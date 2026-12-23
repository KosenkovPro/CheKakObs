use super::*;
use groups::Pane;

impl Desk {
    pub(super) fn toggle_reader(
        &mut self,
        target: PaneTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.review.is_some()
            || self.move_progress.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
            || !target.pane(self).is_some_and(|p| {
                !p.state.selected.is_empty()
                    && p.file.is_none()
                    && !p.state.empty_tabs.contains(&true)
            })
            || !self.sync(w, cx)
        {
            return;
        }
        if let Some(p) = target.pane_mut(self) {
            p.state.reading = !p.state.reading;
            self.reload_reader(target, cx);
            self.focus_document(w, cx);
        }
    }

    pub(super) fn note_actions(
        &self,
        target: PaneTarget,
        reading: bool,
        cx: &Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_none()
            .child(self.pane_tool(
                target,
                2,
                if reading { Icon::New } else { Icon::Read },
                if target == PaneTarget::Active {
                    Cmd::Read
                } else {
                    Cmd::OtherRead
                },
                cx,
            ))
            .child(self.pane_tool(target, 15, Icon::More, Cmd::Menu, cx))
    }

    pub(super) fn note_header(
        &self,
        target: PaneTarget,
        path: &str,
        reading: bool,
        cx: &Context<Self>,
    ) -> Div {
        let title = path.trim_end_matches(".md").replace('/', "  /  ");
        let tip = path.to_owned();
        div()
            .flex()
            .w_full()
            .items_center()
            .flex_none()
            .h(px(36.))
            .mb_2()
            .child(self.pane_tool(target, 12, Icon::Back, Cmd::GoBack, cx))
            .child(self.pane_tool(target, 13, Icon::Forward, Cmd::GoForward, cx))
            .child(
                div()
                    .id("note-breadcrumb")
                    .min_w_0()
                    .flex_1()
                    .text_center()
                    .text_color(self.accent())
                    .text_sm()
                    .truncate()
                    .child(title)
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    }),
            )
            .child(self.note_actions(target, reading, cx))
    }

    pub(super) fn inactive_note(&self, p: &Pane, target: PaneTarget, cx: &Context<Self>) -> Div {
        let font = if self.appearance.mono {
            "Consolas"
        } else {
            "Segoe UI"
        };
        let size = px(self.appearance.font as f32);
        let id = p.mirror.entity_id();
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .px_3()
            .pb_4()
            .pt_1()
            .flex()
            .flex_col()
            .items_center()
            .when(self.workspace.header, |d| {
                d.child(self.note_header(target, &p.state.selected, p.state.reading, cx))
            })
            .child(
                div()
                    .id(("mirror-editor", id))
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .font_family(font)
                    .text_size(size)
                    .when(self.workspace.readable, |d| d.max_w(px(760.)))
                    .when(p.state.reading, |d| d.child(self.reading_view(target, cx)))
                    .when(!p.state.reading, |d| {
                        self.card_events(d, id, cx)
                            .on_mouse_move(
                                cx.listener(move |s, e, _, cx| s.hover_editor(id, e, cx)),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |s, ev, _, cx| s.press_mirror(id, ev, cx)),
                            )
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(move |s, ev, w, cx| s.release_mirror(id, ev, w, cx)),
                            )
                            .child(
                                Editor::new(&p.mirror)
                                    .size_full()
                                    .readonly(true)
                                    .appearance(false)
                                    .bordered(false)
                                    .font_family(font)
                                    .text_size(size)
                                    .aria_label(if target == PaneTarget::Secondary {
                                        "Соседняя группа"
                                    } else {
                                        "Группа вкладок"
                                    }),
                            )
                    }),
            )
    }
}
