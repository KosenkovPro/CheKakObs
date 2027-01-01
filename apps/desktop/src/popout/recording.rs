use super::*;

impl Popout {
    // The main window owns the writer and capture lifetime. Return to it
    // after dispatch so inspecting an editor in this window is not reentrant.
    pub(super) fn record_command(&mut self, cmd: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        let host = w.window_handle();
        let owner = self.owner;
        let desk = self.desk.clone();
        let Ok(Some(intent)) = desk.read_with(cx, |d, _| d.recording_intent(&cmd, Some(host)))
        else {
            return;
        };
        let window = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, main, cx| {
                let outcome = desk.update(cx, |d, cx| {
                    let result =
                        if intent.current(d) {
                            d.record_in(cmd, Some(host), main, cx)
                        } else {
                            Err(d.appearance.language.text(
                            "Изменилась вкладка или состояние диктофона. Повторите команду.",
                            "The tab or recorder changed. Retry the command.",
                        ).to_owned())
                        };
                    if let Err(message) = &result {
                        d.status = message.clone();
                        d.audio.notice = message.clone();
                    }
                    cx.notify();
                    result.err()
                });
                if let Ok(error) = outcome {
                    let _ = window.update(cx, |p, cx| {
                        p.format_error = error;
                        cx.notify();
                    });
                }
            });
        });
    }
    pub(super) fn record_button(
        &self,
        id: &'static str,
        label: &'static str,
        cmd: Cmd,
        source: (&Desk, AnyWindowHandle),
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let intent = source.0.recording_intent(&cmd, Some(source.1));
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .flex_none()
            .px_2()
            .py_1()
            .rounded_md()
            .hover(|d| d.bg(rgba(0x88888832)))
            .child(label)
            .on_click(cx.listener(move |p, _, w, cx| {
                if !p
                    .desk
                    .read_with(cx, |d, _| intent.as_ref().is_some_and(|i| i.current(d)))
                    .unwrap_or(false)
                {
                    cx.notify();
                    return;
                }
                p.window_command(cmd.clone(), palette::Source::Key(false), w, cx);
            }))
    }
    pub(super) fn recording_bar(&self, d: &Desk, h: AnyWindowHandle, cx: &Context<Self>) -> Div {
        let bar = div()
            .flex()
            .flex_none()
            .flex_col()
            .bg(d.panel())
            .px_2()
            .py_1();
        let lang = d.appearance.language;
        if d.audio.saving {
            return bar.child(lang.text(
                "Сохранение и проверка аудиозаписи…",
                "Saving and verifying recording…",
            ));
        }
        let (label, action) = d.audio.recording_label(d.recording_tab(Some(h)), lang);
        bar.child(
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .items_center()
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_color(rgb(if d.appearance.light {
                            0xae2346
                        } else {
                            0xff8094
                        }))
                        .child(label),
                )
                .children(d.audio.level_meter())
                .when_some(d.audio.pause_button(lang), |bar, (label, cmd)| {
                    bar.child(self.record_button("window-record-pause", label, cmd, (d, h), cx))
                })
                .child(self.record_button(
                    "window-record-stop",
                    action,
                    Cmd::StopRecording,
                    (d, h),
                    cx,
                ))
                .child(self.record_button(
                    "window-record-cancel",
                    lang.text("Отменить запись", "Discard recording"),
                    Cmd::CancelRecording,
                    (d, h),
                    cx,
                )),
        )
        .when(!d.audio.notice.is_empty(), |bar| {
            bar.child(div().text_xs().child(d.audio.notice.clone()))
        })
    }
}
