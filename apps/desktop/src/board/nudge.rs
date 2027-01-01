use super::*;
use vault::board::Geometry;

impl Desk {
    pub(super) fn end_nudge(&mut self, review: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = self.board.as_mut().filter(|v| v.nudge_preview().is_some()) else {
            return;
        };
        if review && (v.external.is_some() || !v.compatible_preview(self.workspace.canvas_options))
        {
            return;
        }
        if let Some((draft, next, duplicate)) = v.finish_drag()
            && review
        {
            self.review_geometry(draft, next, duplicate, w, cx);
        } else {
            self.view_focus.focus(w, cx);
        }
        cx.notify();
    }

    pub(super) fn nudge_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.board.is_none()
            || !self.workspace.canvas
            || !self.view_focus.is_focused(w)
            || self.mcp_dialog_open()
            || cx.has_active_drag()
        {
            return false;
        }
        let busy = self.jump_busy(cx);
        let Some(v) = self.board.as_mut() else {
            return false;
        };
        let active = v.nudge_preview().is_some();
        let k = &e.keystroke;
        let m = k.modifiers;
        if m.control || m.platform || m.alt {
            if active && matches!(k.key.as_str(), "a" | "d" | "z" | "y" | "1" | "!" | "delete") {
                w.prevent_default();
                cx.stop_propagation();
                return true;
            }
            return false;
        }
        if busy && !(active && k.key == "escape") {
            return false;
        }
        let options = self.workspace.canvas_options;
        let step = if m.shift { options.spacing } else { 1 };
        let delta = match k.key.as_str() {
            "up" => (0, -step),
            "down" => (0, step),
            "left" => (-step, 0),
            "right" => (step, 0),
            "enter" | "escape" if active => {
                if !e.is_held {
                    self.end_nudge(k.key == "enter", w, cx);
                }
                w.prevent_default();
                cx.stop_propagation();
                return true;
            }
            _ if active => {
                w.prevent_default();
                cx.stop_propagation();
                return true;
            }
            _ => return false,
        };
        if !v.nudge(delta.0, delta.1, options) && !active {
            return false;
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
        true
    }

    pub(super) fn nudge_panel(
        &self,
        v: &View,
        old: Geometry,
        next: Geometry,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let kind = v.gesture.as_ref().map(|g| g.kind());
        let delta = if kind == Some("resize") {
            format!(
                "{} · {} × {} → {} × {}   X {}   Y {}",
                lang.text("Размер", "Size"),
                old.width,
                old.height,
                next.width,
                next.height,
                next.x,
                next.y
            )
        } else {
            format!(
                "{} · X {} ({:+})    Y {} ({:+})",
                if kind == Some("duplicate") {
                    lang.text("Копирование", "Duplicate")
                } else {
                    lang.text("Перемещение", "Move")
                },
                next.x,
                next.x - old.x,
                next.y,
                next.y - old.y
            )
        };
        let target = v.nudge_preview().map(|(draft, _)| draft.id().to_owned());
        let compatible = v.compatible_preview(self.workspace.canvas_options);
        let mut actions = div().flex().gap_2().items_center();
        for (review, label) in [
            (false, lang.text("Отмена · Esc", "Cancel · Esc")),
            (true, lang.text("Проверить · Enter", "Review · Enter")),
        ] {
            let bounds = v.bounds.clone();
            let target = target.clone();
            let disabled = review && (old == next || v.external.is_some() || !compatible);
            let tint = self.selected();
            actions = actions.child(
                div()
                    .id(("canvas-nudge", review as usize))
                    .role(Role::Button)
                    .aria_label(label)
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .child(label)
                    .when(disabled, |b| b.opacity(0.45))
                    .when(!disabled, |b| {
                        b.cursor_pointer()
                            .hover(move |b| b.bg(tint))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if s.board.as_ref().is_some_and(|b| {
                                    std::rc::Rc::ptr_eq(&bounds, &b.bounds)
                                        && b.gesture.as_ref().map(|g| g.kind()) == kind
                                        && b.nudge_preview().is_some_and(|(draft, g)| {
                                            g == next && Some(draft.id()) == target.as_deref()
                                        })
                                }) {
                                    s.end_nudge(review, w, cx);
                                }
                            }))
                    }),
            );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .items_start()
            .pt_2()
            .child(
                div()
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .p_2()
                    .gap_1()
                    .bg(self.panel())
                    .rounded_lg()
                    .shadow_lg()
                    .text_sm()
                    .child(delta)
                    .when(!compatible, |d| {
                        d.child(lang.text(
                            "Окно или привязка изменились. Отмените и повторите жест.",
                            "Window or snapping changed. Cancel and repeat the gesture.",
                        ))
                    })
                    .child(div().text_xs().child(format!(
                        "{} · 1     Shift + {} · {}",
                        lang.text("Стрелки", "Arrows"),
                        lang.text("стрелки", "arrows"),
                        self.workspace.canvas_options.spacing
                    )))
                    .child(actions),
            )
    }
}
