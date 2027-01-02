use super::*;
use crate::search_navigation::{Destination, WindowHit};
use palette::Target;
use std::sync::Weak;

mod canvas;
mod groups;
pub(crate) use canvas::WindowSearchDrag;
mod history;
mod mcp;
mod options;
const PAGE: usize = vault::WindowSearch::PAGE;

// Rebuild results from the current index. Never persist excerpts or open a saved path directly.
pub(crate) fn snapshot_search(
    h: AnyWindowHandle,
    desk: &Desk,
    cx: &mut App,
) -> Option<vault::WindowSearch> {
    h.update(cx, |_, w, cx| {
        let view = Root::read(w, cx).view().clone().downcast::<Popout>().ok()?;
        let window = view.read(cx);
        let p = &window.search;
        let query = p.input.read(cx).value().to_string();
        let file_folds = window.files.snapshot_folds();
        let tree_position = window.files.snapshot_tree(desk);
        let bookmark_position = window.mark_cursor.snapshot(&window.mark_scroll, desk);
        if !window.files.visible
            && bookmark_position.is_none()
            && tree_position.is_none()
            && file_folds.is_empty()
            && !window.marks
            && !p.visible
            && query.is_empty()
            && p.width.is_none()
            && p.display.inherited()
            && window.files.overrides == (None, None)
            && window.last_left.is_none()
            && !p.case
        {
            return None;
        }
        let current = query.trim() == p.last_query && !p.last_query.is_empty();
        let mut state = vault::WindowSearch {
            search_display: p.display,
            file_order: window.files.overrides.0,
            follow_file: window.files.overrides.1,
            last_navigation: window
                .left_key()
                .is_none()
                .then_some(window.last_left)
                .flatten()
                .map(str::to_owned),
            width: p.width,
            bookmarks_visible: window.marks,
            bookmark_position,
            tree_position,
            files_visible: window.files.visible,
            file_folds,
            position: current.then(|| p.position()).flatten(),
            viewport: current.then(|| p.viewport_snapshot()).flatten(),
            exceptions: if current {
                p.groups.exceptions.clone()
            } else {
                Default::default()
            },
            collapsed: (current && !p.groups.exceptions.is_empty()).then_some(p.groups.collapsed),
            visible: p.visible,
            query,
            case_sensitive: p.case,
            offset: if current { p.page } else { 0 },
            selected: if current { p.selected } else { 0 },
        };
        if !state.valid() {
            state.position = None;
            state.viewport = None;
            state.exceptions.clear();
            state.collapsed = None;
        }
        state.valid().then_some(state)
    })
    .ok()
    .flatten()
}
struct Scope {
    display: vault::LayoutSearch,
    query: Weak<vault::PanelQuery>,
    vault: Weak<Vault>,
    epoch: Weak<()>,
    settings: vault::SearchPreferences,
}
impl Scope {
    fn current(&self, d: &Desk) -> bool {
        let view = d.search_view_for(Some(self.display));
        self.query.upgrade().is_some_and(|q| !q.cancelled())
            && self.vault.ptr_eq(&Arc::downgrade(&d.v))
            && self.epoch.ptr_eq(&Arc::downgrade(&d.window_search_epoch))
            && self.settings.order == view.order
            && self.settings.excluded == d.workspace.search.excluded
            && self.settings.extended == view.extended
    }
}
pub(super) struct Panel {
    display: vault::LayoutSearch,
    pub(super) input: Entity<InputState>,
    pub(super) visible: bool,
    pub(super) width: Option<u16>,
    generation: u64,
    last_query: String,
    last_case: bool,
    case: bool,
    scope: Option<Scope>,
    // Retain the rules even while a hidden panel has no running query.
    last_exclusions: Option<String>,
    cancel: Arc<vault::PanelQuery>,
    jump: Arc<()>,
    turning: Option<(usize, Weak<()>)>,
    page: usize,
    selected: usize,
    anchor: Option<search_panel::Anchor>,
    waiting: bool,
    groups: groups::Groups,
    menu: Option<search_panel::Menu>,
    menu_cursor: search_panel::MenuCursor,
    suggestions: search_panel::Suggestions,
    results: Option<vault::Results>,
    message: Option<String>,
    pending: bool,
    restore_selection: bool,
    viewport: search_panel::ViewportRestore,
    position: Option<vault::SearchPosition>,
    history: Option<history::Pending>,
    enter: Option<sidebar::Enter<(Target, Option<u64>, search_panel::SearchOpen)>>,
}
#[cfg(all(test, windows))]
impl Popout {
    pub(crate) fn test_search(h: AnyWindowHandle, cx: &mut App) -> Option<(String, usize)> {
        h.update(cx, |_, w, cx| {
            let view = Root::read(w, cx).view().clone().downcast::<Popout>().ok()?;
            let p = &view.read(cx).search;
            if !p.visible || p.pending {
                return None;
            }
            Some((
                p.input.read(cx).value().to_string(),
                p.results.as_ref()?.files,
            ))
        })
        .ok()
        .flatten()
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
impl Panel {
    pub(super) fn new(
        w: &mut Window,
        cx: &mut Context<Popout>,
        saved: Option<vault::WindowSearch>,
    ) -> Self {
        let query = saved.as_ref().map(|s| s.query.clone()).unwrap_or_default();
        let last_query = query.trim().to_owned();
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Поиск по содержимому")
                .default_value(query)
        });
        cx.subscribe(
            &input,
            |p, _, ev: &gpui_component::input::InputEvent, cx| {
                if matches!(ev, gpui_component::input::InputEvent::Change)
                    && p.search.visible
                    && p.search.input.read(cx).value().trim() != p.search.last_query
                {
                    p.start_search(0, true, cx);
                }
            },
        )
        .detach();
        let mut groups = groups::Groups::default();
        if let Some(state) = &saved {
            groups.collapsed = state.collapsed.unwrap_or_default();
            groups.exceptions = state.exceptions.clone();
        }
        Self {
            display: saved.as_ref().map(|s| s.search_display).unwrap_or_default(),
            input,
            generation: 0,
            visible: saved.as_ref().is_some_and(|s| s.visible),
            width: saved
                .as_ref()
                .and_then(|s| s.width)
                .map(|n| n.clamp(160, 600)),
            last_query,
            last_case: saved.as_ref().is_some_and(|s| s.case_sensitive),
            case: saved.as_ref().is_some_and(|s| s.case_sensitive),
            scope: None,
            last_exclusions: None,
            cancel: Default::default(),
            jump: Arc::new(()),
            turning: None,
            page: saved.as_ref().map_or(0, |s| s.offset),
            selected: saved.as_ref().map_or(0, |s| s.selected),
            anchor: None,
            waiting: false,
            restore_selection: saved.is_some(),
            viewport: search_panel::ViewportRestore::new(
                saved.as_ref().and_then(|s| s.viewport.clone()),
            ),
            position: saved.and_then(|s| s.position),
            history: None,
            enter: None,
            groups,
            menu: None,
            menu_cursor: Default::default(),
            suggestions: Default::default(),
            results: None,
            message: None,
            pending: false,
        }
    }
    pub(super) fn focused(&self, w: &Window, cx: &App) -> bool {
        self.visible && self.input.read(cx).focus_handle(cx).is_focused(w)
    }
    fn turning_group(&self) -> Option<usize> {
        self.turning
            .as_ref()
            .and_then(|(group, token)| token.ptr_eq(&Arc::downgrade(&self.jump)).then_some(*group))
    }
    fn viewport_snapshot(&self) -> Option<vault::SearchViewport> {
        self.viewport.saved().or_else(|| {
            if self.pending {
                return None;
            }
            search_panel::ResultsScroll::Window(&self.groups.scroll)
                .snapshot(self.results.as_ref()?, &|p| self.groups.closed(p))
        })
    }

    fn stop(&mut self) {
        self.viewport = search_panel::ViewportRestore::new(self.viewport_snapshot());
        self.enter = None;
        self.cancel.cancel();
        self.cancel = Arc::default();
        self.jump = Arc::new(());
        self.pending = false;
        self.scope = None;
        self.results = None;
        self.groups.clear();
        self.menu = None;
        self.suggestions = Default::default();
        self.message = None;
    }
    fn position(&self) -> Option<vault::SearchPosition> {
        self.position
            .clone()
            .or_else(|| self.anchor.as_ref().map(search_panel::Anchor::position))
            .or_else(|| {
                if self.waiting || self.restore_selection {
                    return None;
                }
                self.item(self.selected)
                    .map(|(path, h)| vault::SearchPosition::new(&path, h.as_ref()))
            })
    }
    fn navigate_to(&mut self, i: usize) {
        self.viewport = Default::default();
        self.enter = None;
        self.jump = Arc::new(());
        self.select(i);
        self.groups.reveal(i);
    }

    fn select(&mut self, i: usize) {
        self.position = None;
        self.selected = i;
        self.anchor = self
            .item(i)
            .map(|(path, hit)| search_panel::Anchor::new(path, hit));
        self.waiting = false;
        self.restore_selection = false;
    }
    fn install(&mut self, rows: vault::Results, complete: bool) {
        if complete {
            self.groups
                .exceptions
                .retain(|path| rows.groups.iter().any(|g| g.path == *path));
        }
        let old_row = self.groups.choices.get(self.selected).copied();
        self.groups.build(&rows);
        let top = if complete {
            let groups = &self.groups;
            self.viewport.resolve(&rows, |p| groups.closed(p))
        } else {
            None
        };
        let mut unresolved = false;
        if complete && let Some(position) = self.position.take() {
            self.anchor = position
                .resolve(&rows)
                .map(|(path, hit)| search_panel::Anchor::new(path, hit));
            unresolved = self.anchor.is_none();
        }
        let found = self
            .anchor
            .as_ref()
            .and_then(|a| a.locate(&rows, |path| self.groups.closed(path)));
        let lost = unresolved || (self.anchor.is_some() && found.is_none());
        self.results = Some(rows);
        self.waiting = !complete && (lost || self.restore_selection);
        if self.waiting {
            return;
        }
        if lost {
            // Never execute an outstanding jump against a replacement row.
            self.enter = None;
            self.jump = Arc::new(());
            self.anchor = None;
            self.selected = 0;
            if self.restore_selection {
                self.message = Some("Сохранённое совпадение изменилось или исчезло".into());
            }
            self.groups.scroll.scroll_to(Default::default());
        }
        let index = found
            .unwrap_or(self.selected)
            .min(self.len().saturating_sub(1));
        let reveal = self.restore_selection
            || self.selected != index
            || (self.anchor.is_some() && self.groups.choices.get(index).copied() != old_row);
        if self.anchor.is_some() || self.restore_selection {
            let closed = self
                .item(index)
                .is_some_and(|(path, _)| self.groups.closed(&path));
            if closed && self.anchor.is_some() {
                self.selected = index;
            } else {
                self.select(index);
            }
        } else {
            self.selected = index;
        }
        if complete {
            self.restore_selection = false;
        }
        if let Some(row) = top {
            self.groups.scroll.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
        } else if reveal && self.len() > 0 {
            self.groups.reveal(index);
        }
    }
    fn len(&self) -> usize {
        self.groups.choices.len()
    }
    fn item(&self, index: usize) -> Option<(String, Option<vault::SearchHit>)> {
        let row = self.groups.rows.get(*self.groups.choices.get(index)?)?;
        let g = self.results.as_ref()?.groups.get(row.group)?;
        Some((
            g.path.clone(),
            row.line.and_then(|i| g.lines.get(i).cloned()),
        ))
    }
}
impl Popout {
    pub(super) fn toggle_marks(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.search.input.read(cx).is_composing() {
            return;
        }
        if self.search.visible {
            self.hide_search(w, cx);
        }
        if self.files.visible {
            self.hide_files(w, cx);
        }
        self.last_left = Some("bookmarks");
        self.marks = !self.marks;
        if self.marks {
            self.mark_cursor.focus.focus(w, cx);
        } else if self.mark_cursor.focus.is_focused(w) {
            self.close_palette(w, cx);
        }
        cx.notify();
    }

    pub(super) fn search_in_tree_folder(
        &mut self,
        query: String,
        case: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = query.len();
        self.saved_search(query, case, w, cx);
        self.search
            .input
            .update(cx, |field, cx| field.set_selected_range(end..end, cx));
    }

    fn after_query_edit(&mut self, cx: &mut Context<Self>) {
        self.search.enter = None;
        self.search.menu = None;
        self.search.suggestions = Default::default();
        if self.search.input.read(cx).value().trim() != self.search.last_query {
            self.start_search(0, true, cx);
        }
        cx.notify();
    }

    fn clear_vault_query(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.search.input.read(cx).is_composing() {
            return;
        }
        self.search.input.update(cx, |field, cx| {
            field.replace_all("", w, cx);
            field.focus(w, cx);
        });
        self.after_query_edit(cx);
    }

    pub(super) fn saved_search(
        &mut self,
        term: String,
        case: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.search.input.read(cx).is_composing() {
            return;
        }
        self.files.visible = false;
        self.marks = false;
        self.search.visible = true;
        self.search.case = case;
        self.search.input.update(cx, |q, cx| {
            q.set_value(term, w, cx);
            q.focus(w, cx);
            q.select_all(w, cx);
        });
        self.start_search(0, true, cx);
        cx.notify();
    }

    pub(super) fn open_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.files.visible = false;
        self.marks = false;
        let h = w.window_handle();
        let Ok((case, selected)) = self.desk.read_with(cx, |d, cx| {
            let editor = match Target::current(d, h) {
                Some(Target::Editor(id)) if !self.readers.contains_key(&id) => {
                    d.window_tab(h).map(|t| t.e.clone())
                }
                Some(Target::Blank(i)) => d.linked_tab(h, i).and_then(|l| l.editor()),
                _ => None,
            };
            let selected = editor
                .filter(|editor| editor.read(cx).focus_handle(cx).is_focused(w))
                .and_then(|editor| {
                    search_panel::selected_query(&editor, false, cx).map(|s| s.query)
                });
            let selected = selected.or_else(|| {
                let Target::Editor(id) = Target::current(d, h)? else {
                    return None;
                };
                let reader = self.readers.get(&id)?;
                if !reader.focus.is_focused(w) || !reader.current_for(d.window_tab(h)?, cx) {
                    return None;
                }
                self.reader_selection.query(
                    &reader.sources,
                    &reader.rows,
                    &d.selection_hidden(&reader.rows),
                )
            });
            (d.case_sensitive, selected)
        }) else {
            return;
        };
        if !self.search.visible && self.search.input.read(cx).value().is_empty() {
            self.search.case = case;
        }
        self.clear_preview(w, cx);
        let changed = selected
            .as_ref()
            .is_some_and(|text| text.trim() != self.search.last_query);
        self.search.visible = true;
        self.search.input.update(cx, |q, cx| {
            if let Some(text) = selected
                && q.value().as_ref() != text
            {
                q.set_value(text, w, cx);
            }
            q.focus(w, cx);
            q.select_all(w, cx);
        });
        if changed || self.search.scope.is_none() {
            let changed = self.search.input.read(cx).value().trim() != self.search.last_query;
            self.start_search(if changed { 0 } else { self.search.page }, changed, cx);
        }
        cx.notify();
    }

    pub(super) fn hide_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.search.input.read(cx).is_composing() {
            return;
        }
        self.remember_window_query(cx);
        self.search.history = None;
        if self.search.anchor.is_none() && !self.search.restore_selection && !self.search.waiting {
            self.search.anchor = self
                .search
                .item(self.search.selected)
                .map(|(path, h)| search_panel::Anchor::new(path, h));
        }
        self.last_left = Some("search");
        self.search.visible = false;
        self.search.stop();
        self.close_palette(w, cx);
    }
    pub(super) fn sync_search(&mut self, parent: &Entity<Desk>, cx: &mut Context<Self>) {
        if !self.search.visible {
            return;
        }
        let d = parent.read(cx);
        let view = d.search_view_for(Some(self.search.display));
        if self.search.groups.collapsed != view.collapsed {
            self.search.groups.collapsed = view.collapsed;
            self.search.groups.exceptions.clear();
            self.search.regroup();
        }
        if !d.workspace.search_enabled {
            self.search.history = None;
            self.search.visible = false;
            self.search.stop();
            self.resume_editor = true;
        } else if self.search.scope.as_ref().map_or_else(
            || !self.search.input.read(cx).value().trim().is_empty(),
            |s| !s.current(d),
        ) {
            self.start_search(self.search.page, false, cx);
        }
    }

    fn start_search(&mut self, page: usize, reset: bool, cx: &mut Context<Self>) {
        self.load_result_page(page, reset, true, cx);
    }
    fn accepts_search_page(&self, token: &Arc<vault::PanelQuery>, cx: &App) -> bool {
        let s = &self.search;
        s.visible
            && Arc::ptr_eq(token, &s.cancel)
            && !token.cancelled()
            && self.desk.upgrade().is_some_and(|parent| {
                let d = parent.read(cx);
                d.workspace.search_enabled && s.scope.as_ref().is_some_and(|scope| scope.current(d))
            })
    }

    fn load_result_page(&mut self, page: usize, reset: bool, follow: bool, cx: &mut Context<Self>) {
        let Some(parent) = self.desk.upgrade() else {
            return;
        };
        let rules = &parent.read(cx).workspace.search.excluded;
        let changed = self
            .search
            .last_exclusions
            .as_ref()
            .is_some_and(|old| old != rules);
        self.search.last_exclusions = Some(rules.clone());
        let page = if changed { 0 } else { page };
        let reset = reset || changed;
        self.search.stop();
        self.search.generation += 1;
        self.search.page = page;
        if reset || self.search.input.read(cx).value().trim() != self.search.last_query {
            self.search.viewport = Default::default();
        }
        if reset {
            self.search.position = None;
            self.search.anchor = None;
            self.search.waiting = false;
            self.search.restore_selection = false;
            self.search.selected = 0;
            self.search.groups.exceptions.clear();
        }
        cx.notify();
        let term = self.search.input.read(cx).value().trim().to_owned();
        // Programmatic tag changes can emit Change after this search has started.
        if term != self.search.last_query || self.search.case != self.search.last_case {
            self.search.last_case = self.search.case;
            self.search.history = self
                .desk
                .read_with(cx, |d, _| history::Pending::new(d, &term))
                .ok()
                .flatten();
        }
        self.search.last_query.clone_from(&term);
        if term.is_empty() {
            return;
        }
        let Ok((v, index, settings, epoch)) = self.desk.read_with(cx, |d, _| {
            (
                d.v.clone(),
                d.search_index.clone(),
                self.search
                    .display
                    .over(d.sidebar.saved.search_display)
                    .preferences(&d.workspace.search),
                Arc::downgrade(&d.window_search_epoch),
            )
        }) else {
            return;
        };
        if self.search.groups.collapsed != settings.collapsed {
            self.search.groups.collapsed = settings.collapsed;
            self.search.groups.exceptions.clear();
        }
        let cancel = self.search.cancel.clone();
        self.search.scope = Some(Scope {
            display: self.search.display,
            query: Arc::downgrade(&cancel),
            vault: Arc::downgrade(&v),
            settings: settings.clone(),
            epoch,
        });
        let case = self.search.case;
        let position = self.search.position();
        let viewport = self.search.viewport.saved();
        self.search.pending = true;
        let (tx, rx) = async_channel::bounded(2);
        let delay = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(130));
        let task = cx.background_executor().spawn(async move {
            delay.await;
            if cancel.cancelled() {
                return None;
            }
            let result = index.find_panel(
                &v,
                vault::SearchRequest::panel(&term, page, case, &settings)
                    .with_position(position.as_ref())
                    .with_viewport(viewport.as_ref()),
                &cancel,
                |r| {
                    if !cancel.cancelled() {
                        let _ = tx.try_send(r.clone());
                    }
                },
            );
            (!cancel.cancelled()).then_some(result)
        });
        let token = self.search.cancel.clone();
        cx.spawn(async move |this, cx| {
            while let Ok(rows) = rx.recv().await {
                if token.cancelled() {
                    return;
                }
                let _ = this.update(cx, |p, cx| {
                    if !p.accepts_search_page(&token, cx) {
                        return;
                    }
                    p.search.install(rows, false);
                    cx.notify();
                });
            }
            if let Some(rows) = task.await
                && !token.cancelled()
            {
                let _ = this.update(cx, |p, cx| {
                    if !p.accepts_search_page(&token, cx) {
                        return;
                    }
                    if rows.error.is_none() {
                        // At most one page correction, even if the vault changes mid-search.
                        let destination = if follow
                            && (p.search.position.is_some() || p.search.anchor.is_some())
                        {
                            p.search.position().and_then(|pos| pos.page(&rows))
                        } else {
                            None
                        }
                        .or_else(|| p.search.viewport.saved()?.position.page(&rows));
                        let last = rows.files.saturating_sub(1) / PAGE * PAGE;
                        let next = destination.unwrap_or(page.min(last));
                        if next != page && follow {
                            let enter = p.search.enter.take();
                            p.load_result_page(next, false, false, cx);
                            if p.search.anchor.is_some() || p.search.position.is_some() {
                                p.search.enter = enter;
                            }
                            return;
                        }
                    }
                    p.search.pending = false;
                    p.search.install(rows, true);
                    p.schedule_history(cx);
                    if let Some(enter) = p.search.enter.take() {
                        let stamp = p.search.jump.clone();
                        enter.dispatch(cx, move |p, _, (target, serial, duplicate), w, cx| {
                            if Arc::ptr_eq(&stamp, &p.search.jump)
                                && !p.search.pending
                                && p.search_target(w.window_handle(), cx) == Some((target, serial))
                            {
                                p.activate_result(p.search.selected, duplicate, w, cx);
                            }
                        });
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn search_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.search.focused(w, cx) {
            return false;
        }
        if self.search.input.read(cx).is_composing() {
            return true;
        }
        let key = e.keystroke.key.as_str();
        let ctrl = e.keystroke.modifiers.control || e.keystroke.modifiers.platform;
        if crate::field_history::field_history_key(&self.search.input, e, w, cx) {
            self.after_query_edit(cx);
            return true;
        }
        if self.search.menu.is_some() || e.keystroke.modifiers.alt {
            use search_panel::MenuKey;
            let s = &self.search;
            let term = s.input.read(cx).value();
            let complete = !s.pending
                && term.trim() == s.last_query
                && s.results
                    .as_ref()
                    .is_some_and(|r| !r.paths.is_empty() && r.paths.len() == r.files);
            if let Ok(Some(key)) = self.desk.read_with(cx, |d, _| {
                d.search_menu_key(
                    Some(s.display),
                    e,
                    &term,
                    s.case,
                    s.menu,
                    complete,
                    &s.menu_cursor,
                )
            }) {
                w.prevent_default();
                cx.stop_propagation();
                match key {
                    MenuKey::Close => self.search.menu = None,
                    MenuKey::Select(index, action) => self.search.menu_cursor.select(index, action),
                    MenuKey::Run(action) => self.option(action, w, cx),
                    MenuKey::Ignore => {}
                }
                cx.notify();
                return true;
            }
        }
        if self.search.menu.is_none()
            && self.search.input.read(cx).value().trim().is_empty()
            && let Ok(rows) = self.desk.read_with(cx, |d, _| d.search_suggestion_rows())
            && let Some(pick) = self.search.suggestions.key(e, &rows)
        {
            w.prevent_default();
            cx.stop_propagation();
            self.pick_search_suggestion(pick, w, cx);
            return true;
        }
        let n = self.search.len();
        match key {
            "escape" => self.hide_search(w, cx),
            "enter" if self.search.turning_group().is_some() => {}
            "enter" if !e.is_held => {
                if self.search.input.read(cx).value().trim() != self.search.last_query {
                    self.start_search(0, true, cx);
                }
                if self.search.pending
                    && (self.search.waiting || self.search.selected >= self.search.len())
                {
                    if let Some((target, serial)) = self.search_target(w.window_handle(), cx) {
                        self.search.enter = Some(sidebar::Enter::new(
                            &self.search.input,
                            (
                                target,
                                serial,
                                search_panel::SearchOpen::from_modifiers(e.keystroke.modifiers),
                            ),
                            w,
                            cx,
                        ));
                    }
                } else {
                    self.activate_result(
                        self.search.selected,
                        search_panel::SearchOpen::from_modifiers(e.keystroke.modifiers),
                        w,
                        cx,
                    );
                }
            }
            "pageup" | "pagedown" if ctrl && e.keystroke.modifiers.shift => {
                if !e.is_held
                    && let Some(row) = self
                        .search
                        .groups
                        .choices
                        .get(self.search.selected)
                        .and_then(|i| self.search.groups.rows.get(*i))
                    && row.line.is_some()
                {
                    self.turn_excerpts(row.group, key == "pagedown", cx);
                }
            }
            "pageup" | "pagedown" if ctrl => {
                if !e.is_held {
                    self.search_page_by(key == "pagedown", cx);
                }
            }
            "up" | "down" | "pageup" | "pagedown" if n > 0 => {
                let panel = &self.search;
                if panel.input.read(cx).value().trim() != panel.last_query {
                    self.start_search(0, true, cx);
                } else if let Some(results) = &panel.results {
                    let nav =
                        search_panel::Navigation::new(results, Some(panel.selected), |path| {
                            panel.groups.closed(path)
                        });
                    if let Some(i) = nav.keyboard(key, ctrl, e.keystroke.modifiers.shift) {
                        self.search.navigate_to(i);
                        cx.notify();
                    }
                }
            }
            _ if ctrl => {
                let Some(chord) = hotkeys::chord(&e.keystroke) else {
                    return true;
                };
                let Ok(Some(cmd)) = self.desk.read_with(cx, |d, _| {
                    d.resolve_shortcut(&chord)
                        .filter(|cmd| d.module_available(cmd))
                }) else {
                    return true;
                };
                match cmd {
                    Cmd::Search => self.search.input.update(cx, |q, cx| q.select_all(w, cx)),
                    Cmd::Palette if !e.is_held => self.open_palette(w, cx),
                    Cmd::Quick
                    | Cmd::Bookmarks
                    | Cmd::RandomNote
                    | Cmd::Today
                    | Cmd::DailyDate
                    | Cmd::Nearby(_)
                    | Cmd::UniqueNote
                    | Cmd::Cycle(_)
                    | Cmd::TabNumber(_)
                    | Cmd::Close
                    | Cmd::NewTab
                    | Cmd::Reopen
                    | Cmd::Settings
                    | Cmd::Layouts
                    | Cmd::LoadLayout(_)
                    | Cmd::Graph(false) => {
                        self.window_command(cmd, palette::Source::Key(e.is_held), w, cx);
                    }
                    _ => return true,
                }
            }
            _ => return true,
        }
        w.prevent_default();
        cx.stop_propagation();
        true
    }
    fn search_page_by(&mut self, next: bool, cx: &mut Context<Self>) {
        if !self.search.visible || self.search.input.read(cx).is_composing() {
            return;
        }
        // Never carry an offset over to a different query or index.
        if self.search.input.read(cx).value().trim() != self.search.last_query
            || self.search.case != self.search.last_case
            || !self.accepts_search_page(&self.search.cancel, cx)
        {
            self.start_search(0, true, cx);
            return;
        }
        if self.search.pending || self.search.turning_group().is_some() {
            return;
        }
        let offset = self.search.page;
        if next
            && self
                .search
                .results
                .as_ref()
                .is_some_and(|r| offset + PAGE < r.files)
        {
            self.start_search(offset + PAGE, true, cx);
        } else if !next && offset > 0 {
            self.start_search(offset.saturating_sub(PAGE), true, cx);
        }
    }
}

impl Popout {
    fn search_target(&self, h: AnyWindowHandle, cx: &App) -> Option<(Target, Option<u64>)> {
        self.desk
            .read_with(cx, |d, _| {
                let target = Target::current(d, h)?;
                let serial = match target {
                    Target::Blank(k) => d.linked_tab(h, k).map(|l| l.visit_id),
                    Target::Editor(_) => None,
                };
                Some((target, serial))
            })
            .ok()
            .flatten()
    }
    fn activate_result(
        &mut self,
        i: usize,
        opening: search_panel::SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_search_item(i, opening, false, w, cx)
    }
    fn open_search_item(
        &mut self,
        i: usize,
        opening: search_panel::SearchOpen,
        header: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.search.visible
            || self.search.input.read(cx).value().trim() != self.search.last_query
        {
            return;
        }
        self.search.enter = None;
        let Some((path, hit)) = self.search.item(i) else {
            return;
        };
        let hit = hit.filter(|_| !header);
        let h = w.window_handle();
        let owner = self.owner;
        let desk = self.desk.clone();
        let Ok(Some((target, serial, task, group))) = desk.read_with(cx, |d, cx| {
            if !self.search.scope.as_ref()?.current(d)
                || d.jump_busy(cx)
                || self.search.input.read(cx).is_composing()
            {
                return None;
            }
            let target = Target::current(d, h)?;
            let serial = match target {
                Target::Blank(k) => d.linked_tab(h, k).map(|l| l.visit_id),
                _ => None,
            };
            let task = hit
                .as_ref()
                .filter(|_| d.v.contains_note(&path))
                .map(|hit| WindowHit::start(d, path.clone(), hit.clone(), cx));
            let group = opening
                .file_placement(&d.v, &path)
                .then(|| Arc::downgrade(&d.main_links[0].group));
            Some((target, serial, task, group))
        }) else {
            return;
        };
        self.remember_window_query(cx);
        self.search.select(i);
        self.search.message = None;
        self.search.jump = Arc::new(());
        let token = self.search.jump.clone();
        self.search.input.update(cx, |q, cx| q.focus(w, cx));
        cx.notify();
        let jump = Jump {
            group,
            h,
            target,
            serial,
            token,
            header,
            path,
            hit,
            opening,
        };
        cx.spawn(async move |this, cx| {
            let checked = match task {
                Some(job) => Some(job.await),
                None => None,
            };
            let _ = owner.update(cx, |_, main, cx| {
                let _ = desk.update(cx, |d, cx| {
                    if !jump.current(&this, d, cx) {
                        return;
                    }
                    if let Err(message) = jump.apply(checked, d, main, cx) {
                        let _ = this.update(cx, |p, cx| {
                            p.search.message = Some(message);
                            cx.notify();
                        });
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }
}

// Verify both the originating tab and the displayed row after the worker finishes.
// A slot index can be reused by an unrelated linked view.
struct Jump {
    group: Option<Weak<()>>,
    h: AnyWindowHandle,
    target: Target,
    serial: Option<u64>,
    token: Arc<()>,
    header: bool,
    path: String,
    hit: Option<vault::SearchHit>,
    opening: search_panel::SearchOpen,
}
impl Jump {
    fn current(&self, this: &WeakEntity<Popout>, d: &Desk, cx: &mut App) -> bool {
        let h = self.h;
        if self
            .group
            .as_ref()
            .is_some_and(|group| !group.ptr_eq(&Arc::downgrade(&d.main_links[0].group)))
            || !d.has_window(h)
            || !d.workspace.search_enabled
            || d.jump_busy(cx)
            || d.rename.is_some()
            || d.picker.is_some()
            || d.deleting.is_some()
            || Target::current(d, h) != Some(self.target)
            || matches!(self.target, Target::Blank(k) if d.linked_tab(h,k).map(|l|l.visit_id)!=self.serial)
        {
            return false;
        }
        h.update(cx, |_, win, cx| {
            this.read_with(cx, |p, cx| {
                let s = &p.search;
                Arc::ptr_eq(&self.token, &s.jump)
                    && win.is_window_active()
                    && s.focused(win, cx)
                    && !s.input.read(cx).is_composing()
                    && s.scope.as_ref().is_some_and(|scope| scope.current(d))
                    && s.input.read(cx).value().trim() == s.last_query
                    && !s.waiting
                    && s.item(s.selected).is_some_and(|(path, hit)| {
                        path == self.path && (self.header || hit == self.hit)
                    })
            })
            .unwrap_or(false)
        })
        .unwrap_or(false)
    }

    fn apply(
        self,
        checked: Option<WindowHit>,
        d: &mut Desk,
        main: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
        let Self {
            h,
            path,
            hit,
            opening,
            ..
        } = self;
        if d.place_file_result(
            &path,
            hit.as_ref(),
            opening,
            crate::search_navigation::ResultOrigin::Search(None, Arc::downgrade(&self.token)),
            main,
            cx,
        ) {
            return Ok(());
        }
        if let search_panel::SearchOpen::Place(place) = opening
            && d.v.contains_note(&path)
        {
            if hit.is_some() && checked.is_none() {
                return Err("Результат поиска изменился".into());
            }
            d.place_search_result(&path, place, checked, main, cx)?;
            if opening != search_panel::SearchOpen::WINDOW {
                main.activate_window();
            }
            return Ok(());
        }
        open_result(
            d,
            h,
            path,
            hit,
            checked,
            opening != search_panel::SearchOpen::Current,
            true,
            main,
            cx,
        )
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "GPUI window and entity contexts are passed separately from view state"
)]
pub(crate) fn open_result(
    d: &mut Desk,
    h: AnyWindowHandle,
    path: String,
    hit: Option<vault::SearchHit>,
    checked: Option<WindowHit>,
    duplicate: bool,
    search: bool,
    main: &mut Window,
    cx: &mut Context<Desk>,
) -> vault::Result<()> {
    if let Some(checked) = checked {
        let (destination, range) = checked.resolve(d, cx)?;
        let row = hit.ok_or("Результат поиска изменился")?.row;
        return match destination {
            Destination::Fresh(note) => d.open_window_source(h, note, (row, range), main, cx),
            Destination::Existing(id) => d.window_match(h, id, Some((row, range)), duplicate, cx),
        };
    }
    if d.v.contains_note(&path) {
        if let Some(t) = d
            .tabs
            .iter()
            .chain(d.linked_sources.values())
            .find(|t| t.n.path == path)
        {
            return d.window_match(h, t.e.entity_id(), None, duplicate, cx);
        }
        d.send_tree_notes(&[path.clone()].into(), &path, h, main, cx);
        if !d.window_tab(h).is_some_and(|t| t.n.path == path) {
            return Err(format!("Не удалось открыть «{path}». {}", d.status));
        }
    } else {
        if !search && (!d.v.is_board(&path) || !d.workspace.canvas) {
            return Err("Источник недоступен. Проверьте файл и модуль «Холст»".into());
        }
        if search && d.search_viewer(&path, duplicate, main, cx) {
            return Ok(());
        }
        main.activate_window();
        if let Some(hit) = hit.filter(|hit| hit.canvas.is_some()) {
            if search {
                d.open_canvas_match(path, &hit, None, main, cx);
            } else {
                d.open_checked_hit(path, hit, true, main, cx);
            }
        } else {
            d.action(Cmd::Open(path), main, cx);
        }
    }
    Ok(())
}

impl Desk {
    pub(super) fn window_match(
        &mut self,
        h: AnyWindowHandle,
        id: EntityId,
        hit: Option<(u32, std::ops::Range<usize>)>,
        duplicate: bool,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let t = self
            .link_source(id)
            .filter(|t| !t.opening && t.conflict.is_none())
            .ok_or("Проверьте исходную вкладку")?;
        let path = t.n.path.clone();
        let local = t.in_window(h);
        let selected = match Target::current(self, h) {
            Some(Target::Blank(k)) if self.linked_tab(h, k).is_some_and(|l| l.source == id) => {
                Some(k)
            }
            _ => None,
        };
        if !duplicate && selected.is_none() && local {
            self.select_window_at(h, id, hit, cx);
            self.visit_document(&path);
            return Ok(());
        }
        let existing = selected.or_else(|| {
            self.window_rows
                .get(&h.window_id())?
                .links
                .iter()
                .find_map(|(&k, l)| (l.source == id).then_some(k))
        });
        let view = h
            .update(cx, |_, win, cx| {
                Root::read(win, cx).view().clone().downcast::<Popout>()
            })
            .map_err(|_| "Окно закрыто")?
            .map_err(|_| "Окно закрыто")?;
        view.update(cx, |p, cx| p.remember_origin(self, h, cx));
        if let Some(k) = existing.filter(|_| !duplicate) {
            let blanks = self
                .window_blanks
                .get_mut(&h.window_id())
                .filter(|b| k < b.len())
                .ok_or("Вкладка закрыта")?;
            blanks.fill(false);
            blanks[k] = true;
        } else {
            self.open_linked_tab(h, id, cx);
        }
        let Some(Target::Blank(k)) = Target::current(self, h) else {
            return Err("Вкладка закрыта".into());
        };
        let link = self
            .linked_tab(h, k)
            .filter(|l| l.source == id)
            .ok_or("Вкладка закрыта")?;
        let input = link.prepare(self, cx).ok_or("Заметка недоступна")?;
        h.update(cx, |_, win, cx| -> vault::Result<()> {
            view.update(cx, |p, cx| {
                let editor = link.sync_editor(input, win, cx);
                editor.update(cx, |e, cx| {
                    if let Some((row, range)) = hit {
                        crate::groups::reveal_selection(e, &range, cx);
                        e.set_cursor_position(
                            gpui_component::input::Position::new(row, 0),
                            win,
                            cx,
                        );
                        e.set_selected_range(range, cx);
                    }
                    e.focus(win, cx);
                });
                p.link_focus = Some(editor.entity_id());
                p.format_error = None;
                cx.notify();
            });
            Ok(())
        })
        .map_err(|_| "Окно закрыто")??;
        self.visit_document(&path);
        Ok(())
    }
}

impl Popout {
    pub(super) fn search_view(&self, d: &Desk, cx: &Context<Self>) -> Option<Div> {
        let lang = d.appearance.language;
        let panel = &self.search;
        if !panel.visible {
            return None;
        }
        let hover = d.selected();
        let accent = d.accent();
        let r = panel.results.as_ref();
        let info = if let Some(error) = r.and_then(|r| r.error) {
            search_panel::query_message(error, lang).to_owned()
        } else if let Some(r) = r {
            format!(
                "{}{} {} · {} {}",
                if panel.pending {
                    lang.text("Поиск…  ", "Searching…  ")
                } else {
                    ""
                },
                lang.text("Совпадений", "Matches"),
                r.total,
                lang.text("Файлов", "Files"),
                r.files
            )
        } else if panel.pending {
            lang.text("Поиск…", "Searching…").into()
        } else {
            lang.text("Введите запрос", "Enter a query").into()
        };
        let button = move |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .cursor_pointer()
                .px_2()
                .py_1()
                .rounded_sm()
                .hover(move |b| b.bg(hover))
                .child(label)
        };
        let n = panel.len();
        let mut body = div()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .w_full()
            .bg(d.panel())
            .p_2()
            .gap_1()
            .text_xs()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .text_color(accent)
                            .child(lang.text("ПОИСК", "SEARCH")),
                    )
                    .child(
                        button("search-close", "×")
                            .aria_label(lang.text("Закрыть поиск", "Close search"))
                            .on_click(cx.listener(|p, _, w, cx| p.hide_search(w, cx))),
                    ),
            )
            .child(d.vault_search_input(&panel.input, cx, |button| {
                button.on_click(cx.listener(|p, _, w, cx| {
                    cx.stop_propagation();
                    p.clear_vault_query(w, cx);
                }))
            }))
            .child(self.search_options(d, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .py_1()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(info)
                            .when_some(
                                r.filter(|_| !panel.pending && !panel.waiting)
                                    .and_then(|rows| {
                                        search_panel::error_link(&panel.input, rows, lang, cx)
                                    }),
                                |d, link| d.child(link.text_color(accent)),
                            ),
                    )
                    .children(self.search_canvas_targets(d, cx))
                    .when(
                        !panel.pending
                            && r.is_some_and(|r| r.files > 0 && r.files == r.paths.len()),
                        |b| {
                            b.child(
                                d.search_copy_button(panel.menu == Some(search_panel::Menu::Copy))
                                    .on_click(cx.listener(|p, _, w, cx| {
                                        if !p.search.input.read(cx).is_composing() {
                                            p.search.input.update(cx, |q, cx| q.focus(w, cx));
                                            p.option(
                                                search_panel::Action::Toggle(
                                                    search_panel::Menu::Copy,
                                                ),
                                                w,
                                                cx,
                                            );
                                        }
                                    })),
                            )
                        },
                    ),
            );
        if panel.input.read(cx).value().trim().is_empty() && panel.menu.is_none() {
            body = body.child(self.search_suggestions(d, cx));
        }
        if d.search_view_for(Some(panel.display)).explain
            && let Some(r) = r
        {
            body = body.child(
                div()
                    .id("search-explain")
                    .max_h(px(92.))
                    .overflow_y_scroll()
                    .child(r.explanation_in(d.appearance.language).to_owned()),
            );
        }
        if let Some(message) = &panel.message {
            body = body.child(div().text_color(accent).child(message.clone()));
        }
        let style = search_panel::Style::resolve(&d.appearance);
        if n > 0 {
            body = body.child(
                list(
                    panel.groups.scroll.clone(),
                    cx.processor(move |p, i: usize, _, cx| {
                        p.result_row(lang, i, hover, accent, style, cx)
                    }),
                )
                .flex_1()
                .min_h_0()
                .w_full(),
            );
            body = panel.viewport.window(body, &panel.groups.scroll);
        }
        if panel.page > 0 || r.is_some_and(|r| r.files > PAGE) {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        button("search-prev", "←")
                            .aria_label(lang.text("Назад", "Previous"))
                            .on_click(cx.listener(|p, _, _, cx| p.search_page_by(false, cx))),
                    )
                    .child(format!(
                        "{} {}",
                        lang.text("Страница", "Page"),
                        panel.page / PAGE + 1
                    ))
                    .child(
                        button("search-next", "→")
                            .aria_label(lang.text("Далее", "Next"))
                            .on_click(cx.listener(|p, _, _, cx| p.search_page_by(true, cx))),
                    ),
            );
        }
        Some(
            body.capture_any_mouse_up(tabs::search_outside)
                .on_mouse_up_out(MouseButton::Left, tabs::search_outside),
        )
    }
}

impl Desk {
    pub(crate) fn defer_tag_search(
        &self,
        name: &str,
        toggle: bool,
        exact: bool,
        stamp: Arc<()>,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        let name = name.to_owned();
        let desk = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = h.update(cx, |_, w, cx| {
                if !desk
                    .read_with(cx, |d, _| d.tag_current(Some(h.window_id()), &stamp))
                    .unwrap_or(false)
                {
                    return;
                }
                let Ok(view) = Root::read(w, cx).view().clone().downcast::<Popout>() else {
                    return;
                };
                view.update(cx, |p, cx| p.try_panel_tag(&name, toggle, exact, w, cx));
            });
        });
    }
}
impl Popout {
    pub(super) fn search_tag(
        &mut self,
        name: &str,
        toggle: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.try_search_tag(name, toggle, w, cx);
    }
    pub(super) fn try_panel_tag(
        &mut self,
        name: &str,
        toggle: bool,
        exact: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let term = crate::tags::tag_query(&self.search.input.read(cx).value(), name, toggle, exact);
        self.try_property_or_tag_search(name, toggle, Some(term), w, cx)
    }
    pub(super) fn try_search_tag(
        &mut self,
        name: &str,
        toggle: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.try_property_or_tag_search(name, toggle, None, w, cx)
    }
    pub(super) fn try_property_or_tag_search(
        &mut self,
        name: &str,
        toggle: bool,
        property_query: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let h = w.window_handle();
        if self.search.input.read(cx).is_composing()
            || self.blank.input.read(cx).is_composing()
            || self.palette.is_some()
            || self.field_sheet.is_some()
            || self.link_choice.is_some()
            || self.blank.quick.is_some()
            || self.picture.is_some()
        {
            return false;
        }
        let Ok(Some((enabled, case))) = self.desk.read_with(cx, |d, cx| {
            if !d.has_window(h) || d.jump_busy(cx) || d.window_slides.contains_key(&h.window_id()) {
                return None;
            }
            if let Some(Target::Blank(k)) = Target::current(d, h)
                && d.linked_tab(h, k)
                    .and_then(|l| l.editor())
                    .is_some_and(|e| e.read(cx).is_composing())
            {
                return None;
            }
            Some((d.workspace.search_enabled, d.case_sensitive))
        }) else {
            return false;
        };
        if !enabled {
            self.format_error = Some("Поиск выключен".into());
            cx.notify();
            return false;
        }
        if self.format_error.as_deref() == Some("Поиск выключен") {
            self.format_error = None;
        }
        let raw = self.search.input.read(cx).value();
        let term = if let Some(query) = property_query {
            query
        } else {
            crate::tags::tag_query(&raw, name, toggle, false)
        };
        if !self.search.visible && raw.is_empty() {
            self.search.case = case;
        }
        self.clear_preview(w, cx);
        self.files.visible = false;
        self.marks = false;
        self.search.visible = true;
        self.search.input.update(cx, |q, cx| {
            if q.value().as_ref() != term {
                q.set_value(term, w, cx);
            }
            q.focus(w, cx);
        });
        self.start_search(0, true, cx);
        true
    }
}

impl Popout {
    pub(super) fn mcp_window_tags(
        &mut self,
        target: Target,
        id: EntityId,
        name: &str,
        args: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use crate::tags::TagResult;
        let h = w.window_handle();
        if self.search.input.read(cx).is_composing()
            || self.blank.input.read(cx).is_composing()
            || self.palette.is_some()
            || self.picture.is_some()
            || self.field_sheet.is_some()
            || self.link_choice.is_some()
            || self.blank.quick.is_some()
        {
            return Err("Finish window input first");
        }
        let term = self.search.input.read(cx).value();
        let reply = self
            .desk
            .update(cx, |d, cx| {
                if Target::current(d, h) != Some(target)
                    || d.window_slides.contains_key(&h.window_id())
                {
                    return Err("Focus the requested note first");
                }
                if let Target::Blank(i) = target {
                    let link = d
                        .linked_tab(h, i)
                        .filter(|l| l.source == id)
                        .ok_or("Linked tab changed")?;
                    if link.editor().is_some_and(|e| e.read(cx).is_composing()) {
                        return Err("Finish linked input first");
                    }
                }
                d.dispatch_tags(Some(h.window_id()), &term, name, args, w, cx)
            })
            .map_err(|_| "Workspace closed")??;
        match reply {
            TagResult::Reply(value) => Ok(value),
            TagResult::Search(tag, toggle, exact) => {
                if !self.try_panel_tag(&tag, toggle, exact, w, cx) {
                    return Err("Window search unavailable");
                }
                Ok(serde_json::json!({"dispatched":true,"tag":tag,"exact":exact}))
            }
        }
    }
}

impl Desk {
    pub(crate) fn validate_catalog_slot(
        &self,
        i: usize,
        source: Option<EntityId>,
        w: &Window,
        cx: &App,
    ) -> Result<(), &'static str> {
        if self.mcp_dialog_open() || !selected_link_editor(self, w, cx, i) {
            return Err("Focus the requested tab and finish input first");
        }
        let link = self.linked_tab(w.window_handle(), i);
        if link.as_ref().map(|l| l.source) != source {
            return Err("Tab changed. Refresh desktop_views");
        }
        if let Some(link) = link {
            self.linked_input(&link, cx)
                .map_err(|_| "Finish linked input first")?;
        }
        Ok(())
    }

    pub(crate) fn defer_catalog_action(
        &self,
        w: &Window,
        query: Option<String>,
        path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        let Some(target) = Target::current(self, h) else {
            return;
        };
        let slot = match target {
            Target::Blank(i) => Some((i, linked::SlotIdentity::detached(self, h, i))),
            Target::Editor(_) => None,
        };
        let stamp = self.vault_session.clone();
        let Some(token) = self.sidebar.catalog.ready_token() else {
            return;
        };
        let desk = cx.weak_entity();
        let active = w.is_window_active();
        let focus = w.focused(cx);
        cx.defer(move |cx| {
            let host = h
                .update(cx, |_, w, cx| {
                    if (active && !w.is_window_active()) || focus != w.focused(cx) {
                        return None;
                    }
                    let view = Root::read(w, cx).view().clone().downcast::<Popout>().ok()?;
                    if !desk
                        .read_with(cx, |d, cx| {
                            Arc::ptr_eq(&stamp, &d.vault_session)
                                && d.sidebar.catalog.current(&token)
                                && slot.as_ref().is_none_or(|(i, expected)| {
                                    *expected == linked::SlotIdentity::detached(d, h, *i)
                                })
                                && !d.mcp_dialog_open()
                                && !d.jump_busy(cx)
                                && Target::current(d, h) == Some(target)
                                && d.window_mentions.get(&h.window_id()).is_some_and(|r| {
                                    r.shows(RightTab::Properties) && r.catalog.active
                                })
                        })
                        .ok()?
                    {
                        return None;
                    }
                    if let Some(term) = query {
                        view.update(cx, |p, cx| {
                            p.try_property_or_tag_search("", false, Some(term), w, cx)
                        });
                        return None;
                    }
                    Some(view.read(cx).owner)
                })
                .ok()
                .flatten();
            if let (Some(host), Some(path)) = (host, path) {
                let _ = host.update(cx, |_, main, cx| {
                    let _ = desk.update(cx, |d, cx| {
                        if !d.v.contains_note(&path) || d.mcp_dialog_open() {
                            return;
                        }
                        let result = open_result(d, h, path, None, None, false, false, main, cx);
                        if let Some(r) = d.window_mentions.get_mut(&h.window_id()) {
                            r.error = result.err();
                        }
                        cx.notify();
                    });
                });
            }
        });
    }
}
