//! Local print styles are never part of the exportable edition or its digest.
use super::*;
use crate::fonts::{self, Family};
use std::fmt::Write as _;

pub(crate) enum PrintDocument {
    Original(Arc<Edition>),
    Local(String),
}

impl PrintDocument {
    pub(crate) fn html(&self) -> &str {
        match self {
            Self::Original(e) => e.html(),
            Self::Local(html) => html,
        }
    }
}

fn append_name(out: &mut String, name: &str) {
    if name.is_empty() || name == ".SystemUIFont" {
        return;
    }
    out.push('"');
    for c in name.chars() {
        // CSS strings and the HTML raw-text parser both see this value.
        // Hex escapes cannot terminate the style element or open a URL.
        if c.is_ascii_alphanumeric() || c == ' ' || c == '-' {
            out.push(c);
        } else {
            write!(out, "\\{:x} ", u32::from(c)).unwrap();
        }
    }
    out.push_str("\",");
}

fn stack(out: &mut String, fixed: bool) {
    append_name(out, fonts::note(fixed));
    for name in Family::body(fixed).fallbacks().fallback_list() {
        append_name(out, name);
    }
    out.push_str(if fixed {
        "ui-monospace,monospace"
    } else {
        "system-ui,sans-serif"
    });
}

fn css(a: &vault::Appearance) -> String {
    let mut out = String::from("@media print{body{font-family:");
    stack(&mut out, a.mono);
    write!(out, ";font-size:{}px", a.note_font()).unwrap();
    if let Some(height) = a.note_line_height().filter(|h| h.is_finite() && *h > 0.) {
        write!(out, ";line-height:{height}").unwrap();
    }
    let style = a.theme_colors.tasks(a.light);
    write!(
        out,
        ";font-weight:{}}}strong,b{{font-weight:{}",
        style.body_weight(),
        style.strong_weight(style.body_weight())
    )
    .unwrap();
    if let Some(gap) = crate::reading::lists::paragraph_gap(style, f32::from(a.note_font())) {
        write!(out, "}}p:has(+p){{margin-bottom:0}}p+p{{margin-top:{gap}px").unwrap();
    }
    for level in 1..=6 {
        let header = style
            .heading_weight(level)
            .unwrap_or_else(|| style.semibold_weight());
        write!(out, "}}h{level}{{font-weight:{header}").unwrap();
        let em = f32::from(a.note_font());
        if let Some(gap) = crate::reading::lists::heading_gap(style, em) {
            write!(out, ";margin-top:{gap}px").unwrap();
        }
        let size = if let Some(size) = style.heading_size(level, em) {
            write!(out, ";font-size:{size}px").unwrap();
            size
        } else {
            em * crate::reading::lists::heading_scale(level)
        };
        if let Some(height) = style.heading_line_height(level, size) {
            write!(out, ";line-height:{height}").unwrap();
        }
        if let Some(italic) = style.heading_italic(level) {
            out.push_str(if italic {
                ";font-style:italic"
            } else {
                ";font-style:normal"
            });
        }
        if let Some((name, fallbacks)) = fonts::heading(level) {
            out.push_str(";font-family:");
            append_name(&mut out, name);
            for fallback in fallbacks.fallback_list() {
                append_name(&mut out, fallback);
            }
            stack(&mut out, a.mono);
        }
        write!(
            out,
            "}}h{level} strong,h{level} b{{font-weight:{}",
            style.strong_weight(header)
        )
        .unwrap();
    }
    out.push_str("}pre,code,kbd,samp{font-family:");
    stack(&mut out, true);
    out.push_str("}}");
    out
}

fn inject(html: &str, styles: &str) -> Option<String> {
    let len = html.len().checked_add(styles.len())?;
    if len > vault::publish::EDITION_LIMIT {
        return None;
    }
    let at = html.find("</style><body>")?;
    let mut result = String::with_capacity(len);
    result.push_str(&html[..at]);
    result.push_str(styles);
    result.push_str(&html[at..]);
    Some(result)
}

impl Panel {
    pub(crate) fn print_document(
        &mut self,
        lang: vault::UiLanguage,
        cx: &mut Context<Desk>,
    ) -> Option<Arc<PrintDocument>> {
        let edition = self.edition.clone()?;
        let document = match (&self.note, &self.print_css) {
            (Some(_), Some(styles)) => {
                let Some(html) = inject(edition.html(), styles) else {
                    self.error = lang
                        .text(
                            "Не удалось применить шрифты. Отключите шрифты заметки для печати.",
                            "Could not apply print styles. Switch to default print fonts.",
                        )
                        .into();
                    cx.notify();
                    return None;
                };
                PrintDocument::Local(html)
            }
            _ => PrintDocument::Original(edition),
        };
        Some(Arc::new(document))
    }
}

impl Desk {
    pub(super) fn set_print_fonts(
        &mut self,
        enabled: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.publish.as_mut() else {
            return;
        };
        if p.busy
            || p.note.is_none()
            || p.edition.is_none()
            || p.proof.is_some()
            || p.print_css.is_some() == enabled
            || p.visual.as_ref().is_some_and(|view| !view.printable())
        {
            return;
        }
        // The print option only replaces the local renderer. Keep the
        // reviewed bytes and source revisions even if a note changed on disk.
        let reopen = p.visual.take().is_some();
        p.print_css = enabled.then(|| css(&self.appearance));
        p.review_version += 1;
        p.error.clear();
        if reopen {
            self.toggle_site(w, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn print_font_names_are_inert_in_html_and_css() {
        let mut styles = String::from("@media print{code{font-family:");
        append_name(&mut styles, "A\",</style><script>\\β");
        styles.push_str("monospace}}");
        assert!(!styles.contains(['<', '>']));
        assert_eq!(styles.matches('"').count(), 2);
        let source = "<style>body{margin:0}</style><body>Код";
        let result = inject(source, &styles).unwrap();
        assert_eq!(result.replace(&styles, ""), source);
        assert!(result.ends_with("</style><body>Код"));
        assert!(inject("<body>no style", &styles).is_none());
    }
}
