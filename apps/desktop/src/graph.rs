type ControlBounds = Rc<Cell<Option<(bool, Bounds<Pixels>)>>>;

use super::*;
mod colors;
mod connections;
mod defaults;
mod dots;
mod edge;
pub(crate) mod editor;
mod gesture;
mod group_order;
mod import;
mod issues;
mod labels;
mod menu;
mod viewport;
pub(crate) use group_order::dragging_group;
pub(super) mod mcp;
pub(crate) mod missing;
mod navigation;
mod sliders;
pub(crate) mod style;
mod tab;
pub(crate) mod window;
use std::{
    cell::Cell,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};
use vault::graph::{Group, Index, Kind, Layout, Options, Selection};

struct GroupInput {
    input: Entity<InputState>,
    color: u32,
}
impl GroupInput {
    fn new(group: Group, lang: vault::UiLanguage, w: &mut Window, cx: &mut Context<Desk>) -> Self {
        Self {
            color: group.color,
            input: cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(lang.text("Путь или запрос", "Path or query"))
                    .default_value(group.query)
            }),
        }
    }
    fn value(&self, cx: &App) -> Group {
        Group {
            query: self.input.read(cx).value().to_string(),
            color: self.color,
        }
    }
}
pub(crate) struct GraphWatch {
    snapshot: Arc<vault::graph::Snapshot>,
    timeline: Option<Arc<vault::graph::Timeline>>,
}

impl GraphWatch {
    fn capture(graph: &Graph) -> Option<Self> {
        if graph.loading || graph.error.is_some() {
            return None;
        }
        Some(Self {
            snapshot: graph.snapshot.clone()?,
            timeline: graph.applied.as_ref().map(|a| a.timeline.clone()),
        })
    }

    pub(crate) fn changed(&self, vault: &Vault) -> bool {
        self.snapshot.changed(vault)
            || self
                .timeline
                .as_ref()
                .is_some_and(|t| t.attachments_changed(vault))
    }

    fn current(&self, graph: &Graph) -> bool {
        !graph.loading
            && graph.error.is_none()
            && graph
                .snapshot
                .as_ref()
                .is_some_and(|s| Arc::ptr_eq(s, &self.snapshot))
            && match (&self.timeline, &graph.applied) {
                (Some(t), Some(applied)) => Arc::ptr_eq(t, &applied.timeline),
                (None, None) => true,
                _ => false,
            }
    }
}

struct Applied {
    options: Options,
    rules: String,
    groups: Vec<Group>,
    selection: Arc<Selection>,
    counts: Vec<usize>,
    connections: Arc<connections::Connections>,
    timeline: Arc<vault::graph::Timeline>,
}

#[derive(Clone, Copy)]
pub(super) enum Control {
    Section(usize),
    Tags,
    Assets,
    Existing,
    Orphans,
    Incoming,
    Outgoing,
    NeighborLinks,
    ClearFocus,
    Highlight(vault::GraphHighlight),
    Directions,
    Local,
    FollowNote(bool),
    Depth(i32),
    Fit,
    CenterNode,
    Zoom(f32),
    Value(usize, f32),
    ResetParameters(bool),
    Refresh,
    Animate,
    AddGroup,
    RemoveGroup(usize),
    MoveGroup(usize, usize),
    ClearPins,
}
pub(super) struct Graph {
    panel_open: bool,
    pub(crate) tab_pinned: bool,
    pub(crate) group: std::sync::Weak<()>,
    pub index: Option<Arc<Index>>,
    snapshot: Option<Arc<vault::graph::Snapshot>>,
    rewritten: Arc<std::collections::BTreeSet<String>>,
    dirty: bool,
    pub layout: Arc<Layout>,
    pub options: Options,
    follow_note: bool,
    follow_editor: Option<usize>,
    cancel: Arc<AtomicBool>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    painted: Rc<std::cell::RefCell<dots::Painted>>,
    controls: ControlBounds,
    pub query: Entity<InputState>,
    inputs: Vec<GroupInput>,
    group_scroll: ScrollHandle,
    reveal_filter: Rc<Cell<Option<EntityId>>>,
    last_filter: Option<EntityId>,
    group_motion: drag_scroll::Motion,
    color_edit: Option<colors::ColorEdit>,
    requested: Vec<Group>,
    applied: Option<Arc<Applied>>,
    error: Option<String>,
    filter_issues: Vec<vault::graph::FilterIssue>,
    sections: [bool; 4],
    sliders: sliders::Sliders,
    before_reset: Option<Box<vault::GraphState>>,
    import: Option<Result<Rc<import::Plan>, &'static str>>,
    zoom: f32,
    pan: Point<Pixels>,
    drag: Option<gesture::Drag>,
    pending: Option<(usize, Point<Pixels>)>,
    focused: Option<usize>,
    moved_focus: Option<String>,
    move_pending: bool,
    link_offset: Option<usize>,
    arrows: bool,
    highlight: vault::GraphHighlight,
    radius: f32,
    thickness: f32,
    fade: f32,
    hover: Option<usize>,
    loading: bool,
    frame: usize,
    playback: Arc<()>,
}
impl Drop for Graph {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed)
    }
}
impl Graph {
    fn invalidate_after_move(&mut self, moves: &[(String, String)]) {
        self.import = None;
        // Detach the old layout and index together. Neither indices nor a late
        // result from the old job may be used for a click after relocation.
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
        if let Some(i) = self.focused.take() {
            self.moved_focus = self
                .layout
                .nodes
                .get(i)
                .and_then(|n| self.index.as_ref()?.nodes.get(n.id))
                .map(|n| n.path.clone());
        }
        for (old, new) in moves {
            self.options.relocate(old, new);
            if let Some(saved) = &mut self.before_reset {
                saved.options.relocate(old, new);
            }
            if let Some(next) = self
                .moved_focus
                .as_deref()
                .and_then(|path| vault::relocated(path, old, new))
            {
                self.moved_focus = Some(next);
            }
        }
        self.hover = None;
        self.drag = None;
        self.pending = None;
        self.playback = Arc::default();
        self.frame = usize::MAX;
        self.painted = Rc::default();
        self.index = None;
        self.layout = Arc::default();
        self.applied = None;
        self.error = None;
        self.dirty = true;
        self.loading = true;
        self.move_pending = true;
    }

    fn set_follow_note(&mut self, enabled: bool, cx: &App) -> bool {
        if self.options.local.is_none() || self.busy(cx) {
            return false;
        }
        self.follow_note = enabled;
        self.follow_editor = None;
        true
    }

    fn follow_center(&mut self, path: Option<&str>, cx: &App) -> bool {
        let Some(path) = path else { return false };
        if !self.follow_note
            || self.options.local.as_deref() == Some(path)
            || self.busy(cx)
            || self.pending.is_some()
        {
            return false;
        }
        self.options.local = Some(path.to_owned());
        self.moved_focus = None;
        self.focused = None;
        self.link_offset = None;
        self.hover = None;
        self.pan = Point::default();
        true
    }

    pub(crate) fn tab_key(&self) -> String {
        format!("tab-{:?}", self.query.entity_id())
    }

    fn current_issues(&self, cx: &App) -> &[vault::graph::FilterIssue] {
        if self.filter_issues.is_empty()
            || self.loading
            || self.query.read(cx).value().as_ref() != self.options.query
            || self.inputs.len() != self.requested.len()
            || self
                .inputs
                .iter()
                .zip(&self.requested)
                .any(|(row, old)| row.input.read(cx).value().as_ref() != old.query)
        {
            return &[];
        }
        &self.filter_issues
    }

    pub(super) fn state(&self, active: bool, cx: &App) -> vault::GraphState {
        let mut options = self.options.clone();
        options.query = self.query.read(cx).value().to_string();
        vault::GraphState {
            panel_open: Some(self.panel_open),
            tab_pinned: self.tab_pinned,
            active,
            follow_note: self.follow_note,
            follow_editor: self.follow_editor,
            options,
            sections: self.sections,
            colors: String::new(),
            groups: self.inputs.iter().map(|g| g.value(cx)).collect(),
            zoom: self.zoom,
            pan: [self.pan.x.into(), self.pan.y.into()],
            arrows: self.arrows,
            highlight: self.highlight,
            radius: self.radius,
            thickness: self.thickness,
            fade: self.fade,
        }
    }
    #[cfg(test)]
    pub(super) fn media_point(&self, path: &str) -> Option<Point<Pixels>> {
        if self.loading || self.bounds.get().size.width <= px(0.) {
            return None;
        }
        let index = self.index.as_ref()?;
        let i = self
            .layout
            .nodes
            .iter()
            .position(|n| index.nodes[n.id].path == path)?;
        let point = self.position(self.bounds.get(), i);
        (self.hit(point) == Some(i)).then_some(point)
    }
    fn position(&self, b: Bounds<Pixels>, i: usize) -> Point<Pixels> {
        self.projection().position(&self.layout, b, i)
    }
    fn scale(&self, b: Bounds<Pixels>) -> f32 {
        self.projection().scale(&self.layout, b)
    }
    fn frame_count(&self) -> usize {
        self.applied.as_ref().map_or(0, |p| p.timeline.frames)
    }

    fn playing(&self) -> bool {
        self.frame < self.frame_count()
    }

    fn hit(&self, pos: Point<Pixels>) -> Option<usize> {
        if self.playing() {
            return None;
        }
        self.painted.borrow().hit(self, pos)
    }
}
impl Desk {
    // The primary slot is either active or most recently parked. The remaining
    // tabs keep their own GPUI entities and their order across focus changes.
    pub(crate) fn graph_tabs(&self) -> impl Iterator<Item = &Graph> {
        let (before, after) = self.extra_graphs.split_at(self.graph_slot);
        before
            .iter()
            .chain(&self.graph)
            .chain(&self.graph_tab)
            .chain(after)
    }

    pub(crate) fn graph_by_id(&self, id: EntityId) -> Option<&Graph> {
        self.graph_tabs().find(|g| g.query.entity_id() == id)
    }

    pub(crate) fn graph_by_id_mut(&mut self, id: EntityId) -> Option<&mut Graph> {
        self.graph
            .iter_mut()
            .chain(&mut self.graph_tab)
            .chain(&mut self.extra_graphs)
            .find(|g| g.query.entity_id() == id)
    }

    pub(crate) fn graph_active(&self, id: EntityId) -> bool {
        self.graph
            .as_ref()
            .is_some_and(|g| g.query.entity_id() == id)
    }

    pub(crate) fn row_graph(&self, row: &tabs::WindowRow) -> Option<&Graph> {
        let g = self.graph_by_id(row.graph?)?;
        g.group.ptr_eq(&Arc::downgrade(&row.group)).then_some(g)
    }

    // Keep selection for saved layouts and tab navigation even when the
    // selected graph is temporarily covered by a maximized sibling.
    pub(crate) fn graph_shown(&self, id: EntityId) -> bool {
        self.graph_active(id) || (!self.group_zoomed() && self.graph_visible(id))
    }

    pub(crate) fn graph_visible(&self, id: EntityId) -> bool {
        self.graph_active(id)
            || self.split.is_some()
                && std::iter::once(&self.main_links[1])
                    .chain(self.grid.branches.iter().map(|(_, p)| &p.branch_links))
                    .any(|row| row.graph == Some(id) && self.row_graph(row).is_some())
    }

    pub(crate) fn restore_peer_graph(
        &mut self,
        owner: &Arc<()>,
        id: EntityId,
        cx: &mut Context<Self>,
    ) {
        if self.split.is_none() {
            return;
        }
        let row = std::iter::once(&mut self.main_links[1])
            .chain(
                self.grid
                    .branches
                    .iter_mut()
                    .map(|(_, p)| &mut p.branch_links),
            )
            .find(|row| Arc::ptr_eq(owner, &row.group));
        if let Some(row) = row {
            row.graph = Some(id);
            self.build_graph_for(id, true, cx);
        }
    }

    pub(crate) fn switch_to_graph(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(g) = self.row_graph(&self.main_links[1]) else {
            return false;
        };
        let id = g.query.entity_id();
        let owner = self.main_links[1].group.clone();
        self.switch_group(None, w, cx);
        if Arc::ptr_eq(&owner, &self.main_links[0].group) {
            self.select_graph(id, true, w, cx);
        }
        true
    }

    pub(crate) fn park_group_graph(&mut self) -> Option<EntityId> {
        let mut g = self.graph.take()?;
        let id = g.query.entity_id();
        g.group = Arc::downgrade(&self.main_links[0].group);
        g.controls.set(None);
        g.hover = None;
        g.drag = None;
        g.color_edit = None;
        g.frame = usize::MAX;
        self.graph_tab = Some(g);
        Some(id)
    }

    pub(crate) fn graphs_to_close(&self) -> Vec<EntityId> {
        self.graph_tabs()
            .filter(|g| {
                !self.graph_active(g.query.entity_id())
                    && !g.tab_pinned
                    && Arc::ptr_eq(&self.graph_owner(g), &self.main_links[0].group)
            })
            .map(|g| g.query.entity_id())
            .collect()
    }

    fn park_primary(&mut self) {
        self.leave_graph();
        if let Some(g) = self.graph_tab.take() {
            self.extra_graphs.insert(self.graph_slot, g);
        }
    }

    pub(crate) fn promote_graph(&mut self) {
        if self.graph.is_none() && self.graph_tab.is_none() && !self.extra_graphs.is_empty() {
            self.graph_slot = self.graph_slot.min(self.extra_graphs.len() - 1);
            self.graph_tab = Some(self.extra_graphs.remove(self.graph_slot));
        }
    }

    pub(crate) fn take_graph(&mut self, id: EntityId) -> Option<Graph> {
        let index = self.graph_tabs().position(|g| g.query.entity_id() == id)?;
        if index == self.graph_slot {
            let removed = self.graph.take().or_else(|| self.graph_tab.take());
            self.promote_graph();
            removed
        } else {
            let i = index - usize::from(index > self.graph_slot);
            self.graph_slot -= usize::from(index < self.graph_slot);
            Some(self.extra_graphs.remove(i))
        }
    }

    pub(crate) fn copy_graph_tab(
        &mut self,
        id: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(g) = self.graph_by_id(id) else {
            return false;
        };
        if g.busy(cx) || self.jump_busy(cx) || self.mcp_dialog_open() || self.graph_host.is_some() {
            return false;
        }
        let state = g.state(true, cx);
        if !self.guard_file_edit(cx) || !self.sync(w, cx) {
            return false;
        }
        self.open_graph_tab(state, w, cx);
        true
    }

    pub(super) fn close_graph_tab(
        &mut self,
        id: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.move_progress.is_some() || self.file_host.is_some() {
            return false;
        }
        if self.graph_by_id(id).is_none_or(|g| g.busy(cx)) {
            return false;
        }
        self.remove_graph_view(id, true, w, cx)
    }

    // The global graph list interleaves owners. Capture neighbors in this
    // strip before take_graph promotes a different graph into the storage slot.
    fn remove_graph_view(
        &mut self,
        id: EntityId,
        remember: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(g) = self.graph_by_id(id) else {
            return false;
        };
        let active = self.graph_active(id);
        let visible = self.graph_visible(id);
        let owner = self.graph_owner(g);
        let place = remember.then(|| reopen::Place::graph(self, g));
        let neighbor = if visible {
            let mut ids = self
                .graph_tabs()
                .filter(|item| Arc::ptr_eq(&self.graph_owner(item), &owner))
                .map(|item| item.query.entity_id());
            let mut previous = None;
            for candidate in ids.by_ref() {
                if candidate == id {
                    break;
                }
                previous = Some(candidate);
            }
            ids.next().or(previous)
        } else {
            None
        };
        let Some(graph) = self.take_graph(id) else {
            return false;
        };
        if let Some(place) = place {
            self.remember_closed(reopen::Closed::Graph(
                Box::new(graph.state(true, cx)),
                Some(place),
            ));
        }
        drop(graph);
        if active {
            if !neighbor.is_some_and(|next| self.select_graph(next, false, w, cx)) {
                self.restore_after_graph(w, cx);
            }
        } else if visible {
            if let Some(next) = neighbor {
                self.restore_peer_graph(&owner, next, cx);
            } else if let Some(row) = std::iter::once(&mut self.main_links[1])
                .chain(
                    self.grid
                        .branches
                        .iter_mut()
                        .map(|(_, p)| &mut p.branch_links),
                )
                .find(|row| row.graph == Some(id))
            {
                row.graph = None;
            }
        }
        cx.notify();
        true
    }

    fn restore_after_graph(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.get(self.active).filter(|t| {
            self.split
                .as_ref()
                .is_none_or(|p| p.state.current.contains(&t.n.path))
                && t.popout.is_none()
        }) {
            self.open(t.n.path.clone(), w, cx);
        } else if !self.select_neighbor(usize::MAX, w, cx) {
            if self.split.is_some() {
                self.settle_groups(w, cx);
            } else if self.graph_host.is_none() {
                self.show_empty(None, w, cx);
            }
        }
    }

    pub(super) fn leave_graph(&mut self) {
        if let Some(mut g) = self.graph.take() {
            g.cancel.store(true, Ordering::Relaxed);
            g.controls.set(None);
            g.hover = None;
            g.drag = None;
            g.pending = None;
            g.frame = usize::MAX;
            g.color_edit = None;
            self.graph_tab = Some(g)
        }
    }
    pub(super) fn resume_graph(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(g) = &self.graph_tab {
            self.place_graph(g.query.entity_id(), &self.graph_owner(g), w, cx);
        }
    }
    pub(crate) fn right_panel_open(&self) -> bool {
        self.graph.as_ref().map_or(self.right, |g| g.panel_open)
    }

    fn focus_graph_panel(&self, g: &Graph, w: &mut Window, cx: &mut Context<Self>) {
        if g.panel_open && g.sections[0] {
            g.query.update(cx, |q, cx| q.focus(w, cx));
        } else {
            self.view_focus.focus(w, cx);
        }
    }

    pub(crate) fn toggle_graph_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = &mut self.graph else { return };
        if g.panel_open && g.busy(cx) {
            self.status = self
                .appearance
                .language
                .text(
                    "Завершите редактирование графа",
                    "Finish editing the graph first",
                )
                .into();
            return;
        }
        g.panel_open = !g.panel_open;
        g.controls.set(None);
        if let Some(g) = &self.graph {
            self.focus_graph_panel(g, w, cx);
        }
        cx.notify();
    }

    fn focus_saved_graph(&mut self, visible: bool, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut g) = self.graph_tab.take() {
            let changed = g.follow_center(
                self.graph_bound_note(g.follow_editor)
                    .map(|t| t.n.path.as_str()),
                cx,
            );
            g.group = Arc::downgrade(&self.main_links[0].group);
            self.focus_graph_panel(&g, w, cx);
            self.graph = Some(g);
            if !visible || changed {
                self.build_graph(true, cx);
            }
        }
    }
    pub(super) fn show_graph(&mut self, local: bool, w: &mut Window, cx: &mut Context<Self>) {
        let anchor = self
            .selected_link(false)
            .map(|l| l.path(self).to_owned())
            .or_else(|| self.tabs.get(self.active).map(|t| t.n.path.clone()));
        if local && anchor.is_none() {
            self.status = "Сначала откройте заметку".into();
            return;
        }
        self.show_graph_at(if local { anchor } else { None }, w, cx);
    }

    pub(super) fn open_graph_tab(
        &mut self,
        state: vault::GraphState,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_base();
        self.leave_board();
        self.park_primary();
        self.graph_slot = self.extra_graphs.len();
        self.restore_graph(state, w, cx);
        cx.notify();
    }

    pub(super) fn show_graph_at(
        &mut self,
        anchor: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_file_edit(cx) {
            return;
        }
        if !self.sync(w, cx) {
            return;
        }
        let owner = self.main_links[0].group.clone();
        let same =
            |g: &Graph| g.options.local == anchor && Arc::ptr_eq(&self.graph_owner(g), &owner);
        let existing = self
            .graph
            .as_ref()
            .or(self.graph_tab.as_ref())
            .filter(|g| same(g))
            .or_else(|| self.extra_graphs.iter().find(|g| same(g)))
            .map(|g| g.query.entity_id());
        if let Some(id) = existing {
            if !self.graph_active(id) {
                self.place_graph(id, &owner, w, cx);
            }
            return;
        }
        self.open_graph_tab(Self::initial_graph(anchor, false), w, cx)
    }

    fn initial_graph(anchor: Option<String>, follow_note: bool) -> vault::GraphState {
        vault::GraphState::initial(anchor, follow_note)
    }

    pub(crate) fn local_graph_window(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, &'static str> {
        if !self.enabled(&Cmd::LocalGraphWindow) || self.jump_busy(cx) || self.mcp_dialog_open() {
            return Err("Сначала откройте заметку и завершите текущую операцию");
        }
        let path = self
            .graph_editor_note(None)
            .ok_or("Сначала откройте заметку")?
            .n
            .path
            .clone();
        self.local_graph_window_at(None, path, true, w, cx)
    }

    pub(crate) fn local_graph_window_at(
        &mut self,
        source: Option<AnyWindowHandle>,
        path: String,
        selected: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, &'static str> {
        if !self.workspace.graph
            || self.graph_host.is_some()
            || self.file_host.is_some()
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || !self.v.contains_note(&path)
        {
            return Err("Невозможно открыть граф этой заметки");
        }
        // A context menu can target a background tab. Keep its explicit
        // center instead of silently switching to the selected editor.
        let follow = selected
            && self
                .graph_editor_note(source)
                .is_some_and(|t| t.n.path == path);
        let key = self.open_graph_window(
            window::Origin::New,
            Self::initial_graph(Some(path), follow),
            true,
            None,
            w,
            cx,
        )?;
        if follow {
            self.graph_editor.set(source);
        }
        Ok(key)
    }

    pub(super) fn restore_graph(
        &mut self,
        state: vault::GraphState,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = state.active;
        let graph = self.make_graph(state, w, cx);
        if active {
            self.focus_graph_panel(&graph, w, cx);
            self.graph = Some(graph);
            self.build_graph(true, cx)
        } else {
            self.graph_tab = Some(graph);
        }
    }

    pub(crate) fn make_graph(
        &self,
        state: vault::GraphState,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Graph {
        let query = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(
                    self.appearance
                        .language
                        .text("Путь, tag: или file:", "Path, tag: or file:"),
                )
                .default_value(state.options.query.clone())
        });
        let sliders = sliders::Sliders::new(&state, cx);
        let saved = if state.groups.is_empty() {
            groups(&state.colors)
                .enumerate()
                .map(|(i, key)| Group {
                    query: if key.starts_with(['[', '-', '('])
                        || key.starts_with("![[")
                        || key.contains(':')
                        || key.contains(" OR ")
                    {
                        format!(
                            "path:\"{}\"",
                            key.replace('\\', "\\\\").replace('"', "\\\"")
                        )
                    } else {
                        key.to_owned()
                    },
                    color: COLORS[i],
                })
                .collect()
        } else {
            state.groups
        };
        let inputs = saved
            .into_iter()
            .map(|group| GroupInput::new(group, self.appearance.language, w, cx))
            .collect();
        Graph {
            panel_open: state.panel_open.unwrap_or(self.right),
            tab_pinned: state.tab_pinned,
            group: Arc::downgrade(&self.main_links[0].group),
            index: None,
            snapshot: None,
            rewritten: Arc::default(),
            dirty: true,
            layout: Arc::default(),
            options: state.options,
            follow_note: state.follow_note,
            follow_editor: state.follow_editor,
            cancel: Arc::default(),
            bounds: Rc::default(),
            painted: Rc::default(),
            controls: Rc::default(),
            query,
            inputs,
            group_scroll: ScrollHandle::new(),
            reveal_filter: Rc::default(),
            last_filter: None,
            group_motion: Default::default(),
            color_edit: None,
            requested: vec![],
            applied: None,
            error: None,
            filter_issues: Vec::new(),
            sections: state.sections,
            sliders,
            before_reset: None,
            import: None,
            zoom: state.zoom,
            pan: point(px(state.pan[0]), px(state.pan[1])),
            drag: None,
            pending: None,
            focused: None,
            moved_focus: None,
            move_pending: false,
            link_offset: None,
            arrows: state.arrows,
            highlight: state.highlight,
            radius: state.radius,
            thickness: state.thickness,
            fade: state.fade,
            hover: None,
            loading: true,
            frame: usize::MAX,
            playback: Arc::new(()),
        }
    }
    // A published, scoped graph has no cached document for excluded sources.
    // In-flight or parked graphs may still be using earlier rules.
    pub(super) fn graph_sources_affected(
        &self,
        paths: &std::collections::BTreeSet<String>,
        cx: &App,
    ) -> bool {
        self.graph_tabs()
            .chain(
                self.graph_windows
                    .values()
                    .filter_map(|link| link.view.read(cx).graph.as_ref()),
            )
            .any(|g| {
                g.loading
                    || g.dirty
                    || g.error.is_some()
                    || g.index
                        .as_ref()
                        .is_none_or(|index| paths.iter().any(|path| !index.excludes_source(path)))
            })
    }

    pub(crate) fn forget_graph_rewrites(
        &mut self,
        paths: &std::collections::BTreeSet<String>,
        cx: &mut Context<Self>,
    ) {
        self.discard_graph_sources(Some(paths), cx);
    }

    pub(super) fn discard_graph_sources(
        &mut self,
        paths: Option<&std::collections::BTreeSet<String>>,
        cx: &mut Context<Self>,
    ) {
        self.invalidate_graph_jobs(cx, |graph| {
            let Some(paths) = paths else {
                graph.snapshot = None;
                graph.rewritten = Arc::default();
                return;
            };
            if let Some(snapshot) = graph.snapshot.as_mut().and_then(Arc::get_mut) {
                snapshot.forget_rewritten(paths);
            } else if graph.snapshot.is_some() {
                let pending = Arc::make_mut(&mut graph.rewritten);
                pending.extend(paths.iter().cloned());
                if pending.len() > 4096 {
                    graph.snapshot = None;
                    graph.rewritten = Arc::default();
                }
            }
        });
    }

    pub(super) fn graph_catalog_changed(&mut self, cx: &mut Context<Self>) {
        // Recompute edges and ambiguous targets against the new path list.
        // Unchanged source documents can still reuse their parsed snapshots.
        self.invalidate_graph_jobs(cx, |_| {});
        self.refresh_visible_graphs(cx);
    }

    fn invalidate_graph_jobs(&mut self, cx: &mut Context<Self>, update: impl Fn(&mut Graph)) {
        let invalidate = |graph: &mut Graph| {
            // Cancel before invalidating. A late job cannot clear newer writes.
            graph.cancel.store(true, Ordering::Relaxed);
            graph.dirty = true;
            graph.move_pending = true;
            update(graph);
        };
        for graph in self
            .graph
            .iter_mut()
            .chain(&mut self.graph_tab)
            .chain(&mut self.extra_graphs)
        {
            invalidate(graph);
        }
        for link in self.graph_windows.values() {
            link.view.update(cx, |child, _| {
                if let Some(graph) = &mut child.graph {
                    invalidate(graph);
                }
            });
        }
    }

    pub(crate) fn relocate_graph_views(
        &mut self,
        moves: &[(String, String)],
        cx: &mut Context<Self>,
    ) {
        if moves.is_empty() {
            return;
        }
        for graph in self
            .graph
            .iter_mut()
            .chain(&mut self.graph_tab)
            .chain(&mut self.extra_graphs)
        {
            graph.invalidate_after_move(moves);
        }
        for link in self.graph_windows.values() {
            link.view.update(cx, |child, cx| {
                child.v = self.v.clone();
                if let Some(host) = &mut child.graph_host
                    && let Some(path) = &host.anchor
                    && let Some(next) = moves.iter().find_map(|(a, b)| vault::relocated(path, a, b))
                {
                    host.anchor = Some(next);
                }
                if let Some(graph) = &mut child.graph {
                    graph.invalidate_after_move(moves);
                    cx.notify();
                }
            });
        }
    }

    pub(crate) fn refresh_visible_graphs(&mut self, cx: &mut Context<Self>) {
        let ids = self
            .graph_tabs()
            .map(|g| g.query.entity_id())
            .filter(|&id| self.graph_visible(id))
            .collect::<Vec<_>>();
        for id in ids {
            self.build_graph_for(id, true, cx);
        }
    }

    pub(super) fn build_graph(&mut self, refresh: bool, cx: &mut Context<Self>) {
        if let Some(g) = &self.graph {
            self.build_graph_for(g.query.entity_id(), refresh, cx);
        }
    }
    fn build_graph_for(&mut self, id: EntityId, refresh: bool, cx: &mut Context<Self>) {
        let Some(g) = self.graph_by_id_mut(id) else {
            return;
        };
        if g.move_pending && g.busy(cx) {
            return;
        }
        g.move_pending = false;
        g.options.query = g.query.read(cx).value().to_string();
        g.cancel.store(true, Ordering::Relaxed);
        g.cancel = Arc::default();
        g.sliders.applied();
        g.loading = true;
        if !g.filter_issues.is_empty() {
            g.filter_issues.clear();
            g.error = None;
        }
        g.drag = None;
        g.frame = usize::MAX;
        g.hover = None;
        let flag = g.cancel.clone();
        let options = g.options.clone();
        g.requested = g.inputs.iter().map(|input| input.value(cx)).collect();
        let groups = g.requested.clone();
        g.dirty |= refresh;
        let previous = if g.dirty { None } else { g.applied.clone() };
        let last_layout = g.layout.clone();
        let existing = if g.dirty { None } else { g.index.clone() };
        let snapshot = g.snapshot.clone();
        let written = g.rewritten.clone();
        let v = self.v.clone();
        if self.graph_active(id) {
            self.status = self
                .appearance
                .language
                .text("Построение графа…", "Building graph…")
                .into();
        }
        let rules = self.workspace.search.excluded.clone();
        let job = cx.background_executor().spawn(async move {
            let cancelled = || flag.load(Ordering::Relaxed);
            let mut issues = Vec::new();
            let result = vault::Exclusions::parse(&rules).and_then(|excluded| {
                // Changing exclusions changes the indexed sources, including
                // which spelling represents a tag. Reuse only parsed documents.
                let previous = previous.filter(|p| {
                    p.rules == rules
                        && existing
                            .as_ref()
                            .is_some_and(|index| p.selection.belongs_to(index, &v))
                });
                let existing = existing.filter(|_| previous.is_some());
                let cached = previous.as_ref().filter(|p| {
                    p.selection.skipped == 0
                        && p.options.query == options.query
                        && p.groups
                            .iter()
                            .map(|g| &g.query)
                            .eq(groups.iter().map(|g| &g.query))
                });
                let plan = if cached.is_none() {
                    Some(
                        vault::graph::FilterPlan::compile(&options.query, &groups).map_err(
                            |errors| {
                                issues = errors;
                                issues[0].summary()
                            },
                        )?,
                    )
                } else {
                    None
                };
                let (index, rebuilt) = if let Some(index) = existing {
                    (index, None)
                } else {
                    let (index, next) = v.graph_snapshot_after_writes(
                        snapshot.as_deref(),
                        &excluded,
                        &written,
                        cancelled,
                    )?;
                    (Arc::new(index), Some(Arc::new(next)))
                };
                let selection = if let Some(plan) = plan {
                    Arc::new(plan.select_cached(
                        &index,
                        &v,
                        &excluded,
                        previous.as_ref().map(|p| p.selection.as_ref()),
                        cancelled,
                    )?)
                } else {
                    cached.expect("unchanged graph filters").selection.clone()
                };
                let (layout, connections, timeline) = if let Some(p) =
                    previous.as_ref().filter(|p| {
                        p.options == options
                            && (Arc::ptr_eq(&selection, &p.selection)
                                || p.selection.same_visibility(&selection))
                    }) {
                    (last_layout, p.connections.clone(), p.timeline.clone())
                } else {
                    let layout =
                        Arc::new(index.layout_selected(&options, &excluded, &selection, cancelled));
                    let connections =
                        Arc::new(connections::Connections::build(&index, &layout, cancelled)?);
                    let timeline = match rebuilt.as_ref().or(snapshot.as_ref()) {
                        Some(s) => s.timeline(&index, &layout, cancelled)?,
                        None => vault::graph::Timeline::default(),
                    };
                    (layout, connections, Arc::new(timeline))
                };
                let mut counts = vec![0usize; groups.len()];
                for n in &layout.nodes {
                    if let Some(i) = selection.group_ids[n.id] {
                        counts[i] += 1
                    }
                }
                let applied = Arc::new(Applied {
                    options,
                    rules,
                    groups,
                    selection,
                    connections,
                    timeline,
                    counts,
                });
                Ok((index, layout, rebuilt, applied))
            });
            (flag, result, issues)
        });
        cx.spawn(async move |this, cx| {
            let (flag, result, issues) = job.await;
            let _ = this.update(cx, |s, cx| {
                let lang = s.appearance.language;
                let Some(g) = s.graph_by_id_mut(id) else {
                    return;
                };
                if !Arc::ptr_eq(&g.cancel, &flag) || flag.load(Ordering::Relaxed) {
                    return;
                }
                g.loading = false;
                g.filter_issues = issues;
                g.pending = None;
                let mut status;
                match result {
                    Ok((index, layout, rebuilt, applied)) => {
                        g.error = None;
                        if let Some(old) = &g.applied
                            && old.options.pins != applied.options.pins
                            && g.layout.extent > 0.
                        {
                            g.zoom = (g.zoom * layout.extent / g.layout.extent).clamp(0.1, 150.);
                        }
                        if !Arc::ptr_eq(&layout, &g.layout) {
                            g.focused = g.focused.and_then(|i| {
                                let path = &g.index.as_ref()?.nodes[g.layout.nodes.get(i)?.id].path;
                                layout
                                    .nodes
                                    .iter()
                                    .position(|node| index.nodes[node.id].path == *path)
                            });
                        }
                        if let Some(path) = g.moved_focus.take() {
                            g.focused = layout
                                .nodes
                                .iter()
                                .position(|node| index.nodes[node.id].path == path);
                        }
                        if g.focused.is_none() {
                            g.link_offset = None;
                        } else if !Arc::ptr_eq(&layout, &g.layout) && g.link_offset.is_some() {
                            g.link_offset = Some(0);
                        }
                        g.applied = Some(applied);
                        status = format!(
                            "{} · {}    {} · {}",
                            lang.text("Узлов", "Nodes"),
                            layout.nodes.len(),
                            lang.text("Связей", "Links"),
                            layout.edges.len()
                        );
                        if let Some(snapshot) = rebuilt {
                            status.push_str(&format!(
                                "    {} · {}    {} · {}",
                                lang.text("Прочитано", "Read"),
                                snapshot.reads,
                                lang.text("Из кэша", "Cached"),
                                snapshot.reused
                            ));
                            g.snapshot = Some(snapshot);
                            g.rewritten = Arc::default();
                            g.dirty = false;
                        }
                        g.index = Some(index);
                        g.layout = layout;
                        g.hover = None;
                    }
                    Err(e) => {
                        g.error = Some(e.clone());
                        status = e
                    }
                }
                if s.graph_active(id) {
                    s.status = status;
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn graph_input_history_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(g) = self.graph.as_ref().filter(|g| g.panel_open)
            && std::iter::once(&g.query)
                .chain(g.inputs.iter().map(|row| &row.input))
                .any(|field| crate::field_history::field_history_key(field, e, w, cx))
        {
            self.poll_graph(cx);
            return true;
        }
        false
    }

    pub(super) fn poll_graph(&mut self, cx: &mut Context<Self>) {
        // The slider can lose its release event when focus moves to a split.
        // Finish debounced work for any still-visible, parked graph as well.
        if self.split.is_some() {
            let due = self
                .graph_tab
                .iter()
                .chain(&self.extra_graphs)
                .filter(|g| (g.move_pending || g.sliders.due()) && !g.busy(cx))
                .map(|g| g.query.entity_id())
                .filter(|&id| self.graph_visible(id))
                .collect::<Vec<_>>();
            for id in due {
                self.build_graph_for(id, false, cx);
            }
        }
        let Some(g) = &mut self.graph else { return };
        if g.inputs.iter().any(|g| g.input.read(cx).is_composing())
            || g.query.read(cx).is_composing()
        {
            return;
        }
        let term = g.query.read(cx).value();
        if g.move_pending
            || g.sliders.due()
            || term.as_ref() != g.options.query
            || g.inputs.len() != g.requested.len()
            || g.inputs.iter().zip(&g.requested).any(|(row, old)| {
                row.color != old.color || row.input.read(cx).value().as_ref() != old.query
            })
        {
            g.options.query = term.to_string();
            self.build_graph(false, cx)
        }
    }
    pub(super) fn graph_control(&mut self, c: Control, w: &mut Window, cx: &mut Context<Self>) {
        use Control::*;
        let Some(g) = &mut self.graph else { return };
        let o = &mut g.options;
        match c {
            Section(i) => {
                if i == 1 {
                    g.color_edit = None;
                }
                g.sections[i] = !g.sections[i];
                return;
            }
            Tags => o.tags = !o.tags,
            Assets => o.attachments = !o.attachments,
            Existing => o.existing_only = !o.existing_only,
            Orphans => o.orphans = !o.orphans,
            Incoming => o.incoming = !o.incoming,
            Outgoing => o.outgoing = !o.outgoing,
            NeighborLinks => o.neighbor_links = !o.neighbor_links,
            ClearFocus => {
                g.link_offset = None;
                g.focused = None;
                g.hover = None;
                return;
            }
            Highlight(mode) => {
                g.highlight = mode;
                cx.notify();
                return;
            }
            Directions => {
                g.arrows = !g.arrows;
                return;
            }
            CenterNode => {
                if let Some(i) = g.focused
                    && !g.center_node(i, true)
                {
                    self.status = self
                        .appearance
                        .language
                        .text(
                            "Дождитесь расчёта графа или сверните настройки",
                            "Wait for the graph to settle or collapse settings",
                        )
                        .into();
                }
                return;
            }
            Fit => {
                g.zoom = 1.;
                g.pan = Point::default();
                return;
            }
            Zoom(step) => {
                g.zoom = (g.zoom * step).clamp(0.1, 150.);
                return;
            }
            FollowNote(on) => {
                if g.set_follow_note(on, cx) {
                    cx.notify();
                }
                return;
            }
            Local => {
                g.follow_note = false;
                g.follow_editor = None;
                o.local = if o.local.is_some() {
                    None
                } else {
                    self.graph_host
                        .as_ref()
                        .and_then(|host| host.anchor.clone())
                        .or_else(|| self.tabs.get(self.active).map(|t| t.n.path.clone()))
                }
            }
            Depth(d) => {
                if !g.adjust_depth(d, w, cx) {
                    return;
                }
            }
            Value(i, delta) => {
                if !g.adjust(i, delta, w, cx) || i < 3 {
                    return;
                }
            }
            ResetParameters(forces) => {
                if !g.reset_parameters(forces, w, cx) || !forces {
                    return;
                }
            }
            Animate => {
                if g.loading || g.pending.is_some() || g.error.is_some() || g.busy(cx) {
                    return;
                }
                if g.frame_count() == 0 {
                    self.status = self
                        .appearance
                        .language
                        .text(
                            "Нет файлов с доступной датой",
                            "No dated files in this graph",
                        )
                        .into();
                    return;
                }
                if g.playing() {
                    g.frame = usize::MAX;
                    cx.notify();
                    return;
                }
                g.frame = 0;
                g.focused = None;
                g.link_offset = None;
                g.hover = None;
                // A rapidly stopped and restarted playback must not inherit a timer.
                g.playback = Arc::new(());
                let flag = g.playback.clone();
                let delay = (4000 / g.frame_count() as u64).clamp(33, 500);
                cx.notify();
                cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(delay))
                            .await;
                        if !this
                            .update(cx, |s, cx| {
                                let Some(graph) = &mut s.graph else {
                                    return false;
                                };
                                if !Arc::ptr_eq(&flag, &graph.playback) || !graph.playing() {
                                    return false;
                                }
                                graph.frame += 1;
                                cx.notify();
                                graph.playing()
                            })
                            .unwrap_or(false)
                        {
                            break;
                        }
                    }
                })
                .detach();
                return;
            }
            AddGroup => {
                if g.inputs.len() >= Group::LIMIT {
                    return;
                }
                let color = colors::palette()
                    .find(|color| !g.inputs.iter().any(|row| row.color == *color))
                    .unwrap_or(COLORS[g.inputs.len() % COLORS.len()]);
                let new = GroupInput::new(
                    Group {
                        query: String::new(),
                        color,
                    },
                    self.appearance.language,
                    w,
                    cx,
                );
                g.panel_open = true;
                g.sections[1] = true;
                g.reveal_filter.set(Some(new.input.entity_id()));
                new.input.update(cx, |field, cx| field.focus(w, cx));
                g.inputs.push(new);
            }
            RemoveGroup(i) => {
                if i >= g.inputs.len() {
                    return;
                }
                if g.color_edit
                    .as_ref()
                    .is_some_and(|e| e.group == g.inputs[i].input.entity_id())
                {
                    g.color_edit = None;
                }
                g.inputs.remove(i);
            }
            MoveGroup(from, to) => {
                if from == to
                    || from >= g.inputs.len()
                    || to >= g.inputs.len()
                    || !g.can_move_group(cx)
                {
                    return;
                }
                let row = g.inputs.remove(from);
                g.inputs.insert(to, row);
            }
            ClearPins => g.options.pins.clear(),
            Refresh => g.snapshot = None,
        }
        self.build_graph(matches!(c, Refresh), cx);
    }
    pub(super) fn graph_view(&self, g: &Graph, cx: &Context<Self>) -> impl IntoElement {
        use Control::*;
        let lang = self.appearance.language;
        let issues = g.current_issues(cx);
        let hint = |group: Option<usize>| {
            issues
                .iter()
                .enumerate()
                .find(|(_, e)| e.group == group)
                .map(|(position, e)| {
                    let tip = lang.text("Перейти к ошибке", "Go to error");
                    let message = crate::search_panel::query_message(&e.message, lang);
                    self.graph_issue_button(
                        g,
                        position,
                        "graph-inline-error",
                        message.to_owned(),
                        format!("{tip} · {message}"),
                        cx,
                    )
                    .text_xs()
                    .text_color(self.accent())
                })
        };
        let swapped = self.sidebars_swapped();
        let mut panel = div()
            .id("graph-options")
            .min_h_0()
            .w_full()
            .p_2()
            .overflow_y_scroll();
        panel = g.scroll_groups(panel);
        let button = |id: usize, label: String, action| {
            self.btn(70000 + id, label, Cmd::GraphControl(action), cx)
        };
        let owner = g.query.entity_id();
        let hover = self.chrome_hover();
        let row = |id: usize, action: Control| {
            div()
                .id(70000 + id)
                .w_full()
                .min_h(px(32.))
                .px_2()
                .py_1()
                .flex()
                .gap_2()
                .items_center()
                .rounded_md()
                .cursor_pointer()
                .hover(move |d| d.bg(hover))
                .on_click(cx.listener(move |s, _, w, cx| {
                    if s.graph_active(owner) && s.right_panel_open() {
                        s.action(Cmd::GraphControl(action), w, cx);
                    }
                }))
        };
        let toggle = |id, label: &'static str, on: bool, action| {
            row(id, action)
                .child(div().min_w_0().flex_1().text_sm().child(label))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .when(on, |d| d.justify_end())
                        .w(px(32.))
                        .h(px(18.))
                        .px(px(2.))
                        .rounded_full()
                        .bg(if on {
                            self.accent()
                        } else {
                            self.muted_text().opacity(0.5)
                        })
                        .child(div().size(px(14.)).rounded_full().bg(rgb(0xffffff))),
                )
        };
        let o = &g.options;
        panel = panel.child(button(
            0,
            if o.local.is_some() {
                lang.text("Глобальный граф", "Global graph")
            } else {
                lang.text("Локальный граф", "Local graph")
            }
            .into(),
            Local,
        ));
        for (i, title) in [
            lang.text("Фильтры", "Filters"),
            lang.text("Группы", "Groups"),
            lang.text("Отображение", "Display"),
            lang.text("Силы", "Forces"),
        ]
        .iter()
        .enumerate()
        {
            let icon = if g.sections[i] {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            panel = panel.child(
                row(10 + i, Section(i))
                    .mt_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.glyph(icon, 14.))
                    .child(*title)
                    .when(i < 2, |d| {
                        let count = issues
                            .iter()
                            .filter(|e| e.group.is_some() == (i == 1))
                            .count();
                        d.when(count > 0, |d| {
                            d.child(div().text_color(self.accent()).child(format!("⚠ {count}")))
                        })
                    }),
            );
            if !g.sections[i] {
                continue;
            }
            if i == 0 {
                if let Some(path) = &o.local {
                    panel = panel
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .child(button(1, "−".into(), Depth(-1)))
                                .child(format!("{} {}", lang.text("Глубина", "Depth"), o.depth))
                                .child(button(2, "+".into(), Depth(1))),
                        )
                        .child(g.depth_slider(lang))
                        .child(div().px_3().text_xs().truncate().child(path.clone()));
                    for (j, (label, on, action)) in [
                        (
                            lang.text("Входящие ссылки", "Incoming links"),
                            o.incoming,
                            Incoming,
                        ),
                        (
                            lang.text("Исходящие ссылки", "Outgoing links"),
                            o.outgoing,
                            Outgoing,
                        ),
                        (
                            lang.text("Связи одного уровня", "Neighbor links"),
                            o.neighbor_links,
                            NeighborLinks,
                        ),
                        (
                            lang.text("Следовать за заметкой", "Follow active note"),
                            g.follow_note,
                            FollowNote(!g.follow_note),
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        panel = panel.child(toggle(15 + j, label, on, action));
                    }
                    if g.follow_note {
                        panel = panel.child(self.graph_source_menu(g, cx));
                    }
                }
                panel = panel
                    .child(self.graph_filter_field(g, &g.query, cx))
                    .children(hint(None));
                for (j, (label, on, c)) in [
                    (lang.text("Теги", "Tags"), o.tags, Tags),
                    (lang.text("Вложения", "Attachments"), o.attachments, Assets),
                    (
                        lang.text("Только созданные", "Existing files only"),
                        o.existing_only,
                        Existing,
                    ),
                    (lang.text("Изолированные", "Orphans"), o.orphans, Orphans),
                ]
                .into_iter()
                .enumerate()
                {
                    panel = panel.child(toggle(20 + j, label, on, c));
                }
            } else if i == 1 {
                panel = panel.child(div().px_2().text_xs().child(lang.text(
                    "Первое совпадение задаёт цвет. Нажмите на круг, чтобы сменить цвет.",
                    "The first matching group sets the color. Click the circle to change it.",
                )));
                let rows = g.group_order();
                let movable = g.can_move_group(cx);
                for (j, group) in g.inputs.iter().enumerate() {
                    let count = g
                        .applied
                        .as_ref()
                        .filter(|a| {
                            !g.loading
                                && g.error.is_none()
                                && a.groups == g.requested
                                && a.options == g.options
                        })
                        .and_then(|a| a.counts.get(j))
                        .map_or_else(|| "…".into(), |n| n.to_string());
                    let group_id = group.input.entity_id();
                    let hex = format!(
                        "{} · #{:06X}",
                        lang.text("Цвет группы", "Group color"),
                        group.color
                    );
                    panel = panel.child(
                        self.graph_group_row(g, &rows, j, movable, cx)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                            .id(("graph-color", group_id))
                                            .role(Role::Button)
                                            .aria_label(hex.clone())
                                            .tooltip(move |w, cx| {
                                                gpui_component::tooltip::Tooltip::new(hex.clone())
                                                    .build(w, cx)
                                            })
                                            .cursor_pointer()
                                            .px_2()
                                            .text_color(rgb(group.color))
                                            .child("●")
                                            .on_click(cx.listener(move |s, _, w, cx| {
                                                s.pick_graph_color(group_id, w, cx)
                                            })),
                                    )
                                    .child(div().flex_1().text_xs().child(count))
                                    .when(movable && j > 0, |d| {
                                        d.child(self.graph_group_button(&rows, j, -1, cx))
                                    })
                                    .when(movable && j + 1 < g.inputs.len(), |d| {
                                        d.child(self.graph_group_button(&rows, j, 1, cx))
                                    })
                                    .child(self.graph_group_button(&rows, j, 0, cx)),
                            )
                            .children(hint(Some(j)))
                            .children(self.graph_color_editor(g, group_id, cx)),
                    );
                }
                if g.inputs.len() < Group::LIMIT {
                    panel = panel.child(button(
                        90,
                        lang.text("+ Добавить группу", "+ Add group").into(),
                        AddGroup,
                    ))
                }
            } else {
                if i == 2 {
                    panel = panel.child(div().px_2().text_xs().child(lang.text("Перетащите узел, чтобы закрепить. Правая кнопка открывает меню узла. Shift + клик выделяет соседей. Стрелки двигают граф, +/− меняют масштаб. Shift ускоряет движение. Alt + стрелки выбирают узел, Home — ближайший к центру, Enter открывает его.", "Drag a node to pin it. Right-click for node actions. Shift-click to highlight neighbors. Arrows pan, +/− zoom. Hold Shift to speed up. Use Alt + arrows to select, Home for the node nearest the center and Enter to open.")))

                        .child(toggle(3, lang.text("Стрелки", "Arrows"), g.arrows, Directions))
                        .child(div().px_2().mt_1().text_xs().text_color(self.muted_text())
                            .child(lang.text("Подсветка связей", "Highlight connections")))
                        .children([
                            (vault::GraphHighlight::Both, lang.text("Все направления", "Both directions")),
                            (vault::GraphHighlight::Incoming, lang.text("Только входящие", "Incoming only")),
                            (vault::GraphHighlight::Outgoing, lang.text("Только исходящие", "Outgoing only")),
                        ].into_iter().enumerate().map(|(index, (mode, label))| {
                            let selected = mode == g.highlight;
                            row(850 + index, Highlight(mode))
                                .role(Role::Button).aria_label(label)
                                .when(selected, |d| d.bg(self.selected()).text_color(self.accent()))
                                .child(if selected { "●" } else { "○" }).child(label)
                        }))
                        .child(button(
                            8,
                            if g.playing() {
                                lang.text("Остановить", "Stop")
                            } else {
                                lang.text("Запустить анимацию", "Start animation")
                            }
                            .into(),
                            Animate,
                        ))
                        .when(g.playing(), |panel| panel.child(div().px_2().text_xs().child(
                            format!("{} · {} / {}", lang.text("История графа", "Graph history"), g.frame + 1, g.frame_count())
                        )))
                        .when_some(g.applied.as_ref().map(|a| &a.timeline)
                            .filter(|t| t.modified_fallbacks + t.undated > 0), |panel, t| {
                            panel.child(div().px_2().text_xs().child(format!("{} · {}   {} · {}",
                                lang.text("По дате изменения", "Using modification time"), t.modified_fallbacks,
                                lang.text("Без даты", "Undated"), t.undated)))
                        })
                }
                panel = g.parameter_panel(panel, i == 3, self, cx);
            }
        }
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .flex_wrap()
            .child(button(4, "−".into(), Zoom(0.8)))
            .child(button(5, "+".into(), Zoom(1.25)))
            .child(button(6, lang.text("Вписать", "Fit to view").into(), Fit))
            .child(button(7, lang.text("Обновить", "Refresh").into(), Refresh))
            .when(g.focused.is_some(), |d| {
                d.child(button(
                    96,
                    lang.text("К узлу", "Center node").into(),
                    CenterNode,
                ))
            })
            .when(!o.pins.is_empty(), |d| {
                d.child(button(
                    9,
                    format!(
                        "{} ({})",
                        lang.text("Открепить все", "Unpin all"),
                        o.pins.len()
                    ),
                    ClearPins,
                ))
            });
        let mut content = div().flex().flex_col().flex_1().min_w_0().h_full();
        if let Some(i) = g.focused
            && let Some(n) = g.layout.nodes.get(i)
            && let Some(node) = g.index.as_ref().and_then(|index| index.nodes.get(n.id))
        {
            let summary = format!(
                "{} · {} {} · {} {}",
                node.path,
                lang.text("Входящие", "Incoming"),
                n.incoming,
                lang.text("Исходящие", "Outgoing"),
                n.degree - n.incoming
            );
            content = content.child(
                div()
                    .flex()
                    .items_center()
                    .px_3()
                    .child(button(
                        95,
                        lang.text("Снять выделение", "Clear selection").into(),
                        ClearFocus,
                    ))
                    .when(
                        !g.loading
                            && (node.kind == Kind::Note
                                || matches!(node.kind, Kind::Canvas | Kind::Attachment)
                                    && self.tree_window_available(&node.path)),
                        |row| row.child(self.graph_document_menu(g, i, node.path.clone(), cx)),
                    )
                    .when(node.kind == Kind::Missing && !g.loading, |row| {
                        let job = Arc::downgrade(&g.cancel);
                        row.child(
                            div()
                                .id("graph-create-note")
                                .px_2()
                                .py_1()
                                .cursor_pointer()
                                .rounded_sm()
                                .role(Role::Button)
                                .aria_label(
                                    lang.text("Создать заметку по ссылке", "Create note from link"),
                                )
                                .text_color(self.accent())
                                .child(lang.text("Создать заметку…", "Create note…"))
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    if s.graph.as_ref().is_some_and(|g| {
                                        g.focused == Some(i)
                                            && job.ptr_eq(&Arc::downgrade(&g.cancel))
                                    }) {
                                        s.click_missing_node(i, w, cx);
                                    }
                                })),
                        )
                    })
                    .child(
                        div()
                            .id(("graph-node-counts", i))
                            .aria_label(summary.clone())
                            .text_xs()
                            .min_w_0()
                            .truncate()
                            .child(format!(
                                "{}↓ {} · ↑ {} · {}",
                                n.hops
                                    .map(|hops| format!(
                                        "{} {hops} · ",
                                        lang.text("Уровень", "Level")
                                    ))
                                    .unwrap_or_default(),
                                n.incoming,
                                n.degree - n.incoming,
                                node.path
                            ))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(summary.clone()).build(w, cx)
                            }),
                    ),
            );
        }
        content = content.children(self.graph_links(g, cx));
        if g.loading {
            content = content.child(
                div()
                    .px_3()
                    .text_color(self.accent())
                    .child(lang.text("Расчёт…", "Calculating…")),
            )
        } else if g.error.is_none() && g.layout.nodes.is_empty() {
            content = content.child(
                div()
                    .p_3()
                    .child(lang.text("Нет узлов для отображения", "No nodes to display")),
            )
        }
        content = content.children(self.graph_error_message(g, cx));
        if let Some(active) = &g.applied
            && active.selection.skipped > 0
        {
            content = content.child(div().px_3().text_xs().child(format!(
                "{} · {}",
                lang.text(
                    "Фильтр не смог прочитать файлов",
                    "Files the filter could not read"
                ),
                active.selection.skipped
            )));
        }
        if let Some(snapshot) = &g.snapshot
            && snapshot.excluded_sources > 0
            && !g.loading
            && g.error.is_none()
        {
            content = content.child(div().px_3().text_xs().child(format!(
                "{} · {}",
                lang.text("Исключено заметок и холстов", "Excluded notes and canvases"),
                snapshot.excluded_sources
            )));
        }
        if let Some(snapshot) = &g.snapshot
            && let Some(message) = &snapshot.first_error
        {
            let warning = format!(
                "{} {} · {}. {}",
                lang.text(
                    "Граф неполный · пропущено файлов",
                    "Incomplete graph · files skipped"
                ),
                snapshot.skipped,
                message,
                lang.text(
                    "После исправления нажмите «Обновить».",
                    "Click Refresh after resolving the issue."
                )
            );
            content = content.child(
                div()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .text_color(self.accent())
                    .child(warning),
            );
        }
        if let Some(index) = &g.index {
            content = content.child(self.graph_canvas(g, index.clone(), cx));
        }
        // Floating settings leave the canvas transform unchanged in every pane.
        let measured = g.controls.clone();
        let open = g.panel_open;
        let controls =
            div()
                .on_children_prepainted(move |children, _, _| {
                    measured.set(children.first().copied().map(|b| (open, b)));
                })
                .absolute()
                .inset_0()
                .p_2()
                .flex()
                .flex_col()
                .when(swapped, |d| d.items_start())
                .when(!swapped, |d| d.items_end())
                .child(
                    div()
                        .occlude()
                        .flex()
                        .flex_col()
                        .max_h_full()
                        .max_w_full()
                        .rounded_lg()
                        .border_1()
                        .border_color(self.chrome_line())
                        .bg(self.panel())
                        .shadow_md()
                        .when(g.panel_open, |d| {
                            d.w(px(self
                                .appearance
                                .theme_colors
                                .tasks(self.appearance.light)
                                .graph_width()))
                                .child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .px_2()
                                        .py_1()
                                        .border_b_1()
                                        .border_color(self.chrome_line())
                                        .child(
                                            div().flex_1().min_w_0().truncate().child(
                                                lang.text("Настройки графа", "Graph settings"),
                                            ),
                                        )
                                        .child(self.graph_import_button(g, cx))
                                        .child(self.graph_defaults_button(g, cx))
                                        .child(self.tool(70091, Icon::Close, Cmd::ToggleRight, cx)),
                                )
                                .children(self.graph_import_panel(g, cx))
                                .children(self.graph_issue_bar(g, cx))
                                .child(panel)
                        })
                        .when(!g.panel_open, |d| {
                            d.p_1()
                                .child(self.tool(70092, Icon::Settings, Cmd::ToggleRight, cx))
                        }),
                );
        div()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .child(toolbar)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(content)
                    .child(controls),
            )
    }
}
const COLORS: [u32; 6] = [0xf5bd6b, 0x68dccc, 0xe68cba, 0xbca3ff, 0x8bc5fc, 0xc0e27c];
fn groups(text: &str) -> impl Iterator<Item = &str> {
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(COLORS.len())
}

impl Desk {
    pub(crate) fn peer_graph_view(&self, g: &Graph, cx: &Context<Self>) -> Div {
        let id = g.query.entity_id();
        let mut area = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden();
        area = area.children(self.graph_error_message(g, cx));
        if let Some(index) = &g.index {
            area.child(self.graph_canvas(g, index.clone(), cx))
        } else {
            area.child(
                div()
                    .id(("graph-loading", id))
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(g.loading, |d| {
                        d.child(
                            self.appearance
                                .language
                                .text("Построение графа…", "Building graph…"),
                        )
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.activate_graph_canvas(id, w, cx);
                    })),
            )
        }
    }

    fn activate_graph_canvas(
        &mut self,
        id: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.graph_active(id) {
            return true;
        }
        if !self.graph_visible(id) {
            return false;
        }
        let Some(g) = self.graph_by_id(id) else {
            return false;
        };
        self.place_graph(id, &self.graph_owner(g), w, cx) && self.graph_active(id)
    }

    fn graph_canvas(
        &self,
        g: &Graph,
        index: Arc<Index>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = g.query.entity_id();
        let desk = cx.weak_entity();
        let bounds = g.bounds.clone();
        let painted = g.painted.clone();
        let controls = self.graph_active(id).then(|| g.controls.clone());
        let data = g.layout.clone();
        let style = style::Style::resolve(&self.appearance);
        let projection = g.projection();
        let (zoom, arrows, radius, thickness, fade) =
            (g.zoom, g.arrows, g.radius, g.thickness, g.fade);
        let moving = g.moving_node().or(g.pending);
        let hover = g.highlight_center();
        let highlight = g.highlight;
        let applied = g.applied.clone();
        let preview = if g.panel_open {
            g.color_preview(cx)
        } else {
            None
        };
        div()
            .id(("network", id))
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .on_scroll(cx.listener(move |s, e: &ScrollEvent, _, cx| {
                if let Some(g) = s.graph_by_id_mut(id) {
                    if g.drag.is_some() {
                        return;
                    }
                    let delta = f32::from(e.delta.pixel_delta(px(24.)).y);
                    let next = (g.zoom * (delta * 0.004).exp()).clamp(0.1, 150.);
                    g.zoom_at(next, e.position);
                    cx.notify()
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    if s.activate_graph_canvas(id, w, cx) {
                        s.view_focus.focus(w, cx);
                        if let Some(g) = s.graph_by_id_mut(id) {
                            g.begin(e.position)
                        }
                    }
                }),
            )
            .on_hover(cx.listener(move |s, over: &bool, _, cx| {
                if !*over
                    && let Some(g) = s.graph_by_id_mut(id)
                    && g.drag.is_none()
                    && g.hover.take().is_some()
                {
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if let Some(g) = s.graph_by_id_mut(id) {
                    if e.dragging() && g.drag.is_some() {
                        g.update_drag(e.position);
                        cx.notify()
                    } else {
                        g.drag = None;
                        let hit = g.hit(e.position);
                        if g.hover != hit {
                            g.hover = hit;
                            cx.notify()
                        }
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseUpEvent, w, cx| {
                    if s.graph_active(id) {
                        s.finish_graph_drag(e, w, cx)
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    if let Some(g) = s.graph_by_id_mut(id)
                        && g.drag.take().is_some()
                    {
                        g.hover = None;
                        cx.notify()
                    }
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, cx| {
                        bounds.set(b);
                        let scale = projection.scale(&data, b);
                        let points = (0..data.nodes.len())
                            .map(|i| projection.position(&data, b, i))
                            .collect::<Vec<_>>();
                        let revealed = |i: usize| {
                            applied
                                .as_ref()
                                .and_then(|a| a.timeline.reveal.get(i))
                                .is_none_or(|&start| start <= projection.frame)
                        };
                        // During playback only already revealed documents contribute.
                        let historical = applied
                            .as_ref()
                            .filter(|a| projection.frame < a.timeline.frames)
                            .map(|_| {
                                let mut counts = vec![0usize; data.nodes.len()];
                                for &(a, z, _) in &data.edges {
                                    if revealed(a) && revealed(z) {
                                        counts[z] += 1;
                                    }
                                }
                                counts
                            });
                        let sources = |i: usize| {
                            historical
                                .as_ref()
                                .map_or(data.nodes[i].incoming, |counts| counts[i])
                        };
                        let node_radius = |i: usize, hot: bool| {
                            dots::radius(sources(i), radius, data.nodes.len() > 1000, hot)
                        };
                        let mut painted = painted.borrow_mut();
                        if historical.is_none() {
                            painted.begin(&data, projection, radius, hover, highlight, fade);
                        }
                        let highlighted = style::neighbors(&data, hover, highlight);
                        let mut edges = PathBuilder::stroke(px(thickness));
                        let mut active = PathBuilder::stroke(px(thickness + 0.7));
                        let mut drawn = 0;
                        for (edge_index, &(a, z, _)) in data.edges.iter().enumerate() {
                            if !revealed(a) || !revealed(z) {
                                continue;
                            }
                            let hot = highlight.includes(hover, a, z);
                            let (p, q) = (points[a], points[z]);
                            if !hot && (drawn >= 25000 || (!b.contains(&p) && !b.contains(&q))) {
                                continue;
                            }
                            let line = if hot { &mut active } else { &mut edges };
                            let bend = edge::separate(arrows, highlight, hover, a, z)
                                && applied
                                    .as_ref()
                                    .and_then(|v| v.connections.reverse(edge_index))
                                    .is_some();
                            if arrows || bend {
                                let radii = [a, z].map(|i| node_radius(i, highlighted[i]));
                                edge::Stroke::project(p, q, radii, bend, arrows, thickness)
                                    .draw(line);
                            } else {
                                line.move_to(p);
                                line.line_to(q);
                            }
                            drawn += 1;
                        }
                        if let Ok(path) = edges.build() {
                            w.paint_path(path, style.edge(false, hover.is_some()))
                        }
                        if let Ok(path) = active.build() {
                            w.paint_path(path, style.edge(true, false))
                        }
                        // Draw all dots before text. Bound shaping work even on dense graphs.
                        let overlay = controls
                            .as_ref()
                            .and_then(|c| c.get())
                            .map(|(_, rect)| rect);
                        let opacity = labels::opacity(zoom, scale, fade);
                        let mut candidates = labels::Candidates::default();
                        let mut occupied = std::collections::HashSet::new();
                        for (i, p) in points.iter().copied().enumerate() {
                            if !revealed(i) || !b.contains(&p) {
                                continue;
                            }
                            let n = &data.nodes[i];
                            let node = &index.nodes[n.id];
                            let hot = hover == Some(i) || highlighted[i];
                            if !hot
                                && !n.pinned
                                && data.nodes.len() > 3000
                                && !occupied.insert((
                                    (f32::from(p.x) / 5.) as i32,
                                    (f32::from(p.y) / 5.) as i32,
                                ))
                            {
                                continue;
                            }
                            let group = applied.as_ref().and_then(|a| a.group_color(n.id, preview));
                            let color = style.node_color(node.kind, group, hot, hover.is_some());
                            let r = node_radius(i, hot);
                            if historical.is_none() {
                                painted.insert(i, p, r);
                            }
                            w.paint_quad(
                                fill(Bounds::new(p - point(r, r), size(r * 2., r * 2.)), color)
                                    .corner_radii(r),
                            );
                            if n.pinned || moving.is_some_and(|(id, _)| id == i) {
                                let dot = (r * 0.36).max(px(1.5));
                                w.paint_quad(
                                    fill(
                                        Bounds::new(p - point(dot, dot), size(dot * 2., dot * 2.)),
                                        style.pin,
                                    )
                                    .corner_radii(dot),
                                );
                            }
                            if hot || (hover.is_none() && opacity > 0.01) {
                                candidates.offer(i, hover == Some(i), n.pinned, sources(i));
                            }
                        }
                        let mut placed = Vec::new();
                        for i in candidates.ordered() {
                            let hot = hover == Some(i) || highlighted[i];
                            let focused = hover == Some(i);
                            let node = &index.nodes[data.nodes[i].id];
                            let original = labels::name(node, focused);
                            let mut name = original.clone();
                            let mut color = if hot { style.hot_text } else { style.text };
                            if !hot {
                                color.a *= opacity;
                            }
                            let shape = |text: &str| {
                                let mut run = w.text_style().to_run(text.len());
                                run.color = color.into();
                                w.text_system().shape_line(
                                    text.to_owned().into(),
                                    px(12.),
                                    &[run],
                                    None,
                                )
                            };
                            let mut line = shape(&name);
                            let full_width = f32::from(line.width).max(1.);
                            let height = px(16.);
                            let mut rect = None;
                            let mut available = f32::from(b.size.width);
                            for attempt in 0..=4 {
                                if line.width <= px(available) {
                                    rect = labels::place(
                                        b,
                                        overlay,
                                        points[i],
                                        node_radius(i, hot),
                                        line.width,
                                        height,
                                        &placed,
                                        historical.is_none().then_some(&*painted),
                                    );
                                    if rect.is_some() || !focused {
                                        break;
                                    }
                                }
                                if attempt == 4 || available < 12. || name == "…" {
                                    break;
                                }
                                if line.width <= px(available) {
                                    available = f32::from(line.width) * 0.7;
                                } else if attempt > 0 {
                                    available *= 0.85;
                                }
                                name = labels::shorten(&original, available / full_width);
                                line = shape(&name);
                            }
                            let Some(rect) = rect else { continue };
                            if line
                                .paint(rect.origin, height, TextAlign::Left, None, w, cx)
                                .is_ok()
                            {
                                placed.push(rect);
                                if historical.is_none() {
                                    painted.labels.insert(
                                        i,
                                        labels::Label {
                                            text: name,
                                            bounds: rect,
                                            opacity: color.a,
                                        },
                                    );
                                }
                            }
                        }
                    },
                )
                .size_full(),
            )
            .context_menu(move |menu, w, cx| Self::graph_context_menu(&desk, id, menu, w, cx))
    }
}
