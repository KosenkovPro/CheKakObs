use super::*;

#[derive(Clone)]
struct GraphDrag {
    id: EntityId,
    source: Arc<()>,
    title: String,
    index: usize,
}

impl Render for GraphDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .child(self.title.clone())
    }
}

pub(super) enum TabAction {
    Pin(bool),
    Close,
    Follow(bool),
    Duplicate,
    Split(bool),
    Window(bool),
    Move(usize, Arc<()>),
}

impl Desk {
    pub(super) fn graph_tab_actions(&self, graph: &Graph) -> Vec<(String, TabAction)> {
        use TabAction::*;
        let lang = self.appearance.language;
        let mut actions = vec![
            (
                if graph.tab_pinned {
                    lang.text("Открепить вкладку", "Unpin tab")
                } else {
                    lang.text("Закрепить вкладку", "Pin tab")
                }
                .to_owned(),
                Pin(!graph.tab_pinned),
            ),
            (
                lang.text("Закрыть вкладку графа", "Close graph tab")
                    .to_owned(),
                Close,
            ),
        ];
        if graph.options.local.is_some() {
            let title = if graph.follow_note {
                lang.text("Зафиксировать центр графа", "Lock graph center")
            } else {
                lang.text("Следовать за заметкой", "Follow active note")
            };
            actions.push((title.to_owned(), Follow(!graph.follow_note)));
        }
        actions.extend([
            (
                lang.text("Дублировать вкладку графа", "Duplicate graph tab")
                    .to_owned(),
                Duplicate,
            ),
            (
                lang.text("Разделить вправо", "Split right").to_owned(),
                Split(false),
            ),
            (
                lang.text("Разделить вниз", "Split down").to_owned(),
                Split(true),
            ),
            (
                lang.text("Переместить в новое окно", "Move to new window")
                    .to_owned(),
                Window(false),
            ),
            (
                lang.text(
                    "Открыть копию графа в новом окне",
                    "Open a copy of graph in new window",
                )
                .to_owned(),
                Window(true),
            ),
        ]);
        actions.extend(
            self.other_group_menu(&self.graph_owner(graph))
                .into_iter()
                .map(|(label, number, dest)| (label, Move(number, dest))),
        );
        actions
    }

    // Match desktop_groups visual order. A pane can change its slot when
    // focused, but the identity carried by its WindowRow moves with it.
    pub(crate) fn graph_groups(&self) -> Vec<Arc<()>> {
        let Some(pane) = &self.split else {
            return vec![self.main_links[0].group.clone()];
        };
        let active = usize::from(pane.state.second_active);
        self.grid
            .group_order()
            .into_iter()
            .map(|id| {
                if id < 2 {
                    self.main_links[usize::from(id != active)].group.clone()
                } else {
                    self.grid.branches[id - 2].1.branch_links.group.clone()
                }
            })
            .collect()
    }

    pub(crate) fn graph_owner(&self, g: &Graph) -> Arc<()> {
        if !self.graph_active(g.query.entity_id())
            && let Some(group) = g.group.upgrade()
            && self.graph_groups().iter().any(|id| Arc::ptr_eq(id, &group))
        {
            return group;
        }
        self.main_links[0].group.clone()
    }

    /// Match graph_strip, which appends only graphs owned by this row.
    pub(crate) fn graph_header_index(&self, g: &Graph) -> Option<usize> {
        let group = self.graph_owner(g);
        self.graph_tabs()
            .filter(|item| Arc::ptr_eq(&self.graph_owner(item), &group))
            .position(|item| item.query.entity_id() == g.query.entity_id())
    }

    pub(crate) fn selected_graph_header(
        &self,
        row: &tabs::WindowRow,
        start: usize,
    ) -> Option<(Option<EntityId>, usize)> {
        let g = if Arc::ptr_eq(&row.group, &self.main_links[0].group) {
            self.graph.as_ref()?
        } else {
            self.row_graph(row)?
        };
        Some((
            Some(g.query.entity_id()),
            start + self.graph_header_index(g)?,
        ))
    }

    pub(crate) fn graph_position(&self, g: &Graph) -> usize {
        let group = self.graph_owner(g);
        self.graph_groups()
            .iter()
            .position(|id| Arc::ptr_eq(id, &group))
            .unwrap_or(0)
            + 1
    }

    pub(crate) fn reorder_graph(
        &mut self,
        id: EntityId,
        anchor: EntityId,
        after: Option<bool>,
    ) -> bool {
        let Some(g) = self.graph_by_id(id) else {
            return false;
        };
        let Some(target) = self.graph_by_id(anchor) else {
            return false;
        };
        if id == anchor || !Arc::ptr_eq(&self.graph_owner(g), &self.graph_owner(target)) {
            return false;
        }
        let from = self
            .graph_tabs()
            .position(|g| g.query.entity_id() == id)
            .unwrap();
        let at = self
            .graph_tabs()
            .position(|g| g.query.entity_id() == anchor)
            .unwrap();
        let to = at - usize::from(from < at) + usize::from(after.unwrap_or(from < at));
        // Reorder only the parked vector. The primary graph stays live throughout.
        if from == self.graph_slot {
            self.graph_slot = to;
        } else {
            let item = self
                .extra_graphs
                .remove(from - usize::from(from > self.graph_slot));
            self.graph_slot -= usize::from(from < self.graph_slot);
            self.extra_graphs
                .insert(to - usize::from(to > self.graph_slot), item);
            self.graph_slot += usize::from(to <= self.graph_slot);
        }
        true
    }

    pub(crate) fn split_graph_tab(
        &mut self,
        id: EntityId,
        down: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.graph_host.is_some() || self.jump_busy(cx) || self.mcp_dialog_open() {
            return false;
        }
        let Some(g) = self.graph_by_id(id) else {
            return false;
        };
        if g.busy(cx) {
            return false;
        }
        if !self.graph_active(id) && !self.place_graph(id, &self.graph_owner(g), w, cx) {
            return false;
        }
        let Some(g) = self.graph.as_ref().filter(|g| g.query.entity_id() == id) else {
            return false;
        };
        let state = g.state(false, cx);
        let owner = if self.split.is_some() {
            let count = self.grid.branches.len();
            self.add_branch(down, w, cx);
            let Some((_, pane)) = self.grid.branches.get(count) else {
                return false;
            };
            pane.branch_links.group.clone()
        } else {
            self.split_distinct(down, w, cx);
            if self.split.is_none() {
                return false;
            }
            self.main_links[1].group.clone()
        };
        let mut copy = self.make_graph(state, w, cx);
        copy.group = Arc::downgrade(&owner);
        let copy_id = copy.query.entity_id();
        self.extra_graphs.push(copy);
        self.restore_peer_graph(&owner, copy_id, cx);
        cx.notify();
        true
    }

    pub(crate) fn place_graph(
        &mut self,
        id: EntityId,
        to: &Arc<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.jump_busy(cx) || self.mcp_dialog_open() || !self.workspace.graph {
            return false;
        }
        let Some(g) = self.graph_by_id(id) else {
            return false;
        };
        if self.graph.as_ref().is_some_and(|active| active.busy(cx))
            || g.drag.is_some()
            || g.color_edit.is_some()
            || g.query.read(cx).is_composing()
            || g.inputs.iter().any(|row| row.input.read(cx).is_composing())
        {
            return false;
        }
        let target = if Arc::ptr_eq(&self.main_links[0].group, to) {
            PaneTarget::Active
        } else if self.split.is_some() && Arc::ptr_eq(&self.main_links[1].group, to) {
            PaneTarget::Secondary
        } else if let Some((_, pane)) = self
            .grid
            .branches
            .iter()
            .find(|(_, p)| Arc::ptr_eq(&p.branch_links.group, to))
        {
            PaneTarget::Branch(pane.mirror.entity_id())
        } else {
            return false;
        };
        if !self.guard_file_edit(cx) || !self.sync(w, cx) {
            return false;
        }
        // switch_group parks the graph only once a switch can be committed.
        if target != PaneTarget::Active
            && (!target.focus(self, w, cx) || !Arc::ptr_eq(&self.main_links[0].group, to))
        {
            cx.notify();
            return false;
        }
        if self.graph_active(id) && target != PaneTarget::Active {
            return true;
        }
        self.select_graph(id, false, w, cx)
    }

    pub(crate) fn select_graph(
        &mut self,
        id: EntityId,
        visible: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.guard_file_edit(cx) {
            return false;
        }
        let Some(index) = self.graph_tabs().position(|g| g.query.entity_id() == id) else {
            return false;
        };
        self.park_primary();
        self.graph_slot = index;
        self.graph_tab = Some(self.extra_graphs.remove(index));
        self.leave_base();
        self.leave_board();
        self.focus_saved_graph(visible, w, cx);
        cx.notify();
        true
    }

    pub(crate) fn group_drop_target(
        &self,
        nav: Stateful<Div>,
        group: &Arc<()>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let target = group.clone();
        let over = group.clone();
        let accent = self.accent();
        self.page_drop_target(nav, group, cx)
            .drag_over::<GraphDrag>(move |d, drag, _, _| {
                if Arc::ptr_eq(&drag.source, &over) {
                    d
                } else {
                    d.border_b_2().border_color(accent)
                }
            })
            .on_drop(cx.listener(move |s, drag: &GraphDrag, w, cx| {
                cx.stop_propagation();
                if !Arc::ptr_eq(&drag.source, &target)
                    && s.graph_by_id(drag.id)
                        .is_some_and(|g| Arc::ptr_eq(&s.graph_owner(g), &drag.source))
                {
                    s.place_graph(drag.id, &target, w, cx);
                }
            }))
    }

    pub(crate) fn graph_strip(
        &self,
        nav: Stateful<Div>,
        stacked: bool,
        group: &Arc<()>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let mut nav = self.group_drop_target(nav, group, cx);
        for (index, g) in self.group_graphs(group) {
            if !stacked || self.graph_visible(g.query.entity_id()) {
                nav = nav.child(self.graph_header(index, g, None, cx));
            }
        }
        nav
    }

    pub(crate) fn group_graphs<'a>(
        &'a self,
        group: &'a Arc<()>,
    ) -> impl Iterator<Item = (usize, &'a Graph)> {
        self.graph_tabs()
            .enumerate()
            .filter(move |(_, g)| Arc::ptr_eq(&self.graph_owner(g), group))
    }

    pub(crate) fn graph_caption(&self, g: &Graph) -> String {
        g.options
            .local
            .as_deref()
            .map(|path| {
                let name = path
                    .rsplit('/')
                    .next()
                    .unwrap_or(path)
                    .trim_end_matches(".md");
                format!(
                    "{} · {name}",
                    self.appearance
                        .language
                        .text("Локальный граф", "Local graph")
                )
            })
            .unwrap_or_else(|| self.appearance.language.text("Граф", "Graph").to_owned())
    }

    pub(crate) fn activate_graph_header(
        &mut self,
        graph_id: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .graph_tab
            .as_ref()
            .is_some_and(|g| g.query.entity_id() == graph_id)
        {
            self.action(Cmd::ResumeGraph, w, cx);
        } else if !self.graph_active(graph_id)
            && let Some(g) = self.graph_by_id(graph_id)
        {
            self.place_graph(graph_id, &self.graph_owner(g), w, cx);
        }
    }

    pub(crate) fn graph_header(
        &self,
        index: usize,
        g: &Graph,
        spine: Option<usize>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let active = self.graph_visible(g.query.entity_id());
        let source = self.graph_owner(g);
        let accent = self.accent();
        let title = self.graph_caption(g);
        let desk = cx.weak_entity();
        let graph_id = g.query.entity_id();
        let close = self
            .tab_close_button(div().id(("close-graph-tab", graph_id)), active, false)
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                s.close_graph_tab(graph_id, w, cx);
            }));
        let hover = self.chrome_hover();
        let tab = if let Some(pos) = spine {
            let d = div()
                .id(("graph-spine", graph_id))
                .role(Role::Button)
                .aria_label(title.clone())
                .flex_none()
                .flex()
                .flex_col()
                .items_center()
                .h_full()
                .pt_3()
                .gap_2()
                .overflow_hidden()
                .cursor_pointer();
            self.labels
                .palette
                .spine(d, active, self.graph_active(graph_id))
                .when(!active, |d| d.hover(move |d| d.bg(hover)))
                .when(g.tab_pinned, |d| d.child(self.glyph(Icon::PinView, 14.)))
                .child(self.glyph(Icon::Graph, 15.))
                .child(close)
                .child(
                    self.labels
                        .caption(&title, pos, active, self.graph_active(graph_id)),
                )
        } else {
            self.horizontal_tab(
                div().id(("graph-tab", graph_id)),
                active,
                self.graph_active(graph_id),
            )
            .when(g.tab_pinned, |d| d.child(self.glyph(Icon::PinView, 14.)))
            .child(self.glyph(Icon::Graph, 15.))
            .child(div().flex_1().min_w_0().truncate().child(title.clone()))
            .child(close)
        }
        .tooltip({
            let title = title.clone();
            move |w, cx| gpui_component::tooltip::Tooltip::new(title.clone()).build(w, cx)
        })
        .on_click(cx.listener(move |s, _, w, cx| {
            s.activate_graph_header(graph_id, w, cx);
        }))
        .on_drag(
            GraphDrag {
                id: graph_id,
                index,
                source: source.clone(),
                title,
            },
            |drag, _, _, cx| cx.new(|_| drag.clone()),
        )
        .drag_over::<GraphDrag>(move |d, drag, _, _| {
            if !Arc::ptr_eq(&source, &drag.source) || drag.index == index {
                d
            } else if drag.index < index {
                d.border_r_2().border_color(accent)
            } else {
                d.border_l_2().border_color(accent)
            }
        })
        .on_drop(cx.listener(move |s, drag: &GraphDrag, _, cx| {
            if s.reorder_graph(drag.id, graph_id, None) {
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                s.close_graph_tab(graph_id, w, cx);
            }),
        );
        #[cfg(all(test, windows))]
        let tab = tab.relative().child(
            canvas(
                |_, _, _| (),
                |bounds, _, _, _| {
                    crate::smoke::MARK_GRAPH.with(|p| p.set(Some(bounds.center())));
                },
            )
            .absolute()
            .inset_0(),
        );
        tab.context_menu(move |menu, _, cx| {
            let Some(owner) = desk.upgrade() else {
                return menu;
            };
            let menu = Desk::graph_neighbors(menu, &owner, graph_id, cx);
            let s = owner.read(cx);
            let Some(graph) = s.graph_by_id(graph_id) else {
                return menu;
            };
            if graph.query.entity_id() != graph_id {
                return menu;
            }
            let mut menu = menu;
            for (label, action) in s.graph_tab_actions(graph) {
                let owner = desk.clone();
                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                    let _ = owner.update(cx, |s, cx| {
                        if s.graph_by_id(graph_id).is_none() {
                            return;
                        }
                        match &action {
                            TabAction::Pin(enabled) => {
                                if let Some(g) = s.graph_by_id_mut(graph_id) {
                                    g.tab_pinned = *enabled;
                                    cx.notify();
                                }
                            }
                            TabAction::Follow(enabled) => {
                                if let Some(g) = s.graph_by_id_mut(graph_id)
                                    && g.set_follow_note(*enabled, cx)
                                {
                                    cx.notify();
                                }
                            }
                            TabAction::Close => {
                                s.close_graph_tab(graph_id, w, cx);
                            }
                            TabAction::Duplicate => {
                                s.copy_graph_tab(graph_id, w, cx);
                            }
                            TabAction::Split(down) => {
                                s.split_graph_tab(graph_id, *down, w, cx);
                            }
                            TabAction::Window(copy) => {
                                if let Err(message) = s.spawn_graph_tab(*copy, graph_id, w, cx) {
                                    s.status = message.into();
                                    cx.notify();
                                }
                            }
                            TabAction::Move(_, dest) => {
                                s.place_graph(graph_id, dest, w, cx);
                            }
                        }
                    });
                }));
            }
            let Ok(mark) = vault::GraphBookmark::try_from(graph.state(true, cx)) else {
                return menu;
            };
            bookmarks::menu_item(
                menu,
                &desk,
                Cmd::ToggleMark(vault::Bookmark::Graph(mark)),
                cx,
            )
        })
        .into_any_element()
    }
}
