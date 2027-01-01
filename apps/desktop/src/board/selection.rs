use super::*;
use std::collections::BTreeSet;

// Stored separately from explicit post-edit targets, which take priority.
pub(super) struct Resume {
    nodes: Vec<String>,
    primary: Option<String>,
    explicit: bool,
    edge: Option<String>,
    find: Option<find::Find>,
}

impl View {
    pub(super) fn layout_selection(&self) -> Option<vault::BoardSelection> {
        if self.pending.is_some() || self.error.is_some() {
            return self.saved_selection.clone();
        }
        let edge = self.selected_edge;
        let primary = if edge.is_none() {
            Some(self.selected_node?)
        } else {
            None
        };
        if edge.is_none() && self.multi.len() > vault::BoardSelection::MAX_NODES {
            return None;
        }
        let saved = vault::BoardSelection {
            revision: self.data.file_revision().to_owned(),
            nodes: if edge.is_some() {
                Vec::new()
            } else {
                self.selection().into_iter().collect()
            },
            primary,
            edge,
            explicit_layer: self.chosen_layer().is_some(),
        };
        saved.matches_board(&self.data).then_some(saved)
    }

    pub(super) fn restore_saved_selection(&mut self) {
        let Some(saved) = self.saved_selection.take() else {
            return;
        };
        if self.resume.is_some()
            || self.marked.is_some()
            || self.pending_edge.is_some()
            || !self.pending_selection.is_empty()
            || !saved.matches_board(&self.data)
        {
            return;
        }
        self.set_nodes(saved.nodes.into_iter().collect());
        self.selected_node = saved.primary;
        self.selected_edge = saved.edge;
        if saved.explicit_layer {
            self.explicit_layer = saved.primary;
        }
    }

    pub(super) fn suspend_view(&mut self) -> Box<Resume> {
        if let Some(resume) = self.resume.take() {
            return resume;
        }
        let primary = self
            .selected_node
            .and_then(|i| self.data.nodes.get(i))
            .map(|n| n.id.clone());
        let nodes = self
            .selection()
            .into_iter()
            .filter_map(|i| self.data.nodes.get(i).map(|n| n.id.clone()))
            .collect();
        let edge = self
            .selected_edge
            .and_then(|i| self.data.edges.get(i))
            .map(|e| e.id.clone());
        let explicit = self.selected_node.is_some() && self.explicit_layer == self.selected_node;
        Box::new(Resume {
            nodes,
            primary,
            explicit,
            edge,
            find: self.suspend_find(),
        })
    }

    pub(super) fn resume_view(&mut self, cx: &mut Context<Desk>) {
        let Some(saved) = self.resume.take() else {
            return;
        };
        if self.pending_selection.is_empty() && self.pending_edge.is_none() {
            if let Some(edge) = saved.edge {
                self.selected_edge = self.data.edges.iter().position(|e| e.id == edge);
            } else {
                let indices = saved
                    .nodes
                    .iter()
                    .filter_map(|id| self.data.index.get(id).copied())
                    .collect();
                self.set_nodes(indices);
                if let Some(primary) = saved
                    .primary
                    .and_then(|id| self.data.index.get(&id).copied())
                {
                    self.selected_node = Some(primary);
                    self.explicit_layer = saved.explicit.then_some(primary);
                }
            }
        }
        self.find = saved.find;
        if self.find.is_some() {
            Desk::scan_view(self, true, cx);
        }
    }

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
        self.arrange.is_none() && self.arrangement_idle()
    }

    pub(super) fn arrangement_idle(&self) -> bool {
        self.edit.is_none()
            && self.history.is_none()
            && self.group_jump.is_none()
            && self.gesture.is_none()
            && self.drag.is_none()
            && self.pan_drag.is_none()
            && self.marquee.is_none()
            && self.scroll_drag.is_none()
            && self.wire.is_none()
            && self.pending.is_none()
            && self.error.is_none()
    }

    pub(super) fn layers_at(&self, p: Point<Pixels>) -> impl Iterator<Item = usize> + '_ {
        self.data
            .nodes
            .iter()
            .enumerate()
            .rev()
            .filter(move |(_, n)| self.screen(n).contains(&p))
            .map(|(i, _)| i)
    }

    pub(super) fn pick_layer(&mut self, p: Point<Pixels>, index: usize) -> bool {
        if !self.viewport_ready()
            || self.external.is_some()
            || self.options_open
            || !self
                .data
                .nodes
                .get(index)
                .is_some_and(|node| self.screen(node).contains(&p))
        {
            return false;
        }
        self.set_nodes([index].into());
        self.explicit_layer = Some(index);
        self.hot_node = None;
        self.excerpt = None;
        true
    }

    // A group selected by an ordinary click must not capture subsequent
    // gestures on its children. Only explicit layer choices take priority.
    pub(super) fn chosen_layer(&self) -> Option<usize> {
        self.explicit_layer.filter(|&i| {
            self.selected_node == Some(i) && self.selected_edge.is_none() && self.multi.is_empty()
        })
    }

    pub(super) fn action_layer(&self, p: Point<Pixels>) -> Option<usize> {
        self.chosen_layer()
            .filter(|&i| self.screen(&self.data.nodes[i]).contains(&p))
            .or_else(|| self.layer_at(p, false))
    }

    pub(super) fn layer_at(&self, p: Point<Pixels>, cycle: bool) -> Option<usize> {
        let mut hits = self.layers_at(p);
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

    pub(super) fn layer_label(&self, index: usize, lang: vault::UiLanguage) -> String {
        let n = &self.data.nodes[index];
        let value = match &n.kind {
            Kind::Text { text } => text.as_str(),
            Kind::File { file, .. } => file.as_str(),
            Kind::Link { url } => url.as_str(),
            Kind::Group { label, .. } => label.as_deref().unwrap_or(lang.text("Группа", "Group")),
        };
        let title = value
            .trim()
            .lines()
            .next()
            .unwrap_or(&n.id)
            .chars()
            .take(64)
            .collect::<String>();
        format!(
            "{} {} {} {} · {title}",
            lang.text("Слой", "Layer"),
            index + 1,
            lang.text("из", "of"),
            self.data.nodes.len()
        )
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
        self.explicit_layer = if cycle { self.selected_node } else { None };
        self.hot_node = None;
        !cycle && self.selected_node.is_some()
    }

    pub(super) fn select_all_nodes(&mut self) {
        self.set_nodes((0..self.data.nodes.len()).collect());
    }

    pub(super) fn set_nodes(&mut self, mut set: BTreeSet<usize>) {
        self.explicit_layer = None;
        self.selected_node = set.first().copied();
        if set.len() < 2 {
            set.clear()
        }
        self.multi = set;
        self.selected_edge = None;
        self.marked = None;
    }
    pub(super) fn selected_clip(&self) -> Option<vault::board::CardDraft> {
        let node = self.data.nodes.get(self.selected_node?)?;
        self.data
            .selection_draft(&self.path, &node.id, &self.selection())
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
    pub(super) fn copy_selected_cards(&mut self, cx: &mut Context<Self>) -> vault::Result<usize> {
        let v = self.board.as_ref().ok_or("Холст закрыт")?;
        if v.diagram_pending() {
            return Err(self
                .appearance
                .language
                .text("Дождитесь копирования схемы", "Wait for diagram copy")
                .into());
        }
        let draft = v.selected_clip().ok_or("Выберите карточку или группу")?;
        let text = self.v.canvas_clip(&draft)?;
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let count = draft.count();
        self.status = format!(
            "{} · {count}",
            self.appearance
                .language
                .text("Скопировано карточек", "Cards copied")
        );
        cx.notify();
        Ok(count)
    }

    pub(super) fn copy_cards(&mut self, cut: bool, w: &mut Window, cx: &mut Context<Self>) {
        if cut {
            if let Some(draft) = self.board.as_ref().and_then(View::selected_clip) {
                self.cut_cards(draft, w, cx);
            }
        } else if let Err(message) = self.copy_selected_cards(cx) {
            self.status = message;
            cx.notify();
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
        if !m.control
            && !m.platform
            && !m.alt
            && !m.shift
            && self.view_focus.is_focused(w)
            && v.scroll_card_key(&e.keystroke.key)
        {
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
            || !crate::hotkeys::primary(m)
        {
            return false;
        }
        match crate::hotkeys::chord(&e.keystroke).as_deref() {
            Some("Ctrl+A") => v.select_all_nodes(),
            Some(action @ ("Ctrl+C" | "Ctrl+X"))
                if v.viewport_ready()
                    && !v.options_open
                    && v.external.is_none()
                    && v.selected_node.is_some() =>
            {
                if !e.is_held {
                    self.copy_cards(action == "Ctrl+X", w, cx);
                }
            }
            Some("Ctrl+V") if v.viewport_ready() && !v.options_open && v.external.is_none() => {
                if !e.is_held {
                    self.paste_cards(None, w, cx);
                }
            }
            Some("Ctrl+D") if v.selected_node.is_some() => {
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
