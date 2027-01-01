use super::*;

impl Desk {
    pub(super) fn canvas_space_down(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let k = &e.keystroke;
        if !matches!(k.key.as_str(), "space" | " ")
            || k.modifiers.alt
            || k.modifiers.control
            || k.modifiers.platform
            || !self.view_focus.is_focused(w)
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
        {
            return false;
        }
        let Some(v) = self.board.as_mut().filter(|v| {
            !v.options_open
                && v.find.is_none()
                && (v.viewport_ready()
                    || v.pan_drag.is_some()
                    || (v.drag.is_some() && v.gesture.is_some()))
        }) else {
            return false;
        };
        if v.space_key.is_none() && !e.is_held {
            let blur = cx.on_blur(&self.view_focus, w, |desk, _, cx| {
                if let Some(v) = desk.board.as_mut() {
                    v.space_key = None;
                    v.pan_drag = None;
                    cx.notify();
                }
            });
            let deactivate = cx.observe_window_activation(w, |desk, w, cx| {
                if !w.is_window_active()
                    && let Some(v) = desk.board.as_mut()
                {
                    v.space_key = None;
                    v.pan_drag = None;
                    cx.notify();
                }
            });
            v.space_key = Some((blur, deactivate));
            cx.notify();
        }
        w.prevent_default();
        cx.stop_propagation();
        true
    }

    pub(crate) fn canvas_space_up(
        &mut self,
        e: &gpui::KeyUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(e.keystroke.key.as_str(), "space" | " ")
            && let Some(v) = self.board.as_mut()
            && v.space_key.take().is_some()
        {
            cx.notify();
        }
    }

    pub(super) fn canvas_help_button(&self, v: &View, cx: &Context<Self>) -> impl IntoElement {
        let title = self
            .appearance
            .language
            .text("Справка по холсту", "Canvas help");
        let generation = Arc::downgrade(&v.generation);
        div()
            .id("canvas-help")
            .absolute()
            .right_2()
            .bottom_2()
            .size(px(26.))
            .rounded_full()
            .bg(self.panel())
            .shadow_sm()
            .flex()
            .items_center()
            .justify_center()
            .role(Role::Button)
            .aria_label(title)
            .cursor_pointer()
            .child("?")
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(title).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |desk, _, w, cx| {
                if let Some(v) = desk.board.as_mut().filter(|v| {
                    generation.ptr_eq(&Arc::downgrade(&v.generation)) && v.viewport_ready()
                }) {
                    v.help_open = !(v.options_open && v.help_open);
                    v.options_open = v.help_open;
                    v.png_export = None;
                    desk.view_focus.focus(w, cx);
                    cx.notify();
                }
            }))
    }

    pub(super) fn canvas_help_panel(&self, v: &View, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let bounds = v.bounds.clone();
        let tint = self.selected();
        let mut panel = div().flex().flex_col().gap_1().p_2().text_sm().child(
            div()
                .px_2()
                .py_1()
                .child(lang.text("Управление холстом", "Canvas controls")),
        );
        for (keys, action) in help_rows(lang, self.workspace.canvas_options, v.read_only) {
            panel = panel.child(
                div()
                    .px_2()
                    .py_1()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap_2()
                    .child(action)
                    .child(div().text_xs().rounded_md().px_1().bg(tint).child(keys)),
            );
        }
        let done = lang.text("Готово", "Done");
        panel = panel.child(
            div()
                .id("canvas-help-close")
                .role(Role::Button)
                .aria_label(done)
                .cursor_pointer()
                .rounded_md()
                .px_2()
                .py_1()
                .hover(move |d| d.bg(tint))
                .child(done)
                .on_click(cx.listener(move |desk, _, w, cx| {
                    if let Some(v) = desk
                        .board
                        .as_mut()
                        .filter(|v| std::rc::Rc::ptr_eq(&bounds, &v.bounds) && v.help_open)
                    {
                        v.help_open = false;
                        v.options_open = false;
                        desk.view_focus.focus(w, cx);
                        cx.notify();
                    }
                })),
        );
        div()
            .absolute()
            .right_2()
            .bottom(px(42.))
            .w(px(440.))
            .max_w_full()
            .occlude()
            .bg(self.panel())
            .rounded_lg()
            .shadow_lg()
            .child(
                panel
                    .id("canvas-help-rows")
                    .max_h((v.bounds.get().size.height - px(96.)).max(px(64.)))
                    .overflow_y_scroll(),
            )
    }
}

pub(super) fn help_rows(
    lang: vault::UiLanguage,
    opts: Options,
    locked: bool,
) -> Vec<(String, &'static str)> {
    let primary = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    };
    let alt = if cfg!(target_os = "macos") {
        "Option"
    } else {
        "Alt"
    };
    let drag = lang.text("перетаскивание", "drag");
    let wheel = lang.text("колесо", "wheel");
    let arrows = lang.text("стрелки", "arrows");
    let space = lang.text("Пробел", "Space");
    let modified = format!("{primary} + {wheel}");
    let (pan, zoom) = if opts.vertical_wheel {
        (wheel.to_owned(), modified)
    } else {
        (modified, wheel.to_owned())
    };
    let mut rows = vec![
        (format!("{space} + {drag}"), lang.text("Панорама", "Pan")),
        (
            lang.text("Средняя кнопка", "Middle button").to_owned(),
            lang.text("Перетащить холст", "Drag canvas"),
        ),
        (pan, lang.text("Прокрутить холст", "Scroll canvas")),
        (
            format!("{zoom} / {space} + {wheel}"),
            lang.text("Изменить масштаб", "Zoom"),
        ),
        (
            "Shift + 1".into(),
            lang.text("Вместить холст", "Zoom to fit"),
        ),
        (
            "Shift + 2".into(),
            lang.text("Вместить выделение", "Zoom to selection"),
        ),
        (
            "Tab / Shift + Tab".into(),
            lang.text("Следующая / предыдущая", "Next / previous"),
        ),
        (
            format!("{primary} + {arrows}"),
            lang.text("Перейти к соседней карточке", "Select nearby card"),
        ),
        (
            format!("{primary} + {drag}"),
            lang.text("Рамка на пустом месте", "Box select on background"),
        ),
        (
            lang.text("Shift + щелчок", "Shift + click").into(),
            lang.text("Изменить выделение", "Toggle selection"),
        ),
        (
            format!("{primary} + A"),
            lang.text("Выделить всё", "Select all"),
        ),
        (format!("{primary} + C"), lang.text("Копировать", "Copy")),
    ];
    if !locked {
        rows.extend([
            (
                format!("{primary} + X / V"),
                lang.text("Вырезать / вставить", "Cut / paste"),
            ),
            (
                format!("{alt} + {drag}"),
                lang.text("Дублировать", "Duplicate"),
            ),
            (
                format!("Shift + {drag}"),
                lang.text("Двигать по одной оси", "Move along one axis"),
            ),
            (
                lang.text("Край или угол", "Edge or corner").into(),
                lang.text("Изменить размер", "Resize"),
            ),
            (
                lang.text("Shift + край", "Shift + edge").into(),
                lang.text("Сохранять пропорции", "Keep aspect ratio"),
            ),
            (
                space.into(),
                lang.text("Отключить привязку при движении", "Bypass snap during drag"),
            ),
            (arrows.into(), lang.text("Сдвинуть на 1", "Move by 1")),
            (
                format!("Shift + {arrows}"),
                lang.text("Сдвинуть на шаг сетки", "Move by grid spacing"),
            ),
            (
                "Enter / Esc".into(),
                lang.text("Проверить сдвиг / отменить", "Review move / cancel"),
            ),
        ]);
    }
    rows
}
