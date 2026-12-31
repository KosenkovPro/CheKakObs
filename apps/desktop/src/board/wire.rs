use super::*;
use vault::board::Connection;

const SIDES: [Side; 4] = [Side::Top, Side::Right, Side::Bottom, Side::Left];
#[derive(Clone, Copy)]
pub(super) enum Source {
    New(usize, Side),
    Existing(usize, bool),
}
pub(super) enum WireDrop {
    Connection(Connection),
    Card(vault::board::ObjectDraft),
    Remove(vault::board::ObjectDraft),
}
pub(super) struct Wire {
    pub(super) from_body: bool,
    pub(super) source: Source,
    start: Point<Pixels>,
    fixed: Point<Pixels>,
    cursor: Point<Pixels>,
}
fn distance(a: Point<Pixels>, b: Point<Pixels>) -> f32 {
    let d = a - b;
    f32::from(d.x).hypot(f32::from(d.y))
}
impl View {
    #[cfg(all(test, windows))]
    pub(crate) fn preview_for_test(&self) -> [Point<Pixels>; 4] {
        self.wire_preview().unwrap().0
    }
    pub(super) fn hover_node(&self, p: Point<Pixels>) -> Option<usize> {
        self.port_node(p, self.chosen_layer())
    }
    fn port_node(&self, p: Point<Pixels>, preferred: Option<usize>) -> Option<usize> {
        let near = |n: &Node| {
            let r = self.screen(n);
            r.size.width >= px(30.)
                && r.size.height >= px(30.)
                && p.x >= r.left() - px(7.)
                && p.x <= r.right() + px(7.)
                && p.y >= r.top() - px(7.)
                && p.y <= r.bottom() + px(7.)
        };
        if let Some(i) = preferred {
            let n = &self.data.nodes[i];
            if self.screen(n).contains(&p) || near(n) {
                return near(n).then_some(i);
            }
        }
        self.data.nodes.iter().rposition(near)
    }
    fn terminals(&self, i: usize) -> [Point<Pixels>; 2] {
        let e = &self.data.edges[i];
        let curve = edge_curve(
            self.screen(&self.data.nodes[self.data.index[&e.from_node]]),
            self.screen(&self.data.nodes[self.data.index[&e.to_node]]),
            e,
        );
        [curve[0], curve[3]]
    }
    pub(super) fn ports(&self, node: Option<usize>) -> Vec<(Point<Pixels>, Source)> {
        let mut points = Vec::with_capacity(6);
        if let Some(i) = self.selected_edge {
            let [a, b] = self.terminals(i);
            points.push((a, Source::Existing(i, true)));
            points.push((b, Source::Existing(i, false)));
        }
        if let Some(i) = node {
            let r = self.screen(&self.data.nodes[i]);
            for side in SIDES {
                let p = anchor(r, r.center(), Some(side));
                if !points.iter().any(|(q, _)| distance(*q, p) < 8.) {
                    points.push((p, Source::New(i, side)));
                }
            }
        }
        points
    }
    pub(super) fn start_wire(&mut self, e: &MouseDownEvent, ctrl_drag: bool) -> bool {
        if e.modifiers.shift {
            return false;
        }
        let p = e.position - self.bounds.get().origin;
        let Some(wire) = self.wire_at(
            p,
            ctrl_drag && (e.modifiers.control || e.modifiers.platform),
        ) else {
            return false;
        };
        self.wire = Some(wire);
        self.drag = None;
        self.gesture = None;
        true
    }

    pub(super) fn wire_at(&self, p: Point<Pixels>, allow_body: bool) -> Option<Wire> {
        let node = self.hover_node(p);
        let hit = self
            .ports(node)
            .into_iter()
            .find(|(q, _)| distance(*q, p) <= 7.);
        let from_body = hit.is_none();
        let (start, source) = if let Some(port) = hit {
            port
        } else if allow_body {
            let i = node.or_else(|| self.action_layer(p))?;
            let (_, side, port) = self.nearest_port(i, p)?;
            (port, Source::New(i, side))
        } else {
            return None;
        };
        let fixed = match source {
            Source::New(..) => start,
            Source::Existing(i, source) => self.terminals(i)[usize::from(source)],
        };
        Some(Wire {
            source,
            from_body,
            start: p,
            fixed,
            cursor: p,
        })
    }
    pub(super) fn follow_wire(&mut self, p: Point<Pixels>) {
        let local = p - self.bounds.get().origin;
        if let Some(mut wire) = self.wire.take() {
            self.track_wire(&mut wire, local);
            self.wire = Some(wire);
        }
    }

    pub(super) fn track_wire(&self, w: &mut Wire, local: Point<Pixels>) {
        w.cursor = local;
        if let Source::New(i, _) = w.source
            && w.from_body
        {
            let r = self.screen(&self.data.nodes[i]);
            if let Some((side, pt)) = SIDES
                .into_iter()
                .map(|side| (side, anchor(r, r.center(), Some(side))))
                .min_by(|a, b| distance(a.1, local).total_cmp(&distance(b.1, local)))
            {
                w.source = Source::New(i, side);
                w.fixed = pt;
            }
        }
    }
    pub(super) fn destination(&self, p: Point<Pixels>) -> Option<(usize, Side, Point<Pixels>)> {
        // An explicitly selected source group may cover the whole drop area.
        // Resolve the target in paint order, independently of the source.
        let i = self
            .port_node(p, None)
            .or_else(|| self.layer_at(p, false))?;
        self.nearest_port(i, p)
    }
    fn nearest_port(&self, i: usize, p: Point<Pixels>) -> Option<(usize, Side, Point<Pixels>)> {
        let r = self.screen(&self.data.nodes[i]);
        SIDES
            .into_iter()
            .map(|side| (i, side, anchor(r, r.center(), Some(side))))
            .min_by(|a, b| distance(a.2, p).total_cmp(&distance(b.2, p)))
    }
    pub(super) fn end_wire(
        &mut self,
        position: Point<Pixels>,
        options: Options,
    ) -> Option<vault::Result<WireDrop>> {
        self.follow_wire(position);
        let wire = self.wire.take()?;
        if !self.bounds.get().contains(&position) {
            return None;
        }
        self.wire_drop(&wire, options)
    }

    fn wire_card(&self, wire: &Wire, options: Options) -> (vault::board::Geometry, Side) {
        let p = wire.cursor;
        let delta = p - wire.fixed;
        let to = if delta.x.abs() >= delta.y.abs() {
            if delta.x >= px(0.) {
                Side::Left
            } else {
                Side::Right
            }
        } else if delta.y >= px(0.) {
            Side::Top
        } else {
            Side::Bottom
        };
        let world = self.center + (p - middle(self) - self.pan) * (1. / self.scale());
        let (dx, dy) = match to {
            Side::Left => (0., 70.),
            Side::Right => (260., 70.),
            Side::Top => (130., 0.),
            Side::Bottom => (130., 140.),
        };
        let geometry = vault::board::Geometry {
            x: options.align((f32::from(world.x) - dx).round() as i32),
            y: options.align((f32::from(world.y) - dy).round() as i32),
            width: 260,
            height: 140,
        };
        (geometry, to)
    }

    pub(super) fn projected_card(&self, g: vault::board::Geometry) -> Bounds<Pixels> {
        let scale = self.scale();
        let origin =
            middle(self) + self.pan + (point(px(g.x as f32), px(g.y as f32)) - self.center) * scale;
        Bounds::new(
            origin,
            size(px(g.width as f32 * scale), px(g.height as f32 * scale)),
        )
    }

    fn active_drop(&self, w: &Wire) -> bool {
        let p = w.cursor;
        let size = self.bounds.get().size;
        p.x >= px(0.)
            && p.x < size.width
            && p.y >= px(48.)
            && p.y < size.height
            && distance(p, w.start) >= 5.
    }

    pub(super) fn wire_drop(
        &self,
        wire: &Wire,
        options: Options,
    ) -> Option<vault::Result<WireDrop>> {
        let p = wire.cursor;
        if !self.active_drop(wire) {
            return None;
        }
        let Some((target, side, _)) = self.destination(p) else {
            return match wire.source {
                Source::Existing(i, _) => self
                    .data
                    .remove_object(&self.path, &self.data.edges[i].id, true)
                    .map(|draft| Ok(WireDrop::Remove(draft))),
                Source::New(i, from) => {
                    let (geometry, to) = self.wire_card(wire, options);
                    Some(
                        self.data
                            .connected_card(&self.path, geometry, &self.data.nodes[i].id, from, to)
                            .map(WireDrop::Card),
                    )
                }
            };
        };
        if wire.from_body && matches!(wire.source,Source::New(i,_) if i==target) {
            return None;
        }
        if matches!(wire.source,Source::New(i,from) if i==target && side==from) {
            return None;
        }
        let to = &self.data.nodes[target].id;
        Some(
            match wire.source {
                Source::New(i, from) => {
                    self.data
                        .connect(&self.path, (&self.data.nodes[i].id, from), (to, side))
                }
                Source::Existing(i, source) => {
                    self.data
                        .redirect(&self.path, &self.data.edges[i].id, source, to, side)
                }
            }
            .map(WireDrop::Connection),
        )
    }
    pub(super) fn wire_preview(&self) -> Option<([Point<Pixels>; 4], End, End, u32)> {
        self.wire_curve(self.wire.as_ref()?)
    }

    pub(super) fn wire_curve(&self, w: &Wire) -> Option<([Point<Pixels>; 4], End, End, u32)> {
        if let Some((target, side, _)) = self.destination(w.cursor) {
            let bounds = |i: usize| self.screen(&self.data.nodes[i]);
            let (a, b, from, to, start, end) = match w.source {
                Source::New(i, from) => (i, target, Some(from), Some(side), End::None, End::Arrow),
                Source::Existing(i, source) => {
                    let e = &self.data.edges[i];
                    if source {
                        (
                            target,
                            self.data.index[&e.to_node],
                            Some(side),
                            e.to_side,
                            e.from_end,
                            e.to_end,
                        )
                    } else {
                        (
                            self.data.index[&e.from_node],
                            target,
                            e.from_side,
                            Some(side),
                            e.from_end,
                            e.to_end,
                        )
                    }
                }
            };
            return Some((
                routed_curve(bounds(a), bounds(b), from, to, a == b),
                start,
                end,
                0xa779ff,
            ));
        }
        let p = w.cursor;
        let (a, b, from, to) = match w.source {
            Source::New(..) => (w.fixed, p, End::None, End::Arrow),
            Source::Existing(i, source) => {
                let e = &self.data.edges[i];
                let (a, b) = if source { (p, w.fixed) } else { (w.fixed, p) };
                (a, b, e.from_end, e.to_end)
            }
        };
        Some((
            [a, a + (b - a) * 0.33, a + (b - a) * 0.67, b],
            from,
            to,
            if self.active_drop(w) && matches!(w.source, Source::Existing(..)) {
                0xe35762
            } else {
                0xa779ff
            },
        ))
    }

    fn paint_empty_drop(&self, mut stage: Div, w: &Wire, options: Options) -> Div {
        let (text, tint) = match w.source {
            Source::Existing(..) => ("Проверить удаление связи", 0xb13240),
            Source::New(..) => {
                let (g, side) = self.wire_card(w, options);
                if self.data.nodes.len() >= 3000
                    || self.data.edges.len() >= 6000
                    || g.x.unsigned_abs() > 8_000_000
                    || g.y.unsigned_abs() > 8_000_000
                {
                    ("Нельзя добавить карточку", 0xb13240)
                } else {
                    let r = self.projected_card(g);
                    let port = anchor(r, r.center(), Some(side));
                    stage = stage
                        .child(
                            div()
                                .absolute()
                                .left(r.left())
                                .top(r.top())
                                .w(r.size.width)
                                .h(r.size.height)
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(0xa779ff))
                                .bg(rgba(0xa779ff1a)),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(port.x - px(4.))
                                .top(port.y - px(4.))
                                .size(px(8.))
                                .rounded_full()
                                .bg(rgb(0xa779ff)),
                        );
                    ("Создать связанную карточку", 0x6340ac)
                }
            }
        };
        let size = self.bounds.get().size;
        let width = (size.width - px(12.)).clamp(px(0.), px(230.));
        let x = (w.cursor.x + px(14.))
            .min(size.width - width - px(6.))
            .max(px(6.));
        let y = if w.cursor.y > px(90.) {
            w.cursor.y - px(36.)
        } else {
            w.cursor.y + px(14.)
        };
        stage.child(
            div()
                .absolute()
                .left(x)
                .top(y)
                .w(width)
                .px_2()
                .py_1()
                .rounded_md()
                .shadow_sm()
                .bg(rgb(tint))
                .text_color(rgb(0xffffff))
                .text_sm()
                .text_center()
                .truncate()
                .child(text),
        )
    }

    pub(super) fn paint_ports(&self, mut stage: Div, options: Options) -> Div {
        if self.read_only {
            return stage;
        }
        let dot = |p: Point<Pixels>, tint| {
            div()
                .absolute()
                .left(p.x - px(5.))
                .top(p.y - px(5.))
                .size(px(10.))
                .rounded_full()
                .border_1()
                .border_color(rgb(0xffffff))
                .bg(rgb(tint))
                .cursor(gpui::CursorStyle::Crosshair)
        };
        if let Some(w) = &self.wire {
            if let Some((_, _, p)) = self.destination(w.cursor) {
                stage = stage.child(dot(p, 0x52bb91))
            } else if self.active_drop(w) {
                stage = self.paint_empty_drop(stage, w, options);
            }
        } else if self.drag.is_none() {
            for (p, source) in self.ports(self.hot_node) {
                stage = stage.child(dot(
                    p,
                    if matches!(source, Source::New(..)) {
                        0x9065e8
                    } else {
                        0x428dd8
                    },
                ))
            }
        }
        stage
    }
}
