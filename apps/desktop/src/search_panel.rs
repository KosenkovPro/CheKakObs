use super::*;
mod cursor;
pub(crate) mod mcp;
pub(crate) use cursor::Anchor;
use std::time::{Duration, Instant};
use vault::{SearchOrder, SearchPreferences};

#[derive(Default)]
pub(super) struct Panel {
    cursor: cursor::Cursor,
    menu: Option<Menu>,
    due: Option<Instant>,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Menu {
    Sort,
    Options,
    Copy,
}
#[derive(Clone)]
pub(super) enum Action {
    Toggle(Menu),
    Order(SearchOrder),
    Explain,
    Collapse,
    FoldAll(bool),
    More,
    History,
    Forget,
    ForgetOne(String),
    Bookmark,
    Recent(String),
    Copy(bool),
}
impl Desk {
    fn save_search(&mut self, settings: SearchPreferences) -> bool {
        if self.workspace.search == settings {
            return true;
        }
        let mut next = self.workspace.clone();
        next.search = settings;
        match self.v.save_workspace(&self.workspace, &next) {
            Ok(()) => {
                self.workspace = next;
                true
            }
            Err(e) => {
                self.status = e;
                false
            }
        }
    }
    pub(super) fn remember_search(&mut self) {
        if self.search_panel.due.take().is_some()
            && self.results.as_ref().is_some_and(|r| r.error.is_none())
        {
            self.record_search(&self.term.clone());
        }
    }
    pub(crate) fn record_search(&mut self, term: &str) -> bool {
        let mut settings = self.workspace.search.clone();
        settings.remember(term);
        self.save_search(settings)
    }
    pub(super) fn poll_recent(&mut self, term: &str, cx: &mut Context<Self>) {
        if term != self.term {
            self.search_panel.menu = None;
            self.search_panel.due = (!term.is_empty() && !self.workspace.search.history_off)
                .then(|| Instant::now() + Duration::from_secs(2));
        } else if self.results.is_some()
            && self.search_panel.due.is_some_and(|t| Instant::now() >= t)
        {
            self.remember_search();
            cx.notify()
        }
    }
    pub(super) fn panel_action(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        use self::Action::*;
        let menu = self.search_panel.menu.take();
        let p = &self.workspace.search;
        match action {
            Toggle(m) => {
                self.search_panel.menu = (menu != Some(m)).then_some(m);
                return;
            }
            Order(_) | Explain | Collapse | FoldAll(_) | More => {
                self.search_display(action, cx);
                return;
            }
            Bookmark => {
                if self.workspace.bookmarks_enabled {
                    self.mark_search(w, cx);
                }
                return;
            }
            Forget | History | ForgetOne(_) => {
                self.change_search_history(action);
            }
            Recent(text) => {
                if !p.history_off && p.recent.contains(&text) && !self.q.read(cx).is_composing() {
                    self.q.update(cx, |q, cx| {
                        q.set_value(text.clone(), w, cx);
                        q.focus(w, cx);
                        q.select_all(w, cx)
                    });
                }
                return;
            }
            Copy(wiki) => {
                if self.q.read(cx).value().as_ref() == self.term
                    && let Some(text) = self.results.as_ref().and_then(|r| r.copy_text(wiki))
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.status = "Результаты скопированы".into()
                }
                return;
            }
        }
    }
    pub(crate) fn change_search_history(&mut self, action: Action) -> bool {
        let mut p = self.workspace.search.clone();
        match action {
            Action::Forget => p.recent.clear(),
            Action::ForgetOne(query) => {
                if p.history_off || !p.recent.contains(&query) {
                    return false;
                }
                p.recent.retain(|entry| entry != &query);
            }
            Action::History => p.history_off = !p.history_off,
            _ => return false,
        }
        // Invalidate delayed writes in every window, even when the list was empty.
        self.search_panel.due = None;
        self.search_history_epoch = Arc::new(());
        self.save_search(p)
    }
    pub(crate) fn search_display(&mut self, action: Action, cx: &mut Context<Self>) -> bool {
        use self::Action::*;
        let mut p = self.workspace.search.clone();
        match action {
            Order(order) => p.order = order,
            Explain => p.explain = !p.explain,
            FoldAll(value) => p.collapsed = value,
            Collapse => p.collapsed = !p.collapsed,
            More => p.extended = !p.extended,
            _ => return false,
        }
        let reload =
            p.extended != self.workspace.search.extended || p.order != self.workspace.search.order;
        if self.save_search(p) {
            if reload {
                self.refresh(cx)
            } else if matches!(action, Collapse | FoldAll(_)) {
                self.fold_all_results(cx);
            }
            true
        } else {
            false
        }
    }
    pub(crate) fn forget_query_button(&self, index: usize, query: &str) -> Stateful<Div> {
        let hover = self.selected();
        div()
            .id(("forget-recent-query", index))
            .role(Role::Button)
            .aria_label(format!("Убрать из истории поиска · {query}"))
            .flex_none()
            .px_2()
            .py_1()
            .rounded_sm()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .child("×")
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            .tooltip(|w, cx| {
                gpui_component::tooltip::Tooltip::new("Убрать из истории поиска").build(w, cx)
            })
    }
    pub(super) fn recent_view(&self, cx: &Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("recent-search")
            .max_h(px(210.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .text_xs();
        let p = &self.workspace.search;
        if !p.history_off && !p.recent.is_empty() {
            list = list.child(
                div()
                    .py_2()
                    .text_color(self.accent())
                    .child("Недавние запросы"),
            );
            for (i, text) in p.recent.iter().enumerate() {
                let query = text.clone();
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(div().min_w_0().flex_1().overflow_hidden().child(self.btn(
                            94500 + i,
                            text.clone(),
                            Cmd::SearchPanel(Action::Recent(text.clone())),
                            cx,
                        )))
                        .child(self.forget_query_button(i, text).on_click(cx.listener(
                            move |d, _, w, cx| {
                                d.panel_action(Action::ForgetOne(query.clone()), w, cx);
                                cx.notify();
                            },
                        ))),
                )
            }
            list = list.child(self.btn(
                94530,
                "Очистить историю".into(),
                Cmd::SearchPanel(Action::Forget),
                cx,
            ))
        }
        if self.workspace.bookmarks_enabled
            && self
                .workspace
                .targets
                .iter()
                .any(|b| matches!(b, vault::Bookmark::Search { .. }))
        {
            list = list.child(
                div()
                    .py_2()
                    .text_color(self.accent())
                    .child("Запросы в закладках"),
            );
            for (i, row) in self.workspace.mark_rows().into_iter().enumerate() {
                if let vault::MarkItem::Target(mark @ vault::Bookmark::Search { .. }) = row.item {
                    let vault::Bookmark::Search {
                        term,
                        case_sensitive,
                    } = &mark
                    else {
                        continue;
                    };
                    let label = if row.title.is_empty() {
                        term.clone()
                    } else {
                        row.title
                    };
                    let label = if *case_sensitive {
                        format!("Aa · {label}")
                    } else {
                        label
                    };
                    list = list.child(self.btn(94531 + i, label, Cmd::VisitMark(mark), cx));
                }
            }
        }
        list
    }
    pub(super) fn search_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        use self::Action::*;
        let p = &self.workspace.search;
        let mut controls = div()
            .flex()
            .flex_col()
            .text_xs()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .child(self.btn(
                        27,
                        if self.case_sensitive { "✓ Aa" } else { "Aa" }.into(),
                        Cmd::Case,
                        cx,
                    ))
                    .child(self.btn(28, "Очистить".into(), Cmd::Clear, cx))
                    .child(self.btn(
                        94300,
                        "⋯".into(),
                        Cmd::SearchPanel(Toggle(Menu::Options)),
                        cx,
                    )),
            )
            .child(self.btn(
                94301,
                format!("↕ {}", p.order.label()),
                Cmd::SearchPanel(Toggle(Menu::Sort)),
                cx,
            ));
        let can_copy = self.results.as_ref().is_some_and(|r| !r.paths.is_empty());
        let mut rows = Vec::new();
        match self.search_panel.menu {
            Some(Menu::Sort) => {
                for order in SearchOrder::ALL {
                    rows.push((order.label(), p.order == order, Order(order)))
                }
            }
            Some(Menu::Options) => {
                if self.workspace.bookmarks_enabled {
                    rows.push((
                        "Запрос в закладках",
                        self.workspace.targets.contains(&vault::Bookmark::Search {
                            term: self.term.clone(),
                            case_sensitive: self.case_sensitive,
                        }),
                        Bookmark,
                    ));
                }
                if can_copy {
                    rows.push(("Копировать результаты…", false, Toggle(Menu::Copy)))
                }
                rows.extend([
                    ("Объяснить запрос", p.explain, Explain),
                    ("Свернуть результаты", p.collapsed, Collapse),
                    ("Больше контекста", p.extended, More),
                    ("Запоминать запросы", !p.history_off, History),
                    ("Очистить историю", false, Forget),
                ]);
            }
            Some(Menu::Copy) if can_copy => rows.extend([
                ("Список [[ссылок]]", false, Copy(true)),
                ("Пути к файлам", false, Copy(false)),
            ]),
            _ => {}
        }
        for (i, (label, checked, action)) in rows.into_iter().enumerate() {
            controls = controls.child(self.btn(
                94310 + i,
                format!("{}{}", if checked { "✓ " } else { "" }, label),
                Cmd::SearchPanel(action),
                cx,
            ))
        }
        controls
    }
}

/// A filename filter may explicitly match the extension normally hidden in
/// the result list. Keep it visible whenever a highlight would be clipped.
pub(crate) fn path_label(
    path: &str,
    matches: &[std::ops::Range<usize>],
    count: Option<usize>,
    marker: Rgba,
) -> StyledText {
    let stem = path.strip_suffix(".md").unwrap_or(path);
    let shown = if matches.iter().any(|r| r.end > stem.len()) {
        path
    } else {
        stem
    };
    let label = match count {
        Some(n) => format!("{shown}  ·  {n}"),
        None => shown.to_owned(),
    };
    StyledText::new(label).with_highlights(matches.iter().cloned().map(|range| {
        (
            range,
            HighlightStyle {
                background_color: Some(marker.into()),
                ..Default::default()
            },
        )
    }))
}

pub(crate) fn excerpt_controls<T: 'static>(
    group: &vault::SearchGroup,
    id: usize,
    loading: bool,
    cx: &Context<T>,
    turn: impl Fn(&mut T, bool, &mut Context<T>) + Clone + 'static,
) -> Div {
    let mut bar = div().flex().flex_none().items_center().text_xs();
    if loading {
        return bar.px_1().child("Загрузка…");
    }
    for forward in [false, true] {
        let enabled = if forward {
            group.more_lines
        } else {
            group.line_offset > 0
        };
        if !enabled {
            continue;
        }
        let hint = if forward {
            "Следующие совпадения в файле · Ctrl+Shift+PageDown"
        } else {
            "Предыдущие совпадения в файле · Ctrl+Shift+PageUp"
        };
        let turn = turn.clone();
        let label = if forward { "›" } else { "‹" };
        let start = group.line_offset + 1;
        let end = group.line_offset + group.lines.len();
        bar = bar.child(
            div()
                .id(("search-excerpts", id * 2 + usize::from(forward)))
                .role(Role::Button)
                .aria_label(hint)
                .cursor_pointer()
                .rounded_sm()
                .px_1()
                .py_1()
                .hover(|d| d.bg(rgba(0x88888848)))
                .child(label)
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(format!(
                        "{hint} · показаны {start}–{end}"
                    ))
                    .build(w, cx)
                })
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .on_click(cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    turn(s, forward, cx);
                })),
        );
    }
    bar
}
