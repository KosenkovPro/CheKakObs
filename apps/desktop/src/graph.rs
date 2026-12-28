use super::*;
mod colors;
mod connections;
pub(crate) mod editor;
mod gesture;
mod group_order;
pub(crate) use group_order::dragging_group;
pub(super) mod mcp;
pub(crate) mod missing;
mod navigation;
mod sliders;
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
struct Applied {
    options: Options,
    rules: String,
    groups: Vec<Group>,
    selection: Arc<Selection>,
    counts: Vec<usize>,
    connections: Arc<connections::Connections>,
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
    Directions,
    Local,
    FollowNote(bool),
    Depth(i32),
    Fit,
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
    pub(crate) tab_pinned: bool,
    pub(crate) group: std::sync::Weak<()>,
    pub index: Option<Arc<Index>>,
    snapshot: Option<Arc<vault::graph::Snapshot>>,
    dirty: bool,
    pub layout: Arc<Layout>,
    pub options: Options,
    follow_note: bool,
    follow_editor: Option<usize>,
    cancel: Arc<AtomicBool>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    pub query: Entity<InputState>,
    inputs: Vec<GroupInput>,
    group_scroll: ScrollHandle,
    group_motion: drag_scroll::Motion,
    color_edit: Option<colors::ColorEdit>,
    requested: Vec<Group>,
    applied: Option<Arc<Applied>>,
    error: Option<String>,
    sections: [bool; 4],
    sliders: sliders::Sliders,
    zoom: f32,
    pan: Point<Pixels>,
    drag: Option<gesture::Drag>,
    pending: Option<(usize, Point<Pixels>)>,
    focused: Option<usize>,
    link_offset: Option<usize>,
    arrows: bool,
    radius: f32,
    thickness: f32,
    fade: f32,
    hover: Option<usize>,
    loading: bool,
    frame: usize,
}
impl Drop for Graph {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed)
    }
}
impl Graph {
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
        self.focused = None;
        self.link_offset = None;
        self.hover = None;
        self.pan = Point::default();
        true
    }

    pub(crate) fn tab_key(&self) -> String {
        format!("tab-{:?}", self.query.entity_id())
    }

    pub(super) fn state(&self, active: bool, cx: &App) -> vault::GraphState {
        let mut options = self.options.clone();
        options.query = self.query.read(cx).value().to_string();
        vault::GraphState {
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
        let node = &self.layout.nodes[i];
        let (x, y) = self
            .layout
            .frames
            .get(self.frame)
            .map_or((node.x, node.y), |f| f[i]);
        let scale = self.scale(b);
        b.center() + self.pan + point(px(x * scale), px(y * scale))
    }
    fn scale(&self, b: Bounds<Pixels>) -> f32 {
        self.zoom * 0.39 * f32::from(b.size.width.min(b.size.height)) / self.layout.extent.max(1.)
    }
    fn hit(&self, pos: Point<Pixels>) -> Option<usize> {
        let bounds = self.bounds.get();
        let mut nearest = None;
        let mut best = 14. * self.radius;
        for i in 0..self.layout.nodes.len() {
            let d = self.position(bounds, i) - pos;
            let distance = f32::from(d.x).hypot(f32::from(d.y));
            if distance < best {
                nearest = Some(i);
                best = distance
            }
        }
        nearest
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
        let Some(g) = self.graph_by_id(id) else { return false };
        let active = self.graph_active(id);
        let visible = self.graph_visible(id);
        let owner = self.graph_owner(g);
        let place = remember.then(|| reopen::Place::graph(self, g));
        let neighbor = if visible {
            let mut ids = self.graph_tabs()
                .filter(|item| Arc::ptr_eq(&self.graph_owner(item), &owner))
                .map(|item| item.query.entity_id());
            let mut previous = None;
            while let Some(candidate) = ids.next() {
                if candidate == id {
                    break;
                }
                previous = Some(candidate);
            }
            ids.next().or(previous)
        } else {
            None
        };
        let Some(graph) = self.take_graph(id) else { return false };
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
                .chain(self.grid.branches.iter_mut().map(|(_, p)| &mut p.branch_links))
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
    fn focus_saved_graph(&mut self, visible: bool, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut g) = self.graph_tab.take() {
            let changed = g.follow_center(
                self.graph_bound_note(g.follow_editor)
                    .map(|t| t.n.path.as_str()),
                cx,
            );
            g.group = Arc::downgrade(&self.main_links[0].group);
            g.query.update(cx, |q, cx| q.focus(w, cx));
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
        self.right = true;
        self.open_graph_tab(Self::initial_graph(anchor, false), w, cx)
    }

    fn initial_graph(anchor: Option<String>, follow_note: bool) -> vault::GraphState {
        vault::GraphState {
            tab_pinned: false,
            active: true,
            follow_note,
            follow_editor: None,
            options: Options {
                local: anchor,
                ..Default::default()
            },
            colors: String::new(),
            groups: vec![],
            sections: [true, false, false, false],
            zoom: 1.,
            pan: [0.; 2],
            arrows: false,
            radius: 1.,
            thickness: 1.,
            fade: 0.,
        }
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
            graph.query.update(cx, |q, cx| q.focus(w, cx));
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
                .placeholder(self.appearance.language.text("Путь, tag: или file:", "Path, tag: or file:"))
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
            tab_pinned: state.tab_pinned,
            group: Arc::downgrade(&self.main_links[0].group),
            index: None,
            snapshot: None,
            dirty: true,
            layout: Arc::default(),
            options: state.options,
            follow_note: state.follow_note,
            follow_editor: state.follow_editor,
            cancel: Arc::default(),
            bounds: Rc::default(),
            query,
            inputs,
            group_scroll: ScrollHandle::new(),
            group_motion: Default::default(),
            color_edit: None,
            requested: vec![],
            applied: None,
            error: None,
            sections: state.sections,
            sliders,
            zoom: state.zoom,
            pan: point(px(state.pan[0]), px(state.pan[1])),
            drag: None,
            pending: None,
            focused: None,
            link_offset: None,
            arrows: state.arrows,
            radius: state.radius,
            thickness: state.thickness,
            fade: state.fade,
            hover: None,
            loading: true,
            frame: usize::MAX,
        }
    }
    pub(super) fn graph_watch(&self) -> Option<Arc<vault::graph::Snapshot>> {
        self.graph
            .as_ref()
            .filter(|g| !g.loading && g.error.is_none())?
            .snapshot
            .clone()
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
        g.options.query = g.query.read(cx).value().to_string();
        g.cancel.store(true, Ordering::Relaxed);
        g.cancel = Arc::default();
        g.sliders.applied();
        g.loading = true;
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
        let v = self.v.clone();
        if self.graph_active(id) {
            self.status = "Построение графа…".into();
        }
        let rules = self.workspace.search.excluded.clone();
        let job = cx.background_executor().spawn(async move {
            let cancelled = || flag.load(Ordering::Relaxed);
            let result = vault::Exclusions::parse(&rules).and_then(|excluded| {
                let (index, rebuilt) = if let Some(index) = existing {
                    (index, None)
                } else {
                    let (index, next) = v.graph_snapshot(snapshot.as_deref(), cancelled)?;
                    (Arc::new(index), Some(Arc::new(next)))
                };
                let previous = previous.filter(|p| p.rules == rules && p.selection.belongs_to(&index, &v));
                let selection = if let Some(p) = &previous
                    && p.selection.skipped == 0
                    && p.options.query == options.query
                    && p.groups
                        .iter()
                        .map(|g| &g.query)
                        .eq(groups.iter().map(|g| &g.query))
                {
                    p.selection.clone()
                } else {
                    Arc::new(index.select_cached(
                        &v, &options.query, &groups, &excluded,
                        previous.as_ref().map(|p| p.selection.as_ref()), cancelled,
                    )?)
                };
                let (layout, connections) = if let Some(p) = previous.as_ref().filter(|p| p.options == options
                    && (Arc::ptr_eq(&selection, &p.selection) || p.selection.same_visibility(&selection))) {
                    (last_layout, p.connections.clone())
                } else {
                    let layout = Arc::new(index.layout_selected(&options, &excluded, &selection, cancelled));
                    let connections = Arc::new(connections::Connections::build(&index, &layout, cancelled)?);
                    (layout, connections)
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
                    counts,
                });
                Ok((index, layout, rebuilt, applied))
            });
            (flag, result)
        });
        cx.spawn(async move |this, cx| {
            let (flag, result) = job.await;
            let _ = this.update(cx, |s, cx| {
                let Some(g) = s.graph_by_id_mut(id) else {
                    return;
                };
                if !Arc::ptr_eq(&g.cancel, &flag) || flag.load(Ordering::Relaxed) {
                    return;
                }
                g.loading = false;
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
                        if g.focused.is_none() {
                            g.link_offset = None;
                        } else if !Arc::ptr_eq(&layout, &g.layout) && g.link_offset.is_some() {
                            g.link_offset = Some(0);
                        }
                        g.applied = Some(applied);
                        status = format!(
                            "Узлов · {}    Связей · {}",
                            layout.nodes.len(),
                            layout.edges.len()
                        );
                        if let Some(snapshot) = rebuilt {
                            status.push_str(&format!(
                                "    Прочитано · {}    Из кэша · {}",
                                snapshot.reads, snapshot.reused
                            ));
                            g.snapshot = Some(snapshot);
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
    pub(super) fn poll_graph(&mut self, cx: &mut Context<Self>) {
        let Some(g) = &mut self.graph else { return };
        if g.inputs.iter().any(|g| g.input.read(cx).is_composing())
            || g.query.read(cx).is_composing()
        {
            return;
        }
        let term = g.query.read(cx).value();
        if g.sliders.due()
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
            Directions => {
                g.arrows = !g.arrows;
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
            Depth(d) => o.depth = (o.depth as i32 + d).clamp(1, 10) as usize,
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
                if g.layout.frames.is_empty() {
                    self.status = "Для анимации оставьте от 1 до 5000 узлов".into();
                    return;
                }
                if g.frame < g.layout.frames.len() {
                    g.frame = usize::MAX;
                    return;
                }
                g.frame = 0;
                let flag = g.cancel.clone();
                cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(20))
                            .await;
                        if !this
                            .update(cx, |s, cx| {
                                let Some(graph) = &mut s.graph else {
                                    return false;
                                };
                                if !Arc::ptr_eq(&flag, &graph.cancel)
                                    || graph.frame >= graph.layout.frames.len()
                                {
                                    return false;
                                }
                                graph.frame += 1;
                                cx.notify();
                                graph.frame < graph.layout.frames.len()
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
                if from == to || from >= g.inputs.len() || to >= g.inputs.len() || !g.can_move_group(cx) {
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
        let swapped = self.workspace.swapped_sidebars;
        let mut panel = div()
            .id("graph-options")
            .when(swapped, |p| p.border_r_1()).when(!swapped, |p| p.border_l_1())
            .border_color(self.chrome_line())
            .w(px(235.))
            .max_w_full()
            .flex_none()
            .h_full()
            .bg(self.panel())
            .p_2()
            .overflow_y_scroll();
        panel = g.scroll_groups(panel);
        let button =
            |id, label: String, action| self.btn(70000 + id, label, Cmd::GraphControl(action), cx);
        let o = &g.options;
        if self.split.is_some() {
            panel =
                panel.child(self.btn(70091, lang.text("Скрыть настройки графа", "Hide graph settings").into(), Cmd::ToggleRight, cx));
        }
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
        if let Some(path) = &o.local {
            panel = panel
                .child(div().px_3().text_xs().child(path.clone()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(button(1, "−".into(), Depth(-1)))
                        .child(format!("{} {}", lang.text("Глубина", "Depth"), o.depth))
                        .child(button(2, "+".into(), Depth(1))),
                );
            for (j, (label, on, action)) in [
                (lang.text("Входящие ссылки", "Incoming links"), o.incoming, Incoming),
                (lang.text("Исходящие ссылки", "Outgoing links"), o.outgoing, Outgoing),
                (lang.text("Связи одного уровня", "Neighbor links"), o.neighbor_links, NeighborLinks),
                (
                    lang.text("Следовать за заметкой", "Follow active note"),
                    g.follow_note,
                    FollowNote(!g.follow_note),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                panel = panel.child(button(
                    15 + j,
                    format!("{}  {label}", if on { "☑" } else { "☐" }),
                    action,
                ));
            }
            if g.follow_note {
                panel = panel.child(self.graph_source_menu(g, cx));
            }
        }
        for (i, title) in [lang.text("Фильтры", "Filters"), lang.text("Группы", "Groups"), lang.text("Отображение", "Display"), lang.text("Силы", "Forces")]
            .iter()
            .enumerate()
        {
            panel = panel.child(div().text_color(self.accent()).child(button(
                10 + i,
                format!("{}  {title}", if g.sections[i] { "▾" } else { "▸" }),
                Section(i),
            )));
            if !g.sections[i] {
                continue;
            }
            if i == 0 {
                panel = panel.child(Input::new(&g.query));
                for (j, (label, on, c)) in [
                    (lang.text("Теги", "Tags"), o.tags, Tags),
                    (lang.text("Вложения", "Attachments"), o.attachments, Assets),
                    (lang.text("Только созданные", "Existing files only"), o.existing_only, Existing),
                    (lang.text("Изолированные", "Orphans"), o.orphans, Orphans),
                ]
                .into_iter()
                .enumerate()
                {
                    panel = panel.child(button(
                        20 + j,
                        format!("{}  {label}", if on { "☑" } else { "☐" }),
                        c,
                    ))
                }
            } else if i == 1 {
                panel =
                    panel.child(div().px_2().text_xs().child(
                        lang.text("Первое совпадение задаёт цвет. Нажмите на круг, чтобы сменить цвет.", "The first matching group sets the color. Click the circle to change it."),
                    ));
                let rows = g.group_order();
                let movable = g.can_move_group(cx);
                for (j, group) in g.inputs.iter().enumerate() {
                    let count = g
                        .applied
                        .as_ref()
                        .filter(|a| a.groups == g.requested)
                        .and_then(|a| a.counts.get(j))
                        .map_or_else(|| "…".into(), |n| n.to_string());
                    let group_id = group.input.entity_id();
                    let hex = format!("{} · #{:06X}", lang.text("Цвет группы", "Group color"), group.color);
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
                            .children(self.graph_color_editor(g, group_id, cx)),
                    );
                }
                if g.inputs.len() < Group::LIMIT {
                    panel = panel.child(button(90, lang.text("+ Добавить группу", "+ Add group").into(), AddGroup))
                }
            } else {
                if i == 2 {
                    panel = panel.child(div().px_2().text_xs().child(lang.text("Перетащите узел, чтобы закрепить. Правая кнопка меняет закрепление. Shift + клик выделяет соседей.", "Drag a node to pin it. Right-click to toggle pinning. Shift-click to highlight neighbors.")))

                        .child(button(
                            3,
                            format!("{}  {}", if g.arrows { "☑" } else { "☐" }, lang.text("Стрелки", "Arrows")),
                            Directions,
                        ))
                        .child(button(
                            8,
                            if g.frame < g.layout.frames.len() {
                                lang.text("Остановить", "Stop")
                            } else {
                                lang.text("Запустить анимацию", "Start animation")
                            }
                            .into(),
                            Animate,
                        ))
                }
                panel = g.parameter_panel(panel, i == 3, self, cx);
            }
        }
        let mut content = div().flex().flex_col().flex_1().min_w_0().h_full().child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .when(self.split.is_some() && !self.right, |d| {
                    d.child(self.btn(70092, lang.text("Настройки графа", "Graph settings").into(), Cmd::ToggleRight, cx))
                })
                .child(button(4, "−".into(), Zoom(0.8)))
                .child(button(5, "+".into(), Zoom(1.25)))
                .child(button(6, lang.text("Вписать", "Fit to view").into(), Fit))
                .child(button(7, lang.text("Обновить", "Refresh").into(), Refresh))
                .when(!o.pins.is_empty(), |d| {
                    d.child(button(
                        9,
                        format!("{} ({})", lang.text("Открепить все", "Unpin all"), o.pins.len()),
                        ClearPins,
                    ))
                }),
        );
        if let Some(i) = g.focused
            && let Some(n) = g.layout.nodes.get(i)
            && let Some(node) = g.index.as_ref().and_then(|index| index.nodes.get(n.id))
        {
            content = content.child(
                div()
                    .flex()
                    .items_center()
                    .px_3()
                    .child(button(95, lang.text("Снять выделение", "Clear selection").into(), ClearFocus))
                    .when(node.kind == Kind::Note && !g.loading, |row| {
                        row.child(self.graph_note_menu(g, i, node.path.clone(), cx))
                    })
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
                                .aria_label(lang.text("Создать заметку по ссылке", "Create note from link"))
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
                            .text_xs()
                            .truncate()
                            .child(format!("{} {} · {}", lang.text("Связей", "Links"), n.degree, node.path)),
                    ),
            );
        }
        content = content.children(self.graph_links(g, cx));
        if g.loading {
            content = content.child(div().px_3().text_color(self.accent()).child(lang.text("Расчёт…", "Calculating…")))
        } else if g.layout.nodes.is_empty() {
            content = content.child(div().p_3().child(lang.text("Нет узлов для отображения", "No nodes to display")))
        }
        if let Some(error) = &g.error {
            content = content.child(
                div()
                    .px_3()
                    .text_xs()
                    .text_color(self.accent())
                    .child(error.clone()),
            );
        }
        if let Some(active) = &g.applied
            && active.selection.skipped > 0
        {
            content = content.child(div().px_3().text_xs().child(format!(
                "{} · {}", lang.text("Фильтр не смог прочитать файлов", "Files the filter could not read"),
                active.selection.skipped
            )));
        }
        if let Some(snapshot) = &g.snapshot
            && let Some(message) = &snapshot.first_error
        {
            let warning = format!(
                "{} {} · {}. {}",
                lang.text("Граф неполный · пропущено файлов", "Incomplete graph · files skipped"), snapshot.skipped, message,
                lang.text("После исправления нажмите «Обновить».", "Click Refresh after resolving the issue.")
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
        // Avoid reducing a narrow split's graph canvas to zero. Overlay
        // controls in a split, leaving pan and zoom anchored to the canvas.
        div()
            .relative()
            .flex()
            .size_full()
            .overflow_hidden()
            .when(swapped, |d| d.flex_row_reverse())
            .child(content)
            .when(self.right, |d| {
                d.child(panel.when(self.split.is_some(), |p| {
                    p.absolute().top_0().when(swapped, |p| p.left_0()).when(!swapped, |p| p.right_0()).occlude()
                }))
            })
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
        if let Some(message) = g.error.as_ref() {
            area = area.child(div().px_3().py_1().child(message.clone()));
        }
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
                    .when(g.loading, |d| d.child("Построение графа…"))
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
        let bounds = g.bounds.clone();
        let data = g.layout.clone();
        let light = self.appearance.light;
        let accent = self.accent();
        let frame = g.frame;
        let (zoom, pan, hover, arrows, radius, thickness, fade) = (
            g.zoom,
            g.pan,
            g.hover,
            g.arrows,
            g.radius,
            g.thickness,
            g.fade,
        );
        let moving = g.moving_node().or(g.pending);
        let hover = moving.map(|(i, _)| i).or(g.focused).or(hover);
        let applied = g.applied.clone();
        let preview = if self.right { g.color_preview(cx) } else { None };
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
                    let offset = e.position - g.bounds.get().center();
                    g.pan = offset - (offset - g.pan) * (next / g.zoom);
                    g.zoom = next;
                    cx.notify()
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    if s.activate_graph_canvas(id, w, cx)
                        && let Some(g) = s.graph_by_id_mut(id)
                    {
                        g.begin(e.position)
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    if s.activate_graph_canvas(id, w, cx) {
                        s.graph_pin(e.position, cx)
                    }
                }),
            )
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
                        let scale =
                            zoom * 0.39 * f32::from(b.size.width.min(b.size.height)) / data.extent;
                        let origin = b.center() + pan;
                        let points = data
                            .nodes
                            .iter()
                            .enumerate()
                            .map(|(i, n)| {
                                let (x, y) = data.frames.get(frame).map_or((n.x, n.y), |f| f[i]);
                                let pos = origin + point(px(x * scale), px(y * scale));
                                if let Some((id, delta)) = moving
                                    && id == i
                                {
                                    pos + delta
                                } else {
                                    pos
                                }
                            })
                            .collect::<Vec<_>>();
                        let node_radius = |i: usize, hot: bool| {
                            let size_factor = if data.nodes.len() > 1000 && !hot {
                                0.42
                            } else {
                                1.
                            };
                            px((5. + (data.nodes[i].degree as f32).sqrt().min(9.))
                                * radius
                                * size_factor)
                        };
                        let mut highlighted = vec![false; points.len()];
                        if let Some(focus) = hover {
                            for &(a, z, _) in &data.edges {
                                if a == focus || z == focus {
                                    highlighted[a] = true;
                                    highlighted[z] = true;
                                }
                            }
                        }
                        let mut edges = PathBuilder::stroke(px(thickness));
                        let mut active = PathBuilder::stroke(px(thickness + 0.7));
                        let mut drawn = 0;
                        for &(a, z, _) in &data.edges {
                            let hot = hover == Some(a) || hover == Some(z);
                            let (p, q) = (points[a], points[z]);
                            if !hot && (drawn >= 25000 || (!b.contains(&p) && !b.contains(&q))) {
                                continue;
                            }
                            let line = if hot { &mut active } else { &mut edges };
                            line.move_to(p);
                            line.line_to(q);
                            drawn += 1;
                            if arrows {
                                let d = q - p;
                                let len = f32::from(d.x).hypot(f32::from(d.y)).max(1.);
                                let u = d * (1. / len);
                                let perp = point(-u.y, u.x);
                                let tip = f32::from(node_radius(z, hot || highlighted[z]));
                                if len
                                    <= tip + 7. + f32::from(node_radius(a, hot || highlighted[a]))
                                {
                                    continue;
                                }
                                let end = q - u * tip;
                                line.move_to(end - u * 7. + perp * 4.);
                                line.line_to(end);
                                line.line_to(end - u * 7. - perp * 4.);
                            }
                        }
                        if let Ok(path) = edges.build() {
                            let color = match (light, hover.is_some()) {
                                (true, false) => 0xc8c8cc,
                                (true, true) => 0xe9e9eb,
                                (false, false) => 0x48484c,
                                (false, true) => 0x303034,
                            };
                            w.paint_path(path, rgb(color))
                        }
                        if let Ok(path) = active.build() {
                            w.paint_path(path, accent)
                        }
                        let mut labels = 0;
                        let mut occupied = std::collections::HashSet::new();
                        for (i, p) in points.into_iter().enumerate() {
                            if !b.contains(&p) {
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
                            let color = if hot {
                                accent
                            } else if let Some(active) = &applied
                                && let Some(j) = active.selection.group_ids[n.id]
                            {
                                rgb(preview.filter(|(i, _)| *i == j)
                                    .map_or(active.groups[j].color, |(_, color)| color))
                            } else {
                                rgb(match node.kind {
                                    Kind::Note => {
                                        if light {
                                            0x66666b
                                        } else {
                                            0xb3b3b8
                                        }
                                    }
                                    Kind::Missing => {
                                        if light {
                                            0xb0b0b4
                                        } else {
                                            0x646469
                                        }
                                    }
                                    Kind::Tag => {
                                        if light {
                                            0x208377
                                        } else {
                                            0x68dccc
                                        }
                                    }
                                    Kind::Canvas => {
                                        if light {
                                            0xa6691b
                                        } else {
                                            0xf2bc74
                                        }
                                    }
                                    Kind::Attachment => {
                                        if light {
                                            0x3479ac
                                        } else {
                                            0x83b9ef
                                        }
                                    }
                                })
                            };
                            let mut color = color;
                            if hover.is_some() && !hot {
                                color.a = 0.36;
                            }
                            let r = node_radius(i, hot);
                            w.paint_quad(
                                fill(Bounds::new(p - point(r, r), size(r * 2., r * 2.)), color)
                                    .corner_radii(r),
                            );
                            if n.pinned || moving.is_some_and(|(id, _)| id == i) {
                                let dot = (r * 0.36).max(px(1.5));
                                w.paint_quad(
                                    fill(
                                        Bounds::new(p - point(dot, dot), size(dot * 2., dot * 2.)),
                                        rgb(if light { 0xffffff } else { 0x19191c }),
                                    )
                                    .corner_radii(dot),
                                );
                            }
                            if (hover.is_some() && !hot)
                                || (hover != Some(i)
                                    && (labels >= 160 || (!hot && (zoom < fade || scale < 0.24))))
                            {
                                continue;
                            }
                            let label = if hover == Some(i) || node.kind == Kind::Tag {
                                node.path.as_str()
                            } else {
                                node.path.rsplit('/').next().unwrap_or(&node.path)
                            };
                            let name = label.trim_end_matches(".md").replace(['\n', '\r'], " ");
                            let mut run = w.text_style().to_run(name.len());
                            run.color = rgb(if light {
                                0x353538
                            } else if hot {
                                0xffffff
                            } else {
                                0xcacacd
                            })
                            .into();
                            let line =
                                w.text_system()
                                    .shape_line(name.into(), px(12.), &[run], None);
                            let x = (p.x - line.width * 0.5)
                                .max(b.origin.x)
                                .min((b.origin.x + b.size.width - line.width).max(b.origin.x));
                            let _ = line.paint(
                                point(x, p.y + r + px(3.)),
                                px(16.),
                                TextAlign::Left,
                                None,
                                w,
                                cx,
                            );
                            labels += 1;
                        }
                    },
                )
                .size_full(),
            )
    }
}
