use super::*;
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Projection {
    zoom: f32,
    pan: Point<Pixels>,
    pub(super) frame: usize,
    moving: Option<(usize, Point<Pixels>)>,
}

impl Projection {
    pub(super) fn scale(self, layout: &Layout, b: Bounds<Pixels>) -> f32 {
        self.zoom * 0.39 * f32::from(b.size.width.min(b.size.height)) / layout.extent.max(1.)
    }

    pub(super) fn position(self, layout: &Layout, b: Bounds<Pixels>, i: usize) -> Point<Pixels> {
        let n = &layout.nodes[i];
        let (x, y) = (n.x, n.y);
        let scale = self.scale(layout, b);
        let mut p = b.center() + self.pan + point(px(x * scale), px(y * scale));
        if let Some((id, delta)) = self.moving
            && id == i
        {
            p += delta;
        }
        p
    }
}

impl Graph {
    pub(super) fn projection(&self) -> Projection {
        Projection {
            zoom: self.zoom,
            pan: self.pan,
            frame: self.frame,
            moving: self.moving_node().or(self.pending),
        }
    }

    pub(super) fn zoom_at(&mut self, next: f32, anchor: Point<Pixels>) {
        let offset = anchor - self.bounds.get().center();
        let next = next.clamp(0.1, 150.);
        self.pan = offset - (offset - self.pan) * (next / self.zoom);
        self.zoom = next;
    }

    pub(super) fn viewport(&self, active: bool) -> Option<Viewport> {
        let canvas = self.bounds.get();
        if canvas.size.width <= px(0.) || canvas.size.height <= px(0.) {
            return None;
        }
        let overlay = if active {
            let (open, rect) = self.controls.get()?;
            if open != self.panel_open {
                return None;
            }
            let origin = point(canvas.left().max(rect.left()), canvas.top().max(rect.top()));
            let w = canvas.right().min(rect.right()) - origin.x;
            let h = canvas.bottom().min(rect.bottom()) - origin.y;
            (w > px(0.) && h > px(0.)).then(|| Bounds::new(origin, size(w, h)))
        } else {
            None
        };
        Some(Viewport { canvas, overlay })
    }

    /// Arrow navigation starts at the nearest node to the unobstructed center.
    /// Once focused, prefer nearby nodes along the requested axis. Use canvas
    /// coordinates so screen readers and MCP see the same order as the user.
    pub(super) fn navigate_node(&mut self, direction: &str, active: bool) -> Option<usize> {
        let view = self.viewport(active)?;
        let center = view.target()?;
        let from = self
            .focused
            .filter(|&i| i < self.layout.nodes.len() && direction != "home");
        let origin = from.map_or(center, |i| self.position(view.canvas, i));
        let projection = self.projection();
        let mut best = None;
        let mut score = f32::INFINITY;
        for i in 0..self.layout.nodes.len() {
            let p = projection.position(&self.layout, view.canvas, i);
            let d = p - origin;
            let (x, y) = (f32::from(d.x), f32::from(d.y));
            let cost = if from.is_none() {
                x.hypot(y)
            } else {
                let (forward, side) = match direction {
                    "left" => (-x, y),
                    "right" => (x, y),
                    "up" => (-y, x),
                    "down" => (y, x),
                    _ => return None,
                };
                if forward <= 0. {
                    continue;
                }
                forward.hypot(side) + 2. * side.abs()
            };
            if cost < score {
                score = cost;
                best = Some((i, p));
            }
        }
        let (i, p) = best?;
        if !view.exposed(p) && !self.center_node(i, active) {
            return None;
        }
        self.focused = Some(i);
        self.link_offset = None;
        self.hover = None;
        Some(i)
    }

    pub(super) fn center_node(&mut self, i: usize, active: bool) -> bool {
        if self.loading
            || self.playing()
            || self.drag.is_some()
            || self.pending.is_some()
            || i >= self.layout.nodes.len()
        {
            return false;
        }
        let Some(view) = self.viewport(active) else {
            return false;
        };
        let Some(target) = view.target() else {
            return false;
        };
        let p = self.position(view.canvas, i);
        self.pan += target - p;
        self.hover = None;
        true
    }
}

#[derive(Clone, Copy)]
pub(super) struct Viewport {
    pub(super) canvas: Bounds<Pixels>,
    overlay: Option<Bounds<Pixels>>,
}

impl Viewport {
    // Use the full canvas for the small gear. For an expanded panel choose
    // the largest clear strip, including the area below a short panel.
    fn target(self) -> Option<Point<Pixels>> {
        let b = self.canvas;
        let Some(r) = self.overlay else {
            return Some(b.center());
        };
        if !r.contains(&b.center()) && r.size.width <= px(64.) {
            return Some(b.center());
        }
        let mut best = None;
        let mut area = 0.;
        for (x, y, w, h) in [
            (b.left(), b.top(), r.left() - b.left(), b.size.height),
            (r.right(), b.top(), b.right() - r.right(), b.size.height),
            (b.left(), b.top(), b.size.width, r.top() - b.top()),
            (b.left(), r.bottom(), b.size.width, b.bottom() - r.bottom()),
        ] {
            let score = f32::from(w) * f32::from(h);
            if w >= px(24.) && h >= px(24.) && score > area {
                best = Some(point(x + w * 0.5, y + h * 0.5));
                area = score;
            }
        }
        best
    }

    pub(super) fn exposed(self, p: Point<Pixels>) -> bool {
        self.canvas.contains(&p) && !self.overlay.is_some_and(|r| r.contains(&p))
    }

    fn relative(self, p: Point<Pixels>) -> [f32; 2] {
        let d = p - self.canvas.origin;
        [d.x.into(), d.y.into()]
    }

    pub(super) fn describe(self) -> Value {
        json!({"controls":self.overlay.map(|r| json!({"origin":self.relative(r.origin),
        "size":[f32::from(r.size.width),f32::from(r.size.height)]})),
        "centerTarget":self.target().map(|p|self.relative(p))})
    }

    pub(super) fn edge(self, g: &Graph, i: usize, reverse: bool, highlighted: &[bool]) -> Value {
        let (from, to, _) = g.layout.edges[i];
        let bend = reverse && edge::separate(g.arrows, g.highlight, g.highlight_center(), from, to);
        let radii = [from, to].map(|j| {
            dots::radius(
                g.layout.nodes[j].incoming,
                g.radius,
                g.layout.nodes.len() > 1000,
                highlighted[j],
            )
        });
        let line = edge::Stroke::project(
            g.position(self.canvas, from),
            g.position(self.canvas, to),
            radii,
            bend,
            g.arrows,
            g.thickness,
        );
        json!({
            "start": self.relative(line.start),
            "control": line.control.map(|p| self.relative(p)),
            "end": self.relative(line.end),
            "arrowWings": line.wings.map(|points| points.map(|p| self.relative(p))),
        })
    }

    pub(super) fn node(self, g: &Graph, i: usize) -> Value {
        let p = g.position(self.canvas, i);
        let painted = g.painted.borrow();
        let label = painted.label(g, i).map(|label| json!({
            "text":label.text,"opacity":label.opacity,"origin":self.relative(label.bounds.origin),
            "size":[f32::from(label.bounds.size.width),f32::from(label.bounds.size.height)]
        }));
        json!({"point":self.relative(p),"inside":self.canvas.contains(&p),"exposed":self.exposed(p),
            "painted":painted.drawn(g,i),"label":label})
    }
}
