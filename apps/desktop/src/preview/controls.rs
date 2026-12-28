use super::*;

#[derive(Clone, Copy)]
pub(super) enum Control {
    Pin(bool),
    History(bool),
    Expand(bool),
    Close,
}

pub(super) fn card_size(viewport: Size<Pixels>, expanded: bool) -> Option<Size<Pixels>> {
    let compact = preview_size(viewport)?;
    Some(if expanded {
        size(
            (viewport.width - px(16.)).min(px(760.)),
            (viewport.height - px(16.)).min(px(600.)),
        )
    } else {
        compact
    })
}

impl Desk {
    pub(crate) fn pinned_preview_key(
        &mut self,
        window: Option<AnyWindowHandle>,
        key: &Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = key.modifiers;
        let history = m.alt && matches!(key.key.as_str(), "left" | "right");
        if m.shift
            || m.control
            || m.platform
            || (!history
                && (m.alt || !matches!(key.key.as_str(), "pageup" | "pagedown" | "escape")))
        {
            return false;
        }
        let Some(h) = self
            .hover
            .as_ref()
            .filter(|h| h.pinned && h.in_window(window) && h.valid(self, cx))
        else {
            return false;
        };
        if h.moving() {
            if key.key == "escape"
                && let Some(h) = self.hover.as_mut()
            {
                h.cancel_move();
                cx.notify();
            }
            return true;
        }
        if key.key == "escape" {
            self.dismiss_hover(cx);
            return true;
        }
        if history {
            let _ = self.travel_preview(None, key.key == "right", cx);
            return true;
        }
        let Some(Ok(data)) = &h.result else {
            return false;
        };
        if data.pages.count() < 2 {
            return false;
        }
        let current = data.pages.index;
        let next = if key.key == "pageup" {
            current.saturating_sub(1)
        } else {
            (current + 1).min(data.pages.count() - 1)
        };
        if current != next
            && let Err(msg) = self.set_preview_page(next, cx)
        {
            self.status = msg.into();
            cx.notify();
        }
        true
    }

    pub(super) fn preview_control(
        &mut self,
        control: Control,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if matches!(control, Control::Close) {
            self.dismiss_hover(cx);
            return Ok(());
        }
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.zoom.is_some()
            || !self.workspace.page_preview
            || !self
                .hover
                .as_ref()
                .is_some_and(|h| h.result.is_some() && h.valid(self, cx))
        {
            return Err("Wait for a current preview");
        }
        let h = self.hover.as_mut().ok_or("Preview closed")?;
        match control {
            Control::History(forward) => return self.travel_preview(None, forward, cx),
            Control::Pin(on) => h.pinned = on,
            Control::Expand(on) => h.expanded = on,
            Control::Close => unreachable!(),
        }
        h.serial = next_serial();
        // Keep the content generation alive for in-flight Base cover loads.
        cx.notify();
        Ok(())
    }

    pub(super) fn preview_buttons(&self, h: &Hover, width: Pixels) -> Div {
        use Control::*;
        let lang = self.appearance.language;
        let mut bar = div().flex().flex_none().items_center();
        let buttons = [
            (
                "preview-back",
                History(false),
                Icon::Back,
                false,
                lang.text("Назад в предпросмотре · Alt+←", "Back in preview · Alt+←"),
            ),
            (
                "preview-forward",
                History(true),
                Icon::Forward,
                false,
                lang.text(
                    "Вперёд в предпросмотре · Alt+→",
                    "Forward in preview · Alt+→",
                ),
            ),
            (
                "preview-pin",
                Pin(!h.pinned),
                Icon::PinView,
                h.pinned,
                if h.pinned {
                    lang.text("Открепить предпросмотр", "Unpin preview")
                } else {
                    lang.text(
                        "Закрепить до щелчка снаружи",
                        "Keep open until outside click",
                    )
                },
            ),
            (
                "preview-expand",
                Expand(!h.expanded),
                if h.expanded {
                    Icon::ShrinkPreview
                } else {
                    Icon::ExpandPreview
                },
                h.expanded,
                if h.expanded {
                    lang.text("Вернуть обычный размер", "Restore preview size")
                } else {
                    lang.text("Увеличить предпросмотр", "Expand preview")
                },
            ),
            (
                "preview-close",
                Close,
                Icon::Close,
                false,
                lang.text("Закрыть предпросмотр", "Close preview"),
            ),
        ];
        for (id, command, icon, active, label) in buttons {
            if h.result.is_none() && !matches!(command, Close) {
                continue;
            }
            if let History(forward) = command {
                let stack = if forward {
                    &h.history.forward
                } else {
                    &h.history.back
                };
                if stack.is_empty() || width < px(170.) {
                    continue;
                }
            }
            if width < px(112.) && matches!(command, Expand(_)) {
                continue;
            }
            let serial = h.serial;
            let desk = h.desk.clone();
            bar = bar.child(
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(label)
                    .size(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .rounded_sm()
                    .when(active, |d| d.bg(self.selected()))
                    .hover(|d| d.bg(rgba(0x88888848)))
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
                    .child(self.glyph(icon, 15.))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        let _ = desk.update(cx, |d, cx| {
                            if d.hover.as_ref().is_some_and(|h| serial == h.serial) {
                                let _ = d.preview_control(command, cx);
                            }
                        });
                    }),
            );
        }
        bar
    }
}
