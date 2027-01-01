//! Per-edition PDF controls. Neither the vault nor the print dialog inherits them.
use super::*;

const PAPERS: [(&str, f64, f64); 6] = [
    ("A4", 210., 297.),
    ("A3", 297., 420.),
    ("A5", 148., 210.),
    ("Letter", 215.9, 279.4),
    ("Legal", 215.9, 355.6),
    ("Tabloid", 279.4, 431.8),
];
const MARGINS: [u8; 6] = [10, 15, 20, 25, 0, 5];
const MARGIN_PRESETS: [(&str, u8); 3] = [("default", 10), ("minimal", 5), ("none", 0)];
const SCALE_PRESETS: [u8; 9] = [100, 110, 125, 150, 175, 200, 50, 75, 90];
const SCALE_RANGE: std::ops::RangeInclusive<u8> = 10..=200;

// Preserve existing five-byte worker messages. The original nine indices
// remain shortcuts, with intermediate percentages appended to the table.
fn scales() -> impl Iterator<Item = u8> {
    SCALE_PRESETS
        .into_iter()
        .chain(SCALE_RANGE.filter(|v| !SCALE_PRESETS.contains(v)))
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PdfSettings {
    paper: usize,
    margin: usize,
    scale: usize,
    pub(crate) landscape: bool,
    pub(crate) backgrounds: bool,
}

impl PdfSettings {
    #[cfg(any(unix, test))]
    pub(crate) fn encode(self) -> [u8; 5] {
        [
            self.paper as u8,
            self.margin as u8,
            self.scale as u8,
            self.landscape as u8,
            self.backgrounds as u8,
        ]
    }

    #[cfg(any(unix, test))]
    pub(crate) fn decode([paper, margin, scale, landscape, backgrounds]: [u8; 5]) -> Option<Self> {
        PAPERS.get(paper as usize)?;
        MARGINS.get(margin as usize)?;
        scales().nth(scale as usize)?;
        (landscape <= 1 && backgrounds <= 1).then_some(Self {
            paper: paper as usize,
            margin: margin as usize,
            scale: scale as usize,
            landscape: landscape == 1,
            backgrounds: backgrounds == 1,
        })
    }

    pub(crate) fn page_mm(self) -> (f64, f64) {
        let (_, width, height) = PAPERS[self.paper];
        (width, height)
    }

    pub(crate) fn margin_mm(self) -> f64 {
        f64::from(MARGINS[self.margin])
    }

    pub(crate) fn scale(self) -> f64 {
        f64::from(self.percent()) / 100.
    }

    fn percent(self) -> u8 {
        scales().nth(self.scale).expect("validated PDF scale")
    }

    fn preset(self) -> Option<&'static str> {
        MARGIN_PRESETS
            .iter()
            .find(|(_, mm)| *mm == MARGINS[self.margin])
            .map(|(key, _)| *key)
    }

    fn sheet_mm(self) -> [f64; 2] {
        let (w, h) = self.page_mm();
        if self.landscape { [h, w] } else { [w, h] }
    }

    // Web print engines may round the sheet to whole points or CSS pixels.
    fn matches_size(self, actual: Option<[f64; 2]>) -> Option<bool> {
        let [x, y] = actual?;
        let [w, h] = self.sheet_mm();
        Some((x - w).abs() <= 1. && (y - h).abs() <= 1.)
    }

    pub(super) fn describe(self) -> serde_json::Value {
        serde_json::json!({
            "pdfPaper": PAPERS[self.paper].0, "pdfMarginMm": MARGINS[self.margin].to_string(),
            "pdfMarginPreset": self.preset(), "sheetMm": self.sheet_mm(),
            "pdfScalePercent": self.percent().to_string(), "pdfLandscape": self.landscape,
            "pdfBackgrounds": self.backgrounds,
            "choices": {
                "pdfPaper": PAPERS.map(|p| p.0), "pdfMarginMm": MARGINS.map(|v| v.to_string()), "pdfMarginPreset": MARGIN_PRESETS.map(|(key,_)| key),
                "pdfScalePercent": SCALE_RANGE.map(|v| v.to_string()).collect::<Vec<_>>()
            }
        })
    }

    pub(super) fn set(
        &mut self,
        op: &str,
        value: &str,
        enabled: Option<bool>,
    ) -> Result<(), &'static str> {
        let invalid = "Choose a value from edition.pdf.choices";
        match op {
            "pdfPaper" => self.paper = PAPERS.iter().position(|p| p.0 == value).ok_or(invalid)?,
            "pdfMarginPreset" => {
                let (_, mm) = MARGIN_PRESETS
                    .iter()
                    .find(|(key, _)| *key == value)
                    .ok_or(invalid)?;
                self.margin = MARGINS.iter().position(|v| v == mm).ok_or(invalid)?;
            }
            "pdfMarginMm" => {
                self.margin = MARGINS
                    .iter()
                    .position(|v| v.to_string() == value)
                    .ok_or(invalid)?
            }
            "pdfScalePercent" => {
                let percent = value.parse::<u8>().map_err(|_| invalid)?;
                if percent.to_string() != value {
                    return Err(invalid);
                }
                self.scale = scales().position(|v| v == percent).ok_or(invalid)?
            }
            "pdfLandscape" => self.landscape = enabled.ok_or("Expected enabled")?,
            "pdfBackgrounds" => self.backgrounds = enabled.ok_or("Expected enabled")?,
            _ => return Err("Unknown PDF option"),
        }
        Ok(())
    }

    fn cycle(&mut self, index: usize, large_step: bool) {
        match index {
            0 => self.paper = (self.paper + 1) % PAPERS.len(),
            1 => self.landscape = !self.landscape,
            2 => {
                // Default → Minimal → None → additional millimetre choices.
                let next_mm = match MARGINS[self.margin] {
                    10 => 5,
                    5 => 0,
                    0 => 15,
                    15 => 20,
                    20 => 25,
                    _ => 10,
                };
                self.margin = MARGINS
                    .iter()
                    .position(|&mm| mm == next_mm)
                    .unwrap_or_default();
            }
            3 => {
                self.scale = if self.scale < SCALE_PRESETS.len() {
                    (self.scale + 1) % SCALE_PRESETS.len()
                } else {
                    0
                }
            }
            4 => self.backgrounds = !self.backgrounds,
            5 => *self = Self::default(),
            6 | 7 => {
                let step = if large_step { 10 } else { 1 };
                let percent = if index == 6 {
                    self.percent().saturating_sub(step)
                } else {
                    self.percent().saturating_add(step)
                }
                .clamp(*SCALE_RANGE.start(), *SCALE_RANGE.end());
                if let Some(index) = scales().position(|v| v == percent) {
                    self.scale = index;
                }
            }
            _ => {}
        }
    }
}

impl Desk {
    pub(super) fn pdf_controls(&self, panel: &Panel, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let pdf = panel.pdf;
        let margin = match pdf.preset() {
            Some("default") => lang.text("По умолчанию", "Default"),
            Some("minimal") => lang.text("Минимальные", "Minimal"),
            Some("none") => lang.text("Без полей", "None"),
            _ => lang.text("Поля", "Margins"),
        };
        let labels = [
            format!("PDF · {}", PAPERS[pdf.paper].0),
            if pdf.landscape {
                lang.text("Альбомная", "Landscape")
            } else {
                lang.text("Книжная", "Portrait")
            }
            .into(),
            format!(
                "{} {} {}",
                margin,
                MARGINS[pdf.margin],
                lang.text("мм", "mm")
            ),
            format!("{} {}%", lang.text("Масштаб", "Scale"), pdf.percent()),
            if pdf.backgrounds {
                lang.text("Фон включён", "Backgrounds on")
            } else {
                lang.text("Фон выключен", "Backgrounds off")
            }
            .into(),
            lang.text("Сбросить", "Reset").into(),
            "−".into(),
            "+".into(),
        ];
        let version = panel.review_version;
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .items_center()
            .text_sm()
            .children([0, 1, 2, 6, 3, 7, 4, 5].into_iter().map(|index: usize| {
                let label = labels[index].clone();
                let token = panel.token.clone();
                let tip = match index {
                    0 => {
                        let [w, h] = pdf.sheet_mm();
                        format!("{label} · {w} × {h} {}", lang.text("мм", "mm"))
                    }
                    2 => format!("{} · {label}", lang.text("Поля", "Margins")),
                    6 => lang
                        .text(
                            "Уменьшить на 1% · Shift на 10%",
                            "Decrease by 1% · Shift for 10%",
                        )
                        .into(),
                    7 => lang
                        .text(
                            "Увеличить на 1% · Shift на 10%",
                            "Increase by 1% · Shift for 10%",
                        )
                        .into(),
                    _ => label.clone(),
                };
                div()
                    .id(("pdf-setting", index))
                    .role(Role::Button)
                    .aria_label(tip.clone())
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(self.selected())
                    .hover(|b| b.bg(self.accent()))
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                        if let Some(p) = s.publish.as_mut()
                            && Arc::ptr_eq(&token, &p.token)
                            && p.review_version == version
                            && !p.busy
                            && p.pdf == pdf
                            && p.note.is_some()
                            && p.visual.as_ref().is_some_and(|v| v.printable())
                        {
                            p.pdf.cycle(index, e.modifiers().shift);
                            p.error.clear();
                            cx.notify();
                        }
                    }))
            }))
    }
}

/// Keep only one decoded page. Saving reuses the original bytes, including
/// the print engine's pagination and font choices.
pub(super) struct Proof {
    pub(super) data: Arc<Vec<u8>>,
    pub(super) page: u32,
    pub(super) count: u32,
    pub(super) image: Arc<RenderImage>,
    pub(super) actual_sheet_mm: Option<[f64; 2]>,
    settings: PdfSettings,
}

impl Proof {
    pub(super) fn paper_label(&self) -> &'static str {
        PAPERS[self.settings.paper].0
    }

    pub(super) fn sheet_matches(&self) -> Option<bool> {
        self.settings.matches_size(self.actual_sheet_mm)
    }

    pub(super) fn sheet_label(&self, lang: vault::UiLanguage) -> String {
        let [w, h] = self.settings.sheet_mm();
        let mm = lang.text("мм", "mm");
        let margin = lang.text("заданные поля", "requested margins");
        let sheet = match self.actual_sheet_mm {
            Some([x, y]) if self.sheet_matches() == Some(false) => {
                let expected = lang.text("задано", "requested");
                format!("⚠ PDF {x:.1} × {y:.1} {mm} · {expected} {w} × {h} {mm}")
            }
            Some([x, y]) => format!("{x:.1} × {y:.1} {mm}"),
            None => {
                let unknown = lang.text("размер неизвестен · задано", "size unknown · requested");
                format!("{unknown} {w} × {h} {mm}")
            }
        };
        format!("{sheet} · {margin} {} {mm}", self.settings.margin_mm())
    }

    pub(super) fn scale_percent(&self) -> u8 {
        self.settings.percent()
    }
}

impl Desk {
    pub(super) fn render_pdf_proof(
        &mut self,
        data: Arc<Vec<u8>>,
        page: u32,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.publish.as_mut() else {
            return;
        };
        let Some(edition) = p.edition.clone() else {
            return;
        };
        if p.busy || p.note.is_none() {
            return;
        }
        let Some(plan) = &p.plan else { return };
        if let Err(message) = plan.check_pdf_output(&data) {
            p.error = message;
            cx.notify();
            return;
        }
        let settings = p.pdf;
        let version = p.review_version;
        let token = Arc::downgrade(&p.token);
        let cancel = token.clone();
        let bytes = data.clone();
        p.busy = true;
        p.error.clear();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let frame = cx
                .background_executor()
                .spawn(async move {
                    crate::pdf::export_page(&bytes, page, || cancel.upgrade().is_none())
                })
                .await;
            let _ = this.update(cx, |d, cx| {
                let Some(p) = d.publish.as_mut().filter(|p| {
                    p.busy
                        && token.ptr_eq(&Arc::downgrade(&p.token))
                        && p.review_version == version
                        && p.edition.as_ref().is_some_and(|e| Arc::ptr_eq(e, &edition))
                }) else {
                    return;
                };
                p.busy = false;
                match frame {
                    Ok(crate::pdf::ExportPage {
                        image,
                        count,
                        sheet_mm,
                    }) if settings == p.pdf => {
                        // Retire MCP tokens even if a later render has the same
                        // byte length, settings and page count.
                        p.review_version += 1;
                        p.visual = None;
                        p.proof = Some(Proof {
                            data,
                            page,
                            count,
                            image,
                            actual_sheet_mm: sheet_mm,
                            settings,
                        });
                    }
                    _ => {
                        p.error = d
                            .appearance
                            .language
                            .text(
                                "Не удалось показать страницу PDF. Повторите просмотр.",
                                "Could not render the PDF page. Retry the preview.",
                            )
                            .into()
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn turn_pdf_proof(&mut self, next: bool, cx: &mut Context<Self>) {
        let Some(proof) = self.publish.as_ref().and_then(|p| p.proof.as_ref()) else {
            return;
        };
        let page = if next && proof.page < proof.count {
            proof.page + 1
        } else if !next && proof.page > 1 {
            proof.page - 1
        } else {
            return;
        };
        self.render_pdf_proof(proof.data.clone(), page, cx);
    }

    pub(super) fn leave_pdf_proof(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.publish
            && !p.busy
            && p.proof.take().is_some()
        {
            p.error.clear();
            self.toggle_site(w, cx);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn print_proof_checks_both_axes_and_orientation() {
        let mut pdf = PdfSettings::default();
        assert_eq!(pdf.matches_size(None), None);
        assert_eq!(pdf.matches_size(Some([209., 297.8])), Some(true));
        assert_eq!(pdf.matches_size(Some([210., 298.1])), Some(false));
        assert_eq!(pdf.matches_size(Some([215.9, 279.4])), Some(false));
        assert_eq!(pdf.matches_size(Some([297., 210.])), Some(false));
        pdf.landscape = true;
        assert_eq!(pdf.matches_size(Some([297., 210.])), Some(true));
    }

    #[test]
    fn print_settings_preserve_legacy_indices_and_exact_percentages() {
        for (index, percent) in SCALE_PRESETS.into_iter().enumerate() {
            let pdf = PdfSettings::decode([0, 0, index as u8, 0, 0]).unwrap();
            assert_eq!(pdf.percent(), percent);
        }
        let mut pdf = PdfSettings::default();
        pdf.set("pdfPaper", "Tabloid", None).unwrap();
        pdf.set("pdfLandscape", "", Some(true)).unwrap();
        assert_eq!(pdf.sheet_mm(), [431.8, 279.4]);
        for value in SCALE_RANGE {
            pdf.set("pdfScalePercent", &value.to_string(), None)
                .unwrap();
            assert_eq!(pdf.percent(), value);
            assert!(PdfSettings::decode(pdf.encode()) == Some(pdf));
        }
        for invalid in ["9", "201", "83.5", "+25", "010"] {
            assert!(pdf.set("pdfScalePercent", invalid, None).is_err());
        }
        assert!(PdfSettings::decode([6, 0, 0, 0, 0]).is_none());
        assert!(PdfSettings::decode([0, 0, 191, 0, 0]).is_none());
    }

    #[test]
    fn print_margin_names_and_scale_buttons_agree_with_mcp() {
        let mut pdf = PdfSettings::default();
        for (key, mm) in MARGIN_PRESETS {
            let mut agent = PdfSettings::default();
            agent.set("pdfMarginPreset", key, None).unwrap();
            assert_eq!(pdf.preset(), Some(key));
            assert_eq!(pdf.margin_mm(), f64::from(mm));
            assert_eq!(agent.describe(), pdf.describe());
            pdf.cycle(2, false);
        }
        assert_eq!(pdf.preset(), None);
        pdf.cycle(6, false);
        pdf.cycle(6, true);
        assert_eq!(pdf.percent(), 89);
        pdf.cycle(7, true);
        assert_eq!(pdf.percent(), 99);
        pdf.cycle(5, false);
        assert_eq!(pdf.encode(), [0; 5]);
    }
}
