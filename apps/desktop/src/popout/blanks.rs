use super::*;

use crate::picker::{QuickResultAction, QuickTarget};
mod agent;

const PAGE: usize = vault::QuickTab::PAGE;

pub(super) struct Start {
    filter_focus: FocusHandle,
    slot: Option<tabs::QuickTab>,
    window: Option<WindowId>,
    enter: Option<sidebar::Enter<QuickTarget>>,
    intent: Arc<()>,
    pub(super) input: Entity<InputState>,
    pub(super) active: Option<usize>,
    pub(super) quick: Option<EntityId>,
    scroll: ScrollHandle,
    query: String,
    context: Option<picker::QuickContext>,
    restoring: Option<String>,
    offset: usize,
    more: bool,
    hits: Vec<vault::quick::Hit>,
    selected: usize,
    token: Arc<()>,
    pending: bool,
    error: Option<String>,
}
impl Start {
    fn cancel_enter(&mut self) {
        self.enter = None;
        if Arc::weak_count(&self.intent) > 0 {
            self.intent = Arc::new(());
        }
    }

    fn picker_viewport(&self) -> crate::hotkeys::PickerViewport<'_> {
        crate::hotkeys::PickerViewport::new(&self.scroll, self.hits.len(), self.selected)
    }

    fn reveal_selection(&self) {
        let Some(hit) = self.hits.get(self.selected) else {
            return;
        };
        if self.quick.is_none()
            && let Some(slot) = &self.slot
        {
            slot.borrow_mut()
                .remember(self.offset, self.selected, Some(&hit.path));
        }
        self.scroll.scroll_to_item(self.selected);
    }

    pub(super) fn dismiss_quick(&mut self) {
        if self.quick.take().is_some() {
            self.cancel_enter();
            self.token = Arc::new(());
            self.hits.clear();
            self.restoring = None;
            self.pending = false;
            self.context = None;
            self.error = None;
        }
    }

    pub(super) fn new(w: &mut Window, cx: &mut Context<Popout>) -> Self {
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("Название, путь или псевдоним"));
        cx.subscribe(
            &input,
            |s, _, ev: &gpui_component::input::InputEvent, cx| {
                if matches!(ev, gpui_component::input::InputEvent::Change)
                    && (s.blank.slot.is_some() || s.blank.quick.is_some())
                    && s.blank.input.read(cx).value().as_ref() != s.blank.query
                {
                    s.search(cx);
                }
            },
        )
        .detach();
        Self {
            filter_focus: cx.focus_handle(),
            input,
            slot: None,
            window: None,
            enter: None,
            intent: Arc::new(()),
            active: None,
            quick: None,
            scroll: ScrollHandle::new(),
            query: String::new(),
            context: None,
            restoring: None,
            offset: 0,
            more: false,
            hits: vec![],
            selected: 0,
            token: Arc::new(()),
            pending: false,
            error: None,
        }
    }
}
impl Desk {
    pub(crate) fn snapshot_quick_tabs(
        &self,
        id: WindowId,
    ) -> std::collections::BTreeMap<usize, vault::QuickTab> {
        let Some(row) = self.window_rows.get(&id) else {
            return Default::default();
        };
        let len = self.window_blanks.get(&id).map_or(0, Vec::len);
        Self::snapshot_blank_queries(row, len)
    }
    pub(crate) fn snapshot_blank_queries(
        row: &tabs::WindowRow,
        len: usize,
    ) -> std::collections::BTreeMap<usize, vault::QuickTab> {
        row.quick_tabs
            .iter()
            .filter_map(|(&i, state)| {
                let state = state.borrow();
                (i < len
                    && !row.links.contains_key(&i)
                    && state.valid()
                    && *state != vault::QuickTab::default())
                .then(|| (i, state.clone()))
            })
            .collect()
    }
    pub(crate) fn has_window(&self, h: AnyWindowHandle) -> bool {
        self.popouts
            .iter()
            .any(|other| other.window_id() == h.window_id())
    }
    pub(super) fn forget_window(&mut self, h: AnyWindowHandle) {
        if self.mark_edit.as_ref().is_some_and(|edit| edit.window == h) {
            self.mark_edit = None;
        }
        if self.graph_editor.get() == Some(h) {
            self.graph_editor.set(None);
        }
        self.sync_scroll.forget(h.window_id());
        self.wiki.windows.remove(&h.window_id());
        self.window_mentions.remove(&h.window_id());
        self.window_blocks.retain(|_, v| v.window != h);
        self.close_window_video(h);
        if self.audio.window.as_ref().is_some_and(|a| a.in_window(h)) {
            self.audio.window = None;
        }
        self.pdf.windows.remove(&h.window_id());
        self.figures.windows.remove(&h.window_id());
        self.pictures.window_paths.remove(&h.window_id());
        self.pictures.window_zoom.remove(&h.window_id());
        self.panel_headers.close(h.window_id());
        self.window_rows.remove(&h.window_id());
        self.prune_linked_sources();
        self.window_slides.remove(&h.window_id());
        if let Some(message) = self.audio.stop_window_capture(h) {
            self.audio.notice = message.clone();
            self.status = message;
        }
        self.popouts
            .retain(|other| other.window_id() != h.window_id());
        self.window_blanks.remove(&h.window_id());
    }
    pub(crate) fn take_blank(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.forget_blank_rank(i);
        let selected = self.empty_tabs.remove(i);
        self.empty_slots.remove(i);
        if selected && !self.empty_tabs.is_empty() {
            self.show_empty(Some(i.min(self.empty_tabs.len() - 1)), w, cx);
            return;
        }
        if self
            .split
            .as_ref()
            .is_some_and(|p| p.state.current.is_empty())
        {
            self.settle_groups(w, cx);
            return;
        }
        self.status = self
            .tabs
            .get(self.active)
            .map(|t| t.n.path.clone())
            .unwrap_or_default();
        self.focus_document(w, cx);
        cx.notify();
    }
    pub(crate) fn prepare_window_blank(
        &self,
        h: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> Option<Point<Pixels>> {
        if !self.has_window(h)
            || self
                .window_tab(h)
                .is_some_and(|t| t.e.read(cx).is_composing())
            || self
                .window_mentions
                .get(&h.window_id())
                .is_some_and(|r| r.visible && (r.report_composing(cx) || r.index.composing(cx)))
        {
            return None;
        }
        h.update(cx, |_, other, cx| {
            let view = Root::read(other, cx)
                .view()
                .clone()
                .downcast::<Popout>()
                .ok()?;
            let ready = view.update(cx, |p, cx| {
                if p.blank.input.read(cx).is_composing()
                    || p.search.input.read(cx).is_composing()
                    || !p.guard_field_close(cx)
                {
                    return false;
                }
                p.blank.dismiss_quick();
                true
            });
            if !ready {
                return None;
            }
            other.activate_window();
            Some(other.bounds().origin)
        })
        .ok()
        .flatten()
    }

    pub(crate) fn send_blank(
        &mut self,
        h: AnyWindowHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.empty_index() else { return };
        if !self.guard_pane_base(PaneTarget::Active, cx)
            || self.prepare_window_blank(h, cx).is_none()
        {
            return;
        }
        let quick = self.main_links[0].quick_tabs.remove(&i);
        let link = self.main_links[0].remove_link(i);
        if let Some(l) = &link {
            l.park(&self.v, &self.tabs, &self.linked_sources, cx);
        }
        self.take_blank(i, w, cx);
        let blanks = self.window_blanks.entry(h.window_id()).or_default();
        let row = self.window_rows.entry(h.window_id()).or_default();
        row.insert_link(blanks.len(), link);
        if let Some(q) = quick {
            row.quick_tabs.insert(blanks.len(), q);
        }
        blanks.fill(false);
        blanks.push(true);
    }
}

impl Popout {
    pub(super) fn show_quick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.show_scoped_quick(String::new(), w, cx);
    }

    pub(super) fn show_scoped_quick(
        &mut self,
        query: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.blank.input.read(cx).is_composing() {
            return false;
        }
        let source = if let Some(i) = self.blank.active {
            self.desk
                .read_with(cx, |d, _| {
                    d.linked_tab(w.window_handle(), i).map(|l| l.source)
                })
                .ok()
                .flatten()
        } else {
            self.id
        };
        if source.is_none() && (query.is_empty() || self.blank.active.is_none()) {
            return false;
        }
        self.clear_preview(w, cx);
        self.blank.quick = source;
        let end = query.len();
        self.blank.input.update(cx, |q, cx| {
            q.set_value(query, w, cx);
            q.focus(w, cx);
            q.set_selected_range(end..end, cx);
        });
        self.search(cx);
        true
    }

    pub(super) fn relocate_quick_input(
        &mut self,
        moves: &[(String, String)],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.blank.input.read(cx);
        if (self.blank.quick.is_none() && self.blank.slot.is_none())
            || input.is_composing()
            || input.value().as_ref() != self.blank.query
        {
            return;
        }
        let mut updated = vault::QuickTab {
            query: self.blank.query.clone(),
            ..Default::default()
        };
        for (old, new) in moves {
            updated.relocate(old, new);
        }
        if updated.query == self.blank.query {
            return;
        }
        // Retain a blank tab's already relocated anchor. Never replace a newer
        // typed query if focus moved while this window update was queued.
        if self.blank.quick.is_none()
            && self
                .blank
                .slot
                .as_ref()
                .is_none_or(|slot| slot.borrow().query != updated.query)
        {
            return;
        }
        self.blank.input.update(cx, |field, cx| {
            let end = updated.query.len();
            field.set_value(updated.query, w, cx);
            field.set_selected_range(end..end, cx);
        });
        self.search_page(self.blank.offset, cx);
    }

    fn cancel_quick(&mut self, cx: &mut Context<Self>) {
        if self.blank.input.read(cx).is_composing() {
            return;
        }
        self.blank.dismiss_quick();
        self.link_focus = None;
        self.resume_editor = true;
        cx.notify();
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        self.search_page(0, cx);
    }

    pub(super) fn sync_quick_results(&mut self, parent: &Entity<Desk>, cx: &mut Context<Self>) {
        if (self.blank.quick.is_some() || self.blank.active.is_some())
            && self
                .blank
                .context
                .as_ref()
                .is_some_and(|snapshot| !snapshot.current(parent.read(cx)))
            && !self.blank.input.read(cx).is_composing()
        {
            self.search_page(self.blank.offset, cx);
        }
    }

    fn forget_recent(
        &mut self,
        path: Option<&str>,
        token: &std::sync::Weak<()>,
        cx: &mut Context<Self>,
    ) {
        if token.upgrade().is_none()
            || self.blank.input.read(cx).is_composing()
            || (self.blank.quick.is_none() && self.blank.active.is_none())
        {
            return;
        }
        let Some(snapshot) = &self.blank.context else {
            return;
        };
        let result = self.desk.update(cx, |d, cx| {
            if !snapshot.current(d)
                || d.move_progress.is_some()
                || path.is_some_and(|target| !d.recent_documents.iter().any(|p| p == target))
            {
                return Err("Список недавних документов изменился. Повторите действие".into());
            }
            d.remove_recent(path, cx)
        });
        if let Ok(Err(message)) = result {
            self.blank.error = Some(message);
        }
        cx.notify();
    }

    fn turn_page(&mut self, next: bool, cx: &mut Context<Self>) {
        if self.blank.pending
            || self.blank.input.read(cx).is_composing()
            || self.blank.input.read(cx).value().as_ref() != self.blank.query
        {
            return;
        }
        let offset = self.blank.offset;
        if next && self.blank.more {
            self.search_page(offset + PAGE, cx);
        } else if !next && offset > 0 {
            self.search_page(offset.saturating_sub(PAGE), cx);
        }
    }

    fn search_page(&mut self, offset: usize, cx: &mut Context<Self>) {
        let Some(desk) = self.desk.upgrade() else {
            return;
        };
        let d = desk.read(cx);
        let v = d.v.clone();
        let mut recent = d.recent_documents.clone();
        let canvas = d.workspace.canvas;
        let bases = d.workspace.bases;
        let attachments = d.workspace.quick_attachments;
        let excluded = vault::Exclusions::parse(&d.workspace.search.excluded).unwrap_or_default();
        let query = self.blank.input.read(cx).value().to_string();
        let index = d.quick_snapshot(&query, cx);
        self.blank.context = Some(picker::QuickContext::capture(d, &query));
        if query.trim().is_empty()
            && let Some(id) = self.blank.quick
            && let Some(t) = d.link_source(id)
        {
            picker::QuickContext::prioritize_active(&mut recent, &t.n.path);
        }
        self.blank.cancel_enter();
        self.blank.token = Arc::new(());
        #[cfg(test)]
        {
            smoke::WINDOW_SEARCH.with_borrow_mut(|q| *q = Some(self.blank.input.clone()));
            smoke::WINDOW_FIRST.with_borrow_mut(|p| *p = None);
        }
        let mut restore = if self.blank.offset == offset && self.blank.query == query {
            self.blank
                .hits
                .get(self.blank.selected)
                .map(|h| h.path.clone())
                .or_else(|| self.blank.restoring.take())
        } else {
            None
        };
        let saved_selection = if self.blank.quick.is_none()
            && let Some(slot) = &self.blank.slot
        {
            let mut state = slot.borrow_mut();
            if state.query != query || state.offset != offset {
                *state = vault::QuickTab {
                    query: query.clone(),
                    offset,
                    selected: 0,
                    path: None,
                };
            } else if state.path.is_some() {
                // A move may already have updated the slot while hits still show the old path.
                restore = state.path.clone();
            }
            state.selected
        } else {
            0
        };
        let refreshing = restore.is_some() || saved_selection > 0;
        self.blank.offset = offset;
        self.blank.more = false;
        self.blank.query = query.clone();
        self.blank.scroll = ScrollHandle::new();
        self.blank.pending = true;
        self.blank.error = None;
        self.blank.selected = 0;
        self.blank.hits.clear();
        self.blank.restoring = restore.clone();
        let anchor = restore.clone();
        let token = Arc::downgrade(&self.blank.token);
        let (tx, rx) = async_channel::bounded(2);
        let task = token.clone();
        let worker = cx.background_executor().spawn(async move {
            let (page, hits) = index().switcher_page(
                &v,
                &vault::quick::Request {
                    query: &query,
                    recent: &recent,
                    excluded: &excluded,
                    canvas,
                    bases,
                    attachments,
                    offset,
                    limit: PAGE + 1,
                },
                anchor.as_deref(),
                || task.strong_count() == 0,
                |partial| {
                    if !refreshing && !partial.is_empty() {
                        let _ = tx.try_send((partial, false, offset));
                    }
                },
            );
            let _ = tx.send((hits, true, page)).await;
        });
        cx.spawn(async move |this, cx| {
            while let Ok((mut hits, done, offset)) = rx.recv().await {
                if token.upgrade().is_none() {
                    break;
                }
                let _ = this.update(cx, |s, cx| {
                    if !token.ptr_eq(&Arc::downgrade(&s.blank.token)) {
                        return;
                    }
                    // A drag can move this slot before the next render resets
                    // the worker. Never publish its old ranking into another window.
                    if s.blank.quick.is_none()
                        && let (Some(h), Some(slot)) = (s.blank.window, &s.blank.slot)
                        && !s
                            .desk
                            .read_with(cx, |d, _| {
                                let active = d.window_blanks.get(&h)?.iter().position(|&b| b)?;
                                let current = d.window_rows.get(&h)?.quick_tabs.get(&active)?;
                                Some(std::rc::Rc::ptr_eq(current, slot))
                            })
                            .ok()
                            .flatten()
                            .unwrap_or(false)
                    {
                        return;
                    }
                    let Some(parent) = s.desk.upgrade() else {
                        return;
                    };
                    if s.blank
                        .context
                        .as_ref()
                        .is_some_and(|snapshot| !snapshot.current(parent.read(cx)))
                    {
                        s.sync_quick_results(&parent, cx);
                        return;
                    }
                    // A queued Enter must not select a transient alias match.
                    if !done && (s.blank.enter.is_some() || hits.is_empty()) {
                        return;
                    }
                    if done && hits.is_empty() && offset > 0 {
                        s.search_page(0, cx);
                        return;
                    }
                    let state = &mut s.blank;
                    state.pending = false;
                    state.offset = offset;
                    if done {
                        state.restoring = None;
                    }
                    state.more = hits.len() > PAGE;
                    hits.truncate(PAGE);
                    // Preserve the selected path when alias matches rerank the list.
                    let previous = restore.take().or_else(|| {
                        state
                            .hits
                            .get(state.selected)
                            .filter(|_| state.selected > 0)
                            .map(|hit| hit.path.clone())
                    });
                    let found = previous
                        .as_ref()
                        .and_then(|old| hits.iter().position(|h| &h.path == old));
                    let lost = done && refreshing && previous.is_some() && found.is_none();
                    let selected = if lost {
                        state.cancel_enter();
                        state.error = Some(
                            "Выбранный файл исчез из результатов. Выберите другой файл.".into(),
                        );
                        0
                    } else {
                        found.unwrap_or_else(|| saved_selection.min(hits.len().saturating_sub(1)))
                    };
                    if selected != state.selected {
                        state.selected = selected;
                        state.scroll.scroll_to_item(selected);
                    }
                    #[cfg(test)]
                    smoke::WINDOW_FIRST
                        .with_borrow_mut(|p| *p = hits.first().map(|h| h.path.clone()));
                    state.hits = hits;
                    if done
                        && state.quick.is_none()
                        && let Some(slot) = &state.slot
                    {
                        slot.borrow_mut().remember(
                            offset,
                            selected,
                            state.hits.get(selected).map(|h| h.path.as_str()),
                        );
                    }
                    if done && let Some(enter) = state.enter.take() {
                        let target = state.hits.get(selected).map(|h| h.path.clone());
                        let stamp = token.clone();
                        let intent = Arc::downgrade(&state.intent);
                        enter.dispatch(cx, move |p, _, local, w, cx| {
                            if intent.ptr_eq(&Arc::downgrade(&p.blank.intent))
                                && stamp.ptr_eq(&Arc::downgrade(&p.blank.token))
                                && p.blank.hits.get(p.blank.selected).map(|h| &h.path)
                                    == target.as_ref()
                            {
                                p.accept_quick_result(local, w, cx);
                            }
                        });
                    }
                    cx.notify();
                });
            }
            drop(rx);
            worker.await;
        })
        .detach();
        cx.notify();
    }

    pub(super) fn blank_focus(
        &mut self,
        active: Option<usize>,
        linked: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle().window_id();
        self.blank.window = Some(h);
        let slot = active.filter(|_| !linked).and_then(|i| {
            let current = self
                .desk
                .read_with(cx, |d, _| {
                    d.window_rows.get(&h)?.quick_tabs.get(&i).cloned()
                })
                .ok()
                .flatten();
            current.or_else(|| {
                self.desk
                    .update(cx, |d, _| {
                        let row = d.window_rows.get_mut(&h)?;
                        Some(row.quick_tabs.entry(i).or_default().clone())
                    })
                    .ok()
                    .flatten()
            })
        });
        // Slot numbers move when a neighbour closes. A replacement at the
        // same index must still get its own input, selection and worker.
        let same = match (&self.blank.slot, &slot) {
            (Some(a), Some(b)) => std::rc::Rc::ptr_eq(a, b),
            (None, None) => self.blank.active == active,
            _ => false,
        };
        self.blank.active = active;
        if same {
            return;
        }
        self.blank.slot = slot;
        self.blank.cancel_enter();
        self.blank.token = Arc::new(());
        self.blank.hits.clear();
        self.blank.restoring = None;
        self.blank.context = None;
        self.blank.pending = false;
        self.blank.error = None;
        if let Some(slot) = &self.blank.slot {
            let saved = slot.borrow().clone();
            self.blank.input.update(cx, |q, cx| {
                if q.value().as_ref() != saved.query {
                    q.set_value(saved.query, w, cx);
                }
                q.focus(w, cx);
            });
            self.search_page(saved.offset, cx);
        }
    }

    pub(super) fn pick_blank(
        &mut self,
        index: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        if self.blank.input.read(cx).is_composing() {
            return;
        }
        let _ = self.desk.clone().update(cx, |d, cx| {
            if !d.has_window(h) || d.window_tab(h).is_some_and(|t| t.e.read(cx).is_composing()) {
                return;
            }
            if index != self.blank.active && index.is_some_and(|i| d.linked_tab(h, i).is_some()) {
                self.remember_origin(d, h, cx);
            }
            let tabs = d.window_blanks.entry(h.window_id()).or_default();
            if index.is_some_and(|i| i >= tabs.len()) {
                return;
            }
            tabs.fill(false);
            if let Some(i) = index {
                tabs[i] = true
            } else {
                tabs.push(true)
            }
            cx.notify();
        });
    }

    pub(super) fn close_blank(&mut self, send_back: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.close_blank_at(None, send_back, w, cx);
    }

    pub(super) fn close_blank_at(
        &mut self,
        target: Option<(usize, usize, linked::SlotIdentity)>,
        send_back: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.blank.input.read(cx).is_composing() {
            return;
        }
        let h = w.window_handle();
        let owner = self.owner;
        let desk = self.desk.clone();
        let change = |d: &mut Desk, main: Option<&mut Window>, cx: &mut Context<Desk>| {
            if !d.has_window(h) {
                return;
            }
            let note_count = d.window_tabs(h).len();
            let Some(tabs) = d.window_blanks.get(&h.window_id()) else {
                return;
            };
            let i = match target {
                Some((i, count, identity))
                    if tabs.len() == count
                        && i < count
                        && identity == linked::SlotIdentity::detached(d, h, i) =>
                {
                    i
                }
                Some(_) => return,
                None => match tabs.iter().position(|&b| b) {
                    Some(i) => i,
                    None => return,
                },
            };
            if d.linked_base_edit(h, i) {
                d.guard_base_blocks(Some(h), cx);
                return;
            }
            let active = tabs[i];
            let visual = d
                .window_rows
                .get(&h.window_id())
                .map_or(note_count + i, |row| {
                    row.slots.visual(note_count + i, note_count, 0)
                });
            let quick = d
                .window_rows
                .get(&h.window_id())
                .and_then(|r| r.quick_tabs.get(&i))
                .cloned();
            if let Some(main) = main {
                // Keep the source intact until the destination actually exists.
                if !active
                    || d.linked_tab(h, i).is_some()
                    || d.move_progress.is_some()
                    || d.review.is_some()
                    || d.picker.is_some()
                {
                    return;
                }
                let count = d.empty_tabs.len();
                d.action(Cmd::NewTab, main, cx);
                if d.empty_tabs.len() != count + 1 || d.empty_index() != Some(count) {
                    return;
                }
                d.resume_quick_tab(quick, main, cx);
                main.activate_window();
            } else {
                let link = d
                    .window_rows
                    .get(&h.window_id())
                    .and_then(|row| row.links.get(&i).cloned());
                if let Some(l) = &link {
                    l.park(&d.v, &d.tabs, &d.linked_sources, cx);
                }
                self.closed.blank(visual, link, quick);
            }
            if let Some(row) = d.window_rows.get_mut(&h.window_id()) {
                row.remove_link(i);
                row.slots.remove(i);
            }
            let Some(tabs) = d.window_blanks.get_mut(&h.window_id()) else {
                return;
            };
            tabs.remove(i);
            if !active {
                self.blank.active = tabs.iter().position(|&b| b);
                if tabs.is_empty() {
                    d.window_blanks.remove(&h.window_id());
                }
                d.prune_linked_sources();
                cx.notify();
                return;
            }
            // Outstanding search results belong to the old slot, even if a
            // neighbour now occupies exactly the same index.
            self.blank.token = Arc::new(());
            self.blank.cancel_enter();
            self.blank.context = None;
            self.blank.active = None;
            if tabs.is_empty() {
                d.window_blanks.remove(&h.window_id());
            }
            let next = d.window_neighbor(h, visual);
            self.resume_editor = matches!(next, Some(palette::Target::Editor(_)));
            if next.is_none() {
                // Commit the local history before a subsequent MCP request can
                // observe an empty editor window waiting for its next render.
                d.archive_window_tabs(h, Some(&self.closed), cx);
                d.forget_window(h);
                w.remove_window();
            }
            d.prune_linked_sources();
            cx.notify();
        };
        if send_back {
            let _ = owner.update(cx, |_, main, cx| {
                let _ = desk.update(cx, |d, cx| change(d, Some(main), cx));
            });
        } else {
            let _ = desk.update(cx, |d, cx| change(d, None, cx));
        }
    }

    pub(super) fn open_from_blank(&self, path: Option<String>, w: &Window, cx: &mut Context<Self>) {
        if self.blank.input.read(cx).is_composing() {
            return;
        }
        self.submit_note(path, false, QuickTarget::Current, w, cx);
    }

    fn submit_note(
        &self,
        path: Option<String>,
        create: bool,
        target: QuickTarget,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        self.queue_submission(path, create, None, target, w, cx);
    }

    fn queue_submission(
        &self,
        path: Option<String>,
        create: bool,
        confirmed: Option<String>,
        target: QuickTarget,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(submit) = self.prepare_submission(path, create, confirmed, target, w, cx) else {
            return;
        };
        let desk = self.desk.clone();
        let owner = self.owner;
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, main, cx| {
                let _ = desk.update(cx, |d, cx| submit(d, main, cx));
            });
        });
    }

    fn prepare_submission(
        &self,
        path: Option<String>,
        create: bool,
        confirmed: Option<String>,
        target: QuickTarget,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Option<QuickSubmission> {
        if self.blank.input.read(cx).is_composing() {
            return None;
        }
        let h = w.window_handle();
        let weak = cx.weak_entity();
        let token = Arc::downgrade(&self.blank.token);
        let intent = Arc::downgrade(&self.blank.intent);
        let source = self.blank.quick;
        let folder = if path.is_none() {
            let Ok(rule) = self
                .desk
                .read_with(cx, |d, _| d.workspace.new_note_folder.clone())
            else {
                return None;
            };
            Some(rule)
        } else {
            None
        };
        let active = self.blank.active;
        let draft = self.blank.slot.clone();
        let query = self.blank.input.read(cx).value().to_string();
        if create && vault::quick::SwitcherQuery::parse(&query).filtered() {
            return None;
        }
        if path.is_some() && (self.blank.pending || query != self.blank.query) {
            return None;
        }
        Some(Box::new(move |d, main, cx| {
            let slot = d
                .window_blanks
                .get(&h.window_id())
                .and_then(|tabs| tabs.iter().position(|&b| b));
            if token.upgrade().is_none()
                || intent.upgrade().is_none()
                || folder
                    .as_ref()
                    .is_some_and(|rule| *rule != d.workspace.new_note_folder)
                || (create && d.workspace.quick_existing_only)
                || slot != active
                || draft.as_ref().is_some_and(|q| {
                    !slot
                        .and_then(|i| d.window_rows.get(&h.window_id())?.quick_tabs.get(&i))
                        .is_some_and(|current| std::rc::Rc::ptr_eq(q, current))
                })
                || !d.has_window(h)
                || source.is_some_and(|id| {
                    !d.workspace.quick_switcher
                        || if let Some(i) = slot {
                            d.linked_tab(h, i).is_none_or(|l| l.source != id)
                        } else {
                            d.window_tab(h).is_none_or(|t| {
                                t.e.entity_id() != id || t.e.read(cx).is_composing()
                            })
                        }
                })
                || (slot.is_none() && source.is_none())
                || d.review.is_some()
                || d.move_progress.is_some()
                || !weak
                    .read_with(cx, |p, cx| {
                        p.blank
                            .context
                            .as_ref()
                            .is_some_and(|snapshot| snapshot.current(d))
                            && path.as_ref().is_none_or(|target| {
                                p.blank.hits.iter().any(|hit| hit.path == *target)
                            })
                            && p.blank.quick == source
                            && !p.blank.input.read(cx).is_composing()
                            && p.blank.input.read(cx).value().as_ref() == query
                    })
                    .unwrap_or(false)
            {
                return Err("Quick Switcher changed. Refresh desktop_quick");
            }
            if target == QuickTarget::FileMenu {
                let file = path.as_deref().ok_or("Select a file first")?;
                let opened = d.window_file_menu(file, Some(h), main, cx);
                let _ = weak.update(cx, |p, cx| {
                    p.blank.error = (!opened).then(|| {
                        d.appearance
                            .language
                            .text(
                                "Завершите действие в главном окне",
                                "Finish the action in the main window",
                            )
                            .into()
                    });
                    cx.notify();
                });
                return Ok(None);
            }
            let linked_slot = slot.is_some_and(|i| d.linked_tab(h, i).is_some());
            let local = target != QuickTarget::Current;
            if let Some(file) = path.as_deref().filter(|file| {
                matches!(
                    target,
                    QuickTarget::Views
                        | QuickTarget::Right
                        | QuickTarget::Down
                        | QuickTarget::Window
                ) || !d.v.contains_note(file)
            }) {
                let outcome = if target == QuickTarget::Views {
                    d.quick_views(file, false, main, cx)
                        .map(|_| main.activate_window())
                } else if d.v.contains_note(file) {
                    if d.picker.is_some() || d.rename.is_some() || d.deleting.is_some() {
                        Err("Завершите действие в главном окне".into())
                    } else if target == QuickTarget::Window {
                        d.quick_note_window(file, main, cx)
                    } else {
                        d.note_in_split(file, target == QuickTarget::Down, main, cx)
                            .map(|_| main.activate_window())
                    }
                } else if target == QuickTarget::Tab || target.split_direction().is_some() {
                    if d.picker.is_some() {
                        Err(d
                            .appearance
                            .language
                            .text(
                                "Завершите действие в главном окне",
                                "Finish the action in the main window",
                            )
                            .into())
                    } else if let Some(down) = target.split_direction() {
                        d.quick_file_split(file, down, main, cx)
                    } else {
                        d.quick_document_tab(file, main, cx)
                    }
                } else {
                    d.open_quick_file(file, local, main, cx)
                };
                let _ = weak.update(cx, |p, cx| {
                    match outcome {
                        Ok(()) if source.is_some() => p.cancel_quick(cx),
                        Ok(()) => p.blank.error = None,
                        Err(e) => p.blank.error = Some(e),
                    }
                    cx.notify();
                });
                return Ok(None);
            }
            if local
                && let Some(path) = &path
                && let Some(t) = d
                    .tabs
                    .iter()
                    .chain(d.linked_sources.values())
                    .find(|t| t.n.path == *path && !t.opening)
            {
                let id = t.e.entity_id();
                let _ = weak.update(cx, |p, cx| p.remember_origin(d, h, cx));
                d.open_linked_tab(h, id, cx);
                let _ = weak.update(cx, |p, cx| {
                    p.blank.dismiss_quick();
                    p.format_error = None;
                    cx.notify();
                });
                return Ok(None);
            }
            let busy = path.as_ref().is_some_and(|path| {
                d.tabs.iter().any(|t| {
                    t.n.path == *path
                        && (t.opening
                            || t.e.read(cx).is_composing()
                            || (t.conflict.is_some() && (local || source.is_none())))
                })
            });
            if busy || !d.sync(main, cx) {
                let _ = weak.update(cx, |p, cx| {
                    p.blank.error = Some(if busy {
                        "Завершите ввод, загрузку или разрешите конфликт в открытой заметке".into()
                    } else {
                        format!("Переход отложен · {}", d.status)
                    });
                    cx.notify();
                });
                return Err("Finish editing or resolve the save conflict first");
            }
            let origin = source
                .and_then(|id| d.link_source(id))
                .map(|t| t.n.path.clone());
            let creating = path.is_none();
            let result = match path {
                Some(path) => Ok(path),
                None if create => d
                    .v
                    .available_note_path(&query, &d.workspace.new_note_folder, origin.as_deref())
                    .and_then(|name| {
                        if confirmed.as_ref().is_some_and(|expected| expected != &name) {
                            return Err("Путь изменился. Обновите предварительный просмотр".into());
                        }
                        Arc::make_mut(&mut d.v).create(&name, "")?;
                        d.refresh(cx);
                        Ok(name)
                    }),
                None => Arc::make_mut(&mut d.v)
                    .untitled_localized(
                        &d.workspace.new_note_folder,
                        origin.as_deref(),
                        d.appearance.language,
                    )
                    .inspect(|_| d.refresh(cx)),
            };
            let written = result
                .as_ref()
                .map(|p| creating.then(|| p.clone()))
                .map_err(|_| "Note creation failed. Refresh desktop_quick");
            let error = match result {
                Ok(path) => {
                    // A note has one writer. Enter follows it, Ctrl+Enter brings it here.
                    if source.is_some()
                        && !local
                        && !create
                        && let Some(t) = d.tabs.iter().find(|t| t.n.path == path && !t.in_window(h))
                    {
                        let target = t.popout;
                        let id = t.e.entity_id();
                        let _ = weak.update(cx, |s, cx| s.cancel_quick(cx));
                        if let Some(other) = target {
                            d.select_window(other, id, cx);
                            if d.window_tab(other).is_some_and(|t| t.e.entity_id() == id) {
                                d.visit_document(&path);
                            }
                        } else {
                            d.action(Cmd::Open(path), main, cx);
                            main.activate_window();
                        }
                        return written;
                    }
                    let already = d.window_tabs(h).iter().any(|t| t.n.path == path);
                    d.send_tree_notes(&[path.clone()].into(), &path, h, main, cx);
                    if create && let Some(t) = d.window_tab(h).filter(|t| t.n.path == path) {
                        t.open_window_reader.set(false);
                    }
                    if d.window_tab(h).is_some_and(|t| t.n.path == path)
                        && source.is_none()
                        && !linked_slot
                        && !local
                        && let Some(i) = slot
                        && let Some(tabs) = d.window_blanks.get_mut(&h.window_id())
                        && tabs.get(i) == Some(&false)
                    {
                        if !already {
                            tabs.remove(i);
                            if let Some(at) = d.window_rows.get_mut(&h.window_id()).and_then(|r| {
                                r.remove_link(i);
                                r.slots.replace_with_note(i)
                            }) {
                                let id = d.window_tab(h).unwrap().e.entity_id();
                                let before = d.window_tabs(h).get(at).map(|t| t.e.entity_id());
                                d.reorder_window(h, id, before, cx);
                            }
                        }
                        cx.notify();
                        return written;
                    }
                    if (source.is_some() || local || linked_slot)
                        && d.window_tab(h).is_some_and(|t| t.n.path == path)
                    {
                        let _ = weak.update(cx, |s, cx| s.cancel_quick(cx));
                        return written;
                    }
                    format!("Не удалось открыть «{path}». {}", d.status)
                }
                Err(e) => e,
            };
            let _ = weak.update(cx, |s, cx| {
                s.blank.error = Some(error);
                cx.notify();
            });
            // A navigation failure must not invite a second write.
            written
        }))
    }

    fn create_quick_note(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.desk.upgrade() else {
            return;
        };
        let d = owner.read(cx);
        let origin = self
            .blank
            .quick
            .and_then(|id| d.link_source(id))
            .map(|t| t.n.path.as_str());
        match d.quick_candidate(&self.blank.input.read(cx).value(), origin) {
            Ok(path) => self.queue_submission(None, true, Some(path), QuickTarget::Tab, w, cx),
            Err(error) => {
                self.blank.error = Some(error);
                cx.notify();
            }
        }
    }

    fn accept_quick_result(&mut self, local: QuickTarget, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(hit) = self.blank.hits.get(self.blank.selected) {
            self.submit_note(Some(hit.path.clone()), false, local, w, cx);
        } else if local == QuickTarget::Current
            && self.blank.hits.is_empty()
            && !self.blank.pending
            && self.blank.offset == 0
            && self.blank.error.is_none()
            && !self.blank.query.trim().is_empty()
            && self.blank.input.read(cx).value().as_ref() == self.blank.query
        {
            self.create_quick_note(w, cx);
        }
    }

    pub(super) fn blank_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.blank.input.read(cx).is_composing() {
            return true;
        }
        if e.keystroke.key == "enter" && self.blank.filter_focus.contains_focused(w, cx) {
            self.blank.cancel_enter();
            return true;
        }
        if !e.is_held || e.keystroke.key != "enter" {
            self.blank.cancel_enter();
        }
        let n = self.blank.hits.len();
        match e.keystroke.key.as_str() {
            "right"
                if !e.keystroke.modifiers.modified()
                    && !self.blank.pending
                    && self.blank.input.read(cx).focus_handle(cx).is_focused(w)
                    && self.blank.input.read(cx).selected_range()
                        == (self.blank.query.len()..self.blank.query.len())
                    && self.blank.selected < n =>
            {
                if !e.is_held {
                    self.submit_note(
                        Some(self.blank.hits[self.blank.selected].path.clone()),
                        false,
                        QuickTarget::FileMenu,
                        w,
                        cx,
                    );
                }
            }
            "pageup" | "pagedown"
                if e.keystroke.modifiers.control || e.keystroke.modifiers.platform =>
            {
                if !e.is_held {
                    self.turn_page(e.keystroke.key == "pagedown", cx);
                }
            }
            "enter" if QuickTarget::create_chord(e.keystroke.modifiers) => {
                if !e.is_held {
                    self.create_quick_note(w, cx);
                }
            }
            "enter" => {
                if !e.is_held {
                    let m = e.keystroke.modifiers;
                    let local = QuickTarget::from_modifiers(m);
                    if self.blank.input.read(cx).value().as_ref() != self.blank.query {
                        self.search(cx);
                    }
                    if self.blank.pending {
                        self.blank.enter =
                            Some(sidebar::Enter::new(&self.blank.input, local, w, cx));
                    } else {
                        self.accept_quick_result(local, w, cx);
                    }
                }
            }
            "escape" if self.blank.quick.is_some() => self.cancel_quick(cx),
            "pageup" | "pagedown" if n > 0 => {
                self.blank.selected = self
                    .blank
                    .picker_viewport()
                    .page(e.keystroke.key == "pagedown")
            }
            "escape" => self.close_blank(false, w, cx),
            "up" if n > 0 => self.blank.selected = (self.blank.selected + n - 1) % n,
            "down" if n > 0 => self.blank.selected = (self.blank.selected + 1) % n,
            _ => return false,
        }
        self.blank.reveal_selection();
        cx.stop_propagation();
        w.prevent_default();
        cx.notify();
        true
    }

    pub(super) fn quick_view(&self, d: &Desk, cx: &Context<Self>) -> Option<Div> {
        self.blank.quick?;
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x08071066))
                .flex()
                .flex_col()
                .items_center()
                .pb_4()
                .pt(px(65.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, _, cx| {
                        cx.stop_propagation();
                        s.cancel_quick(cx);
                    }),
                )
                .child(
                    div()
                        .w(px(620.))
                        .max_w(relative(0.93))
                        .min_h_0()
                        .max_h_full()
                        .border_1()
                        .border_color(d.selected())
                        .flex()
                        .flex_col()
                        .gap_2()
                        .bg(d.panel())
                        .rounded_lg()
                        .shadow_lg()
                        .p_3()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(self.start_page(d, cx)),
                ),
        )
    }

    fn blank_document_picker(
        &mut self,
        canvas: bool,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.blank.quick.is_some() || self.blank.input.read(cx).is_composing() {
            return Err("Finish input on the start tab");
        }
        let index = self.blank.active.ok_or("Select a start tab")?;
        let slot = self.blank.slot.clone().ok_or("Start tab changed")?;
        let window = w.window_handle();
        self.blank.cancel_enter();
        self.owner
            .update(cx, |_, main, cx| {
                self.desk
                    .update(cx, |d, cx| {
                        let id = window.window_id();
                        if !d
                            .window_blanks
                            .get(&id)
                            .and_then(|tabs| tabs.get(index))
                            .copied()
                            .unwrap_or(false)
                            || !d
                                .window_rows
                                .get(&id)
                                .and_then(|row| row.quick_tabs.get(&index))
                                .is_some_and(|current| std::rc::Rc::ptr_eq(current, &slot))
                            || d.window_slides.contains_key(&id)
                        {
                            return Err("Start tab changed");
                        }
                        d.start_document_picker(canvas, main, cx)
                    })
                    .map_err(|_| "Workspace closed")?
            })
            .map_err(|_| "Main window unavailable")?
    }

    pub(super) fn start_page(&self, d: &Desk, cx: &Context<Self>) -> Div {
        let lang = d.appearance.language;
        let hover = d.selected();
        let accent = d.accent();
        let overlay = self.blank.quick.is_some();
        let existing_only = d.workspace.quick_existing_only
            || vault::quick::SwitcherQuery::parse(&self.blank.query).filtered();
        let candidate = (!existing_only
            && !self.blank.pending
            && !self.blank.query.trim().is_empty()
            && !self.blank.input.read(cx).is_composing()
            && self.blank.input.read(cx).value().as_ref() == self.blank.query)
            .then(|| {
                let origin = self
                    .blank
                    .quick
                    .and_then(|id| d.link_source(id))
                    .map(|t| t.n.path.as_str());
                d.quick_candidate(&self.blank.query, origin)
            });
        let can_create = candidate.as_ref().is_some_and(Result::is_ok);
        let file = self
            .blank
            .hits
            .get(self.blank.selected)
            .is_some_and(|h| !d.v.contains_note(&h.path));
        let message = if let Some(error) = &self.blank.error {
            error.as_str()
        } else if self.blank.pending {
            lang.text("Поиск…", "Searching…")
        } else if self.blank.hits.is_empty() {
            lang.text("Файлы не найдены", "No files found")
        } else {
            if overlay {
                ""
            } else {
                lang.text("Быстрый переход", "Quick switcher")
            }
        };
        let page_button = |next: bool| {
            div()
                .id(if next {
                    "window-next-page"
                } else {
                    "window-prev-page"
                })
                .px_2()
                .rounded_md()
                .cursor_pointer()
                .hover(move |r| r.bg(hover))
                .child(if next {
                    lang.text("Далее →", "Next →")
                } else {
                    lang.text("← Назад", "← Previous")
                })
                .on_mouse_down(MouseButton::Left, |_, w, cx| {
                    w.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |p, _, _, cx| p.turn_page(next, cx)))
        };
        let open = if !self.blank.pending && !self.blank.hits.is_empty() {
            d.quick_tab_counts()
        } else {
            Default::default()
        };
        let results = div()
            .id("window-note-results")
            .min_h_0()
            .max_h(px(if overlay { 350. } else { 320. }))
            .overflow_y_scroll()
            .track_scroll(&self.blank.scroll)
            .children(self.blank.hits.iter().enumerate().map(|(i, hit)| {
                let path = hit.path.clone();
                let stamp = Arc::downgrade(&self.blank.token);
                let recent = hit.recent && self.blank.query.trim().is_empty();
                let (title, details) = picker::QuickLabel::new(&path, Some(hit), recent, lang)
                    .styled(d.appearance.light);
                let icon = if recent {
                    Icon::Clock
                } else if d.v.is_board(&path) {
                    Icon::Canvas
                } else if d.v.is_base(&path) {
                    Icon::Table
                } else {
                    Icon::File
                };
                let hint = picker::QuickLabel::hint(hit, lang);
                let remove = path.clone();
                let token = Arc::downgrade(&self.blank.token);
                div()
                    .id(("window-hit", i))
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                    })
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .cursor_pointer()
                    .rounded_md()
                    .when(i == self.blank.selected, |d| d.bg(hover))
                    .hover(move |d| d.bg(hover))
                    .child(d.glyph(icon, 16.))
                    .child(div().min_w_0().flex_1().truncate().child(title))
                    .child(
                        div()
                            .max_w(relative(0.52))
                            .truncate()
                            .text_xs()
                            .text_color(accent)
                            .child(details),
                    )
                    .when_some(
                        open.get(path.as_str())
                            .copied()
                            .filter(|_| tab_search::TabQuery::can_filter_file(&path)),
                        |row, count| {
                            let file = path.clone();
                            let version = stamp.clone();
                            row.child(d.quick_views_button(i, count).on_click(cx.listener(
                                move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    if version.ptr_eq(&Arc::downgrade(&s.blank.token))
                                        && !s.blank.pending
                                        && !s.blank.input.read(cx).is_composing()
                                        && s.blank.input.read(cx).value().as_ref() == s.blank.query
                                        && s.blank.hits.get(i).is_some_and(|hit| hit.path == file)
                                    {
                                        s.blank.cancel_enter();
                                        s.submit_note(
                                            Some(file.clone()),
                                            false,
                                            QuickTarget::Views,
                                            w,
                                            cx,
                                        );
                                    }
                                },
                            )))
                        },
                    )
                    .when(recent, |row| {
                        row.child(
                            div()
                                .id(("window-forget", i))
                                .size(px(21.))
                                .flex_none()
                                .role(Role::Button)
                                .aria_label(
                                    lang.text("Убрать из недавних", "Remove from recent files"),
                                )
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_sm()
                                .hover(|item| item.bg(rgba(0x98989a44)))
                                .child(d.glyph(Icon::Close, 13.))
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(
                                        lang.text("Убрать из недавних", "Remove from recent files"),
                                    )
                                    .build(w, cx)
                                })
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    cx.stop_propagation();
                                    s.forget_recent(Some(&remove), &token, cx)
                                })),
                        )
                    })
                    .on_mouse_down(MouseButton::Left, |_, w, cx| {
                        w.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                        if !stamp.ptr_eq(&Arc::downgrade(&s.blank.token))
                            || !s.blank.hits.get(i).is_some_and(|hit| hit.path == path)
                        {
                            return;
                        }
                        s.blank.cancel_enter();
                        let modifiers = event.modifiers();
                        s.submit_note(
                            Some(path.clone()),
                            false,
                            QuickTarget::from_modifiers(modifiers),
                            w,
                            cx,
                        )
                    }))
            }));
        let token = Arc::downgrade(&self.blank.token);
        div().when(!overlay, |row| row.flex_1()).w_full().min_h_0().flex().justify_center().child(
            div().w_full().min_h_0().when(!overlay, |panel| panel.max_w(px(540.))).flex().flex_col()
                .when(overlay, |panel| panel.child(div().flex().items_center().justify_between()
                    .text_xs().text_color(accent)
                    .child(lang.text("БЫСТРЫЙ ПЕРЕХОД", "QUICK SWITCHER"))
                    .when(!self.blank.pending && !self.blank.hits.is_empty(), |row|
                        row.child(hotkeys::palette_position(d, self.blank.selected, self.blank.hits.len())))))
                .when(!overlay, |panel| panel.p_6()
                    .child(div().text_xl().py_3().child(lang.text(stack::EMPTY_TITLE, "New tab")))
                    .child(div().id("new-note").py_2().px_3().rounded_md()
                        .role(Role::Button).aria_label(lang.text("Новая заметка", "New note"))
                        .tab_index(0).focus_visible(move |d|d.bg(hover))
                        .cursor_pointer().text_color(accent).hover(move |d|d.bg(hover))
                        .flex().items_center().justify_between()
                        .child(lang.text("+ Новая заметка", "+ New note"))
                        .when_some(hotkeys::Command::lookup(&Cmd::New), |row,command| row.child(
                            div().text_xs().child(hotkeys::display_keys(&command.keys(&d.workspace)))))
                        .on_click(cx.listener(|s,_,w,cx|s.open_from_blank(None,w,cx))))
                    .child(div().flex().flex_wrap().gap_1().children(
                        [(true, d.workspace.canvas, lang.text("+ Новый холст", "+ New canvas")),
                         (false, d.workspace.bases, lang.text("+ Новая база", "+ New base"))]
                        .into_iter().filter(|(_, enabled, _)| *enabled).map(|(canvas, _, label)| {
                            let token = Arc::downgrade(&self.blank.token);
                            div().id(if canvas { "start-new-canvas" } else { "start-new-base" })
                                .role(Role::Button).aria_label(label).tab_index(0)
                                .py_1().px_3().rounded_md().cursor_pointer().text_color(accent)
                                .hover(move |d|d.bg(hover)).focus_visible(move |d|d.bg(hover))
                                .child(label)
                                .tooltip(move |w,cx| gpui_component::tooltip::Tooltip::new(
                                    lang.text("Выбрать путь в главном окне", "Choose path in main window")).build(w,cx))
                                .on_click(cx.listener(move |s,_,w,cx| {
                                    if !token.ptr_eq(&Arc::downgrade(&s.blank.token)) { return; }
                                    if s.blank_document_picker(canvas,w,cx).is_err() {
                                        s.blank.error=Some(lang.text("Завершите действие и повторите", "Finish the current operation and retry").into());
                                        cx.notify();
                                    }
                                }))
                        }))))
                .child(div().py_2().child(Input::new(&self.blank.input)))
                .child({
                    let owner = cx.weak_entity();
                    let token = Arc::downgrade(&self.blank.token);
                    let path = self.blank.hits.get(self.blank.selected).map(|h| h.path.as_str());
                    picker::scope_bar(d, &self.blank.query, path, &self.blank.filter_focus, move |query, w, cx| {
                        let _ = owner.update(cx, |s, cx| {
                            if token.upgrade().is_none() || s.blank.input.read(cx).is_composing()
                                || s.blank.input.read(cx).value().as_ref() != s.blank.query { return; }
                            s.blank.cancel_enter();
                            s.blank.input.update(cx, |field, cx| {
                                field.set_value(query, w, cx);
                                field.focus(w, cx);
                            });
                            s.search(cx);
                        });
                    })
                })
                .when(!message.is_empty() || !d.recent_documents.is_empty(), |panel| panel.child(div().flex().items_center().gap_2().text_xs().py_2().text_color(accent)
                    .child(div().flex_1().min_w_0().child(message.to_owned()))
                    .when(!d.recent_documents.is_empty(), |row| row.child(
                        div().id("window-clear-recent").cursor_pointer().rounded_md().px_2().py_1()
                            .hover(move|item| item.bg(hover)).child(lang.text("Очистить недавние", "Clear recent files"))
                            .on_mouse_down(MouseButton::Left, |_,w,cx|{ w.prevent_default();cx.stop_propagation(); })
                            .on_click(cx.listener(move|p,_,_,cx|p.forget_recent(None,&token,cx)))
                    ))))
                .child(results)
                .when(!self.blank.pending && (self.blank.more || self.blank.offset > 0), |panel|
                    panel.child(div().flex().gap_2().text_xs().py_2().text_color(accent)
                        .when(self.blank.offset>0,|row|row.child(page_button(false)))
                        .child(format!("{} {}", lang.text("Страница", "Page"), self.blank.offset/PAGE+1))
                        .when(self.blank.more,|row|row.child(page_button(true)))))
                .when_some(candidate, |panel, candidate| {
                    panel.child(d.quick_create_row(candidate, |path, button| {
                        let stamp = Arc::downgrade(&self.blank.token);
                        button.on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            if stamp.upgrade().is_none() || s.blank.pending
                                || s.blank.input.read(cx).value().as_ref() != s.blank.query
                            { return; }
                            s.blank.cancel_enter();
                            s.queue_submission(None, true, Some(path.clone()), QuickTarget::Tab, w, cx);
                        }))
                    }))
                })
                .when(!file && !existing_only && self.blank.query.trim().is_empty() && d.workspace.new_note_folder != "/", |panel| {
                    let origin = self.blank.quick.and_then(|id| d.link_source(id)).map(|t| t.n.path.as_str());
                    panel.child(div().text_xs().child(d.new_note_hint(origin)))
                })
                .when(!self.blank.pending, |row| {
                    let Some(hit) = self.blank.hits.get(self.blank.selected) else {return row};
                    let menu_path = hit.path.clone();
                    let menu_token = Arc::downgrade(&self.blank.token);
                    row.child(div().id("window-file-menu").role(Role::Button).tab_index(0)
                        .cursor_pointer().text_color(d.accent()).focus_visible(|el|el.underline())
                        .child(lang.text("→  Меню файла в главном окне", "→  File menu in main window"))
                        .on_mouse_down(MouseButton::Left, |_,w,_| w.prevent_default())
                        .on_click(cx.listener(move |s,_,w,cx| {
                            cx.stop_propagation();
                            if menu_token.upgrade().is_some() && s.blank.hits.get(s.blank.selected).is_some_and(|h|h.path == menu_path) {
                                s.blank.cancel_enter();
                                s.submit_note(Some(menu_path.clone()), false, QuickTarget::FileMenu, w, cx);
                            }
                        })))
                    .child(d.quick_result_actions(&hit.path, true, |action,button| {
                        let path = hit.path.clone();
                        let token = Arc::downgrade(&self.blank.token);
                        button.on_click(cx.listener(move|s,_,w,cx|{
                            cx.stop_propagation();
                            if token.upgrade().is_none() || s.blank.pending
                                || s.blank.input.read(cx).is_composing()
                                || !s.blank.hits.get(s.blank.selected).is_some_and(|h|h.path==path)
                            {return;}
                            s.blank.cancel_enter();
                            if s.blank.input.read(cx).value().as_ref() != s.blank.query { return; }
                            match action {
                                QuickResultAction::Open(target) => s.submit_note(Some(path.clone()),false,target,w,cx),
                                QuickResultAction::File(op) => {
                                    let Ok(Some(v)) = s.desk.read_with(cx, |d,_| {
                                        s.blank.context.as_ref().filter(|c| c.current(d)).map(|_| d.v.clone())
                                    }) else { return };
                                    s.blank.error = op.run(&v, &path, cx).err().map(|error| op.failure(lang, error));
                                    cx.notify();
                                }
                            }
                        }))
                    }))
                })
                .child(div().text_xs().py_2().child(hotkeys::display_chord(if self.blank.hits.is_empty() {
                    if !can_create { lang.text("Esc  Закрыть", "Esc  Close") } else if !self.blank.pending && self.blank.error.is_none() { lang.text("Enter  Создать заметку    Esc  Закрыть", "Enter  Create note    Esc  Close") } else { lang.text("Shift+Enter  Создать заметку    Esc  Закрыть", "Shift+Enter  Create note    Esc  Close") }
                } else if self.blank.hits.get(self.blank.selected).is_some_and(|h| d.v.is_other_file(&h.path)) {
                    lang.text("Enter  Показать в файловом менеджере    Esc  Закрыть", "Enter  Show in file manager    Esc  Close")
                } else if self.blank.hits.get(self.blank.selected).is_some_and(|h| !d.v.contains_note(&h.path) && d.can_open_document_tab(&h.path)) {
                    lang.text("Enter  Открыть    Ctrl+Enter  Вкладка в главном окне    Esc  Закрыть", "Enter  Open    Ctrl+Enter  Tab in main window    Esc  Close")
                } else if file && can_create {
                    lang.text("Enter  Открыть файл    Alt+Enter  Отдельное окно    Shift+Enter  Создать", "Enter  Open file    Alt+Enter  New window    Shift+Enter  Create")
                } else if file {
                    lang.text("Enter  Открыть файл    Alt+Enter  Отдельное окно    Esc  Закрыть", "Enter  Open file    Alt+Enter  New window    Esc  Close")
                } else if !can_create && overlay {
                    lang.text("Enter  Открыть    Ctrl+Enter  Новая вкладка    Esc  Закрыть", "Enter  Open    Ctrl+Enter  New tab    Esc  Close")
                } else if !can_create {
                    lang.text("Enter  Открыть    Esc  Закрыть", "Enter  Open    Esc  Close")
                } else if overlay {
                    lang.text("Enter  Открыть    Ctrl+Enter  Новая вкладка    Shift+Enter  Создать    Esc  Закрыть", "Enter  Open    Ctrl+Enter  New tab    Shift+Enter  Create    Esc  Close")
                } else {lang.text("Enter  Открыть    Shift+Enter  Создать заметку    Esc  Закрыть", "Enter  Open    Shift+Enter  Create note    Esc  Close")})))
        )
    }
}
