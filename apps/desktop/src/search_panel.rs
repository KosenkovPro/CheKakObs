use super::*;
pub(crate) mod canvas;
mod cursor;
pub(crate) use canvas::SearchCards;
mod result_menu;
pub(crate) use result_menu::{MatchPart, ResultAction, ResultPanel, copy_result, result_menu};
mod navigation;
mod viewport;
pub(crate) use self::navigation::Navigation;
pub(crate) use viewport::{Restore as ViewportRestore, ResultsScroll};
mod style;
pub(crate) use style::Style;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SearchOpen {
    Current,
    Duplicate,
    Place(SearchPlace),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SearchPlace {
    Split { down: bool },
    Window,
}

impl SearchOpen {
    /// File results opened from a secondary window must retain the originating
    /// main group across asynchronous handoff. Notes keep their own editor.
    pub(crate) fn file_placement(self, vault: &vault::Vault, path: &str) -> bool {
        matches!(self, Self::Place(_))
            || (self == Self::Duplicate
                && (vault.indexed_page_source(path)
                    || vault.is_board(path)
                    || vault.is_base(path)
                    || vault.local_media(path) == Some(vault::LocalMedia::Pdf)))
    }

    pub(crate) const WINDOW: Self = Self::Place(SearchPlace::Window);

    pub(crate) fn split(down: bool) -> Self {
        Self::Place(SearchPlace::Split { down })
    }

    pub(crate) fn from_modifiers(m: Modifiers) -> Self {
        if !m.control && !m.platform {
            Self::Current
        } else if m.alt {
            Self::split(m.shift)
        } else if m.shift {
            Self::WINDOW
        } else {
            Self::Duplicate
        }
    }
}
mod selection;
pub(crate) use selection::selected_query;
mod operators;
pub(crate) use operators::{Operator, error_link, query_message, select_text};
mod suggestions;
pub(crate) use self::suggestions::{Pick, Suggestion, Suggestions};
mod toolbar;
pub(crate) use toolbar::{MenuCursor, MenuKey, Tool};
pub(crate) mod mcp;
pub(crate) use cursor::Anchor;
use std::time::{Duration, Instant};
use vault::{SearchOrder, SearchPreferences};

#[derive(Default)]
pub(super) struct Panel {
    cursor: cursor::Cursor,
    pub(crate) match_copy: Option<crate::search_navigation::MatchCopy>,
    menu: Option<Menu>,
    menu_cursor: MenuCursor,
    suggestions: Suggestions,
    due: Option<Instant>,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Menu {
    Sort,
    Operators,
    Options,
    Copy,
}
#[derive(Clone, PartialEq)]
pub(super) enum Action {
    Toggle(Menu),
    Operator(Operator),
    Order(SearchOrder),
    InheritDisplay,
    Explain,
    Collapse,
    FoldAll(bool),
    More,
    History,
    Forget,
    ForgetOne(String),
    Bookmark,
    Recent(String),
    Copy(vault::SearchCopy),
    CopyQuery,
    CopyUri(bool),
}

pub(super) fn uri_options(lang: vault::UiLanguage) -> [(&'static str, bool, Action); 2] {
    [
        (
            lang.text("URI поиска CheKakObs", "CheKakObs search URI"),
            false,
            Action::CopyUri(false),
        ),
        (
            lang.text("URI поиска Obsidian", "Obsidian search URI"),
            false,
            Action::CopyUri(true),
        ),
    ]
}

pub(super) fn copy_uri(
    result: Result<String, String>,
    lang: vault::UiLanguage,
    cx: &mut App,
) -> String {
    match result {
        Ok(text) => {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            lang.text("URI поиска скопирован", "Search URI copied")
                .into()
        }
        Err(message) => message,
    }
}

pub(super) fn copy_query(term: &str, case: bool, cx: &mut App) -> String {
    match vault::query_markdown(term, case) {
        Ok(text) => {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            "Блок поиска скопирован".into()
        }
        Err(message) => message,
    }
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
            self.record_search(&self.term.clone(), self.case_sensitive);
        }
    }
    pub(crate) fn record_search(&mut self, term: &str, case: bool) -> bool {
        let mut settings = self.workspace.search.clone();
        settings.remember_with_case(term, case);
        self.save_search(settings)
    }
    pub(super) fn reset_search_scope(&mut self) {
        self.search_panel.cursor = Default::default();
        self.search_panel.match_copy = None;
        self.search_panel.menu = None;
        self.search_panel.menu_cursor = Default::default();
        self.pending_hit = None;
    }

    pub(super) fn schedule_recent(&mut self, term: &str) {
        self.search_panel.due = (!term.is_empty() && !self.workspace.search.history_off)
            .then(|| Instant::now() + Duration::from_secs(2));
    }

    pub(super) fn poll_recent(&mut self, term: &str, cx: &mut Context<Self>) {
        if term != self.term {
            self.search_panel.suggestions = Default::default();
            self.search_panel.menu = None;
            self.schedule_recent(term);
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
        if matches!(action, Copy(_) | CopyQuery | CopyUri(_)) {
            self.search_panel.match_copy = None;
        }
        let p = &self.workspace.search;
        match action {
            Toggle(m) => {
                self.search_panel.menu_cursor = MenuCursor::default();
                self.search_panel.menu = (menu != Some(m)).then_some(m);
                if self.search_panel.menu.is_some() {
                    self.search_panel.cursor.cancel();
                    self.q.update(cx, |q, cx| q.focus(w, cx));
                }
            }
            Operator(op) => {
                self.search_panel.cursor.cancel();
                if let Err(message) = op.insert(&self.q, w, cx) {
                    self.status = message.into();
                }
                cx.notify();
            }
            Order(_) | Explain | Collapse | FoldAll(_) | More | InheritDisplay => {
                self.search_display(action, cx);
            }
            Bookmark => {
                if self.workspace.bookmarks_enabled {
                    self.mark_search(w, cx);
                }
            }
            Forget | History | ForgetOne(_) => {
                self.change_search_history(action);
            }
            Recent(text) => {
                if !p.history_off
                    && let Some(i) = p.recent.iter().position(|q| q == &text)
                {
                    let case = p.recent_case.get(i).copied().unwrap_or(self.case_sensitive);
                    self.open_saved_search(&text, case, w, cx);
                }
            }
            CopyUri(obsidian) => {
                if !self.q.read(cx).is_composing() {
                    let result =
                        self.v
                            .search_uri(&self.q.read(cx).value(), self.case_sensitive, obsidian);
                    self.status = copy_uri(result, self.appearance.language, cx);
                    cx.notify();
                }
            }
            CopyQuery => {
                if !self.q.read(cx).is_composing() {
                    self.status = copy_query(&self.q.read(cx).value(), self.case_sensitive, cx);
                    cx.notify();
                }
            }
            Copy(format) => {
                if self.search_ready(cx)
                    && !self.q.read(cx).is_composing()
                    && self.search_panel.cursor.turning.is_none()
                    && let Some(text) = self
                        .results
                        .as_ref()
                        .and_then(|r| r.copy_in(&self.v, format))
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.status = self
                        .appearance
                        .language
                        .text("Результаты скопированы", "Results copied")
                        .into()
                } else {
                    self.status = format.copy_error(self.appearance.language).into()
                }
            }
        }
    }
    pub(crate) fn change_search_history(&mut self, action: Action) -> bool {
        let mut p = self.workspace.search.clone();
        match action {
            Action::Forget => {
                p.recent.clear();
                p.recent_case.clear();
            }
            Action::ForgetOne(query) => {
                if p.history_off || !p.recent.contains(&query) {
                    return false;
                }
                p.forget_recent(&query);
            }
            Action::History => p.history_off = !p.history_off,
            _ => return false,
        }
        // Invalidate delayed writes in every window, even when the list was empty.
        self.search_panel.due = None;
        self.search_history_epoch = Arc::new(());
        self.save_search(p)
    }
    pub(crate) fn search_presentation(&self) -> vault::SearchView {
        self.search_view_for(None)
    }

    pub(crate) fn search_view_for(&self, window: Option<vault::LayoutSearch>) -> vault::SearchView {
        window
            .unwrap_or_default()
            .over(self.sidebar.saved.search_display)
            .resolve(&self.workspace.search)
    }

    pub(crate) fn search_preferences(&self) -> SearchPreferences {
        self.sidebar
            .saved
            .search_display
            .preferences(&self.workspace.search)
    }

    pub(crate) fn search_display(&mut self, action: Action, cx: &mut Context<Self>) -> bool {
        use self::Action::*;
        let before = self.search_presentation();
        let mut local = self.sidebar.saved.search_display;
        let mut base = self.workspace.search.clone();
        let fold = matches!(action, Collapse | FoldAll(_));
        fn set<T>(local: &mut Option<T>, base: &mut T, value: T) {
            if local.is_some() {
                *local = Some(value);
            } else {
                *base = value;
            }
        }
        match action {
            Order(order) => set(&mut local.order, &mut base.order, order),
            Explain => set(&mut local.explain, &mut base.explain, !before.explain),
            FoldAll(value) => set(&mut local.collapsed, &mut base.collapsed, value),
            Collapse => set(&mut local.collapsed, &mut base.collapsed, !before.collapsed),
            More => set(&mut local.extended, &mut base.extended, !before.extended),
            InheritDisplay => local = Default::default(),
            _ => return false,
        }
        if !self.save_search(base) {
            return false;
        }
        self.sidebar.saved.search_display = local;
        let after = self.search_presentation();
        if fold || before.collapsed != after.collapsed {
            self.fold_all_results(cx);
        }
        if before.extended != after.extended || before.order != after.order {
            self.refresh(cx);
        }
        cx.notify();
        true
    }
    pub(crate) fn forget_query_button(&self, index: usize, query: &str) -> Stateful<Div> {
        let lang = self.appearance.language;
        let hover = self.selected();
        div()
            .id(("forget-recent-query", index))
            .role(Role::Button)
            .aria_label(format!(
                "{} · {query}",
                lang.text("Убрать из истории поиска", "Remove from search history")
            ))
            .flex_none()
            .px_2()
            .py_1()
            .rounded_sm()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .child("×")
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            .tooltip(move |w, cx| {
                gpui_component::tooltip::Tooltip::new(
                    lang.text("Убрать из истории поиска", "Remove from search history"),
                )
                .build(w, cx)
            })
    }
    pub(super) fn open_saved_search(
        &mut self,
        term: &str,
        case: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.search_enabled || self.q.read(cx).is_composing() {
            return;
        }
        self.parked_query = None;
        self.search_open = true;
        self.left = true;
        self.bookmarks = false;
        self.search_panel = Default::default();
        self.case_sensitive = case;
        self.offset = 0;
        self.term = term.to_owned();
        self.schedule_recent(term);
        self.q.update(cx, |q, cx| {
            q.set_value(term.to_owned(), w, cx);
            q.focus(w, cx);
            q.select_all(w, cx);
        });
        self.refresh(cx);
        cx.notify();
    }

    fn after_query_edit(&mut self, cx: &mut Context<Self>) {
        self.search_panel.cursor.cancel();
        self.search_panel.menu = None;
        self.search_panel.suggestions = Default::default();
        self.parked_query = None;
        self.search_open = true;
        let query = self.q.read(cx).value().to_string();
        if self.term != query {
            self.poll_recent(&query, cx);
            self.term = query;
            self.offset = 0;
            self.refresh(cx);
        }
        cx.notify();
    }

    pub(super) fn clear_vault_query(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.q.read(cx).is_composing() {
            return;
        }
        self.action(Cmd::Clear, w, cx);
        self.search_open = true;
        cx.notify();
    }

    pub(super) fn search_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        let term = self.q.read(cx).value();
        let complete = term.as_ref() == self.term
            && self
                .results
                .as_ref()
                .is_some_and(|r| !r.paths.is_empty() && r.paths.len() == r.files);
        self.search_toolbar(
            None,
            &term,
            self.case_sensitive,
            self.search_panel.menu,
            self.results.as_ref().filter(|_| complete),
            &self.search_panel.menu_cursor,
            |button, tool| {
                button.on_click(cx.listener(move |s, _, w, cx| {
                    if s.q.read(cx).is_composing() {
                        return;
                    }
                    match tool.clone() {
                        Tool::Option(action) => s.action(Cmd::SearchPanel(action), w, cx),
                        Tool::Case => {
                            s.search_panel.menu = None;
                            s.action(Cmd::Case, w, cx);
                            s.q.update(cx, |q, cx| q.focus(w, cx));
                        }
                        Tool::Refresh => {
                            s.search_panel.menu = None;
                            s.refresh(cx);
                        }
                    }
                    cx.notify();
                }))
            },
        )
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
    lang: vault::UiLanguage,
    group: &vault::SearchGroup,
    id: usize,
    loading: bool,
    cx: &Context<T>,
    turn: impl Fn(&mut T, bool, &mut Context<T>) + Clone + 'static,
) -> Div {
    let mut bar = div().flex().flex_none().items_center().text_xs();
    if loading {
        return bar.px_1().child(lang.text("Загрузка…", "Loading…"));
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
            lang.text(
                "Следующие совпадения в файле · Ctrl+Shift+PageDown",
                "Next matches in file · Ctrl+Shift+PageDown",
            )
        } else {
            lang.text(
                "Предыдущие совпадения в файле · Ctrl+Shift+PageUp",
                "Previous matches in file · Ctrl+Shift+PageUp",
            )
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
                        "{hint} · {} {start}–{end}",
                        lang.text("показаны", "showing")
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

#[cfg(test)]
mod opening_tests {
    use super::*;

    #[test]
    fn search_modifiers_distinguish_window_tab_and_both_splits() {
        for platform in [false, true] {
            let mods = |alt, shift| Modifiers {
                control: !platform,
                platform,
                alt,
                shift,
                ..Default::default()
            };
            assert!(SearchOpen::from_modifiers(mods(false, false)) == SearchOpen::Duplicate);
            assert!(SearchOpen::from_modifiers(mods(false, true)) == SearchOpen::WINDOW);
            for down in [false, true] {
                assert!(SearchOpen::from_modifiers(mods(true, down)) == SearchOpen::split(down));
            }
        }
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        assert!(SearchOpen::from_modifiers(shift) == SearchOpen::Current);
    }
}
