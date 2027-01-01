use super::*;
use vault::board::Geometry;

fn anchors(origin: i32, extent: u32) -> [i32; 3] {
    [
        origin,
        origin.saturating_add_unsigned(extent / 2),
        origin.saturating_add_unsigned(extent),
    ]
}
#[derive(Clone, Copy, Default)]
pub(super) struct Modifiers {
    pub constrain: bool,
    pub free: bool,
}

fn proportional(original: Geometry, width: u32, height: u32) -> (u32, u32) {
    let w = f64::from(original.width.max(1));
    let h = f64::from(original.height.max(1));
    let sx = f64::from(width) / w;
    let sy = f64::from(height) / h;
    let factor = if (sx - 1.).abs() >= (sy - 1.).abs() {
        sx
    } else {
        sy
    };
    let min = (32. / w.min(h)).min(1.);
    let max = (1_000_000. / w.max(h)).max(min);
    let factor = factor.clamp(min, max);
    ((w * factor).round() as u32, (h * factor).round() as u32)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Grip(i8, i8);

impl Grip {
    const ALL: [Self; 8] = [
        Self(1, 1),
        Self(-1, -1),
        Self(1, -1),
        Self(-1, 1),
        Self(-1, 0),
        Self(1, 0),
        Self(0, -1),
        Self(0, 1),
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self(-1, -1) => "topLeft",
            Self(1, -1) => "topRight",
            Self(-1, 1) => "bottomLeft",
            Self(1, 1) => "bottomRight",
            Self(-1, 0) => "left",
            Self(1, 0) => "right",
            Self(0, -1) => "top",
            _ => "bottom",
        }
    }

    pub(super) fn cursor(self) -> gpui::CursorStyle {
        use gpui::CursorStyle::*;
        match self {
            Self(0, _) => ResizeUpDown,
            Self(_, 0) => ResizeLeftRight,
            Self(x, y) if x == y => ResizeUpLeftDownRight,
            _ => ResizeUpRightDownLeft,
        }
    }

    fn bounds(self, r: Bounds<Pixels>) -> Bounds<Pixels> {
        let thickness = if self.0 == 0 || self.1 == 0 {
            px(4.)
        } else if self == Self(1, 1) {
            px(14.)
        } else {
            px(10.)
        };
        let axis = |dir, start: Pixels, end: Pixels| match dir {
            -1 => (start, thickness),
            1 => (end - thickness, thickness),
            _ => (
                start + px(10.),
                end - start - px(if self.0 == 1 || self.1 == 1 { 24. } else { 20. }),
            ),
        };
        let (x, w) = axis(self.0, r.left(), r.right());
        let (y, h) = axis(self.1, r.top(), r.bottom());
        Bounds::new(point(x, y), size(w, h))
    }

    fn resized(self, old: Geometry, x: i32, y: i32, constrain: bool) -> Geometry {
        let extent = |dir, origin: i32, n: u32, edge: i32| {
            let raw = match dir {
                -1 => origin.saturating_add_unsigned(n).saturating_sub(edge),
                1 => edge.saturating_sub(origin),
                _ => return n,
            };
            raw.clamp(32.min(n) as i32, 1_000_000) as u32
        };
        let width = extent(self.0, old.x, old.width, x);
        let height = extent(self.1, old.y, old.height, y);
        let (width, height) = if constrain {
            proportional(old, width, height)
        } else {
            (width, height)
        };
        let origin = |dir, start: i32, old: u32, new: u32| {
            let delta = old as i32 - new as i32;
            start.saturating_add(match dir {
                -1 => delta,
                0 => delta / 2,
                _ => 0,
            })
        };
        Geometry {
            x: origin(self.0, old.x, old.width, width),
            y: origin(self.1, old.y, old.height, height),
            width,
            height,
        }
    }

    fn step(self, old: Geometry, current: Geometry, dx: i32, dy: i32) -> Geometry {
        let edge = |dir, origin: i32, size: u32, delta: i32| {
            let start = if dir == 1 {
                origin.saturating_add_unsigned(size)
            } else {
                origin
            };
            start.saturating_add(delta)
        };
        let mut next = self.resized(
            old,
            edge(self.0, current.x, current.width, dx),
            edge(self.1, current.y, current.height, dy),
            false,
        );
        if self.0 == 0 {
            next.width = current.width;
            next.x = current.x;
        }
        if self.1 == 0 {
            next.height = current.height;
            next.y = current.y;
        }
        next
    }
}

pub(super) struct Gesture {
    targets: [Vec<i32>; 2],
    pub(super) guides: [Option<i32>; 2],
    pub(super) start: Option<Point<Pixels>>,
    draft: vault::board::CardDraft,
    duplicate: bool,
    scale: f32,
    viewport: (Size<Pixels>, Point<Pixels>, Point<Pixels>),
    pub(super) grip: Option<Grip>,
    options: Options,
    original: Geometry,
    current: Geometry,
}
impl Gesture {
    pub(super) fn kind(&self) -> &'static str {
        if self.duplicate {
            "duplicate"
        } else if self.grip.is_some() {
            "resize"
        } else if self.start.is_some() {
            "drag"
        } else {
            "nudge"
        }
    }
}

impl View {
    // A keyboard or agent preview has no pointer down. Only an explicit review
    // can consume it.
    pub(crate) fn nudge_preview(&self) -> Option<(&vault::board::CardDraft, Geometry)> {
        if self.drag.is_some() {
            return None;
        }
        self.gesture.as_ref().map(|g| (&g.draft, g.current))
    }

    pub(super) fn compatible_preview(&self, options: Options) -> bool {
        self.gesture.as_ref().is_none_or(|g| {
            g.start.is_none()
                || (g.scale == self.scale()
                    && g.viewport == (self.bounds.get().size, self.center, self.pan)
                    && g.options.snap == options.snap
                    && g.options.spacing == options.spacing
                    && g.options.objects == options.objects)
        })
    }

    pub(super) fn nudge(&mut self, dx: i32, dy: i32, options: Options) -> bool {
        if self.read_only
            || self.external.is_some()
            || self.options_open
            || (self.selected_edge.is_some() && self.gesture.is_none())
            || !self.compatible_preview(options)
            || self.drag.is_some()
        {
            return false;
        }
        if self.gesture.is_none() {
            if !self.viewport_ready() {
                return false;
            }
            let Some(n) = self.selected_node.and_then(|i| self.data.nodes.get(i)) else {
                return false;
            };
            let Some(draft) = self.data.selection_draft(&self.path, &n.id, &self.multi) else {
                return false;
            };
            let original = draft.geometry();
            self.gesture = Some(Gesture {
                targets: Default::default(),
                start: None,
                guides: [None; 2],
                draft,
                duplicate: false,
                scale: self.scale(),
                viewport: (self.bounds.get().size, self.center, self.pan),
                grip: None,
                options,
                original,
                current: original,
            });
            self.hot_node = None;
        }
        let Some(g) = self.gesture.as_mut() else {
            return false;
        };
        g.guides = [None; 2];
        if let Some(grip) = g.grip {
            g.current = grip.step(g.original, g.current, dx, dy);
            return true;
        }
        let x = g.current.x - g.original.x + dx;
        let y = g.current.y - g.original.y + dy;
        g.current = g.draft.moved(x, y);
        true
    }

    pub(super) fn begin_drag(&mut self, e: &MouseDownEvent, options: Options) {
        self.drag = Some((e.position, self.pan));
        self.gesture = None;
        self.marquee = None;
        let local = e.position - self.bounds.get().origin;
        if (e.modifiers.control || e.modifiers.platform)
            && !self
                .data
                .nodes
                .iter()
                .any(|n| self.screen(n).contains(&local))
        {
            self.draw_marquee(e.position, e.position);
            return;
        }
        if self.read_only || open::placement_chord(e.modifiers) {
            return;
        }
        self.gesture = self.drag_at(local, e.modifiers.alt, options);
    }

    pub(super) fn resize_handles(
        r: Bounds<Pixels>,
    ) -> impl Iterator<Item = (Grip, Bounds<Pixels>)> {
        let enabled = r.size.width >= px(32.) && r.size.height >= px(32.);
        Grip::ALL
            .into_iter()
            .filter(move |_| enabled)
            .map(move |g| (g, g.bounds(r)))
    }

    fn drag_at(&self, local: Point<Pixels>, duplicate: bool, options: Options) -> Option<Gesture> {
        let n = &self.data.nodes[self.action_layer(local)?];
        let grip = Self::resize_handles(self.screen(n))
            .find_map(|(g, b)| (!duplicate && b.contains(&local)).then_some(g));
        let resize = grip.is_some();
        let original = Geometry::from(n);
        let draft = if resize {
            self.data.resize_draft(&self.path, &n.id)
        } else {
            self.data.selection_draft(&self.path, &n.id, &self.multi)
        };
        let draft = draft?;
        let mut targets = [Vec::new(), Vec::new()];
        if options.objects {
            let area = self.bounds.get().size;
            for (index, other) in self.data.nodes.iter().enumerate() {
                if other.id == n.id || (!resize && draft.contains_node(index)) {
                    continue;
                }
                let r = self.screen(other);
                if r.right() < px(0.)
                    || r.bottom() < px(48.)
                    || r.left() > area.width
                    || r.top() > area.height
                {
                    continue;
                }
                targets[0].extend(anchors(other.x, other.width));
                targets[1].extend(anchors(other.y, other.height));
            }
            for t in &mut targets {
                t.sort_unstable();
                t.dedup();
            }
        }
        Some(Gesture {
            targets,
            start: Some(local),
            guides: [None; 2],
            draft,
            duplicate,
            scale: self.scale(),
            viewport: (self.bounds.get().size, self.center, self.pan),
            grip,
            options,
            original,
            current: original,
        })
    }

    pub(super) fn preview_drag(
        &mut self,
        start: Point<Pixels>,
        end: Point<Pixels>,
        id: &str,
        kind: &str,
        options: Options,
        modifiers: Modifiers,
    ) -> Result<(), &'static str> {
        if self.read_only || !self.mcp_idle() {
            return Err("Canvas busy or locked. Cancel an existing preview first");
        }
        if self.marked_label_at(start).is_some() || self.wire_at(start, false).is_some() {
            return Err("A label or connection handle occupies the starting point");
        }
        let g = self
            .drag_at(start, kind == "duplicate", options)
            .ok_or("Start on a visible card")?;
        if g.draft.id() != id {
            return Err("Another card is at the start point");
        }
        if g.grip.is_some() != (kind == "resize") {
            return Err(
                "Start resize on a side or corner away from connection dots, drag elsewhere",
            );
        }
        self.gesture = Some(g);
        self.hot_node = None;
        self.update_drag(end - start, modifiers);
        Ok(())
    }

    pub(super) fn adjust_drag(
        &mut self,
        end: Point<Pixels>,
        options: Options,
        modifiers: Modifiers,
    ) -> Result<(), &'static str> {
        let g = self
            .gesture
            .as_ref()
            .filter(|_| {
                self.drag.is_none()
                    && !self.read_only
                    && self.external.is_none()
                    && self.compatible_preview(options)
            })
            .ok_or(
                "No compatible drag preview. Cancel and restart after viewport or option changes",
            )?;
        let start = g.start.ok_or("Not a drag preview")?;
        self.update_drag(end - start, modifiers);
        Ok(())
    }

    pub(super) fn update_drag(&mut self, delta: Point<Pixels>, modifiers: Modifiers) {
        let Some(g) = &mut self.gesture else { return };
        let d = |distance: Pixels| (f32::from(distance) / g.scale).round() as i32;
        let (x, y) = (d(delta.x), d(delta.y));
        let old = g.original;
        g.guides = [None; 2];
        if delta.x.abs() + delta.y.abs() < px(5.) {
            g.current = old;
            return;
        }
        let (delta_x, delta_y) = (delta.x, delta.y);
        let axis = |index: usize, origin: i32, extent: u32, delta: i32| {
            let dir = g.grip.map(|g| [g.0, g.1][index]);
            if dir == Some(0) {
                return (origin, None);
            }
            let start = if dir == Some(1) {
                origin.saturating_add_unsigned(extent)
            } else {
                origin
            };
            let raw = start.saturating_add(delta);
            if modifiers.constrain
                && g.grip.is_none()
                && index == usize::from(delta_x.abs() >= delta_y.abs())
            {
                return (origin, None);
            }
            if modifiers.free {
                return (raw, None);
            }
            let edges = anchors(raw, if dir.is_some() { 0 } else { extent });
            let targets = &g.targets[index];
            let mut best = None;
            for edge in edges {
                let split = targets.partition_point(|&v| v < edge);
                for &target in
                    targets[split.saturating_sub(1)..(split + 1).min(targets.len())].iter()
                {
                    let distance = target.abs_diff(edge);
                    if distance as f32 * g.scale <= 6. && best.is_none_or(|(d, _, _)| distance < d)
                    {
                        best = Some((distance, target, edge));
                    }
                }
            }
            if let Some((_, target, edge)) = best {
                (
                    raw.saturating_add(target.saturating_sub(edge)),
                    Some(target),
                )
            } else {
                (g.options.align(raw), None)
            }
        };
        let (left, gx) = axis(0, old.x, old.width, x);
        let (top, gy) = axis(1, old.y, old.height, y);
        g.current = if let Some(grip) = g.grip {
            grip.resized(old, left, top, modifiers.constrain)
        } else {
            g.draft
                .moved(left.saturating_sub(old.x), top.saturating_sub(old.y))
        };
        let r = g.current;
        g.guides = [
            gx.filter(|v| anchors(r.x, r.width).contains(v)),
            gy.filter(|v| anchors(r.y, r.height).contains(v)),
        ];
    }
    pub(super) fn paint_guides(&self, mut stage: Div) -> Div {
        if let Some(g) = &self.gesture {
            let origin = middle(self) + self.pan - self.center * self.scale();
            if let Some(x) = g.guides[0] {
                stage = stage.child(
                    div()
                        .absolute()
                        .left(origin.x + px(x as f32 * self.scale()))
                        .top_0()
                        .bottom_0()
                        .w(px(1.))
                        .bg(rgba(0xbb8cffdd)),
                );
            }
            if let Some(y) = g.guides[1] {
                stage = stage.child(
                    div()
                        .absolute()
                        .top(origin.y + px(y as f32 * self.scale()))
                        .left_0()
                        .right_0()
                        .h(px(1.))
                        .bg(rgba(0xbb8cffdd)),
                );
            }
        }
        stage
    }
    pub(super) fn paint_copy_sources(&self, mut stage: Div) -> Div {
        let Some(g) = self
            .gesture
            .as_ref()
            .filter(|g| g.duplicate && g.current != g.original)
        else {
            return stage;
        };
        let k = self.scale();
        let area = self.bounds.get().size;
        for (i, n) in self.data.nodes.iter().enumerate() {
            if !g.draft.contains_node(i) {
                continue;
            }
            let b = rect(n);
            let p = middle(self) + self.pan + (b.origin - self.center) * k;
            let w = b.size.width * k;
            let h = b.size.height * k;
            if p.x + w < px(0.) || p.y + h < px(48.) || p.x > area.width || p.y > area.height {
                continue;
            }
            stage = stage.child(
                div()
                    .absolute()
                    .left(p.x)
                    .top(p.y)
                    .w(w)
                    .h(h)
                    .rounded_lg()
                    .border_1()
                    .border_color(rgba(0xb792ffcc))
                    .bg(rgba(0xb792ff22)),
            );
        }
        stage
    }
    pub(super) fn live_rect(&self, n: &Node) -> Bounds<Pixels> {
        if let Some(g) = &self.gesture {
            let a = if g.draft.id() == n.id {
                g.current
            } else if g.grip.is_none()
                && self
                    .data
                    .index
                    .get(&n.id)
                    .is_some_and(|i| g.draft.contains_node(*i))
            {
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
    pub(super) fn finish_drag(&mut self) -> Option<(vault::board::CardDraft, Geometry, bool)> {
        let g = self.gesture.take()?;
        if g.original == g.current {
            return None;
        }
        Some((g.draft, g.current, g.duplicate))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_keeps_opposite_edges_and_respects_inactive_axis() {
        let old = Geometry {
            x: -20,
            y: 10,
            width: 100,
            height: 80,
        };
        for grip in Grip::ALL {
            let next = grip.resized(
                old,
                if grip.0 < 0 { -40 } else { 100 },
                if grip.1 < 0 { -30 } else { 130 },
                false,
            );
            assert_eq!(next.x, if grip.0 < 0 { -40 } else { -20 });
            assert_eq!(next.y, if grip.1 < 0 { -30 } else { 10 });
            assert_eq!(next.width, if grip.0 == 0 { 100 } else { 120 });
            assert_eq!(next.height, if grip.1 == 0 { 80 } else { 120 });
        }
        let left = Grip(-1, 0);
        let next = left.resized(old, -70, 0, true);
        assert_eq!(
            (next.x, next.y, next.width, next.height),
            (-70, -10, 150, 120)
        );
        let adjusted = left.step(old, next, 1, 7);
        assert_eq!(
            (adjusted.x, adjusted.y, adjusted.width, adjusted.height),
            (-69, -10, 149, 120)
        );
        let small = Grip(-1, -1).resized(old, 500, 500, false);
        assert_eq!(
            (small.x, small.y, small.width, small.height),
            (48, 58, 32, 32)
        );
    }

    #[test]
    fn proportional_resize_respects_small_and_large_edges() {
        let wide = Geometry {
            x: -40,
            y: 30,
            width: 240,
            height: 120,
        };
        assert_eq!(proportional(wide, 360, 120), (360, 180));
        assert_eq!(proportional(wide, 240, 60), (120, 60));
        assert_eq!(proportional(wide, 32, 32), (64, 32));
        assert_eq!(proportional(wide, 240, 1_000_000), (1_000_000, 500_000));
        let tiny = Geometry {
            width: 16,
            height: 80,
            ..wide
        };
        assert_eq!(proportional(tiny, 16, 40), (16, 80));
    }
}
