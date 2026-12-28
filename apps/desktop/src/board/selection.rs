use super::*;
use std::collections::BTreeSet;

impl View {
    pub(super) fn queue_selection(
        &mut self,
        focus: Vec<vault::CanvasMatch>,
        fallback: Vec<String>,
    ) {
        if focus.is_empty() {
            self.pending_selection = fallback;
        } else if let [vault::CanvasMatch::Edge(id)] = focus.as_slice() {
            self.pending_edge = Some(id.clone());
        } else {
            self.pending_selection = focus
                .into_iter()
                .filter_map(|item| match item {
                    vault::CanvasMatch::Node(id) => Some(id),
                    vault::CanvasMatch::Edge(_) => None,
                })
                .collect();
        }
    }

    pub(super) fn frame_area(&mut self, area: Bounds<Pixels>) {
        let size = self.bounds.get().size;
        let fit = |available: Pixels, extent: Pixels| {
            f32::from(available).max(1.) / f32::from(extent).max(1.)
        };
        let scale = fit(size.width - px(96.), area.size.width)
            .min(fit(size.height - px(144.), area.size.height))
            .min(1.);
        self.zoom = 1.;
        self.zoom = (scale / self.scale()).clamp(0.1, 128.);
        self.pan = (self.center - area.center()) * self.scale();
    }

    pub(super) fn frame_selection(&mut self) -> bool {
        if !self.viewport_ready()
            || self.options_open
            || self.bounds.get().size.height <= px(48.)
            || self.bounds.get().size.width <= px(0.)
        {
            return false;
        }
        let area = if let Some(edge) = self.selected_edge.and_then(|i| self.data.edges.get(i)) {
            let node = |id: &str| {
                self.data
                    .index
                    .get(id)
                    .and_then(|&i| self.data.nodes.get(i))
                    .map(rect)
            };
            node(&edge.from_node)
                .zip(node(&edge.to_node))
                .map(|(a, b)| a.union(&b))
        } else {
            self.selection()
                .into_iter()
                .filter_map(|i| self.data.nodes.get(i))
                .map(rect)
                .reduce(|a, b| a.union(&b))
        };
        let Some(area) = area else {
            return false;
        };
        self.marked = None;
        self.excerpt = None;
        self.frame_area(area);
        if let Some(i) = self.selected_edge {
            self.reveal_edge_label(i);
        }
        true
    }

    // A loop's midpoint can be far from the card. Only pan when the label
    // would otherwise be clipped by the toolbar or viewport.
    pub(super) fn reveal_edge_label(&mut self, index: usize) {
        let edge = &self.data.edges[index];
        let size = self.bounds.get().size;
        let from = self.screen(&self.data.nodes[self.data.index[&edge.from_node]]);
        let to = self.screen(&self.data.nodes[self.data.index[&edge.to_node]]);
        let label = cubic(edge_curve(from, to, edge), 0.5);
        let x = self.label_width(&edge.id) * 0.5 + px(8.);
        let y = px(15.);
        let center = middle(self);
        let safe = point(
            label
                .x
                .clamp(x.min(center.x), (size.width - x).max(center.x)),
            label
                .y
                .clamp((px(48.) + y).min(center.y), (size.height - y).max(center.y)),
        );
        self.pan += safe - label;
    }

    pub(super) fn viewport_ready(&self) -> bool {
        self.edit.is_none()
            && self.history.is_none()
            && self.arrange.is_none()
            && self.gesture.is_none()
            && self.drag.is_none()
            && self.marquee.is_none()
            && self.scroll_drag.is_none()
            && self.wire.is_none()
            && self.pending.is_none()
            && self.error.is_none()
    }

    pub(super) fn layer_at(&self, p: Point<Pixels>, cycle: bool) -> Option<usize> {
        let mut hits = self
            .data
            .nodes
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, n)| self.screen(n).contains(&p))
            .map(|(i, _)| i);
        let first = hits.next()?;
        if cycle && let Some(current) = self.selected_node {
            if current == first {
                return hits.next().or(Some(first));
            }
            if hits.any(|i| i == current) {
                return hits.next().or(Some(first));
            }
        }
        Some(first)
    }

    pub(super) fn layer_label(&self, index: usize) -> String {
        let n = &self.data.nodes[index];
        let value = match &n.kind {
            Kind::Text { text } => text.as_str(),
            Kind::File { file, .. } => file.as_str(),
            Kind::Link { url } => url.as_str(),
            Kind::Group { label, .. } => label.as_deref().unwrap_or("Группа"),
        };
        let title = value
            .trim()
            .lines()
            .next()
            .unwrap_or(&n.id)
            .chars()
            .take(64)
            .collect::<String>();
        format!("Слой {} из {} · {title}", index + 1, self.data.nodes.len())
    }

    /// Returns whether a pointer click may also follow a card destination.
    /// Selection itself never opens a file or activates a URL.
    pub(super) fn pick_at(&mut self, p: Point<Pixels>, extend: bool, cycle: bool) -> bool {
        let top = self.layer_at(p, false);
        if extend && let Some(i) = top {
            self.toggle_node(i);
            return false;
        }
        self.multi.clear();
        self.selected_edge = self.edge_at(p, top.is_none(), cycle);
        self.marked = None;
        self.selected_node = if self.selected_edge.is_some() {
            None
        } else if cycle {
            self.layer_at(p, true)
        } else {
            top
        };
        !cycle && self.selected_node.is_some()
    }

    pub(super) fn select_all_nodes(&mut self) {
        self.set_nodes((0..self.data.nodes.len()).collect());
    }

    pub(super) fn set_nodes(&mut self, mut set: BTreeSet<usize>) {
        self.selected_node = set.first().copied();
        if set.len() < 2 {
            set.clear()
        }
        self.multi = set;
        self.selected_edge = None;
        self.marked = None;
    }
    pub(super) fn selection(&self) -> BTreeSet<usize> {
        let mut set = self.multi.clone();
        set.extend(self.selected_node);
        set
    }
    pub(super) fn toggle_node(&mut self, index: usize) {
        let mut set = self.selection();
        if !set.remove(&index) {
            set.insert(index);
        }
        self.set_nodes(set);
    }
    pub(super) fn draw_marquee(&mut self, start: Point<Pixels>, end: Point<Pixels>) {
        let origin = point(start.x.min(end.x), start.y.min(end.y)) - self.bounds.get().origin;
        self.marquee = Some(Bounds::new(
            origin,
            size((start.x - end.x).abs(), (start.y - end.y).abs()),
        ));
    }
    pub(super) fn finish_marquee(&mut self, extend: bool) {
        let Some(area) = self.marquee.take() else {
            return;
        };
        let mut set = if extend {
            self.selection()
        } else {
            BTreeSet::new()
        };
        if area.size.width + area.size.height >= px(5.) {
            for (i, node) in self.data.nodes.iter().enumerate() {
                let r = self.screen(node);
                if r.left() >= area.left()
                    && r.top() >= area.top()
                    && r.right() <= area.right()
                    && r.bottom() <= area.bottom()
                {
                    set.insert(i);
                }
            }
        }
        self.set_nodes(set);
    }
    pub(super) fn paint_selection(&self, mut stage: Div) -> Div {
        // The selected card may be fully occluded by an opaque higher layer.
        if self.multi.is_empty()
            && let Some(i) = self.selected_node
            && let Some(n) = self.data.nodes.get(i)
            && i + 1 < self.data.nodes.len()
        {
            let r = self.screen(n);
            if r.right() >= px(0.)
                && r.bottom() >= px(0.)
                && r.left() <= self.bounds.get().size.width
                && r.top() <= self.bounds.get().size.height
            {
                stage = stage.child(
                    div()
                        .absolute()
                        .left(r.left())
                        .top(r.top())
                        .w(r.size.width)
                        .h(r.size.height)
                        .rounded_lg()
                        .border_2()
                        .border_color(rgb(0xb792ff)),
                );
            }
        }
        if let Some(area) = self.marquee {
            stage = stage.child(
                div()
                    .absolute()
                    .left(area.left())
                    .top(area.top())
                    .w(area.size.width)
                    .h(area.size.height)
                    .border_1()
                    .border_color(rgb(0xb792ff))
                    .bg(rgba(0xa779ff25)),
            );
        }
        stage
    }
}
impl Desk {
    pub(super) fn copy_cards(&mut self, cut: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = self.board.as_ref() else { return };
        if let Some(index) = v.selected_node
            && let Some(draft) =
                v.data
                    .selection_draft(&v.path, &v.data.nodes[index].id, &v.selection())
        {
            if cut {
                self.cut_cards(draft, w, cx);
            } else {
                match self.v.canvas_clip(&draft) {
                    Ok(text) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        self.status = format!("Скопировано карточек · {}", draft.count());
                    }
                    Err(error) => self.status = error,
                }
            }
        }
    }
    pub(super) fn selection_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(v) = &mut self.board else {
            return false;
        };
        let m = e.keystroke.modifiers;
        if !m.control && !m.platform && !m.alt && !m.shift && self.view_focus.is_focused(w) && v.scroll_card_key(&e.keystroke.key) {
            w.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        if m.shift
            && !m.control
            && !m.platform
            && !m.alt
            && matches!(e.keystroke.key.as_str(), "2" | "@" | "\"")
            && self.view_focus.is_focused(w)
            && v.frame_selection()
        {
            w.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        if v.edit.is_some()
            || v.history.is_some()
            || v.pending.is_some()
            || v.error.is_some()
            || v.drag.is_some()
            || v.wire.is_some()
            || !self.view_focus.is_focused(w)
            || m.shift
            || m.alt
            || !(m.control || m.platform)
        {
            return false;
        }
        match e.keystroke.key.as_str() {
            "a" => v.select_all_nodes(),
            "c" | "x"
                if v.viewport_ready()
                    && !v.options_open
                    && v.external.is_none()
                    && v.selected_node.is_some() =>
            {
                if !e.is_held {
                    self.copy_cards(e.keystroke.key == "x", w, cx);
                }
            }
            "v" if v.viewport_ready() && !v.options_open && v.external.is_none() => {
                if !e.is_held {
                    self.paste_cards(None, w, cx);
                }
            }
            "d" if v.selected_node.is_some() => {
                if !e.is_held {
                    self.edit_selection(edit::Tool::Duplicate, w, cx)
                }
            }
            _ => return false,
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
        true
    }
}
