use super::*;

// A hit includes the exact range and revision. Only a unique excerpt may
// carry the visual selection across revisions; opening still checks the new hit.
#[derive(Clone, PartialEq)]
pub(crate) struct Anchor {
    path: String,
    hit: Option<vault::SearchHit>,
}
impl Anchor {
    pub(crate) fn new(path: String, hit: Option<vault::SearchHit>) -> Self {
        Self { path, hit }
    }
    pub(crate) fn position(&self) -> vault::SearchPosition {
        vault::SearchPosition::new(&self.path, self.hit.as_ref())
    }
    pub(crate) fn locate(
        &self,
        results: &vault::Results,
        closed: impl Fn(&str) -> bool,
    ) -> Option<usize> {
        let mut start = 0;
        for g in &results.groups {
            let collapsed = closed(&g.path);
            if g.path == self.path {
                if collapsed || self.hit.is_none() {
                    return Some(start);
                }
                let h = self.hit.as_ref()?;
                if let Some(i) = g.lines.iter().position(|v| v.same_location(h)) {
                    return Some(start + i);
                }
                if !h.on_page(g.line_offset) {
                    return None;
                }
                let mut same = g.lines.iter().enumerate().filter(|(_, v)| {
                    v.canvas == h.canvas
                        && v.before == h.before
                        && v.matched == h.matched
                        && v.after == h.after
                });
                let (i, _) = same.next()?;
                return same.next().is_none().then_some(start + i);
            }
            start += super::navigation::group_rows(g, collapsed);
        }
        None
    }
}

#[derive(Default)]
pub(super) struct Cursor {
    query: String,
    case: bool,
    offset: usize,
    anchor: Option<Anchor>,
    restore: Option<vault::SearchPosition>,
    parked: bool,
    corrected: bool,
    exceptions: std::collections::BTreeSet<String>,
    index: Option<usize>,
    // Folded headers and open groups with a single excerpt both occupy one
    // keyboard stop, but they contribute different numbers of rendered rows.
    child: Option<usize>,
    scroll: ScrollHandle,
    pub(super) viewport: super::ViewportRestore,
    enter: Option<sidebar::Enter<(sidebar::Origin, SearchOpen)>>,
    stamp: Arc<()>,
    pub(super) turning: Option<usize>,
}
impl Cursor {
    pub(super) fn cancel_enter(&mut self) {
        self.enter = None;
    }

    pub(super) fn cancel(&mut self) {
        self.cancel_enter();
        self.turning = None;
        if Arc::weak_count(&self.stamp) > 0 {
            self.stamp = Arc::new(());
        }
    }
}

fn item(
    rows: &vault::Results,
    closed: impl Fn(&str) -> bool,
    mut i: usize,
) -> Option<(Anchor, usize)> {
    let mut child = 0;
    for g in &rows.groups {
        let lines = if closed(&g.path) { 0 } else { g.lines.len() };
        if i < lines.max(1) {
            let hit = if lines == 0 {
                None
            } else {
                g.lines.get(i).cloned()
            };
            return Some((
                Anchor::new(g.path.clone(), hit),
                child + if lines == 0 { 0 } else { i + 1 },
            ));
        }
        i -= lines.max(1);
        child += lines + 1;
    }
    None
}

impl Desk {
    pub(crate) fn search_closed(&self, path: &str) -> bool {
        self.search_presentation().collapsed ^ self.search_panel.cursor.exceptions.contains(path)
    }
    pub(crate) fn fold_all_results(&mut self, cx: &mut Context<Self>) {
        let c = &mut self.search_panel.cursor;
        c.exceptions.clear();
        c.cancel();
        c.index = None;
        self.pending_hit = None;
        self.sync_search_selection(cx);
    }
    pub(crate) fn fold_search_file(&mut self, id: u64, path: &str, cx: &mut Context<Self>) {
        if self.query_id != id
            || !self.search_ready(cx)
            || !self
                .results
                .as_ref()
                .or(self.partial_results.as_ref())
                .is_some_and(|rows| {
                    rows.groups
                        .iter()
                        .any(|g| g.path == path && !g.lines.is_empty())
                })
        {
            return;
        }
        let c = &mut self.search_panel.cursor;
        c.cancel();
        if !c.exceptions.remove(path) {
            c.exceptions.insert(path.to_owned());
        }
        self.pending_hit = None;
        self.sync_search_selection(cx);
        cx.notify();
    }
    pub(crate) fn search_scroll(&self) -> &ScrollHandle {
        &self.search_panel.cursor.scroll
    }
    pub(super) fn selected_search_path(&self) -> Option<String> {
        let (anchor, _) = item(
            self.results.as_ref()?,
            |path| self.search_closed(path),
            self.search_choice()?,
        )?;
        Some(anchor.path)
    }

    pub(crate) fn search_choice(&self) -> Option<usize> {
        self.search_panel.cursor.index
    }

    pub(crate) fn park_main_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let query = self.q.read(cx).value();
        if !query.is_empty() {
            if self.workspace.search_enabled && query.as_ref() == self.term {
                self.remember_search();
            }
            self.parked_query = Some(query.to_string());
        }
        self.search_panel.menu = None;
        self.search_panel.due = None;
        self.search_open = false;
        self.term.clear();
        self.offset = 0;
        self.q.update(cx, |q, cx| q.set_value("", w, cx));
    }

    pub(crate) fn main_search_snapshot(&self, query: &str) -> Option<vault::MainSearch> {
        let c = &self.search_panel.cursor;
        if query.trim().is_empty() || query != c.query || self.case_sensitive != c.case {
            return None;
        }
        let position = c
            .restore
            .clone()
            .or_else(|| c.anchor.as_ref().map(Anchor::position));
        let viewport = self.search_viewport();
        if viewport.is_none() && position.is_none() && c.offset == 0 && c.exceptions.is_empty() {
            return None;
        }
        let state = vault::MainSearch {
            offset: c.offset,
            position,
            viewport,
            collapsed: self.search_presentation().collapsed,
            exceptions: c.exceptions.clone(),
        };
        state.valid().then_some(state)
    }

    pub(crate) fn restore_main_search(&mut self, query: &str, saved: Option<vault::MainSearch>) {
        self.search_panel = Default::default();
        let Some(saved) = saved else { return };
        let collapsed = self.search_presentation().collapsed;
        let c = &mut self.search_panel.cursor;
        c.query = query.to_owned();
        c.case = self.case_sensitive;
        c.offset = saved.offset;
        c.parked = true;
        c.restore = saved.position;
        c.viewport = super::ViewportRestore::new(saved.viewport);
        if saved.collapsed == collapsed {
            c.exceptions = saved.exceptions;
        }
    }

    // Only the final result has the ordered paths of all pages. Keep the
    // pending selection through one redirect, even when no partial page arrived.
    pub(crate) fn follow_search_position(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(rows) = self.results.as_ref().filter(|r| r.error.is_none()) else {
            return false;
        };
        let c = &mut self.search_panel.cursor;
        if c.corrected {
            return false;
        }
        let page = vault::WindowSearch::PAGE;
        let destination = if let Some(pos) = &c.restore {
            pos.page(rows)
        } else if let Some(a) = &c.anchor {
            rows.paths
                .iter()
                .position(|p| p == &a.path)
                .map(|i| i / page * page)
        } else {
            None
        }
        .or_else(|| c.viewport.saved()?.position.page(rows));
        let last = rows.files.saturating_sub(1) / page * page;
        let offset = destination.unwrap_or(self.offset.min(last));
        if offset == self.offset {
            return false;
        }
        let enter = c.enter.take();
        let tracked = c.restore.is_some() || c.anchor.is_some();
        c.offset = offset;
        self.offset = offset;
        self.refresh(cx);
        let c = &mut self.search_panel.cursor;
        c.corrected = true;
        if tracked {
            c.enter = enter;
        }
        true
    }

    pub(crate) fn current_search_position(&self) -> Option<vault::SearchPosition> {
        let c = &self.search_panel.cursor;
        c.restore
            .clone()
            .or_else(|| c.anchor.as_ref().map(Anchor::position))
    }
    pub(crate) fn search_viewport(&self) -> Option<vault::SearchViewport> {
        let c = &self.search_panel.cursor;
        c.viewport.saved().or_else(|| {
            super::ResultsScroll::Main(&c.scroll)
                .snapshot(self.results.as_ref()?, &|p| self.search_closed(p))
        })
    }

    pub(crate) fn search_list(&self) -> Div {
        let c = &self.search_panel.cursor;
        c.viewport.main(div(), &c.scroll)
    }

    pub(crate) fn begin_search_selection(&mut self) {
        let viewport = self.search_viewport();
        let c = &mut self.search_panel.cursor;
        c.cancel();
        c.corrected = false;
        c.viewport = super::ViewportRestore::new(viewport);
        if self.term.is_empty() && self.parked_query.as_ref() == Some(&c.query) {
            c.parked = true;
            c.index = None;
            return;
        }
        if c.parked && self.term == c.query && self.case_sensitive == c.case {
            self.offset = c.offset;
            c.parked = false;
        }
        if self.term.is_empty()
            || c.query != self.term
            || c.case != self.case_sensitive
            || c.offset != self.offset
        {
            *c = Cursor {
                query: self.term.clone(),
                case: self.case_sensitive,
                offset: self.offset,
                ..Default::default()
            };
        }
        c.index = None;
    }

    pub(crate) fn sync_search_selection(&mut self, cx: &mut Context<Self>) {
        let Some(rows) = self.results.as_ref().or(self.partial_results.as_ref()) else {
            return;
        };
        let collapsed = self.search_presentation().collapsed;
        let c = &mut self.search_panel.cursor;
        let complete = self.results.is_some();
        if complete {
            c.viewport
                .resolve(rows, |path| collapsed ^ c.exceptions.contains(path));
            c.exceptions
                .retain(|path| rows.groups.iter().any(|g| g.path == *path));
        }
        if c.restore.is_some() {
            if !complete {
                c.index = None;
                return;
            }
            c.anchor = c
                .restore
                .take()
                .and_then(|pos| pos.resolve(rows))
                .map(|(path, hit)| Anchor::new(path, hit));
            if c.anchor.is_none() {
                c.cancel();
                self.pending_hit = None;
                if rows.error.is_none() {
                    self.status = "Сохранённое совпадение изменилось или исчезло".into();
                }
            }
        }
        let found = c
            .anchor
            .as_ref()
            .and_then(|a| a.locate(rows, |path| collapsed ^ c.exceptions.contains(path)));
        if found.is_none() && c.anchor.is_some() {
            c.index = None;
            if !complete {
                return;
            }
            c.cancel();
            self.pending_hit = None;
            c.anchor = None;
            c.scroll.scroll_to_item(0);
        }
        let index = found.unwrap_or(0);
        let Some((key, child)) = item(rows, |path| collapsed ^ c.exceptions.contains(path), index)
        else {
            c.index = None;
            if complete {
                c.cancel()
            }
            return;
        };
        if c.anchor.is_some() {
            if !(collapsed ^ c.exceptions.contains(&key.path)) {
                c.anchor = Some(key);
            }
            if c.index != Some(index) || c.child != Some(child) {
                c.scroll.scroll_to_item(child);
            }
        }
        c.index = Some(index);
        c.child = Some(child);
        if complete && let Some(enter) = c.enter.take() {
            let stamp = Arc::downgrade(&c.stamp);
            enter.dispatch(cx, move |d, input, (origin, duplicate), w, cx| {
                if d.q == *input
                    && stamp.ptr_eq(&Arc::downgrade(&d.search_panel.cursor.stamp))
                    && origin.current(d)
                    && d.search_choice() == Some(index)
                {
                    d.activate_search_row(index, duplicate, w, cx);
                }
            });
        }
    }

    pub(crate) fn search_ready(&self, cx: &App) -> bool {
        self.left
            && !self.bookmarks
            && self.workspace.search_enabled
            && !self.term.is_empty()
            && self.q.read(cx).value().as_ref() == self.term
            && !self.jump_busy(cx)
            && self.picker.is_none()
            && self.rename.is_none()
            && self.deleting.is_none()
    }
    pub(super) fn select_search_row(&mut self, index: usize, scroll: bool) -> Option<Anchor> {
        let rows = self.results.as_ref().or(self.partial_results.as_ref())?;
        let (key, child) = item(rows, |path| self.search_closed(path), index)?;
        let c = &mut self.search_panel.cursor;
        c.cancel();
        c.index = Some(index);
        c.child = Some(child);
        c.viewport = Default::default();
        c.restore = None;
        c.anchor = Some(key.clone());
        if scroll {
            c.scroll.scroll_to_item(child)
        }
        self.pending_hit = None;
        Some(key)
    }
    fn activate_search_row(
        &mut self,
        index: usize,
        opening: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.search_ready(cx) {
            return;
        }
        let Some(key) = self.select_search_row(index, false) else {
            return;
        };
        self.open_search_anchor(key, opening, w, cx);
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn click_search_row(
        &mut self,
        id: u64,
        index: usize,
        path: &str,
        hit: Option<&vault::SearchHit>,
        opening: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.query_id != id || !self.search_ready(cx) {
            return;
        }
        let Some(rows) = self.results.as_ref().or(self.partial_results.as_ref()) else {
            return;
        };
        let Some((key, _)) = item(rows, |path| self.search_closed(path), index) else {
            return;
        };
        if key.path != path || hit.is_some() && key.hit.as_ref() != hit {
            return;
        }
        self.select_search_row(index, false);
        self.open_search_anchor(Anchor::new(path.to_owned(), hit.cloned()), opening, w, cx);
    }
    fn open_search_anchor(
        &mut self,
        key: Anchor,
        opening: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Anchor { path, hit } = key;
        if self.place_file_result(
            &path,
            hit.as_ref(),
            opening,
            crate::search_navigation::ResultOrigin::Search(
                None,
                Arc::downgrade(&self.search_panel.cursor.stamp),
            ),
            w,
            cx,
        ) {
            return;
        }
        if let SearchOpen::Place(place) = opening
            && self.v.contains_note(&path)
        {
            if let Some(hit) = hit {
                let task = crate::search_navigation::WindowHit::start(self, path.clone(), hit, cx);
                let group = Arc::downgrade(&self.main_links[0].group);
                let stamp = Arc::downgrade(&self.search_panel.cursor.stamp);
                self.defer_hit(task, w, cx, move |checked, d, w, cx| {
                    if !group.ptr_eq(&Arc::downgrade(&d.main_links[0].group))
                        || !stamp.ptr_eq(&Arc::downgrade(&d.search_panel.cursor.stamp))
                        || !d.search_ready(cx)
                    {
                        return;
                    }
                    if let Err(message) = d.place_search_result(&path, place, Some(checked), w, cx)
                    {
                        d.status = message;
                    }
                    cx.notify();
                });
            } else if let Err(message) = self.place_search_result(&path, place, None, w, cx) {
                self.status = message;
            }
            cx.notify();
            return;
        }
        let duplicate = opening != SearchOpen::Current;
        if self.search_viewer(&path, duplicate, w, cx) {
            return;
        }
        if let Some(hit) = hit {
            if hit.canvas.is_some() {
                self.open_canvas_match(path, &hit, None, w, cx);
            } else if duplicate && self.v.contains_note(&path) {
                self.duplicate_search_hit(path, hit, w, cx);
            } else {
                self.open_hit(path, hit, w, cx);
            }
        } else if duplicate && self.v.contains_note(&path) {
            if let Err(message) = self.new_note_tab(path, w, cx) {
                self.status = message;
            }
        } else {
            self.action(Cmd::Open(path), w, cx)
        }
        cx.notify();
    }
    pub(crate) fn main_search_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let k = &e.keystroke;
        if !self.left
            || self.bookmarks
            || !self.workspace.search_enabled
            || !self.q.read(cx).focus_handle(cx).is_focused(w)
        {
            return false;
        }
        if self.q.read(cx).is_composing() {
            return true;
        }
        if crate::field_history::field_history_key(&self.q, e, w, cx) {
            self.after_query_edit(cx);
            return true;
        }
        if self.search_panel.menu.is_some() || k.modifiers.alt {
            let term = self.q.read(cx).value();
            let complete = term.as_ref() == self.term
                && self
                    .results
                    .as_ref()
                    .is_some_and(|r| !r.paths.is_empty() && r.paths.len() == r.files);
            if let Some(key) = self.search_menu_key(
                None,
                e,
                &term,
                self.case_sensitive,
                self.search_panel.menu,
                complete,
                &self.search_panel.menu_cursor,
            ) {
                w.prevent_default();
                cx.stop_propagation();
                match key {
                    MenuKey::Close => self.search_panel.menu = None,
                    MenuKey::Select(index, action) => {
                        self.search_panel.menu_cursor.select(index, action)
                    }
                    MenuKey::Run(action) => self.panel_action(action, w, cx),
                    MenuKey::Ignore => {}
                }
                cx.notify();
                return true;
            }
        }
        let value = self.q.read(cx).value();
        if value.is_empty() {
            if self.term.is_empty() && self.search_panel.menu.is_none() {
                let rows = self.search_suggestion_rows();
                if let Some(pick) = self.search_panel.suggestions.key(e, &rows) {
                    w.prevent_default();
                    cx.stop_propagation();
                    self.pick_search(pick, w, cx);
                    return true;
                }
            }
            return false;
        }
        if !matches!(
            k.key.as_str(),
            "enter" | "down" | "up" | "pageup" | "pagedown"
        ) {
            return false;
        }
        let value = value.to_string();
        w.prevent_default();
        cx.stop_propagation();
        if k.key == "enter" && (e.is_held || self.search_panel.cursor.turning.is_some()) {
            return true;
        }
        if self.term != value {
            self.poll_recent(&value, cx);
            self.parked_query = None;
            self.term = value;
            self.offset = 0;
            self.refresh(cx);
        }
        if !self.search_ready(cx) {
            return true;
        }
        let ctrl = k.modifiers.control || k.modifiers.platform;
        if ctrl && k.modifiers.shift && matches!(k.key.as_str(), "pageup" | "pagedown") {
            if !e.is_held
                && let (Some(rows), Some(i)) = (&self.results, self.search_choice())
                && let Some((key, _)) = item(rows, |path| self.search_closed(path), i)
                && key.hit.is_some()
                && let Some((group, g)) = rows
                    .groups
                    .iter()
                    .enumerate()
                    .find(|(_, g)| g.path == key.path)
            {
                self.turn_excerpts(self.query_id, group, g.line_offset, k.key == "pagedown", cx);
            }
            return true;
        }
        self.search_panel.cursor.cancel();
        if k.key == "enter" {
            if let Some(index) = self.search_choice() {
                self.activate_search_row(index, SearchOpen::from_modifiers(k.modifiers), w, cx);
            } else if self.results.is_none() {
                self.search_panel.cursor.enter = Some(sidebar::Enter::new(
                    &self.q,
                    (
                        sidebar::Origin::capture(self),
                        SearchOpen::from_modifiers(k.modifiers),
                    ),
                    w,
                    cx,
                ));
            }
            return true;
        }
        let next = matches!(k.key.as_str(), "down" | "pagedown");
        let page = matches!(k.key.as_str(), "pageup" | "pagedown");
        if page && ctrl {
            if !e.is_held
                && let Some(r) = &self.results
            {
                if next && self.offset + 200 < r.files {
                    self.action(Cmd::Page(self.offset + 200), w, cx)
                } else if !next && self.offset > 0 {
                    self.action(Cmd::Page(self.offset.saturating_sub(200)), w, cx)
                }
            }
            return true;
        }
        let Some(rows) = self.results.as_ref().or(self.partial_results.as_ref()) else {
            return true;
        };
        let nav =
            super::Navigation::new(rows, self.search_choice(), |path| self.search_closed(path));
        if let Some(index) = nav.keyboard(&k.key, ctrl, k.modifiers.shift) {
            self.select_search_row(index, true);
            cx.notify();
        }
        true
    }
}

impl Desk {
    pub(crate) fn turning_excerpts(&self, group: usize) -> bool {
        self.search_panel.cursor.turning == Some(group)
    }
    pub(crate) fn turn_excerpts(
        &mut self,
        id: u64,
        index: usize,
        offset: usize,
        forward: bool,
        cx: &mut Context<Self>,
    ) {
        if self.query_id != id || !self.search_ready(cx) {
            return;
        }
        let Some(g) = self.results.as_ref().and_then(|r| r.groups.get(index)) else {
            return;
        };
        if self.turning_excerpts(index)
            || g.line_offset != offset
            || self.search_closed(&g.path)
            || (forward && !g.more_lines)
            || (!forward && offset == 0)
        {
            return;
        }
        let old = g.clone();
        let term = self.term.clone();
        let case = self.case_sensitive;
        let extended = self.search_presentation().extended;
        let vault = self.v.clone();
        let c = &mut self.search_panel.cursor;
        c.cancel();
        c.turning = Some(index);
        cx.notify();
        let stamp = Arc::downgrade(&c.stamp);
        let work = cx
            .background_executor()
            .spawn(async move { old.turn_page(&vault, &term, case, extended, forward) });
        cx.spawn(async move |desk, cx| {
            let result = work.await;
            let _ = desk.update(cx, |s, cx| {
                if s.query_id != id || stamp.strong_count() == 0 {
                    return;
                }
                s.search_panel.cursor.turning = None;
                cx.notify();
                if !s.search_ready(cx) {
                    return;
                }
                let Some(g) = s.results.as_mut().and_then(|r| r.groups.get_mut(index)) else {
                    return;
                };
                match result {
                    Err(message) => s.status = message,
                    Ok(next) => {
                        let anchor = Anchor::new(next.path.clone(), next.lines.first().cloned());
                        *g = next;
                        let c = &mut s.search_panel.cursor;
                        c.cancel();
                        c.index = None;
                        c.anchor = Some(anchor);
                        c.restore = None;
                        s.pending_hit = None;
                        s.sync_search_selection(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
