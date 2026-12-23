use super::*;
use std::time::{Duration, Instant};
use vault::{SearchOrder, SearchPreferences};

#[derive(Default)]
pub(super) struct Panel {
    menu: Option<Menu>,
    due: Option<Instant>,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Menu {
    Sort,
    Options,
    Copy,
}
#[derive(Clone, Copy)]
pub(super) enum Action {
    Toggle(Menu),
    Order(SearchOrder),
    Explain,
    Collapse,
    More,
    History,
    Forget,
    Bookmark,
    Recent(usize),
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
            let mut settings = self.workspace.search.clone();
            settings.remember(&self.term);
            self.save_search(settings);
        }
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
        let mut p = self.workspace.search.clone();
        match action {
            Toggle(m) => {
                self.search_panel.menu = (menu != Some(m)).then_some(m);
                return;
            }
            Order(order) => p.order = order,
            Explain => p.explain = !p.explain,
            Collapse => p.collapsed = !p.collapsed,
            More => p.extended = !p.extended,
            Bookmark => {
                if self.workspace.bookmarks_enabled {
                    self.mark_search(w, cx);
                }
                return;
            }
            Forget => {
                p.recent.clear();
                self.search_panel.due = None
            }
            History => {
                p.history_off = !p.history_off;
                self.search_panel.due = None
            }
            Recent(i) => {
                if let Some(text) = p.recent.get(i) {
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
        let reload =
            p.extended != self.workspace.search.extended || p.order != self.workspace.search.order;
        if self.save_search(p) && reload {
            self.offset = 0;
            self.refresh(cx)
        }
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
                list = list.child(self.btn(
                    94500 + i,
                    text.clone(),
                    Cmd::SearchPanel(Action::Recent(i)),
                    cx,
                ))
            }
            list = list.child(self.btn(
                94530,
                "Очистить историю".into(),
                Cmd::SearchPanel(Action::Forget),
                cx,
            ))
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
