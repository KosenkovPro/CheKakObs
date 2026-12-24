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
        let Some(mut pos) = tabs::boundary(&row.scroll, w.mouse_position(), notes + tabs.len())
        else {
            return;
        };
        let old = row.slots.visual(notes + drag.index, notes, 0);
        if pos > old {
            pos -= 1;
        }
        tabs.remove(drag.index);
        let quick = row.quick_tabs.remove(&drag.index);
        let link = row.remove_link(drag.index);
        row.slots.remove(drag.index);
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
        let mut link = None;
        let mut quick = None;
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
            if let Some(row) = self.window_rows.get_mut(&source.window_id()) {
                quick = row.quick_tabs.remove(&drag.index);
                link = row.remove_link(drag.index);
                if let Some(l) = &link {
                    l.park(&self.v, &self.tabs, &self.linked_sources, cx);
                }
                row.slots.remove(drag.index);
            }
            let tabs = self.window_blanks.get_mut(&source.window_id()).unwrap();
            let active = tabs.remove(drag.index);
            if tabs.is_empty() {
                self.window_blanks.remove(&source.window_id());
            } else if active {
                let next = drag.index.min(tabs.len() - 1);
                tabs[next] = true;
            }
        }
        if let Some(pos) = main_pos {
            self.insert_main_blank(pos, link, quick, w, cx);
            w.activate_window();
        } else {
            self.receive_window_blank(target, local, link, quick);
        }
        cx.notify();
    }

    pub(crate) fn receive_window_blank(
        &mut self,
        target: AnyWindowHandle,
        local: Point<Pixels>,
        link: Option<std::rc::Rc<popout::linked::Linked>>,
        quick: Option<tabs::QuickTab>,
    ) {
        let notes = self.window_tabs(target).len();
        let tabs = self.window_blanks.entry(target.window_id()).or_default();
        let i = self
            .window_rows
            .get_mut(&target.window_id())
            .and_then(|row| {
                let pos = tabs::boundary(&row.scroll, local, notes + tabs.len())?;
                Some(row.slots.insert_visual(pos, notes, 0, tabs.len()))
            })
            .unwrap_or(tabs.len());
        let row = self.window_rows.entry(target.window_id()).or_default();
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

    fn insert_main_blank(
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
        let quick = row.quick_tabs.remove(&drag.index);
        let link = row.remove_link(drag.index);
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
        let rank = self.blank_boundary(
            other,
            notes,
            boundary,
            (other == drag.other).then_some(drag.index),
        );
        if drag.other != other {
            if drag.other {
                self.forget_secondary_blank(drag.index);
            } else {
                self.forget_blank_rank(drag.index);
            }
        }
        let (source, slots) = if drag.other {
            let p = &mut self.split.as_mut().unwrap().state;
            (&mut p.empty_tabs, &mut p.empty_slots)
        } else {
            (&mut self.empty_tabs, &mut self.empty_slots)
        };
        let active = source.remove(drag.index);
        if active && drag.other && !other && !source.is_empty() {
            let next = drag.index.min(source.len() - 1);
            source[next] = true;
        }
        slots.remove(drag.index);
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
        } else if !drag.other && active {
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
        let hover = self.selected();
        let tabs = self.blank_order(other).0;
        let side = self.split.as_ref().map(|p| p.state.second_active);
        let selected = tabs.iter().position(|&b| b);
        for i in range {
            let active = tabs[i];
            let link = self.main_links[other as usize].links.get(&i);
            let label = link.map_or_else(
                || stack::EMPTY_TITLE.to_owned(),
                |l| {
                    format!(
                        "{}↗ {}",
                        if l.pinned.get() { "◆ " } else { "" },
                        l.path(self)
                            .rsplit('/')
                            .next()
                            .unwrap_or_default()
                            .trim_end_matches(".md")
                    )
                },
            );
            let tooltip = link.map_or(stack::EMPTY_TITLE, |l| l.path(self)).to_owned();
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
                            identity: SlotIdentity::at(&self.main_links[other as usize], i),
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
                    .when_some(spine, |d, position| {
                        d.flex_col()
                            .w(px(32.))
                            .h_full()
                            .pt_3()
                            .bg(if active { hover } else { self.panel() })
                            .border_r_1()
                            .border_color(hover)
                            .overflow_hidden()
                            .child(self.labels.title(&label, position))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(w, cx)
                            })
                    })
                    .when(spine.is_none(), |d| {
                        d.mt_1()
                            .h(px(36.))
                            .max_w_full()
                            .px_2()
                            .gap_2()
                            .rounded_t_md()
                            .child(div().min_w_0().truncate().child(label))
                    })
                    .when(active && spine.is_none(), |d| {
                        d.bg(rgb(if self.appearance.light {
                            0xffffff
                        } else {
                            0x1e1e20
                        }))
                    })
                    .when(!active, |d| d.hover(move |d| d.bg(hover)))
                    .when(active && spine.is_none(), |d| {
                        d.child(
                            div()
                                .id(("empty-close", i))
                                .flex_none()
                                .size(px(20.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_sm()
                                .hover(move |d| d.bg(hover))
                                .child(self.glyph(Icon::Close, 14.))
                                .tooltip(|w, cx| {
                                    gpui_component::tooltip::Tooltip::new("Закрыть вкладку")
                                        .build(w, cx)
                                })
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    if other {
                                        s.action(Cmd::CloseOtherTab, w, cx);
                                    } else if s.empty_index() == Some(i) {
                                        s.action(Cmd::Close, w, cx);
                                    }
                                })),
                        )
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if other {
                            s.activate_other_empty(Some(i), w, cx)
                        } else {
                            s.action(Cmd::SelectEmpty(i), w, cx)
                        }
                    })),
            );
        }
        nav
    }

    pub(super) fn empty_view(&self, target: PaneTarget, cx: &Context<Self>) -> Div {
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
                        "Новая вкладка"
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
            let keys = command.keys(&self.workspace).join(" · ");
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
                    .child(div().flex_1().min_w_0().truncate().child(command.title))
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
                        .child("Недавние заметки"),
                );
            }
            let path = path.clone();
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
                .on_click(cx.listener(move |s, _, w, cx| {
                    s.empty_action(target, Cmd::Open(path.clone()), w, cx)
                }));
            #[cfg(all(test, windows))]
            let item = if i == 0 && matches!(target, PaneTarget::Branch(_)) {
                smoke::toolbar_point(item, 188200)
            } else {
                item
            };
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
