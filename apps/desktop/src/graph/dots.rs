use super::*;
use std::collections::HashMap;
use std::sync::Weak;

const CELL: f32 = 32.;

fn cell(p: Point<Pixels>) -> (i32, i32) {
    (
        (f32::from(p.x) / CELL).floor() as i32,
        (f32::from(p.y) / CELL).floor() as i32,
    )
}

struct Dot {
    index: usize,
    previous: Option<usize>,
    center: Point<Pixels>,
    radius: f32,
}

/// Only dots admitted by the canvas paint pass are pointer targets.
/// In dense views many graph vertices deliberately share one painted dot.
#[derive(Default)]
pub(super) struct Painted {
    layout: Weak<Layout>,
    projection: Option<viewport::Projection>,
    radius: f32,
    highlight: Option<usize>,
    mode: vault::GraphHighlight,
    fade: f32,
    pub(super) labels: HashMap<usize, labels::Label>,
    drawn: Vec<bool>,
    cells: HashMap<(i32, i32), usize>,
    dots: Vec<Dot>,
    reach: f32,
}

impl Painted {
    pub(super) fn begin(
        &mut self,
        layout: &Arc<Layout>,
        projection: viewport::Projection,
        radius: f32,
        highlight: Option<usize>,
        mode: vault::GraphHighlight,
        fade: f32,
    ) {
        self.layout = Arc::downgrade(layout);
        self.projection = Some(projection);
        self.radius = radius;
        self.highlight = highlight;
        self.mode = mode;
        self.fade = fade;
        self.labels.clear();
        self.drawn.clear();
        self.drawn.resize(layout.nodes.len(), false);
        self.cells.clear();
        self.dots.clear();
        self.reach = 5.;
    }

    pub(super) fn insert(&mut self, index: usize, center: Point<Pixels>, radius: Pixels) {
        let radius = f32::from(radius);
        self.reach = self.reach.max(radius);
        self.drawn[index] = true;
        // Reuse a single allocation across frames, even on a large display.
        let previous = self.cells.insert(cell(center), self.dots.len());
        self.dots.push(Dot {
            index,
            previous,
            center,
            radius,
        });
    }

    fn current(&self, g: &Graph) -> bool {
        self.layout.as_ptr() == Arc::as_ptr(&g.layout)
            && self.projection == Some(g.projection())
            && self.radius == g.radius
            && self.mode == g.highlight
    }

    pub(super) fn drawn(&self, g: &Graph, index: usize) -> Option<bool> {
        if !self.current(g) || self.highlight != g.highlight_center() {
            return None;
        }
        self.drawn.get(index).copied()
    }

    pub(super) fn label(&self, g: &Graph, index: usize) -> Option<&labels::Label> {
        if self.fade != g.fade || !self.drawn(g, index)? {
            return None;
        }
        self.labels.get(&index)
    }

    // Search only cells that could contain a circle intersecting the text box.
    pub(super) fn intersects_label(&self, rect: Bounds<Pixels>) -> bool {
        let pad = px(self.reach + 1.);
        let (x0, y0) = cell(point(rect.left() - pad, rect.top() - pad));
        let (x1, y1) = cell(point(rect.right() + pad, rect.bottom() + pad));
        for x in x0..=x1 {
            for y in y0..=y1 {
                let mut next = self.cells.get(&(x, y)).copied();
                while let Some(at) = next {
                    let dot = &self.dots[at];
                    next = dot.previous;
                    let p = dot.center;
                    let dx = f32::from(p.x - p.x.clamp(rect.left(), rect.right()));
                    let dy = f32::from(p.y - p.y.clamp(rect.top(), rect.bottom()));
                    if dx * dx + dy * dy < (dot.radius + 1.).powi(2) {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub(super) fn hit(&self, g: &Graph, pos: Point<Pixels>) -> Option<usize> {
        if !self.current(g) || !g.bounds.get().contains(&pos) {
            return None;
        }
        let (x, y) = cell(pos);
        let steps = (self.reach / CELL).ceil() as i32;
        let mut covered = None;
        let mut nearest = None;
        let mut best = 25.;
        for dx in -steps..=steps {
            for dy in -steps..=steps {
                let mut next = self.cells.get(&(x + dx, y + dy)).copied();
                while let Some(at) = next {
                    let dot = &self.dots[at];
                    next = dot.previous;
                    let delta = dot.center - pos;
                    let x = f32::from(delta.x);
                    let y = f32::from(delta.y);
                    let distance = x * x + y * y;
                    if distance <= dot.radius * dot.radius {
                        // Later dots are drawn on top. Never prefer the hit
                        // padding of another tiny dot over visible ink.
                        covered = covered.max(Some(dot.index));
                    } else if distance < best {
                        best = distance;
                        nearest = Some(dot.index);
                    }
                }
            }
        }
        covered.or(nearest)
    }
}

pub(super) fn radius(incoming: usize, factor: f32, dense: bool, hot: bool) -> Pixels {
    let scale = if dense && !hot { 0.42 } else { 1. };
    px((5. + (incoming as f32).sqrt().min(9.)) * factor * scale)
}
