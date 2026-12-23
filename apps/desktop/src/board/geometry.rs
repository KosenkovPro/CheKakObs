use super::*;
use vault::board::Geometry;

pub(super) struct Gesture {
    draft: vault::board::CardDraft,
    group: bool,
    scale: f32,
    resize: bool,
    original: Geometry,
    current: Geometry,
}
impl View {
    pub(super) fn begin_drag(&mut self, e: &MouseDownEvent) {
        self.drag = Some((e.position, self.pan));
        self.gesture = None;
        if e.modifiers.shift {
            return;
        }
        let local = e.position - self.bounds.get().origin;
        let Some(n) = self
            .data
            .nodes
            .iter()
            .rev()
            .find(|n| self.screen(n).contains(&local))
        else {
            return;
        };
        let r = self.screen(n);
        let resize = r.size.width >= px(32.)
            && r.size.height >= px(32.)
            && local.x >= r.right() - px(14.)
            && local.y >= r.bottom() - px(14.);
        let original = Geometry::from(n);
        let Some(draft) = self.data.geometry_draft(&self.path, &n.id) else {
            return;
        };
        self.gesture = Some(Gesture {
            draft,
            group: matches!(n.kind, Kind::Group { .. }),
            scale: self.scale(),
            resize,
            original,
            current: original,
        });
    }
    pub(super) fn update_drag(&mut self, delta: Point<Pixels>) {
        let Some(g) = &mut self.gesture else { return };
        let d = |distance: Pixels| (f32::from(distance) / g.scale).round() as i32;
        let (x, y) = (d(delta.x), d(delta.y));
        let old = g.original;
        g.current = if delta.x.abs() + delta.y.abs() < px(5.) {
            old
        } else if g.resize {
            let size =
                |n: u32, delta: i32| n.saturating_add_signed(delta).clamp(32.min(n), 1_000_000);
            Geometry {
                width: size(old.width, x),
                height: size(old.height, y),
                ..old
            }
        } else {
            g.draft.moved(x, y)
        };
    }
    pub(super) fn live_rect(&self, n: &Node) -> Bounds<Pixels> {
        if let Some(g) = &self.gesture {
            let a = if g.draft.id() == n.id {
                g.current
            } else if g.group && !g.resize && g.original.contains(n.into()) {
                Geometry {
                    x: n.x + (g.current.x - g.original.x),
                    y: n.y + (g.current.y - g.original.y),
                    ..n.into()
                }
            } else {
                return rect(n);
            };
            return Bounds::new(
                point(px(a.x as f32), px(a.y as f32)),
                size(px(a.width as f32), px(a.height as f32)),
            );
        }
        rect(n)
    }
    pub(super) fn finish_drag(&mut self) -> Option<(vault::board::CardDraft, Geometry)> {
        let g = self.gesture.take()?;
        if g.original == g.current {
            return None;
        }
        Some((g.draft, g.current))
    }

    // Recomputing a fit after changing the outermost node would undo the
    // visual move. Keep the world origin and scale in each existing viewport.
    pub(super) fn retain_camera(&mut self, old: &Self) {
        if old.pending.is_none() && old.error.is_none() {
            self.bounds.set(old.bounds.get());
            self.camera = Some((old.center, old.scale()));
        }
    }
    pub(super) fn restore_camera(&mut self) {
        if let Some((center, scale)) = self.camera.take() {
            self.zoom = (self.zoom * scale / self.scale()).clamp(0.1, 128.);
            self.pan += (self.center - center) * self.scale();
        }
    }
}
