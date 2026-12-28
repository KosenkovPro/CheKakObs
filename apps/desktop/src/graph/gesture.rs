use super::*;

#[derive(Clone, Copy)]
pub(super) struct Drag {
    start: Point<Pixels>,
    pan: Point<Pixels>,
    node: Option<usize>,
    delta: Point<Pixels>,
    moving: bool,
}

impl Graph {
    pub(crate) fn cancel_gesture(&mut self) -> bool {
        if let Some(drag) = self.drag.take() {
            self.pan = drag.pan;
            self.hover = None;
            return true;
        }
        self.focused.take().is_some()
    }

    pub(super) fn begin(&mut self, pos: Point<Pixels>) {
        if self.loading || self.frame < self.layout.frames.len() {
            return;
        }
        self.drag = Some(Drag {
            start: pos,
            pan: self.pan,
            node: self.hit(pos),
            delta: Point::default(),
            moving: false,
        });
    }

    pub(super) fn update_drag(&mut self, pos: Point<Pixels>) {
        let Some(drag) = &mut self.drag else { return };
        let delta = pos - drag.start;
        if !drag.moving && delta.x.abs() + delta.y.abs() <= px(5.) {
            return;
        }
        drag.moving = true;
        drag.delta = delta;
        self.hover = drag.node;
        if drag.node.is_none() {
            self.pan = drag.pan + delta
        }
    }

    pub(super) fn moving_node(&self) -> Option<(usize, Point<Pixels>)> {
        let drag = self.drag.filter(|d| d.moving)?;
        let i = drag.node?;
        let node = self
            .index
            .as_ref()?
            .nodes
            .get(self.layout.nodes.get(i)?.id)?;
        (self.options.local.as_ref() != Some(&node.path)).then_some((i, drag.delta))
    }

    pub(super) fn set_position(
        &mut self,
        i: usize,
        delta: Option<Point<Pixels>>,
    ) -> vault::Result<()> {
        let index = self.index.as_ref().ok_or("Граф недоступен")?;
        let n = self.layout.nodes.get(i).ok_or("Узел больше не виден")?;
        let path = &index.nodes[n.id].path;
        if self.options.local.as_ref() == Some(path) {
            return Err("Центр локального графа закреплён автоматически".into());
        }
        if delta.is_none() && self.options.pins.remove(path).is_some() {
            return Ok(());
        }
        let delta = delta.unwrap_or_default();
        let scale = self.scale(self.bounds.get());
        if scale <= 0. || !scale.is_finite() {
            return Err("Дождитесь отображения графа".into());
        }
        let at = [
            n.x + f32::from(delta.x) / scale,
            n.y + f32::from(delta.y) / scale,
        ];
        self.options.pin(path.clone(), at)
    }
}

impl Desk {
    pub(super) fn graph_pin(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(g) = &mut self.graph else { return };
        if g.loading || g.drag.is_some() || g.frame < g.layout.frames.len() {
            return;
        }
        let Some(i) = g.hit(pos) else { return };
        match g.set_position(i, None) {
            Ok(()) => self.build_graph(false, cx),
            Err(message) => self.status = message,
        }
        cx.notify();
    }

    pub(super) fn finish_graph_drag(
        &mut self,
        e: &MouseUpEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(g) = &mut self.graph else { return };
        g.update_drag(e.position);
        let Some(drag) = g.drag.take() else { return };
        cx.notify();
        if drag.moving {
            if let Some(i) = drag.node {
                match g.set_position(i, Some(drag.delta)) {
                    Ok(()) => {
                        g.pending = Some((i, drag.delta));
                        self.build_graph(false, cx)
                    }
                    Err(message) => self.status = message,
                }
            }
            return;
        }
        let Some(i) = drag.node else {
            g.link_offset = None;
            g.focused = None;
            return;
        };
        if g.hit(e.position) != Some(i) {
            return;
        }
        if e.modifiers.shift {
            g.link_offset = None;
            g.focused = if g.focused == Some(i) { None } else { Some(i) };
            return;
        }
        self.activate_graph_node(i, e.modifiers.control, w, cx);
    }
    pub(super) fn activate_graph_node(
        &mut self,
        i: usize,
        toggle: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(g) = &self.graph else { return };
        let Some(index) = &g.index else { return };
        let node = &index.nodes[g.layout.nodes[i].id];
        let path = node.path.clone();
        let kind = node.kind;
        if kind == Kind::Missing {
            self.click_missing_node(i, w, cx);
            return;
        }
        if kind == Kind::Note {
            self.click_graph_note(path, None, w, cx);
            return;
        }
        if let Some(host) = &self.graph_host {
            host.route(
                move |owner, w, cx| {
                    if kind == Kind::Tag {
                        owner.select_tag(path.trim_start_matches('#'), toggle, w, cx);
                    } else if kind == Kind::Canvas
                        || (kind == Kind::Attachment && owner.v.local_media(&path).is_some())
                    {
                        owner.action(Cmd::Open(path), w, cx);
                    } else {
                        return;
                    }
                    w.activate_window();
                },
                cx,
            );
            return;
        }
        if kind == Kind::Tag {
            self.select_tag(path.trim_start_matches('#'), toggle, w, cx)
        } else if kind == Kind::Canvas
            || (kind == Kind::Attachment && self.v.local_media(&path).is_some())
        {
            self.action(Cmd::Open(path), w, cx)
        } else {
            self.status = path
        }
    }
}
