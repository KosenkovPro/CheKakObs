//! Per-edition PDF controls. Neither the vault nor the print dialog inherits them.
use super::*;

const PAPERS: [(&str, f64, f64); 5] = [
    ("A4", 210., 297.),
    ("A3", 297., 420.),
    ("A5", 148., 210.),
    ("Letter", 215.9, 279.4),
    ("Legal", 215.9, 355.6),
];
const MARGINS: [u8; 6] = [10, 15, 20, 25, 0, 5];
const SCALES: [u8; 9] = [100, 110, 125, 150, 175, 200, 50, 75, 90];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PdfSettings {
    paper: usize,
    margin: usize,
    scale: usize,
    pub(crate) landscape: bool,
    pub(crate) backgrounds: bool,
}

impl PdfSettings {
    pub(crate) fn page_mm(self) -> (f64, f64) {
        let (_, width, height) = PAPERS[self.paper];
        (width, height)
    }

    pub(crate) fn margin_mm(self) -> f64 {
        f64::from(MARGINS[self.margin])
    }

    pub(crate) fn scale(self) -> f64 {
        f64::from(SCALES[self.scale]) / 100.
    }

    pub(super) fn describe(self) -> serde_json::Value {
        serde_json::json!({
            "pdfPaper": PAPERS[self.paper].0, "pdfMarginMm": MARGINS[self.margin].to_string(),
            "pdfScalePercent": SCALES[self.scale].to_string(), "pdfLandscape": self.landscape,
            "pdfBackgrounds": self.backgrounds,
            "choices": {
                "pdfPaper": PAPERS.map(|p| p.0), "pdfMarginMm": MARGINS.map(|v| v.to_string()), "pdfScalePercent": SCALES.map(|v| v.to_string())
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
            "pdfMarginMm" => {
                self.margin = MARGINS
                    .iter()
                    .position(|v| v.to_string() == value)
                    .ok_or(invalid)?
            }
            "pdfScalePercent" => {
                self.scale = SCALES
                    .iter()
                    .position(|v| v.to_string() == value)
                    .ok_or(invalid)?
            }
            "pdfLandscape" => self.landscape = enabled.ok_or("Expected enabled")?,
            "pdfBackgrounds" => self.backgrounds = enabled.ok_or("Expected enabled")?,
            _ => return Err("Unknown PDF option"),
        }
        Ok(())
    }

    fn cycle(&mut self, index: usize) {
        match index {
            0 => self.paper = (self.paper + 1) % PAPERS.len(),
            1 => self.landscape = !self.landscape,
            2 => self.margin = (self.margin + 1) % MARGINS.len(),
            3 => self.scale = (self.scale + 1) % SCALES.len(),
            4 => self.backgrounds = !self.backgrounds,
            _ => *self = Self::default(),
        }
    }
}

impl Desk {
    pub(super) fn pdf_controls(&self, panel: &Panel, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let pdf = panel.pdf;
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
                lang.text("Поля", "Margins"),
                MARGINS[pdf.margin],
                lang.text("мм", "mm")
            ),
            format!("{} {}%", lang.text("Масштаб", "Scale"), SCALES[pdf.scale]),
            if pdf.backgrounds {
                lang.text("Фон включён", "Backgrounds on")
            } else {
                lang.text("Фон выключен", "Backgrounds off")
            }
            .into(),
            lang.text("Сбросить", "Reset").into(),
        ];
        let version = panel.review_version;
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .items_center()
            .text_sm()
            .children(labels.into_iter().enumerate().map(|(index, label)| {
                let token = panel.token.clone();
                div()
                    .id(("pdf-setting", index))
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(self.selected())
                    .hover(|b| b.bg(self.accent()))
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(p) = s.publish.as_mut()
                            && Arc::ptr_eq(&token, &p.token)
                            && p.review_version == version
                            && !p.busy
                            && p.pdf == pdf
                            && p.note.is_some()
                            && p.visual.as_ref().is_some_and(|v| v.printable())
                        {
                            p.pdf.cycle(index);
                            p.error.clear();
                            cx.notify();
                        }
                    }))
            }))
    }
}
