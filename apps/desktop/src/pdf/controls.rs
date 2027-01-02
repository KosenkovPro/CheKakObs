use super::*;
use gpui_component::input::InputEvent;

pub(super) struct PageEntry {
    pub(super) zoom: bool,
    input: Entity<InputState>,
    _subscription: Subscription,
}

impl PageEntry {
    pub(super) fn token(&self, cx: &App) -> String {
        crate::mcp_session::digest_hex(&format!(
            "{:?}",
            (
                self.input.entity_id(),
                self.zoom,
                self.input.read(cx).value(),
                self.composing(cx)
            )
        ))
    }

    pub(super) fn composing(&self, cx: &App) -> bool {
        self.input.read(cx).is_composing()
    }
}

impl Desk {
    pub(super) fn dismiss_pdf_entry(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.pdf.entry = None;
        self.pdf.message.clear();
        self.view_focus.focus(w, cx);
        cx.notify();
    }

    pub(super) fn edit_pdf_page(
        &mut self,
        digit: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_pdf_number(digit, false, w, cx)
    }

    pub(super) fn edit_pdf_number(
        &mut self,
        digit: Option<&str>,
        zoom: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = &self.pdf.active else { return };
        if self
            .pdf
            .find
            .as_ref()
            .is_some_and(|f| f.input.read(cx).is_composing())
        {
            return;
        }
        let text = if zoom {
            self.pdf.current_percent().unwrap_or(100).to_string()
        } else {
            digit
                .map(str::to_owned)
                .unwrap_or_else(|| t.page.to_string())
        };
        let input = cx.new(|cx| InputState::new(w, cx));
        input.update(cx, |i, cx| {
            i.set_value(text, w, cx);
            i.focus(w, cx);
            if digit.is_none() {
                i.select_all(w, cx);
            }
        });
        let sub = cx.subscribe(&input, |s, field, ev: &InputEvent, cx| {
            if s.pdf
                .entry
                .as_ref()
                .is_none_or(|entry| entry.input != field)
            {
                return;
            }
            if matches!(ev, InputEvent::Blur) {
                s.pdf.entry = None;
            }
            if matches!(ev, InputEvent::Blur | InputEvent::Change) {
                s.pdf.message.clear();
                cx.notify();
            }
        });
        self.pdf.entry = Some(PageEntry {
            zoom,
            input,
            _subscription: sub,
        });
        self.pdf.message.clear();
        cx.notify();
    }

    pub(crate) fn pdf_entry_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(entry) = &self.pdf.entry else {
            return false;
        };
        let field = entry.input.read(cx);
        if !field.focus_handle(cx).is_focused(w) {
            return false;
        }
        if field.is_composing() {
            return true;
        }
        let k = &e.keystroke;
        let close = hotkeys::close_view(k);
        if !close && !matches!(k.key.as_str(), "enter" | "escape") {
            return true;
        }
        cx.stop_propagation();
        w.prevent_default();
        if e.is_held {
            return true;
        }
        if k.key == "enter" {
            let text = entry.input.read(cx).value();
            let text = text.trim();
            if entry.zoom {
                if let Some(code) = parse_zoom(text) {
                    self.pdf.set_zoom(code);
                    self.dismiss_pdf_entry(w, cx);
                } else {
                    self.pdf.message = self
                        .appearance
                        .language
                        .text(
                            "Введите целое число от 25 до 400%",
                            "Enter a whole percentage from 25 to 400",
                        )
                        .into();
                    entry.input.update(cx, |i, cx| i.select_all(w, cx));
                }
                cx.notify();
                return true;
            }
            let count = self
                .pdf
                .active
                .as_ref()
                .and_then(|t| self.pdf.page_count(t));
            if text.len() <= 9
                && text.bytes().all(|b| b.is_ascii_digit())
                && let Ok(n) = text.parse::<u32>()
                && count.is_some_and(|max| (1..=max).contains(&n))
            {
                self.goto_pdf_page(n, w, cx);
            } else {
                let lang = self.appearance.language;
                self.pdf.message = match count {
                    Some(max) => format!(
                        "{} 1–{max}",
                        lang.text("Введите номер страницы", "Enter a page number")
                    ),
                    None => lang
                        .text("Дождитесь загрузки PDF", "Wait for the PDF to load")
                        .into(),
                };
                entry.input.update(cx, |i, cx| i.select_all(w, cx));
                cx.notify();
            }
        } else {
            self.dismiss_pdf_entry(w, cx);
            if close {
                self.close_pdf(w, cx);
            }
        }
        true
    }

    pub(super) fn zoom_input(&self) -> Option<Div> {
        let entry = self.pdf.entry.as_ref().filter(|e| e.zoom)?;
        Some(div().flex_none().w(px(78.)).child(Input::new(&entry.input)))
    }

    pub(super) fn page_number(&self, t: &PdfTarget, count: String, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let mut row = div().flex().items_center().gap_1().flex_none();
        if let Some(entry) = self.pdf.entry.as_ref().filter(|e| !e.zoom) {
            row = row.child(div().w(px(90.)).child(Input::new(&entry.input)));
        } else {
            let hover = self.chrome_hover();
            row = row.child(
                div()
                    .id("pdf-page-number")
                    .role(Role::Button)
                    .aria_label(lang.text("Перейти к странице", "Go to page"))
                    .cursor_pointer()
                    .rounded_sm()
                    .px_2()
                    .py_1()
                    .bg(self.tab_surface())
                    .border_1()
                    .border_color(self.chrome_line())
                    .hover(move |d| d.bg(hover))
                    .child(t.page.to_string())
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(
                            lang.text("Перейти к странице", "Go to page"),
                        )
                        .build(w, cx)
                    })
                    .on_click(cx.listener(|s, _, w, cx| s.edit_pdf_page(None, w, cx))),
            );
        }
        row.child(
            div()
                .text_color(self.muted_text())
                .child(format!("/ {count}")),
        )
    }
}

fn parse_zoom(text: &str) -> Option<i32> {
    let digits = text.strip_suffix('%').unwrap_or(text).trim();
    if digits.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    vault::PdfState::zoom_code(digits.parse().ok()?)
}

fn step_zoom(code: i32, increase: bool) -> i32 {
    let Some(percent) = vault::PdfState::zoom_percent(code) else {
        return if increase { 1 } else { 0 };
    };
    let next = if increase {
        ((percent / 25 + 1) * 25).min(400)
    } else {
        (percent - 1) / 25 * 25
    };
    vault::PdfState::zoom_code(next).unwrap_or(0)
}

impl Pdf {
    pub(super) fn zoom_scale(level: i32) -> f32 {
        vault::PdfState::zoom_percent(level).unwrap_or(100) as f32 / 100.
    }

    fn current_percent(&self) -> Option<i32> {
        if !matches!(
            self.zoom,
            vault::PdfState::FIT_WIDTH | vault::PdfState::FIT_HEIGHT
        ) {
            return vault::PdfState::zoom_percent(self.zoom);
        }
        let scale = self.effective_scale(self.get(self.active.as_ref()?)?);
        (scale > 0.).then(|| (100. * scale).round() as i32)
    }

    pub(super) fn step_zoom(&mut self, increase: bool) {
        let code = if matches!(
            self.zoom,
            vault::PdfState::FIT_WIDTH | vault::PdfState::FIT_HEIGHT
        ) {
            self.current_percent().unwrap_or(100).clamp(25, 400)
        } else {
            self.zoom
        };
        self.set_zoom(step_zoom(code, increase));
    }

    pub(super) fn width_top(&self) -> Option<u16> {
        if self.zoom != vault::PdfState::FIT_WIDTH {
            return None;
        }
        let page = self.active.as_ref()?.page;
        let (stored_page, height, fraction) = self.width_anchor.get()?;
        if page != stored_page {
            return None;
        }
        let top = if height > 0. {
            -f32::from(self.scroll.offset().y) / height
        } else {
            fraction
        };
        Some((top.clamp(0., 1.) * f32::from(u16::MAX)).round() as u16)
    }

    pub(super) fn track_width(&self, page: u32) -> impl IntoElement + use<> {
        let scroll = self.scroll.clone();
        let anchor = self.width_anchor.clone();
        let followed = self.continuous()
            && self
                .active
                .as_ref()
                .and_then(|t| self.page_count(t))
                .is_some_and(|count| page < count);
        canvas(
            move |paper, w, _| {
                let height = f32::from(paper.size.height);
                if height <= 0. || scroll.bounds().size.height <= px(0.) {
                    return;
                }
                if let Some((old_page, old_height, top)) = anchor.get()
                    && old_page == page
                    && old_height != height
                {
                    let limit = if followed {
                        paper.size.height
                    } else {
                        (paper.size.height - scroll.bounds().size.height).max(px(0.))
                    };
                    let next = point(px(0.), -px(height * top).min(limit));
                    if next != scroll.offset() {
                        scroll.set_offset(next);
                        w.request_animation_frame();
                    }
                }
                anchor.set(Some((
                    page,
                    height,
                    (-f32::from(scroll.offset().y) / height).clamp(0., 1.),
                )));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    pub(super) fn set_zoom(&mut self, level: i32) {
        if self.zoom == level {
            return;
        }
        self.zoom_remainder = 0.;
        self.width_anchor.set(None);
        let size = self.scroll.bounds().size;
        if let Some(p) = self.active.as_ref().and_then(|t| self.get(t))
            && level > 0
            && size.width > px(0.)
            && size.height > px(0.)
        {
            let offset = self.scroll.offset();
            let resolve = |code| {
                if code == vault::PdfState::FIT_HEIGHT {
                    f32::from(size.height) / p.height.max(1) as f32
                } else if code == vault::PdfState::FIT_WIDTH {
                    f32::from(size.width) / p.width.max(1) as f32
                } else {
                    Self::zoom_scale(code)
                }
            };
            let scale = resolve(level);
            // Fit mode centers the whole sheet. Fixed sizes are top-left aligned.
            let axis = |extent: f32, view: Pixels, old: Pixels| {
                let half = f32::from(view) * 0.5;
                let old_scale = resolve(self.zoom);
                let at = if self.zoom == 0 || extent * old_scale <= 2. * half {
                    extent * 0.5
                } else {
                    (half - f32::from(old)) / old_scale
                };
                px((half - at * scale).clamp((2. * half - extent * scale).min(0.), 0.))
            };
            if level == vault::PdfState::FIT_WIDTH {
                // Start at the top when leaving a full-page overview. Preserve
                // the first visible line when switching from a fixed scale.
                let old_height = p.height.max(1) as f32 * resolve(self.zoom);
                let top = if self.zoom == 0 {
                    0.
                } else {
                    (-f32::from(offset.y) / old_height).clamp(0., 1.)
                };
                if let Some(t) = &self.active {
                    self.width_anchor.set(Some((t.page, 0., top)));
                }
                self.scroll
                    .set_offset(point(px(0.), -px(p.height as f32 * scale * top)));
            } else {
                self.scroll.set_offset(point(
                    axis(p.width as f32, size.width, offset.x),
                    axis(p.height as f32, size.height, offset.y),
                ));
            }
        } else {
            self.scroll.set_offset(Default::default());
        }
        if level == 0 {
            self.reveal_mark.set(false);
        } else if self.zoom == 0
            && self.find.is_none()
            && self.region.is_none()
            && self
                .active
                .as_ref()
                .is_some_and(|t| t.annotation().is_some())
        {
            self.reveal_mark.set(true);
        }
        self.zoom = level;
    }
}

#[cfg(test)]
mod zoom_tests {
    use super::*;

    #[test]
    fn exact_percent_preserves_presets_and_steps_to_nearest_stop() {
        for percent in 25..=400 {
            let code = parse_zoom(&format!("{percent} %")).unwrap();
            assert_eq!(vault::PdfState::zoom_percent(code), Some(percent));
        }
        for (code, percent) in [(1, 75), (2, 100), (3, 125), (4, 150), (5, 175)] {
            assert_eq!(parse_zoom(&percent.to_string()), Some(code));
        }
        for bad in ["0", "24%", "401", "1.5", "-50", "75%%", ""] {
            assert_eq!(parse_zoom(bad), None);
        }
        assert_eq!(step_zoom(0, true), 1);
        assert_eq!(step_zoom(137, false), 3);
        assert_eq!(step_zoom(137, true), 4);
        assert_eq!(step_zoom(5, true), 200);
        assert_eq!(step_zoom(400, true), 400);
        assert_eq!(step_zoom(25, false), 0);
    }
}
