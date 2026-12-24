use super::*;
use std::collections::BTreeSet;

impl View {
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
            "a" => v.set_nodes((0..v.data.nodes.len()).collect()),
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
