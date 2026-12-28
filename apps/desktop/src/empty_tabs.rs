use super::*;
use crate::popout::linked::SlotIdentity;

// Empty tabs never acquire an editor, path, revision or recovery draft.
// Each group stores its own selection and visual slots.
#[derive(Clone)]
pub(super) struct EmptyDrag {
    source: WeakEntity<Desk>,
    side: Option<bool>,
    other: bool,
    index: usize,
    len: usize,
    selected: Option<usize>,
    epoch: Arc<()>,
    input: Option<WeakEntity<InputState>>,
    identity: SlotIdentity,
    label: SharedString,
}

impl EmptyDrag {
    pub(super) fn grid_origin(&self, s: &Desk) -> Option<(bool, usize)> {
        let side = s.split.as_ref().map(|p| p.state.second_active);
        if self.other && side.is_none() {
            return None;
        }
        let blanks = s.blank_order(self.other).0;
        (self.input.is_none()
            && self.identity == SlotIdentity::at(&s.main_links[self.other as usize], self.index)
            && self.side == side
            && Arc::ptr_eq(&self.epoch, &s.window_epoch)
            && self.len == blanks.len()
            && self.index < self.len
            && self.selected == blanks.iter().position(|&b| b))
        .then_some((self.other, self.index))
    }

    pub(super) fn detached(
        source: WeakEntity<Desk>,
        epoch: Arc<()>,
        input: &Entity<InputState>,
        index: usize,
        len: usize,
        selected: Option<usize>,
        identity: SlotIdentity,
        label: SharedString,
    ) -> Self {
        Self {
            source,
            epoch,
            input: Some(input.downgrade()),
            identity,
            label,
            index,
            len,
            selected,
            other: false,
            side: None,
        }
    }
}
impl Render for EmptyDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .child(self.label.clone())
    }
}

impl Desk {
    pub(super) fn empty_index(&self) -> Option<usize> {
        self.empty_tabs.iter().position(|&selected| selected)
    }

    pub(super) fn show_empty(
        &mut self,
        index: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_file_edit(cx) {
            return;
        }
        if index.is_some_and(|i| i >= self.empty_tabs.len())
            || self
                .tabs
                .get(self.active)
                .is_some_and(|t| t.e.read(cx).is_composing())
        {
            return;
        }
        self.leave_board();
        self.leave_base();
        self.leave_graph();
        self.zoom = None;
        self.tab_menu = false;
        self.drafts = None;
        self.trash = None;
        self.sidebar.history_request = None;
        if let Some(history) = &mut self.history {
            history.clear();
        }
        if let Some(i) = index {
            self.empty_tabs[i] = true;
        } else {
            self.empty_tabs.push(true);
        }
        self.status = self
            .selected_link(false)
            .map_or_else(|| stack::EMPTY_TITLE.into(), |l| l.path(self).to_owned());
        if self.history.is_some() {
            self.load_history(true, cx);
        }
        self.view_focus.focus(w, cx);
        cx.notify();
    }

    pub(super) fn close_empty(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.empty_index() != Some(i) {
            return;
        }
        let visual = self.remember_link_or_empty(false, i, cx);
        self.forget_blank_rank(i);
        self.empty_tabs.remove(i);
        self.empty_slots.remove(i);
        if self.select_neighbor(visual, w, cx) {
            return;
        }
        if self
            .split
            .as_ref()
            .is_some_and(|p| p.state.current.is_empty())
        {
            self.settle_groups(w, cx);
        } else if let Some(t) = self.tabs.get(self.active) {
            self.open(t.n.path.clone(), w, cx);
        } else if let Some(item) = self.web.items.len().checked_sub(1) {
            self.select_web(item, w, cx);
        } else if let Some(item) = self.pdf.tabs.last() {
            self.select_pdf(item.path.clone(), w, cx);
        } else if let Some(item) = self.bases.last() {
            self.show_base(item.path.clone(), None, w, cx);
        } else if let Some(item) = self.boards.last() {
            self.show_board(item.path.clone(), w, cx);
        } else if self.graph_tab.is_some() {
            self.resume_graph(w, cx);
        } else {
            self.status = "Нет открытых заметок".into();
            self.focus_document(w, cx);
        }
    }

    pub(super) fn activate_other_empty(
        &mut self,
        index: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = &self.split else { return };
        if index.is_some_and(|i| i >= p.state.empty_tabs.len()) {
            return;
        }
        let side = p.state.second_active;
        self.switch_group(None, w, cx);
        if self
            .split
            .as_ref()
            .is_some_and(|p| p.state.second_active != side)
        {
            self.show_empty(index, w, cx);
        }
    }

    pub(crate) fn open_start_recent(
        &mut self,
        path: &str,
        target: picker::QuickTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.recent_documents.iter().any(|entry| entry == path) || !self.v.contains_note(path) {
            self.status = "Список недавних заметок изменился".into();
            cx.notify();
            return;
        }
        let result = match target {
            picker::QuickTarget::Current => return self.action(Cmd::Open(path.to_owned()), w, cx),
            picker::QuickTarget::Tab => self.new_note_tab(path.to_owned(), w, cx),
            picker::QuickTarget::Right => self.note_to_right(path, w, cx),
            picker::QuickTarget::Down => self.note_in_split(path, true, w, cx),
            picker::QuickTarget::Window => self.quick_note_window(path, w, cx),
        };
        if let Err(message) = result {
            self.status = message;
        }
        cx.notify();
    }

    fn empty_action(
        &mut self,
        target: PaneTarget,
        cmd: Cmd,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if target != PaneTarget::Active
            && (!target.focus(self, w, cx) || self.empty_index().is_none())
        {
            return;
        }
        self.action(cmd, w, cx);
    }

    pub(super) fn blank_order(&self, other: bool) -> (&[bool], &vault::EmptySlots) {
        if other {
            let state = &self.split.as_ref().unwrap().state;
            (&state.empty_tabs, &state.empty_slots)
        } else {
            (&self.empty_tabs, &self.empty_slots)
        }
    }

    pub(super) fn reorder_window_blank(
        &mut self,
        drag: &EmptyDrag,
        spine: Option<usize>,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        let notes = self.window_tabs(h).len();
        let Some(row) = self.window_rows.get_mut(&h.window_id()) else {
            return;
        };
        let Some(tabs) = self.window_blanks.get_mut(&h.window_id()) else {
            return;
        };
        if drag.source.entity_id() != cx.entity_id()
            || !Arc::ptr_eq(&drag.epoch, &self.window_epoch)
            || drag
                .input
                .as_ref()
                .and_then(WeakEntity::upgrade)
                .is_none_or(|q| q.read(cx).is_composing())
            || drag.identity != SlotIdentity::at(row, drag.index)
            || drag.len != tabs.len()
            || drag.index >= tabs.len()
            || drag.selected != tabs.iter().position(|&b| b)
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return;
        }
        let Some(pos) = row.drop_boundary(w.mouse_position(), notes + tabs.len()).or(spine) else {
            return;
        };
        self.position_window_blank(h, drag.index, pos, cx);
    }

    pub(super) fn position_window_blank(
        &mut self,
        h: AnyWindowHandle,
        index: usize,
        mut pos: usize,
        cx: &mut Context<Self>,
    ) {
        let notes = self.window_tabs(h).len();
        let Some(tabs) = self.window_blanks.get_mut(&h.window_id()) else {
            return;
        };
        if index >= tabs.len() || pos > notes + tabs.len() {
            return;
        }
        let row = self.window_rows.entry(h.window_id()).or_default();
        let old = row.slots.visual(notes + index, notes, 0);
        if pos > old {
            pos -= 1;
        }
        tabs.remove(index);
        let quick = row.quick_tabs.remove(&index);
        let link = row.remove_link(index);
        row.slots.remove(index);
        let i = row.slots.insert_visual(pos, notes, 0, tabs.len());
        row.insert_link(i, link);
        if let Some(q) = quick {
            row.quick_tabs.insert(i, q);
        }
        tabs.fill(false);
        tabs.insert(i, true);
        cx.notify();
    }

    pub(super) fn transfer_empty(
        &mut self,
        drag: &EmptyDrag,
        source: AnyWindowHandle,
        target: AnyWindowHandle,
        screen: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let main = w.window_handle().window_id();
        let from_main = source.window_id() == main;
        let to_main = target.window_id() == main;
        if drag.source.entity_id() != cx.entity_id()
            || !Arc::ptr_eq(&drag.epoch, &self.window_epoch)
            || source.window_id() == target.window_id()
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
            || drag.index >= drag.len
        {
            return;
        }
        let current = if from_main {
            if drag.input.is_some()
                || drag.side != self.split.as_ref().map(|p| p.state.second_active)
                || (drag.other && self.split.is_none())
            {
                return;
            }
            self.blank_order(drag.other).0
        } else {
            if !self.has_window(source)
                || drag
                    .input
                    .as_ref()
                    .and_then(WeakEntity::upgrade)
                    .is_none_or(|q| q.read(cx).is_composing())
            {
                return;
            }
            let Some(tabs) = self.window_blanks.get(&source.window_id()) else {
                return;
            };
            tabs.as_slice()
        };
        if current.len() != drag.len || current.iter().position(|&b| b) != drag.selected {
            return;
        }
        let identity = if from_main {
            SlotIdentity::at(&self.main_links[drag.other as usize], drag.index)
        } else {
            SlotIdentity::detached(self, source, drag.index)
        };
        if drag.identity != identity {
            return;
        }
        let (link, quick);
        let local = if to_main {
            screen - w.bounds().origin
        } else {
            let Some(origin) = self.prepare_window_blank(target, cx) else {
                return;
            };
            screen - origin
        };
        let main_pos = if to_main {
            let Some(pos) = self.prepare_blank_drop(local, w, cx) else {
                return;
            };
            if !self.has_window(source)
                || drag.identity != SlotIdentity::detached(self, source, drag.index)
                || self
                    .window_blanks
                    .get(&source.window_id())
                    .is_none_or(|tabs| {
                        tabs.len() != drag.len || tabs.iter().position(|&b| b) != drag.selected
                    })
            {
                return;
            }
            Some(pos)
        } else {
            None
        };
        if from_main {
            let row = &mut self.main_links[drag.other as usize];
            if drag.identity != SlotIdentity::at(row, drag.index) {
                return;
            }
            quick = row.quick_tabs.remove(&drag.index);
            link = row.remove_link(drag.index);
            if let Some(l) = &link {
                l.park(&self.v, &self.tabs, &self.linked_sources, cx);
            }
            if drag.other {
                self.forget_secondary_blank(drag.index);
                let p = &mut self.split.as_mut().unwrap().state;
                if p.empty_tabs.remove(drag.index) && !p.empty_tabs.is_empty() {
                    let next = drag.index.min(p.empty_tabs.len() - 1);
                    p.empty_tabs[next] = true;
                }
                p.empty_slots.remove(drag.index);
                self.settle_groups(w, cx);
            } else if drag.selected == Some(drag.index) {
                self.take_blank(drag.index, w, cx);
            } else {
                self.forget_blank_rank(drag.index);
                self.empty_tabs.remove(drag.index);
                self.empty_slots.remove(drag.index);
            }
        } else {
            (link, quick) = self.take_window_slot(source, drag.index, cx);
        }
        if let Some(pos) = main_pos {
            self.insert_main_blank(pos, link, quick, w, cx);
            w.activate_window();
        } else {
            self.receive_window_blank(target, local, link, quick);
        }
        cx.notify();
    }

    pub(super) fn take_window_slot(
        &mut self,
        source: AnyWindowHandle,
        index: usize,
        cx: &mut Context<Self>,
    ) -> (
        Option<std::rc::Rc<popout::linked::Linked>>,
        Option<tabs::QuickTab>,
    ) {
        let mut quick = None;
        let mut link = None;
        if let Some(row) = self.window_rows.get_mut(&source.window_id()) {
            quick = row.quick_tabs.remove(&index);
            link = row.remove_link(index);
            if let Some(l) = &link {
                l.park(&self.v, &self.tabs, &self.linked_sources, cx);
            }
            row.slots.remove(index);
        }
        let tabs = self.window_blanks.get_mut(&source.window_id()).unwrap();
        let active = tabs.remove(index);
        if tabs.is_empty() {
            self.window_blanks.remove(&source.window_id());
        } else if active {
            let next = index.min(tabs.len() - 1);
            tabs[next] = true;
        }
        (link, quick)
    }

    pub(crate) fn receive_window_blank(
        &mut self,
        target: AnyWindowHandle,
        local: Point<Pixels>,
        link: Option<std::rc::Rc<popout::linked::Linked>>,
        quick: Option<tabs::QuickTab>,
    ) {
        let notes = self.window_tabs(target).len();
        let count = notes
            + self
                .window_blanks
                .get(&target.window_id())
                .map_or(0, Vec::len);
        let pos = self
            .window_rows
            .get(&target.window_id())
            .and_then(|row| row.drop_boundary(local, count))
            .unwrap_or(count);
        self.insert_window_slot(target, pos, link, quick);
    }
    pub(super) fn insert_window_slot(
        &mut self,
        target: AnyWindowHandle,
        pos: usize,
        link: Option<std::rc::Rc<popout::linked::Linked>>,
        quick: Option<tabs::QuickTab>,
    ) {
        let notes = self.window_tabs(target).len();
        let tabs = self.window_blanks.entry(target.window_id()).or_default();
        let row = self.window_rows.entry(target.window_id()).or_default();
        let i = row.slots.insert_visual(pos, notes, 0, tabs.len());
        row.insert_link(i, link);
        if let Some(q) = quick {
            row.quick_tabs.insert(i, q);
        }
        tabs.fill(false);
        tabs.insert(i, true);
    }

    pub(super) fn forget_secondary_blank(&mut self, i: usize) {
        let Some(p) = self.split.as_mut() else { return };
        let notes = p.state.other.len();
        let rank = p.state.empty_slots.visual(notes + i, notes, 0);
        for (_, position) in &mut p.state.file_slots {
            *position -= usize::from(*position > rank);
        }
    }

    // Work in the strip's visible order, including attachments. Only convert
    // to the document rank after removing the old position of a local drag.
    pub(super) fn blank_boundary(
        &mut self,
        other: bool,
        notes: usize,
        pos: usize,
        from: Option<usize>,
    ) -> usize {
        let row = self.pane_row(notes, other);
        let mut order = (*row.order).clone();
        let mut at = pos.min(order.len());
        if let Some(i) = from.and_then(|k| order.iter().position(|&id| id == row.blank_start() + k))
        {
            order.remove(i);
            at -= usize::from(i < at);
        }
        let rank = order[..at].iter().filter(|&&id| row.document(id)).count();
        order.insert(at, usize::MAX);
        let files = row.slots(&order);
        if other {
            self.split.as_mut().unwrap().state.file_slots = files;
        } else {
            self.file_slots = files;
        }
        rank
    }

    pub(super) fn insert_main_blank(
        &mut self,
        pos: usize,
        link: Option<std::rc::Rc<popout::linked::Linked>>,
        quick: Option<tabs::QuickTab>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let notes = self.group_tabs().len();
        let rank = self.blank_boundary(false, notes, pos, None);
        let i = self
            .empty_slots
            .insert_visual(rank, notes, 0, self.empty_tabs.len());
        self.empty_tabs.insert(i, false);
        self.main_links[0].insert_link(i, link);
        if let Some(q) = &quick {
            self.main_links[0].quick_tabs.insert(i, q.clone());
        }
        self.show_empty(Some(i), w, cx);
        if self.empty_index() == Some(i) {
            self.resume_quick_tab(quick, w, cx);
        }
    }

    pub(super) fn drop_empty(
        &mut self,
        drag: &EmptyDrag,
        other: bool,
        before: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_file_edit(cx) {
            return;
        }
        if drag.input.is_some()
            || !Arc::ptr_eq(&drag.epoch, &self.window_epoch)
            || self.review.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
            || drag.source.entity_id() != cx.entity_id()
            || drag.side != self.split.as_ref().map(|p| p.state.second_active)
            || (self.split.is_none() && (drag.other || other))
            || self.move_progress.is_some()
            || drag.selected != self.blank_order(drag.other).0.iter().position(|&b| b)
            || drag.len != self.blank_order(drag.other).0.len()
            || drag.index >= drag.len
        {
            return;
        }
        let row = &mut self.main_links[drag.other as usize];
        if drag.identity != SlotIdentity::at(row, drag.index) {
            return;
        }
        let notes = self.strip_tabs(other).len();
        let row = self.pane_row(notes, other);
        let boundary = before
            .filter(|_| !self.is_stack(other))
            .and_then(|note| row.order.iter().position(|&id| id == note))
            .or_else(|| {
                self.pane_drop(w.mouse_position(), other)
                    .map(|site| site.pos)
            })
            .unwrap_or(row.order.len());
        self.move_blank_to_boundary(drag.index, drag.other, other, boundary, w, cx);
    }

    pub(super) fn move_blank_to_boundary(
        &mut self,
        index: usize,
        from_other: bool,
        other: bool,
        boundary: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.move_graph_document((from_other, other), grid::Pick::Blank(index), boundary, w, cx).is_some() {
            return;
        }
        let notes = self.strip_tabs(other).len();
        let row = &mut self.main_links[from_other as usize];
        let quick = row.quick_tabs.remove(&index);
        let link = row.remove_link(index);
        let rank = self.blank_boundary(
            other,
            notes,
            boundary,
            (other == from_other).then_some(index),
        );
        if from_other != other {
            if from_other {
                self.forget_secondary_blank(index);
            } else {
                self.forget_blank_rank(index);
            }
        }
        let (source, slots) = if from_other {
            let p = &mut self.split.as_mut().unwrap().state;
            (&mut p.empty_tabs, &mut p.empty_slots)
        } else {
            (&mut self.empty_tabs, &mut self.empty_slots)
        };
        let active = source.remove(index);
        if active && from_other && !other && !source.is_empty() {
            let next = index.min(source.len() - 1);
            source[next] = true;
        }
        slots.remove(index);
        let (target, slots) = if other {
            let p = &mut self.split.as_mut().unwrap().state;
            (&mut p.empty_tabs, &mut p.empty_slots)
        } else {
            (&mut self.empty_tabs, &mut self.empty_slots)
        };
        let i = slots.insert_visual(rank, notes, 0, target.len());
        target.fill(false);
        target.insert(i, true);
        self.main_links[other as usize].insert_link(i, link);
        if let Some(q) = quick {
            self.main_links[other as usize].quick_tabs.insert(i, q);
        }
        if other && let Some(pane) = self.split.as_mut() {
            pane.state.selected_file = None;
            pane.file = None;
        }
        if !other {
            self.show_empty(Some(i), w, cx);
        } else if !from_other && active {
            self.status = self
                .tabs
                .get(self.active)
                .map(|t| t.n.path.clone())
                .unwrap_or_default();
            self.focus_document(w, cx);
        }
        self.settle_groups(w, cx);
        cx.notify();
    }

    pub(super) fn empty_strip(
        &self,
        nav: Stateful<Div>,
        other: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        nav.on_drop(cx.listener(move |s, drag: &EmptyDrag, w, cx| {
            s.drop_empty(drag, other, None, w, cx);
        }))
    }

    pub(super) fn empty_items(
        &self,
        mut nav: Stateful<Div>,
        other: bool,
        range: std::ops::Range<usize>,
        spine: Option<usize>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let lang = self.appearance.language;
        let hover = self.chrome_hover();
        let tabs = self.blank_order(other).0;
        let side = self.split.as_ref().map(|p| p.state.second_active);
        let selected = tabs.iter().position(|&b| b);
        for i in range {
            let active = tabs[i] && if other { self.row_graph(&self.main_links[1]).is_none() && self.peer_web().is_none() } else { self.graph.is_none() && self.web.active.is_none() };
            let link = self.main_links[other as usize].links.get(&i);
            let label = link.map_or_else(
                || lang.text(stack::EMPTY_TITLE, "New tab").to_owned(),
                |l| {
                    format!(
                        "↗ {}",
                        self.labels.captions.title(l.path(self))
                    )
                },
            );
            let tooltip = link.map_or(lang.text(stack::EMPTY_TITLE, "New tab"), |l| l.path(self)).to_owned();
            let owner = cx.weak_entity();
            let slot = SlotIdentity::at(&self.main_links[other as usize], i);
            nav = nav.child(
                div()
                    .id((
                        if spine.is_some() {
                            "empty-spine"
                        } else {
                            "empty-tab"
                        },
                        i,
                    ))
                    .role(Role::Button).aria_label(tooltip.clone())
                    .on_mouse_down(MouseButton::Middle, self.middle_close(
                        &self.main_links[other as usize], grid::Pick::Blank(i), cx,
                    ))
                    .when(i == 0, |d| {
                        #[cfg(all(test, windows))]
                        let d = smoke::toolbar_point(
                            d,
                            if spine.is_some() {
                                if other { 80205 } else { 80204 }
                            } else if other {
                                80202
                            } else {
                                80201
                            },
                        );
                        d
                    })
                    .on_drag(
                        EmptyDrag {
                            source: cx.weak_entity(),
                            side,
                            other,
                            index: i,
                            len: tabs.len(),
                            selected,
                            epoch: self.window_epoch.clone(),
                            input: None,
                            identity: slot.clone(),
                            label: label.clone().into(),
                        },
                        |drag, _, w, cx| {
                            tabs::begin_drag(drag, drag.source.clone(), w.window_handle(), w, cx)
                        },
                    )
                    .flex()
                    .items_center()
                    .flex_none()
                    .cursor_pointer()
                    .when(link.is_some_and(|l| l.pinned.get()), |d| d.child(self.glyph(Icon::PinView, 14.)))
                    .when_some(spine, |d, position| {
                        self.main_spine_hint(d, other).flex_col()
                            .w(px(32.))
                            .h_full()
                            .pt_3()
                            .map(|d| self.labels.palette.spine(d, active))
                            .overflow_hidden()
                            .child(self.group_close_button(
                                div().id(("close-empty-spine", i)), &self.main_links[other as usize],
                                grid::Pick::Blank(i), active, cx,
                            ))
                            .when(link.is_some(), |d| d.child("↗"))
                            .child(self.labels.title(&tooltip, position, active))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(w, cx)
                            })
                    })
                    .when(spine.is_none(), |d| {
                        self.horizontal_tab(d, active)
                            .child(div().flex_1().min_w_0().truncate().child(label))
                    })
                    .when(!active && spine.is_some(), |d| d.hover(move |d| d.bg(hover)))
                    .when(spine.is_none(), |d| {
                        d.child(self.group_close_button(
                            div().id(("empty-close", i)), &self.main_links[other as usize],
                            grid::Pick::Blank(i), active, cx,
                        ))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if other {
                            s.activate_other_empty(Some(i), w, cx)
                        } else {
                            s.action(Cmd::SelectEmpty(i), w, cx)
                        }
                    }))
                    .context_menu(move |menu,w,cx| Self::blank_tab_menu(menu,&owner,i,&slot,w,cx)),
            );
        }
        nav
    }

    fn start_slot(&self, target: PaneTarget) -> Option<(usize, SlotIdentity)> {
        let (index, row) = match target {
            PaneTarget::Active => (self.empty_index()?, &self.main_links[0]),
            PaneTarget::Secondary | PaneTarget::Branch(_) => {
                let p = target.pane(self)?;
                let row = if target == PaneTarget::Secondary {
                    &self.main_links[1]
                } else {
                    &p.branch_links
                };
                (p.state.empty_tabs.iter().position(|&selected| selected)?, row)
            }
        };
        Some((index, SlotIdentity::at(row, index)))
    }

    pub(super) fn empty_view(&self, target: PaneTarget, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let accent = self.accent();
        let hover = self.selected();
        if let Some(link) = self.pane_link(target) {
            return self.main_link_view(link, target, cx);
        }
        let loaded = self.v.name().is_some();
        let mut list = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(450.))
            .gap_1()
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .mb_3()
                    .child(if loaded {
                        lang.text("Новая вкладка", "New tab")
                    } else {
                        "CheKakObs"
                    }),
            );
        for (i, (cmd, icon)) in [
            (Cmd::New, Icon::New),
            (Cmd::Quick, Icon::File),
            (Cmd::SearchPane, Icon::Search),
            (Cmd::Folder, Icon::Folder),
        ]
        .into_iter()
        .enumerate()
        {
            if !self.module_available(&cmd) || loaded == matches!(cmd, Cmd::Folder) {
                continue;
            }
            let command = hotkeys::Command::lookup(if matches!(cmd, Cmd::SearchPane) {
                &Cmd::Search
            } else {
                &cmd
            })
            .unwrap();
            let keys = crate::hotkeys::display_keys(&command.keys(&self.workspace));
            list = list.child(
                div()
                    .id(("empty-command", i))
                    .flex()
                    .items_center()
                    .px_2()
                    .h(px(36.))
                    .gap_3()
                    .cursor_pointer()
                    .rounded_md()
                    .hover(move |d| d.bg(hover))
                    .child(self.glyph(icon, 17.))
                    .child(div().flex_1().min_w_0().truncate().child(command.title_in(lang)))
                    .child(div().text_xs().text_color(accent).child(keys))
                    .on_click(
                        cx.listener(move |s, _, w, cx| s.empty_action(target, cmd.clone(), w, cx)),
                    ),
            );
        }
        let recent = self
            .recent_documents
            .iter()
            .filter(|p| self.v.contains_note(p))
            .take(5);
        for (i, path) in recent.enumerate() {
            if i == 0 {
                list = list.child(
                    div()
                        .text_sm()
                        .text_color(accent)
                        .mt_4()
                        .mb_1()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(lang.text("Недавние заметки", "Recent notes"))
                        .child(
                            div()
                                .id("start-clear-recent")
                                .text_xs()
                                .cursor_pointer()
                                .rounded_md()
                                .px_2()
                                .py_1()
                                .hover(move |d| d.bg(hover))
                                .child(lang.text("Очистить все недавние", "Clear recent notes"))
                                .on_click(cx.listener(|s, _, _, cx| s.forget_documents(None, cx))),
                        ),
                );
            }
            let path = path.clone();
            let remove = path.clone();
            let menu_path = path.clone();
            let item = div()
                .id(("empty-recent", i))
                .flex()
                .items_center()
                .gap_3()
                .px_2()
                .h(px(32.))
                .cursor_pointer()
                .rounded_md()
                .hover(move |d| d.bg(hover))
                .child(self.glyph(Icon::File, 16.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(path.trim_end_matches(".md").replace('/', "  /  ")),
                )
                .child(
                    div()
                        .id(("start-forget", i))
                        .size(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|d| d.bg(rgba(0x98989a44)))
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(lang.text("Убрать из недавних", "Remove from recent notes")).build(w, cx)
                        })
                        .child(self.glyph(Icon::Close, 13.))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            cx.stop_propagation();
                            if s.recent_documents.contains(&remove) {
                                s.forget_documents(Some(&remove), cx);
                            }
                        })),
                )
                .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                    if target != PaneTarget::Active
                        && (!target.focus(s, w, cx) || s.empty_index().is_none())
                    {
                        return;
                    }
                    let m = e.modifiers();
                    s.open_start_recent(
                        &path,
                        picker::QuickTarget::from_modifiers(m),
                        w,
                        cx,
                    )
                }));
            #[cfg(all(test, windows))]
            let item = if i == 0 && matches!(target, PaneTarget::Branch(_)) {
                smoke::toolbar_point(item, 188200)
            } else {
                item
            };
            let desk = cx.weak_entity();
            let session = Arc::downgrade(&self.vault_session);
            let slot = self.start_slot(target);
            let item = item.context_menu(move |mut menu, _, _| {
                use picker::QuickTarget::*;
                for (title, destination) in [
                    (lang.text("Открыть", "Open"), Current),
                    (lang.text("Открыть в новой вкладке", "Open in new tab"), Tab),
                    (lang.text("Открыть справа", "Open to the right"), Right),
                    (lang.text("Открыть снизу", "Open below"), Down),
                    (lang.text("Открыть в новом окне", "Open in new window"), Window),
                ] {
                    let owner = desk.clone();
                    let session = session.clone();
                    let slot = slot.clone();
                    let path = menu_path.clone();
                    menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |s, cx| {
                            if !session.ptr_eq(&Arc::downgrade(&s.vault_session))
                                || s.start_slot(target) != slot
                                || (slot.is_none() && (target != PaneTarget::Active || !s.tabs.is_empty() || s.special_view() || s.graph.is_some()))
                                || s.jump_busy(cx) || s.mcp_dialog_open()
                                || !s.recent_documents.contains(&path) || !s.v.contains_note(&path)
                            {
                                return;
                            }
                            if target != PaneTarget::Active && (!target.focus(s,w,cx) || s.empty_index().is_none()) {
                                return;
                            }
                            s.open_start_recent(&path, destination, w, cx);
                        });
                    }));
                }
                menu
            });
            list = list.child(item);
        }
        div().flex_1().min_w_0().min_h_0().child(
            div()
                .id(if target != PaneTarget::Active {
                    "other-new-tab-actions"
                } else {
                    "new-tab-actions"
                })
                .size_full()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .items_center()
                .px_4()
                .pt(px(48.))
                .pb_6()
                .child(list.flex_none()),
        )
    }
}
