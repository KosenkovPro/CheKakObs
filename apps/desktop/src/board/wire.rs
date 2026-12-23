use super::*;
use vault::board::Connection;

const SIDES: [Side; 4] = [Side::Top, Side::Right, Side::Bottom, Side::Left];
#[derive(Clone, Copy)]
enum Source {
    New(usize, Side),
    Existing(usize, bool),
}
pub(super) struct Wire {
    source: Source,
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
        self.data.nodes.iter().rposition(|n| {
            let r = self.screen(n);
            r.size.width >= px(30.)
                && r.size.height >= px(30.)
                && p.x >= r.left() - px(7.)
                && p.x <= r.right() + px(7.)
                && p.y >= r.top() - px(7.)
                && p.y <= r.bottom() + px(7.)
        })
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
    fn ports(&self, node: Option<usize>) -> Vec<(Point<Pixels>, Source)> {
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
    pub(super) fn start_wire(&mut self, e: &MouseDownEvent) -> bool {
        if e.modifiers.shift {
            return false;
        }
        let p = e.position - self.bounds.get().origin;
        let node = self.hover_node(p);
        let Some((start, source)) = self
            .ports(node)
            .into_iter()
            .find(|(q, _)| distance(*q, p) <= 7.)
        else {
            return false;
        };
        let fixed = match source {
            Source::New(..) => start,
            Source::Existing(i, source) => self.terminals(i)[usize::from(source)],
        };
        self.wire = Some(Wire {
            source,
            start,
            fixed,
            cursor: p,
        });
        self.drag = None;
        self.gesture = None;
        true
    }
    pub(super) fn follow_wire(&mut self, p: Point<Pixels>) {
        if let Some(w) = &mut self.wire {
            w.cursor = p - self.bounds.get().origin
        }
    }
    fn destination(&self, p: Point<Pixels>) -> Option<(usize, Side, Point<Pixels>)> {
        let i = self.hover_node(p).or_else(|| {
            self.data
                .nodes
                .iter()
                .rposition(|n| self.screen(n).contains(&p))
        })?;
        let r = self.screen(&self.data.nodes[i]);
        SIDES
            .into_iter()
            .map(|side| (i, side, anchor(r, r.center(), Some(side))))
            .min_by(|a, b| distance(a.2, p).total_cmp(&distance(b.2, p)))
    }
    pub(super) fn end_wire(
        &mut self,
        position: Point<Pixels>,
    ) -> Option<vault::Result<Connection>> {
        let wire = self.wire.take()?;
        let p = position - self.bounds.get().origin;
        if distance(p, wire.start) < 5. {
            return None;
        }
        let (target, side, _) = self.destination(p)?;
        if matches!(wire.source,Source::New(i,from) if i==target && side==from) {
            return None;
        }
        let to = &self.data.nodes[target].id;
        Some(match wire.source {
            Source::New(i, from) => {
                self.data
                    .connect(&self.path, (&self.data.nodes[i].id, from), (to, side))
            }
            Source::Existing(i, source) => {
                self.data
                    .redirect(&self.path, &self.data.edges[i].id, source, to, side)
            }
        })
    }
    pub(super) fn wire_preview(&self) -> Option<([Point<Pixels>; 4], End, End, u32)> {
        let w = self.wire.as_ref()?;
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
            0xa779ff,
        ))
    }
    pub(super) fn paint_ports(&self, mut stage: Div) -> Div {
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
