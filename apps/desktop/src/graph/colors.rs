use super::*;

pub(super) fn palette() -> impl Iterator<Item = u32> {
    COLORS
        .into_iter()
        .chain([0xff5252, 0xff9638, 0x378df5, 0x17a873, 0xffffff, 0x000000])
}

pub(super) struct ColorEdit {
    pub(super) group: EntityId,
    pub(super) input: Entity<InputState>,
    _subscription: Subscription,
}

pub(super) fn parse_rgb(text: &str) -> Option<u32> {
    let code = text.trim();
    let code = code.strip_prefix('#').unwrap_or(code);
    if !code.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match code.len() {
        6 => u32::from_str_radix(code, 16).ok(),
        3 => Some(
            code.bytes()
                .fold(0, |n, b| n * 256 + 17 * (b as char).to_digit(16).unwrap()),
        ),
        _ => None,
    }
}

impl Graph {
    pub(super) fn color_preview(&self, cx: &App) -> Option<(usize, u32)> {
        let edit = self.color_edit.as_ref()?;
        let applied = self.applied.as_ref()?;
        if self.loading || self.error.is_some() || applied.groups != self.requested {
            return None;
        }
        let index = self
            .inputs
            .iter()
            .position(|row| row.input.entity_id() == edit.group)?;
        let input = edit.input.read(cx);
        if input.is_composing() || applied.groups.get(index)? != &self.inputs[index].value(cx) {
            return None;
        }
        Some((index, parse_rgb(&input.value())?))
    }
}

impl Desk {
    pub(super) fn preview_graph_color(
        &mut self,
        editor: EntityId,
        color: u32,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = self
            .graph
            .as_ref()
            .and_then(|g| g.color_edit.as_ref())
            .filter(|e| e.input.entity_id() == editor && !e.input.read(cx).is_composing())
        else {
            return false;
        };
        edit.input.update(cx, |input, cx| {
            input.set_value(format!("#{color:06X}"), w, cx);
            input.focus(w, cx);
        });
        cx.notify();
        true
    }

    pub(super) fn pick_graph_color(
        &mut self,
        group: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(g) = self.graph.as_mut() else { return };
        let Some(row) = g.inputs.iter().find(|row| row.input.entity_id() == group) else {
            return;
        };
        if g.color_edit.as_ref().is_some_and(|e| e.group == group) {
            g.color_edit = None;
            row.input.update(cx, |field, cx| field.focus(w, cx));
        } else {
            let value = format!("#{:06X}", row.color);
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("#RRGGBB")
                    .default_value(value)
            });
            let sub = cx.subscribe(
                &input,
                |_, _, event: &gpui_component::input::InputEvent, cx| {
                    if matches!(event, gpui_component::input::InputEvent::Change) {
                        cx.notify();
                    }
                },
            );
            input.update(cx, |i, cx| i.focus(w, cx));
            g.color_edit = Some(ColorEdit {
                group,
                input,
                _subscription: sub,
            });
        }
        cx.notify();
    }

    pub(super) fn finish_graph_color(
        &mut self,
        editor: EntityId,
        apply: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(g) = self.graph.as_mut() else { return };
        let Some(edit) = g
            .color_edit
            .as_ref()
            .filter(|e| e.input.entity_id() == editor)
        else {
            return;
        };
        if edit.input.read(cx).is_composing() {
            return;
        }
        let Some(row) = g
            .inputs
            .iter_mut()
            .find(|r| r.input.entity_id() == edit.group)
        else {
            return;
        };
        let old = row.color;
        if apply {
            let Some(color) = parse_rgb(&edit.input.read(cx).value()) else {
                return;
            };
            row.color = color;
        }
        let changed = old != row.color;
        row.input.update(cx, |i, cx| i.focus(w, cx));
        g.color_edit = None;
        if changed {
            self.build_graph(false, cx);
        }
        cx.notify();
    }

    pub(crate) fn graph_color_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = self.graph.as_ref().and_then(|g| g.color_edit.as_ref()) else {
            return false;
        };
        if !edit.input.read(cx).focus_handle(cx).is_focused(w) {
            return false;
        }
        let key = e.keystroke.key.as_str();
        if edit.input.read(cx).is_composing() || !matches!(key, "enter" | "escape") {
            return true;
        }
        w.prevent_default();
        cx.stop_propagation();
        if !e.is_held {
            self.finish_graph_color(edit.input.entity_id(), key == "enter", w, cx);
        }
        true
    }

    pub(super) fn graph_color_editor(
        &self,
        g: &Graph,
        id: EntityId,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let edit = g.color_edit.as_ref().filter(|e| e.group == id)?;
        let lang = self.appearance.language;
        let original = g
            .inputs
            .iter()
            .find(|row| row.input.entity_id() == id)?
            .color;
        let reset = format!(
            "{} · #{original:06X}",
            lang.text("Вернуть исходный цвет", "Restore original color")
        );
        let editor = edit.input.entity_id();
        let value = parse_rgb(&edit.input.read(cx).value());
        let mut palette = div().flex().flex_wrap().gap_1();
        for (i, color) in self::palette().enumerate() {
            let hex = format!("#{color:06X}");
            palette = palette.child(
                div()
                    .id(("graph-swatch", i))
                    .size(px(23.))
                    .rounded_md()
                    .role(Role::Button)
                    .aria_label(hex.clone())
                    .bg(rgb(color))
                    .border_2()
                    .border_color(if value == Some(color) {
                        self.accent()
                    } else {
                        self.selected()
                    })
                    .cursor_pointer()
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(hex.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.preview_graph_color(editor, color, w, cx);
                    })),
            );
        }
        let button = |apply: bool| {
            div()
                .id(if apply { "color-apply" } else { "color-cancel" })
                .role(Role::Button)
                .cursor_pointer()
                .px_2()
                .py_1()
                .rounded_md()
                .hover(|d| d.bg(rgba(0x88888848)))
                .child(if apply {
                    lang.text("Применить", "Apply")
                } else {
                    lang.text("Отмена", "Cancel")
                })
                .on_click(
                    cx.listener(move |s, _, w, cx| s.finish_graph_color(editor, apply, w, cx)),
                )
        };
        Some(
            div()
                .flex()
                .flex_col()
                .p_2()
                .gap_2()
                .text_xs()
                .child(palette)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(Input::new(&edit.input)))
                        .child(
                            div()
                                .id(("graph-original-color", editor))
                                .role(Role::Button)
                                .aria_label(reset.clone())
                                .cursor_pointer()
                                .size(px(24.))
                                .flex_none()
                                .rounded_md()
                                .border_1()
                                .border_color(self.selected())
                                .bg(rgb(original))
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(reset.clone())
                                        .build(w, cx)
                                })
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.preview_graph_color(editor, original, w, cx);
                                })),
                        )
                        .child(
                            div()
                                .size(px(24.))
                                .flex_none()
                                .rounded_md()
                                .border_1()
                                .border_color(self.selected())
                                .when_some(value, |d, color| d.bg(rgb(color))),
                        ),
                )
                .when(value.is_none(), |d| {
                    d.child(lang.text("Введите #RGB или #RRGGBB", "Enter #RGB or #RRGGBB"))
                })
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .when(value.is_some(), |d| d.child(button(true)))
                        .child(button(false)),
                ),
        )
    }
}
