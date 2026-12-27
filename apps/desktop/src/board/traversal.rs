use super::*;

impl View {
    // Use world coordinates so navigation works across the whole board, at any zoom.
    fn neighbor(&self, direction: &str) -> Option<usize> {
        let current = self.selected_node.map(|i| rect(&self.data.nodes[i]));
        let origin = current
            .map(|r| r.center())
            .unwrap_or_else(|| self.center - self.pan * (1. / self.scale()));
        let mut best = None;
        for (i, n) in self.data.nodes.iter().enumerate().rev() {
            if Some(i) == self.selected_node {
                continue;
            }
            let r = rect(n);
            // Do not jump to the enclosing group when looking for its children.
            if matches!(n.kind, Kind::Group { .. }) && current.is_some_and(|c| r.union(&c) == r) {
                continue;
            }
            let delta = r.center() - origin;
            let (forward, side, half) = match direction {
                "up" => (-delta.y, delta.x, r.size.width * 0.5),
                "down" => (delta.y, delta.x, r.size.width * 0.5),
                "left" => (-delta.x, delta.y, r.size.height * 0.5),
                "right" => (delta.x, delta.y, r.size.height * 0.5),
                _ => return None,
            };
            let forward = f32::from(forward);
            let side = f32::from(side).abs();
            let gap = (side - f32::from(half)).max(0.);
            if (forward <= 0. || gap > forward)
                && !(current.is_none() && forward == 0. && side == 0.)
            {
                continue;
            }
            let score = forward * forward + side * side + 3. * gap * gap;
            if best.is_none_or(|(distance, _)| score < distance) {
                best = Some((score, i));
            }
        }
        best.map(|(_, i)| i)
    }

    pub(super) fn traverse(&mut self, step: &str) -> Option<(bool, String)> {
        let size = self.bounds.get().size;
        if !self.viewport_ready()
            || self.options_open
            || self.external.is_some()
            || size.width <= px(0.)
            || size.height <= px(48.)
        {
            return None;
        }
        let nodes = self.data.nodes.len();
        let count = nodes + self.data.edges.len();
        if count == 0 {
            return None;
        }
        let current = self
            .selected_node
            .or_else(|| self.selected_edge.map(|i| nodes + i));
        let index = match step {
            "next" => current.map_or(0, |i| (i + 1) % count),
            "previous" => current.map_or(count - 1, |i| (i + count - 1) % count),
            _ => self.neighbor(step)?,
        };
        if index >= nodes {
            let i = index - nodes;
            let edge = &self.data.edges[i];
            let id = edge.id.clone();
            self.data.index.get(&edge.from_node)?;
            self.data.index.get(&edge.to_node)?;
            self.set_nodes(Default::default());
            self.selected_edge = Some(i);
            self.frame_selection();
            return Some((true, id));
        }
        self.set_nodes([index].into());
        self.excerpt = None;
        let n = &self.data.nodes[index];
        let id = n.id.clone();
        let area = rect(n);
        let r = self.screen(n);
        // Keep the user's zoom and pan only as far as necessary for a visible card.
        let margin = px(16.);
        let available = point(
            size.width - margin * 2.,
            size.height - px(48.) - margin * 2.,
        );
        if r.size.width > available.x || r.size.height > available.y {
            self.frame_area(area);
        } else {
            let shift = |lo: Pixels, hi: Pixels, min: Pixels, max: Pixels| {
                (min - lo).max(px(0.)) - (hi - max).max(px(0.))
            };
            self.pan += point(
                shift(r.left(), r.right(), margin, size.width - margin),
                shift(r.top(), r.bottom(), px(48.) + margin, size.height - margin),
            );
        }
        Some((false, id))
    }
}

impl Desk {
    pub(super) fn traversal_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(v) = &self.board else {
            return false;
        };
        let key = &e.keystroke;
        let m = key.modifiers;
        if m.alt
            || !self.workspace.canvas
            || !self.view_focus.is_focused(w)
            || !v.viewport_ready()
            || v.options_open
            || v.external.is_some()
            || cx.has_active_drag()
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
        {
            return false;
        }
        let step = match key.key.as_str() {
            "tab" if !m.control && !m.platform => {
                if m.shift {
                    "previous"
                } else {
                    "next"
                }
            }
            dir @ ("left" | "right" | "up" | "down")
                if !m.shift && (v.read_only || m.control || m.platform) =>
            {
                dir
            }
            _ => return false,
        };
        if self.board.as_mut().and_then(|v| v.traverse(step)).is_some() {
            cx.notify();
        }
        w.prevent_default();
        cx.stop_propagation();
        true
    }
}
