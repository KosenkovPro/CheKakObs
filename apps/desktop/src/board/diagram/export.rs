use super::*;

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub width: f32,
    pub height: f32,
    pub area: f64,
}

impl Frame {
    pub(super) fn output(self, zoom: u16, png: bool) -> Result<(u32, u32, f32), &'static str> {
        let longest = self.width.max(self.height);
        if !longest.is_finite() || longest > 4_000_000. || self.width <= 0. || self.height <= 0. {
            return Err(LARGE);
        }
        let scale = if zoom == 0 {
            (3072. / longest).min(1.5)
        } else {
            f32::from(zoom) / 100.
        };
        let w = (self.width * scale).ceil() as u32;
        let h = (self.height * scale).ceil() as u32;
        if w.max(h) > 16384
            || u64::from(w) * u64::from(h) > 32_000_000
            || (png && self.area * f64::from(scale).powi(2) > 96_000_000.)
        {
            return Err(LARGE);
        }
        Ok((w, h, scale))
    }
}

#[derive(Clone, Copy)]
pub(in crate::board) struct Export {
    pub(super) viewport: bool,
    pub(super) zoom: u16,
    pub(super) private: bool,
    pub(super) logo: bool,
    images: bool,
    frame: Frame,
}

impl Export {
    pub(super) fn region(self, v: &View) -> Result<[f32; 4], &'static str> {
        let size = v.bounds.get().size;
        let scale = v.scale();
        let center = v.center - v.pan * (1. / scale);
        let width = f32::from(size.width) / scale;
        let height = (f32::from(size.height) - 48.) / scale;
        if width <= 0. || height <= 0. || !width.is_finite() || !height.is_finite() {
            return Err(CHANGED);
        }
        Ok([
            f32::from(center.x) - width / 2.,
            f32::from(center.y) - height / 2.,
            width,
            height,
        ])
    }

    fn dimensions(self, v: &View) -> Result<(u32, u32, f32), &'static str> {
        let mut frame = self.frame;
        if self.viewport {
            let [_, _, width, height] = self.region(v)?;
            frame.width = width;
            frame.height = height;
        }
        frame.output(self.zoom, true)
    }

    pub(in crate::board) fn snapshot(self, v: &View) -> serde_json::Value {
        let size = self.dimensions(v).ok().map(|(w, h, _)| [w, h]);
        json!({"viewportOnly":self.viewport,"region":self.viewport.then(||self.region(v).ok()),
            "zoomPercent":self.zoom,"logo":self.logo,"privacy":self.private,"images":self.images,"pixels":size})
    }
}

impl Desk {
    pub(crate) fn canvas_export_action(
        &mut self,
        op: &str,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let v = self
            .board
            .as_mut()
            .filter(|v| {
                self.workspace.canvas
                    && v.viewport_ready()
                    && !v.diagram_pending()
                    && v.external.is_none()
                    && !v.data.nodes.is_empty()
            })
            .ok_or("Open a non-empty Canvas first")?;
        let mut action = Diagram {
            selection: false,
            png: true,
            save: true,
            images: false,
            settings: None,
        };
        if op == "pngOpen" {
            let frame = Drawing::new(
                v,
                Diagram {
                    png: false,
                    ..action
                },
                self.appearance.light,
                &self.pictures,
            )?
            .frame;
            v.help_open = false;
            v.png_export = Some(Export {
                viewport: false,
                zoom: 0,
                private: false,
                logo: true,
                images: ImageScope::new(v, &self.pictures).whole,
                frame,
            });
            v.options_open = true;
        } else {
            let mut s = v
                .png_export
                .filter(|_| v.options_open)
                .ok_or("Open PNG settings first")?;
            match op {
                "pngViewport" => s.viewport = !s.viewport,
                "pngZoom" => {
                    s.zoom = match s.zoom {
                        0 => 25,
                        25 => 50,
                        50 => 75,
                        75 => 100,
                        100 => 150,
                        150 => 200,
                        200 => 300,
                        300 => 400,
                        _ => 0,
                    }
                }
                "pngPrivacy" => s.private = !s.private,
                "pngLogo" => s.logo = !s.logo,
                "pngImages" => s.images = !s.images,
                "pngCancel" => {
                    v.options_open = false;
                    v.png_export = None;
                    cx.notify();
                    return Ok(json!({"closed":true}));
                }
                "pngSave" => {
                    s.dimensions(v)?;
                    action.images = s.images;
                    action.settings = Some(s);
                    if !ImageScope::new(v, &self.pictures).allows(action) {
                        return Err(images::MISSING);
                    }
                    v.options_open = false;
                    let result = self.render_diagram(action, w, cx);
                    if let Some(v) = self.board.as_mut() {
                        if result.is_err() {
                            v.options_open = true;
                        } else {
                            v.png_export = None;
                        }
                    }
                    return result;
                }
                _ => return Err("Unknown PNG setting"),
            }
            v.png_export = Some(s);
        }
        cx.notify();
        Ok(json!({"pngExport":v.png_export.map(|s|s.snapshot(v))}))
    }

    pub(in crate::board) fn canvas_export_panel(
        &self,
        v: &View,
        s: Export,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let estimate = match s.dimensions(v) {
            Ok((w, h, _)) => format!("{w} × {h} px"),
            Err(_) => lang.text("Уменьшите масштаб", "Reduce zoom").to_owned(),
        };
        let zoom = if s.zoom == 0 {
            lang.text("Авто", "Auto").to_owned()
        } else {
            format!("{}%", s.zoom)
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .p_2()
            .gap_1()
            .text_sm()
            .child(
                div()
                    .px_2()
                    .py_1()
                    .child(lang.text("Экспорт PNG", "Export PNG")),
            )
            .child(div().px_2().text_xs().child(estimate));
        let check = |flag: bool, label: &str| format!("{}  {label}", if flag { "✓" } else { "　" });
        for (op, label) in [
            (
                "pngViewport",
                if s.viewport {
                    lang.text("Только видимая область", "Viewport only")
                } else {
                    lang.text("Весь холст", "Full canvas")
                }
                .to_owned(),
            ),
            (
                "pngZoom",
                format!("{} · {zoom}", lang.text("Масштаб", "Zoom")),
            ),
            (
                "pngLogo",
                check(s.logo, lang.text("Показывать CheKakObs", "Show CheKakObs")),
            ),
            (
                "pngPrivacy",
                check(s.private, lang.text("Скрыть текст", "Hide text")),
            ),
            (
                "pngImages",
                check(
                    s.images,
                    lang.text("Включить изображения", "Include images"),
                ),
            ),
            ("pngSave", lang.text("Сохранить…", "Save…").to_owned()),
            ("pngCancel", lang.text("Отмена", "Cancel").to_owned()),
        ] {
            let bounds = v.bounds.clone();
            let tint = self.selected();
            panel = panel.child(
                div()
                    .id(op)
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .hover(move |d| d.bg(tint))
                    .child(label)
                    .on_click(cx.listener(move |desk, _, w, cx| {
                        if !desk
                            .board
                            .as_ref()
                            .is_some_and(|v| std::rc::Rc::ptr_eq(&bounds, &v.bounds))
                        {
                            return;
                        }
                        if let Err(message) = desk.canvas_export_action(op, w, cx) {
                            desk.status = Diagram::error(lang, message).to_owned();
                            cx.notify();
                        }
                    })),
            );
            if op == "pngImages" && s.private && s.images {
                panel = panel.child(div().px_2().text_xs().child(lang.text(
                    "Текст внутри картинок останется",
                    "Text inside images stays visible",
                )));
            }
        }
        div()
            .absolute()
            .top(px(50.))
            .right_2()
            .max_w_full()
            .occlude()
            .bg(self.panel())
            .rounded_lg()
            .shadow_lg()
            .child(
                panel
                    .id("canvas-export-settings")
                    .max_h((v.bounds.get().size.height - px(58.)).max(px(64.)))
                    .overflow_y_scroll(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_estimate_rounds_up_and_bounds_raster_and_card_area() {
        let frame = Frame {
            width: 900.5,
            height: 480.25,
            area: 100_000.,
        };
        assert_eq!(frame.output(200, true), Ok((1801, 961, 2.)));
        let wide = Frame {
            width: 8192.,
            height: 4096.,
            ..frame
        };
        assert_eq!(wide.output(0, true), Ok((3072, 1536, 0.375)));
        assert_eq!(wide.output(100, true), Err(LARGE));
        let layered = Frame {
            area: 25_000_000.,
            ..frame
        };
        assert_eq!(layered.output(200, true), Err(LARGE));
        assert!(layered.output(100, true).is_ok());
    }
}
