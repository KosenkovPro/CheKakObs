use super::*;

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
}

impl EmptyDrag {
    pub(super) fn grid_origin(&self, s: &Desk) -> Option<(bool, usize)> {
        let side = s.split.as_ref().map(|p| p.state.second_active);
        if self.other && side.is_none() {
            return None;
        }
        let blanks = s.blank_order(self.other).0;
        (self.input.is_none()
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
    ) -> Self {
        Self {
            source,
            epoch,
            input: Some(input.downgrade()),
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
            .child("Новая вкладка")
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
        self.status = "Новая вкладка".into();
        self.view_focus.focus(w, cx);
        cx.notify();
    }

    pub(super) fn close_empty(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.empty_index() != Some(i) {
            return;
        }
        self.forget_blank_rank(i);
        self.empty_tabs.remove(i);
        self.empty_slots.remove(i);
        self.remember_closed(reopen::Closed::Empty);
        if !self.empty_tabs.is_empty() {
            self.show_empty(Some(i.min(self.empty_tabs.len() - 1)), w, cx);
        } else if self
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
        row.slots.remove(drag.index);
        let i = row.slots.insert_visual(pos, notes, 0, tabs.len());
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
        let local = if to_main {
            screen - w.bounds().origin
        } else {
            if !self.has_window(target) {
                return;
            }
            let Ok(origin) = target.update(cx, |_, other, _| {
                other.activate_window();
                other.bounds().origin
            }) else {
                return;
            };
            screen - origin
        };
        if from_main {
            if drag.other {
                let p = &mut self.split.as_mut().unwrap().state;
                p.empty_tabs.remove(drag.index);
                p.empty_slots.remove(drag.index);
                self.settle_groups(w, cx);
            } else if drag.selected == Some(drag.index) {
                self.take_blank(drag.index, w, cx);
            } else {
                self.empty_tabs.remove(drag.index);
                self.empty_slots.remove(drag.index);
            }
        } else {
            if let Some(row) = self.window_rows.get_mut(&source.window_id()) {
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
        if to_main {
            self.insert_main_blank(local, w, cx);
            w.activate_window();
        } else {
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
            tabs.fill(false);
            tabs.insert(i, true);
        }
        cx.notify();
    }

    fn insert_main_blank(&mut self, local: Point<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(tabs::DropSite {
            other,
            pos,
            notes,
            count,
            extra,
        }) = self.main_drop(local)
        {
            if other {
                let p = &mut self.split.as_mut().unwrap().state;
                let i = p.empty_slots.insert_visual(pos, notes, extra, count);
                p.empty_tabs.fill(false);
                p.empty_tabs.insert(i, true);
                self.activate_other_empty(Some(i), w, cx);
            } else {
                let (pos, extra) = if self.mixed_files() {
                    (self.position_document(notes, pos, None), 0)
                } else {
                    (pos, extra)
                };
                let i = self.empty_slots.insert_visual(pos, notes, extra, count);
                self.empty_tabs.insert(i, false);
                self.show_empty(Some(i), w, cx);
            }
            return;
        }
        self.show_empty(None, w, cx);
    }

    pub(super) fn drop_empty(
        &mut self,
        drag: &EmptyDrag,
        other: bool,
        before: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if drag.input.is_some()
            || !Arc::ptr_eq(&drag.epoch, &self.window_epoch)
            || self.review.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
            || drag.source.entity_id() != cx.entity_id()
            || drag.side != self.split.as_ref().map(|p| p.state.second_active)
            || (self.split.is_none() && (drag.other || other))
            || drag.len != self.blank_order(drag.other).0.len()
            || drag.index >= drag.len
        {
            return;
        }
        if !other
            && !drag.other
            && (self.mixed_files() || self.is_stack(false))
            && let Some(site) = self.local_drop(w.mouse_position())
        {
            let notes = site.notes;
            let old = self.empty_slots.visual(notes + drag.index, notes, 0);
            let row = self.file_row(notes);
            let logical = row.blank_start() + drag.index;
            let boundary = before
                .filter(|_| !self.is_stack(false))
                .and_then(|note| row.order.iter().position(|&id| id == note))
                .unwrap_or(site.pos);
            let rank = self.position_document(notes, boundary, Some(logical));
            self.empty_slots.remove(drag.index);
            self.empty_tabs.remove(drag.index);
            let i = self.empty_slots.insert_visual(
                rank - usize::from(old < rank),
                notes,
                0,
                self.empty_tabs.len(),
            );
            self.empty_tabs.insert(i, false);
            self.show_empty(Some(i), w, cx);
            return;
        }
        let (source, slots) = if drag.other {
            let p = &mut self.split.as_mut().unwrap().state;
            (&mut p.empty_tabs, &mut p.empty_slots)
        } else {
            (&mut self.empty_tabs, &mut self.empty_slots)
        };
        let active = source.remove(drag.index);
        slots.remove(drag.index);
        let (target, slots) = if other {
            let p = &mut self.split.as_mut().unwrap().state;
            (&mut p.empty_tabs, &mut p.empty_slots)
        } else {
            (&mut self.empty_tabs, &mut self.empty_slots)
        };
        let i = before.map_or(target.len(), |n| slots.insert(n));
        target.fill(false);
        target.insert(i, true);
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
                            .child(self.labels.title(stack::EMPTY_TITLE, position))
                            .tooltip(|w, cx| {
                                gpui_component::tooltip::Tooltip::new(stack::EMPTY_TITLE)
                                    .build(w, cx)
                            })
                    })
                    .when(spine.is_none(), |d| {
                        d.mt_1()
                            .h(px(36.))
                            .max_w_full()
                            .px_2()
                            .gap_2()
                            .rounded_t_md()
                            .child(div().min_w_0().truncate().child(stack::EMPTY_TITLE))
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
