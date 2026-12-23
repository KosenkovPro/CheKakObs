use super::*;
use std::{
    cell::Cell,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};
use vault::graph::{Index, Kind, Layout, Options};

#[derive(Clone, Copy)]
pub(super) enum Control {
    Section(usize),
    Tags,
    Assets,
    Existing,
    Orphans,
    Directions,
    Local,
    Depth(i32),
    Fit,
    Zoom(f32),
    Value(usize, f32),
    Refresh,
    Animate,
}
pub(super) struct Graph {
    pub index: Option<Arc<Index>>,
    pub layout: Arc<Layout>,
    pub options: Options,
    cancel: Arc<AtomicBool>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    pub query: Entity<InputState>,
    group: Entity<InputState>,
    colors: String,
    sections: [bool; 4],
    zoom: f32,
    pan: Point<Pixels>,
    drag: Option<(Point<Pixels>, Point<Pixels>)>,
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
            colors: self.group.read(cx).value().to_string(),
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
        let scale =
            self.zoom * 0.39 * f32::from(b.size.width.min(b.size.height)) / self.layout.extent;
        b.center() + self.pan + point(px(x * scale), px(y * scale))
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
            g.frame = usize::MAX;
            self.graph_tab = Some(g)
        }
    }
    pub(super) fn resume_graph(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.sync(w, cx) {
            return;
        }
        self.leave_base();
        self.leave_board();
        if let Some(g) = self.graph_tab.take() {
            g.query.update(cx, |q, cx| q.focus(w, cx));
            self.graph = Some(g);
            self.build_graph(true, cx)
        }
    }
    pub(super) fn show_graph(&mut self, local: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.sync(w, cx) {
            return;
        }
        let anchor = self.tabs.get(self.active).map(|t| t.n.path.clone());
        if local && anchor.is_none() {
            self.status = "Сначала откройте заметку".into();
            return;
        }
        self.leave_base();
        self.leave_board();
        self.leave_graph();
        if let Some(g) = &mut self.graph_tab {
            g.options.local = if local { anchor } else { None };
            self.resume_graph(w, cx);
            return;
        }
        self.right = true;
        self.restore_graph(
            vault::GraphState {
                active: true,
                options: Options {
                    local: if local { anchor } else { None },
                    ..Default::default()
                },
                colors: String::new(),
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
                .placeholder("Поиск по пути")
                .default_value(state.options.query.clone())
        });
        let group = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Пути через запятую")
                .default_value(state.colors.clone())
        });
        let graph = Graph {
            index: None,
            layout: Arc::default(),
            options: state.options,
            cancel: Arc::default(),
            bounds: Rc::default(),
            query,
            group,
            colors: state.colors,
            sections: state.sections,
            zoom: state.zoom,
            pan: point(px(state.pan[0]), px(state.pan[1])),
            drag: None,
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
    pub(super) fn build_graph(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let Some(g) = &mut self.graph else { return };
        g.cancel.store(true, Ordering::Relaxed);
        g.cancel = Arc::default();
        g.loading = true;
        g.frame = usize::MAX;
        g.hover = None;
        let flag = g.cancel.clone();
        let options = g.options.clone();
        let existing = if refresh { None } else { g.index.clone() };
        let v = self.v.clone();
        self.status = "Построение графа…".into();
        let rules = self.workspace.search.excluded.clone();
        let job = cx.background_executor().spawn(async move {
            let cancelled = || flag.load(Ordering::Relaxed);
            let result = vault::Exclusions::parse(&rules).and_then(|excluded| {
                existing
                    .map(Ok)
                    .unwrap_or_else(|| v.index_until(cancelled).map(Arc::new))
                    .map(|index| {
                        let layout = index.layout_filtered(&options, &excluded, cancelled);
                        (index, Arc::new(layout))
                    })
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
                match result {
                    Ok((index, layout)) => {
                        s.status = format!(
                            "Узлов · {}    Связей · {}",
                            layout.nodes.len(),
                            layout.edges.len()
                        );
                        g.index = Some(index);
                        g.layout = layout;
                        g.hover = None;
                    }
                    Err(e) => s.status = e,
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn poll_graph(&mut self, cx: &mut Context<Self>) {
        let Some(g) = &mut self.graph else { return };
        let colors = g.group.read(cx).value().to_string();
        if colors != g.colors {
            g.colors = colors;
            cx.notify()
        }
        if g.query.read(cx).is_composing() {
            return;
        }
        let term = g.query.read(cx).value().to_string();
        if term != g.options.query {
            g.options.query = term;
            self.build_graph(false, cx)
        }
    }
    pub(super) fn graph_control(&mut self, c: Control, cx: &mut Context<Self>) {
        use Control::*;
        let Some(g) = &mut self.graph else { return };
        let o = &mut g.options;
        match c {
            Section(i) => {
                g.sections[i] = !g.sections[i];
                return;
            }
            Tags => o.tags = !o.tags,
            Assets => o.attachments = !o.attachments,
            Existing => o.existing_only = !o.existing_only,
            Orphans => o.orphans = !o.orphans,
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
            Value(i, d) => match i {
                0 => {
                    g.radius = (g.radius + d).clamp(0.4, 3.);
                    return;
                }
                1 => {
                    g.thickness = (g.thickness + d).clamp(0.3, 4.);
                    return;
                }
                2 => {
                    g.fade = (g.fade + d).clamp(0., 3.);
                    return;
                }
                3 => o.center = (o.center + d).clamp(0., 2.),
                4 => o.repel = (o.repel + d).clamp(0., 50.),
                5 => o.strength = (o.strength + d).clamp(0., 3.),
                _ => o.distance = (o.distance + d).clamp(25., 700.),
            },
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
            Refresh => (),
        }
        self.build_graph(matches!(c, Refresh), cx);
    }
    pub(super) fn graph_view(&self, g: &Graph, cx: &Context<Self>) -> impl IntoElement {
        use Control::*;
        let mut panel = div()
            .id("graph-options")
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
                panel = panel.child(Input::new(&g.group));
                for (j, key) in groups(&g.colors).enumerate() {
                    panel = panel.child(
                        div()
                            .p_2()
                            .text_color(rgb(COLORS[j]))
                            .child(format!("●  {key}")),
                    )
                }
            } else {
                if i == 2 {
                    panel = panel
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
                for (k, (label, val, step)) in [
                    ("Размер", g.radius, 0.2),
                    ("Линии", g.thickness, 0.2),
                    ("Порог подписей", g.fade, 0.2),
                    ("Притяжение", o.center, 0.1),
                    ("Отталкивание", o.repel, 2.),
                    ("Сила связи", o.strength, 0.2),
                    ("Расстояние", o.distance, 25.),
                ]
                .into_iter()
                .enumerate()
                {
                    if (k < 3) != (i == 2) {
                        continue;
                    }
                    panel = panel.child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .text_xs()
                            .child(button(30 + 2 * k, "−".into(), Value(k, -step)))
                            .child(format!("{label} {val:.2}"))
                            .child(button(31 + 2 * k, "+".into(), Value(k, step))),
                    )
                }
            }
        }
        let mut content = div().flex().flex_col().flex_1().min_w_0().h_full().child(
            div()
                .flex()
                .items_center()
                .child(button(4, "−".into(), Zoom(0.8)))
                .child(button(5, "+".into(), Zoom(1.25)))
                .child(button(6, "Вписать".into(), Fit))
                .child(button(7, "Обновить".into(), Refresh)),
        );
        if g.loading {
            content = content.child(div().px_3().text_color(self.accent()).child("Расчёт…"))
        } else if g.layout.nodes.is_empty() {
            content = content.child(div().p_3().child("Нет узлов для отображения"))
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
        let keys = groups(&g.colors).map(str::to_lowercase).collect::<Vec<_>>();
        div()
            .id("network")
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                if let Some(g) = &mut s.graph {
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
                        g.drag = Some((e.position, g.pan))
                    }
                }),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                if let Some(g) = &mut s.graph {
                    if e.dragging()
                        && let Some((start, pan)) = g.drag
                    {
                        g.pan = pan + (e.position - start);
                        cx.notify()
                    } else {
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
                cx.listener(|s, e: &MouseUpEvent, w, cx| {
                    let Some(g) = &mut s.graph else { return };
                    let Some((start, _)) = g.drag.take() else {
                        return;
                    };
                    let diff = e.position - start;
                    if diff.x.abs() + diff.y.abs() > px(5.) {
                        return;
                    }
                    if let Some(i) = g.hit(e.position)
                        && let Some(index) = &g.index
                    {
                        let node = &index.nodes[g.layout.nodes[i].id];
                        let path = node.path.clone();
                        if matches!(node.kind, Kind::Note | Kind::Canvas)
                            || (node.kind == Kind::Attachment && s.v.local_media(&path).is_some())
                        {
                            s.action(Cmd::Open(path), w, cx)
                        } else {
                            s.status = path;
                            cx.notify()
                        }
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
                                origin + point(px(x * scale), px(y * scale))
                            })
                            .collect::<Vec<_>>();
                        let mut highlighted = vec![false; points.len()];
                        let mut edges = PathBuilder::stroke(px(thickness));
                        let mut active = PathBuilder::stroke(px(thickness + 0.7));
                        let mut drawn = 0;
                        for &(a, z, _) in &data.edges {
                            let hot = hover == Some(a) || hover == Some(z);
                            let (p, q) = (points[a], points[z]);
                            if hot {
                                highlighted[a] = true;
                                highlighted[z] = true
                            }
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
                                let end = q - u * (9. * radius);
                                line.move_to(end - u * 7. + perp * 4.);
                                line.line_to(end);
                                line.line_to(end - u * 7. - perp * 4.);
                            }
                        }
                        if let Ok(path) = edges.build() {
                            w.paint_path(path, rgb(0x514b63))
                        }
                        if let Ok(path) = active.build() {
                            w.paint_path(path, rgb(0xb69bfa))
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
                                && data.nodes.len() > 3000
                                && !occupied.insert((
                                    (f32::from(p.x) / 5.) as i32,
                                    (f32::from(p.y) / 5.) as i32,
                                ))
                            {
                                continue;
                            }
                            let color = if hot {
                                if light { 0x7042c4 } else { 0xe0caff }
                            } else if let Some(j) = keys
                                .iter()
                                .position(|k| node.path.to_lowercase().contains(k))
                            {
                                COLORS[j]
                            } else {
                                match node.kind {
                                    Kind::Note => {
                                        if light {
                                            0x554870
                                        } else {
                                            0xc3b9da
                                        }
                                    }
                                    Kind::Missing => {
                                        if light {
                                            0xaea5c1
                                        } else {
                                            0x706981
                                        }
                                    }
                                    Kind::Tag => 0x68dccc,
                                    Kind::Canvas => 0xf2bc74,
                                    Kind::Attachment => 0x83b9ef,
                                }
                            };
                            let size_factor = if data.nodes.len() > 1000 && !hot {
                                0.42
                            } else {
                                1.
                            };
                            let r =
                                px((5. + (n.degree as f32).sqrt().min(9.)) * radius * size_factor);
                            w.paint_quad(
                                fill(
                                    Bounds::new(p - point(r, r), size(r * 2., r * 2.)),
                                    rgb(color),
                                )
                                .corner_radii(r),
                            );
                            if hover != Some(i)
                                && (labels >= 160 || zoom < fade || (!hot && scale < 0.24))
                            {
                                continue;
                            }
                            let name = node.path.trim_end_matches(".md").replace(['\n', '\r'], " ");
                            let mut run = w.text_style().to_run(name.len());
                            run.color = rgb(if light {
                                0x342e49
                            } else if hot {
                                0xffffff
                            } else {
                                0xd7d1e8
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
