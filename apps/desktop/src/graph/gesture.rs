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
        self.link_offset = None;
        self.focused.take().is_some()
    }

    pub(super) fn begin(&mut self, pos: Point<Pixels>) {
        if self.loading || self.playing() {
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
        if hotkeys::primary(e.modifiers) && e.modifiers.alt {
            self.split_graph_document(i, e.modifiers.shift, w, cx);
            return;
        }
        if e.modifiers.shift {
            g.link_offset = None;
            g.focused = if g.focused == Some(i) { None } else { Some(i) };
            return;
        }
        self.activate_graph_node(i, hotkeys::primary(e.modifiers), w, cx);
    }
    pub(crate) fn graph_navigation_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        if key == "enter"
            && hotkeys::primary(mods)
            && mods.alt
            && self.view_focus.is_focused(w)
            && !self.tab_menu
            && !self.mcp_dialog_open()
            && !cx.has_active_drag()
        {
            let Some(i) = self.graph.as_ref().and_then(|g| g.focused) else {
                return false;
            };
            if !e.is_held {
                self.split_graph_document(i, mods.shift, w, cx);
            }
            w.prevent_default();
            cx.stop_propagation();
            return true;
        }
        let arrow = matches!(key, "left" | "right" | "up" | "down");
        let zoom = matches!(key, "+" | "=" | "-");
        if !(arrow || zoom || matches!(key, "home" | "enter" | "escape"))
            || mods.control
            || mods.platform
            || (mods.alt && !arrow)
            || (mods.shift && !arrow && !zoom)
            || self.tab_menu
            || self.mcp_dialog_open()
            || cx.has_active_drag()
        {
            return false;
        }
        let Some(g) = self.graph.as_mut() else {
            return false;
        };
        if !self.view_focus.is_focused(w) {
            if key != "enter"
                || !g.panel_open
                || g.busy(cx)
                || !g.query.read(cx).focus_handle(cx).is_focused(w)
            {
                return false;
            }
            if !e.is_held {
                self.view_focus.focus(w, cx);
            }
            w.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        if g.busy(cx)
            || g.loading
            || g.error.is_some()
            || g.pending.is_some()
            || g.playing()
            || g.layout.nodes.is_empty()
        {
            return false;
        }
        match key {
            "enter" => {
                let Some(i) = g.focused.filter(|&i| i < g.layout.nodes.len()) else {
                    return false;
                };
                if !e.is_held {
                    self.activate_graph_node(i, false, w, cx);
                }
            }
            "escape" => {
                if !g.cancel_gesture() {
                    return false;
                }
            }
            _ if zoom => {
                let step = if mods.shift { 1.5 } else { 1.2 };
                let ratio = if key == "-" { 1. / step } else { step };
                g.zoom = (g.zoom * ratio).clamp(0.1, 150.);
            }
            _ if arrow && !mods.alt => {
                let step = px(if mods.shift { 96. } else { 32. });
                match key {
                    "left" => g.pan.x -= step,
                    "right" => g.pan.x += step,
                    "up" => g.pan.y -= step,
                    _ => g.pan.y += step,
                }
            }
            _ => {
                g.navigate_node(key, true);
            }
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
        true
    }

    fn split_graph_document(
        &mut self,
        i: usize,
        down: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(g) = self.graph.as_ref().filter(|g| g.accepts_node_action(cx)) else {
            return;
        };
        let Some(node) = g
            .index
            .as_ref()
            .and_then(|index| index.nodes.get(g.layout.nodes.get(i)?.id))
        else {
            return;
        };
        let destination = navigation::Destination::Split { down };
        if node.kind == Kind::Note
            || matches!(node.kind, Kind::Canvas | Kind::Attachment)
                && navigation::Files::for_graph(self, cx)
                    .is_some_and(|files| files.supports(&node.path, destination))
        {
            self.click_graph_document(node.path.clone(), Some(destination), w, cx);
        }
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
            self.click_graph_document(path, None, w, cx);
            return;
        }
        if let Some(host) = &self.graph_host {
            host.route(
                move |owner, w, cx| {
                    if kind == Kind::Tag {
                        owner.select_tag(path.trim_start_matches('#'), toggle, w, cx);
                    } else if matches!(kind, Kind::Canvas | Kind::Attachment)
                        && owner.tree_window_available(&path)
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
        } else if matches!(kind, Kind::Canvas | Kind::Attachment)
            && self.tree_window_available(&path)
        {
            self.action(Cmd::Open(path), w, cx)
        } else {
            self.status = path
        }
    }
}
