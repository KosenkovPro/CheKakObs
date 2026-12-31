use super::*;
use vault::board::Geometry;

fn anchors(origin: i32, extent: u32) -> [i32; 3] {
    [
        origin,
        origin.saturating_add_unsigned(extent / 2),
        origin.saturating_add_unsigned(extent),
    ]
}
pub(super) struct Gesture {
    targets: [Vec<i32>; 2],
    pub(super) guides: [Option<i32>; 2],
    pub(super) start: Option<Point<Pixels>>,
    draft: vault::board::CardDraft,
    duplicate: bool,
    scale: f32,
    viewport: (Size<Pixels>, Point<Pixels>, Point<Pixels>),
    resize: bool,
    options: Options,
    original: Geometry,
    current: Geometry,
}
impl Gesture {
    pub(super) fn kind(&self) -> &'static str {
        if self.duplicate {
            "duplicate"
        } else if self.resize {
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
                resize: false,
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
        if g.resize {
            let adjust = |size: u32, original: u32, step: i32| {
                size.saturating_add_signed(step)
                    .clamp(32.min(original), 1_000_000)
            };
            g.current.width = adjust(g.current.width, g.original.width, dx);
            g.current.height = adjust(g.current.height, g.original.height, dy);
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
        if self.read_only || e.modifiers.shift || open::placement_chord(e.modifiers) {
            return;
        }
        self.gesture = self.drag_at(local, e.modifiers.alt, options);
    }

    pub(super) fn resize_handle(r: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        (r.size.width >= px(32.) && r.size.height >= px(32.)).then(|| {
            Bounds::new(
                point(r.right() - px(14.), r.bottom() - px(14.)),
                size(px(14.), px(14.)),
            )
        })
    }

    fn drag_at(&self, local: Point<Pixels>, duplicate: bool, options: Options) -> Option<Gesture> {
        let n = &self.data.nodes[self.action_layer(local)?];
        let resize = !duplicate
            && Self::resize_handle(self.screen(n)).is_some_and(|handle| handle.contains(&local));
        let original = Geometry::from(n);
        let draft = if resize {
            self.data.geometry_draft(&self.path, &n.id)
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
            resize,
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
        if g.resize != (kind == "resize") {
            return Err("Start resize on the bottom right handle, drag elsewhere");
        }
        self.gesture = Some(g);
        self.hot_node = None;
        self.update_drag(end - start);
        Ok(())
    }

    pub(super) fn adjust_drag(
        &mut self,
        end: Point<Pixels>,
        options: Options,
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
        self.update_drag(end - start);
        Ok(())
    }

    pub(super) fn update_drag(&mut self, delta: Point<Pixels>) {
        let Some(g) = &mut self.gesture else { return };
        let d = |distance: Pixels| (f32::from(distance) / g.scale).round() as i32;
        let (x, y) = (d(delta.x), d(delta.y));
        let old = g.original;
        g.guides = [None; 2];
        if delta.x.abs() + delta.y.abs() < px(5.) {
            g.current = old;
            return;
        }
        let axis = |index: usize, origin: i32, extent: u32, delta: i32| {
            let start = if g.resize {
                origin.saturating_add_unsigned(extent)
            } else {
                origin
            };
            let raw = start.saturating_add(delta);
            let edges = anchors(raw, if g.resize { 0 } else { extent });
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
        g.current = if g.resize {
            let size = |origin: i32, n: u32, edge: i32| {
                edge.saturating_sub(origin)
                    .clamp(32.min(n) as i32, 1_000_000) as u32
            };
            Geometry {
                width: size(old.x, old.width, left),
                height: size(old.y, old.height, top),
                ..old
            }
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
            } else if !g.resize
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
