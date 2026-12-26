use super::*;
mod colors;
mod gesture;
pub(super) mod mcp;
mod sliders;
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
    fn new(group: Group, w: &mut Window, cx: &mut Context<Desk>) -> Self {
        Self {
            color: group.color,
            input: cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("Путь или запрос")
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
    Depth(i32),
    Fit,
    Zoom(f32),
    Value(usize, f32),
    ResetParameters(bool),
    Refresh,
    Animate,
    AddGroup,
    RemoveGroup(usize),
    MoveGroup(usize, bool),
    ClearPins,
}
pub(super) struct Graph {
    pub index: Option<Arc<Index>>,
    snapshot: Option<Arc<vault::graph::Snapshot>>,
    dirty: bool,
    pub layout: Arc<Layout>,
    pub options: Options,
    cancel: Arc<AtomicBool>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    pub query: Entity<InputState>,
    inputs: Vec<GroupInput>,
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
    pub(super) fn state(&self, active: bool, cx: &App) -> vault::GraphState {
        let mut options = self.options.clone();
        options.query = self.query.read(cx).value().to_string();
        vault::GraphState {
            active,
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
        if !self.guard_file_edit(cx) {
            return;
        }
        if !self.sync(w, cx) {
            return;
        }
        self.leave_base();
        self.leave_board();
        self.focus_saved_graph(w, cx);
    }
    fn focus_saved_graph(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(g) = self.graph_tab.take() {
            g.query.update(cx, |q, cx| q.focus(w, cx));
            self.graph = Some(g);
            self.build_graph(true, cx)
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
        self.leave_base();
        self.leave_board();
        self.leave_graph();
        if let Some(g) = &mut self.graph_tab {
            g.options.local = anchor;
            self.focus_saved_graph(w, cx);
            return;
        }
        self.right = true;
        self.restore_graph(
            vault::GraphState {
                active: true,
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
            },
            w,
            cx,
        )
    }
    pub(super) fn restore_graph(
        &mut self,
        state: vault::GraphState,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Путь, tag: или file:")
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
            .map(|group| GroupInput::new(group, w, cx))
            .collect();
        let graph = Graph {
            index: None,
            snapshot: None,
            dirty: true,
            layout: Arc::default(),
            options: state.options,
            cancel: Arc::default(),
            bounds: Rc::default(),
            query,
            inputs,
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
            arrows: state.arrows,
            radius: state.radius,
            thickness: state.thickness,
            fade: state.fade,
            hover: None,
            loading: true,
            frame: usize::MAX,
        };
        if state.active {
            graph.query.update(cx, |q, cx| q.focus(w, cx));
            self.graph = Some(graph);
            self.build_graph(true, cx)
        } else {
            self.graph_tab = Some(graph);
        }
    }
    pub(super) fn graph_watch(&self) -> Option<Arc<vault::graph::Snapshot>> {
        self.graph
            .as_ref()
            .filter(|g| !g.loading && g.error.is_none())?
            .snapshot
            .clone()
    }
    pub(super) fn build_graph(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let Some(g) = &mut self.graph else { return };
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
        self.status = "Построение графа…".into();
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
                let previous = previous.filter(|p| p.rules == rules);
                let selection = if let Some(p) = &previous
                    && p.options.query == options.query
                    && p.groups
                        .iter()
                        .map(|g| &g.query)
                        .eq(groups.iter().map(|g| &g.query))
                {
                    p.selection.clone()
                } else {
                    Arc::new(index.select(&v, &options.query, &groups, &excluded, cancelled)?)
                };
                let layout = if previous.as_ref().is_some_and(|p| p.options == options) {
                    last_layout
                } else {
                    Arc::new(index.layout_selected(&options, &excluded, &selection, cancelled))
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
                    counts,
                });
                Ok((index, layout, rebuilt, applied))
            });
            (flag, result)
        });
        cx.spawn(async move |this, cx| {
            let (flag, result) = job.await;
            let _ = this.update(cx, |s, cx| {
                let Some(g) = &mut s.graph else { return };
                if !Arc::ptr_eq(&g.cancel, &flag) {
                    return;
                }
                g.loading = false;
                g.pending = None;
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
                        g.applied = Some(applied);
                        s.status = format!(
                            "Узлов · {}    Связей · {}",
                            layout.nodes.len(),
                            layout.edges.len()
                        );
                        if let Some(snapshot) = rebuilt {
                            s.status.push_str(&format!(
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
                        s.status = e
                    }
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
            Local => {
                o.local = if o.local.is_some() {
                    None
                } else {
                    self.tabs.get(self.active).map(|t| t.n.path.clone())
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
            MoveGroup(i, down) => {
                let other = if down { i + 1 } else { i.saturating_sub(1) };
                if i >= g.inputs.len() || other >= g.inputs.len() {
                    return;
                }
                g.inputs.swap(i, other);
            }
            ClearPins => g.options.pins.clear(),
            Refresh => g.snapshot = None,
        }
        self.build_graph(matches!(c, Refresh), cx);
    }
    pub(super) fn graph_view(&self, g: &Graph, cx: &Context<Self>) -> impl IntoElement {
        use Control::*;
        let mut panel = div()
            .id("graph-options")
            .border_l_1()
            .border_color(self.chrome_line())
            .w(px(235.))
            .flex_none()
            .h_full()
            .bg(self.panel())
            .p_2()
            .overflow_y_scroll();
        let button =
            |id, label: String, action| self.btn(70000 + id, label, Cmd::GraphControl(action), cx);
        let o = &g.options;
        panel = panel.child(button(
            0,
            if o.local.is_some() {
                "Глобальный граф"
            } else {
                "Локальный граф"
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
                        .child(format!("Глубина {}", o.depth))
                        .child(button(2, "+".into(), Depth(1))),
                );
            for (j, (label, on, action)) in [
                ("Входящие ссылки", o.incoming, Incoming),
                ("Исходящие ссылки", o.outgoing, Outgoing),
                ("Связи одного уровня", o.neighbor_links, NeighborLinks),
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
        }
        for (i, title) in ["Фильтры", "Группы", "Отображение", "Силы"]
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
                    ("Теги", o.tags, Tags),
                    ("Вложения", o.attachments, Assets),
                    ("Только созданные", o.existing_only, Existing),
                    ("Изолированные", o.orphans, Orphans),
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
                        "Первое совпадение задаёт цвет. Нажмите на круг, чтобы сменить цвет.",
                    ));
                for (j, group) in g.inputs.iter().enumerate() {
                    let count = g
                        .applied
                        .as_ref()
                        .filter(|a| a.groups == g.requested)
                        .and_then(|a| a.counts.get(j))
                        .map_or_else(|| "…".into(), |n| n.to_string());
                    let id = 100 + j * 4;
                    let group_id = group.input.entity_id();
                    let hex = format!("Цвет группы · #{:06X}", group.color);
                    panel = panel.child(
                        div()
                            .py_1()
                            .child(Input::new(&group.input))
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
                                    .when(j > 0, |d| {
                                        d.child(button(id, "↑".into(), MoveGroup(j, false)))
                                    })
                                    .when(j + 1 < g.inputs.len(), |d| {
                                        d.child(button(id + 1, "↓".into(), MoveGroup(j, true)))
                                    })
                                    .child(button(id + 2, "×".into(), RemoveGroup(j))),
                            )
                            .children(self.graph_color_editor(g, group_id, cx)),
                    );
                }
                if g.inputs.len() < Group::LIMIT {
                    panel = panel.child(button(90, "+ Добавить группу".into(), AddGroup))
                }
            } else {
                if i == 2 {
                    panel = panel.child(div().px_2().text_xs().child("Перетащите узел, чтобы закрепить. Правая кнопка меняет закрепление. Shift + клик выделяет соседей."))

                        .child(button(
                            3,
                            format!("{}  Стрелки", if g.arrows { "☑" } else { "☐" }),
                            Directions,
                        ))
                        .child(button(
                            8,
                            if g.frame < g.layout.frames.len() {
                                "Остановить"
                            } else {
                                "Запустить анимацию"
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
                .child(button(4, "−".into(), Zoom(0.8)))
                .child(button(5, "+".into(), Zoom(1.25)))
                .child(button(6, "Вписать".into(), Fit))
                .child(button(7, "Обновить".into(), Refresh))
                .when(!o.pins.is_empty(), |d| {
                    d.child(button(
                        9,
                        format!("Открепить все ({})", o.pins.len()),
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
                    .child(button(9, "Снять выделение".into(), ClearFocus))
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .child(format!("Связей {} · {}", n.degree, node.path)),
                    ),
            );
        }
        if g.loading {
            content = content.child(div().px_3().text_color(self.accent()).child("Расчёт…"))
        } else if g.layout.nodes.is_empty() {
            content = content.child(div().p_3().child("Нет узлов для отображения"))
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
                "Фильтр не смог прочитать файлов · {}",
                active.selection.skipped
            )));
        }
        if let Some(snapshot) = &g.snapshot
            && let Some(message) = &snapshot.first_error
        {
            let warning = format!(
                "Граф неполный · пропущено файлов {} · {}. После исправления нажмите «Обновить».",
                snapshot.skipped, message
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
        div()
            .flex()
            .size_full()
            .child(content)
            .when(self.right, |d| d.child(panel))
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
    fn graph_canvas(&self, g: &Graph, index: Arc<Index>, cx: &Context<Self>) -> impl IntoElement {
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
        div()
            .id("network")
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                if let Some(g) = &mut s.graph {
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
                cx.listener(|s, e: &MouseDownEvent, _, _| {
                    if let Some(g) = &mut s.graph {
                        g.begin(e.position)
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, e: &MouseDownEvent, _, cx| s.graph_pin(e.position, cx)),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                if let Some(g) = &mut s.graph {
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
                cx.listener(|s, e: &MouseUpEvent, w, cx| s.finish_graph_drag(e, w, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    if let Some(g) = &mut s.graph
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
                                rgb(active.groups[j].color)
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
