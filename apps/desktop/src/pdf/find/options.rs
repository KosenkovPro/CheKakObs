use super::*;
use serde_json::Value;

#[derive(Clone, Copy)]
pub(crate) struct SearchOptions {
    pub(crate) search: vault::PdfSearch,
    pub(crate) expanded: bool,
    pub(crate) highlight_all: bool,
}

// Page and original UTF-8 offset survive changes to case and accent folding.
// If the old occurrence disappears, advance to the next one and wrap once.
pub(super) fn resume_index(hits: &[PdfHit], anchor: Option<(u32, usize)>) -> usize {
    let Some(anchor) = anchor else { return 0 };
    let next = hits.partition_point(|hit| (hit.page, hit.range.start) < anchor);
    if next < hits.len() { next } else { 0 }
}

impl Find {
    pub(crate) fn search_options(&self) -> SearchOptions {
        SearchOptions {
            search: self.options,
            expanded: self.expanded,
            highlight_all: self.highlight_all,
        }
    }

    pub(in crate::pdf) fn can_change_options(&self) -> bool {
        self.searching() && self.anchor.is_none() && self.error.is_none()
    }

    pub(super) fn options_token(&self, t: &PdfTarget, cx: &App) -> String {
        crate::mcp_session::digest_hex(&format!(
            "{}/{}/{}/{}/{:?}/{}",
            self.result_token(t),
            self.expanded,
            self.pending,
            self.can_change_options(),
            self.error,
            self.input.read(cx).value()
        ))
    }
}

impl Desk {
    pub(in crate::pdf) fn pdf_filter_command(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let filter = match key {
            "search-options" => Filter::Settings,
            "match-case" => Filter::Case,
            "whole-words" => Filter::Whole,
            "diacritics" => Filter::Marks,
            "highlight-all" => Filter::All,
            _ => return,
        };
        self.toggle_pdf_filter(filter, w, cx);
    }

    pub(super) fn apply_pdf_options(&mut self, options: SearchOptions, cx: &mut Context<Self>) {
        let Some(f) = self.pdf.find.as_mut().filter(|f| f.can_change_options()) else {
            return;
        };
        let rematch = f.options != options.search && !f.input.read(cx).value().trim().is_empty();
        f.options = options.search;
        f.expanded = options.expanded;
        f.highlight_all = options.highlight_all;
        if rematch {
            self.refresh_pdf_matches(true, cx);
        } else {
            // No search means the user may be selecting text, including
            // an imported selection that is still waiting for the text layer.
            cx.notify();
        }
    }

    pub(in crate::pdf) fn set_pdf_search_options(
        &mut self,
        a: &Value,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let target = self.pdf.active.as_ref().ok_or("Open a PDF")?;
        let f = self.pdf.find.as_ref().ok_or("Open textLayer first")?;
        if !f.can_change_options() || a["token"] != f.options_token(target, cx) {
            return Err("Read fresh search.optionsToken and finish any text selection");
        }
        let mut next = f.search_options();
        let mut supplied = false;
        for (key, flag) in [
            ("caseSensitive", &mut next.search.case_sensitive),
            ("wholeWords", &mut next.search.whole_words),
            ("diacritics", &mut next.search.diacritics),
            ("highlightAll", &mut next.highlight_all),
            ("expanded", &mut next.expanded),
        ] {
            if let Some(value) = a.get(key) {
                *flag = value.as_bool().ok_or("Expected a boolean search option")?;
                supplied = true;
            }
        }
        if !supplied {
            return Err("Specify at least one search option");
        }
        self.apply_pdf_options(next, cx);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_filter_retains_position_or_wraps() {
        let hits = [
            PdfHit {
                page: 1,
                range: 20..24,
            },
            PdfHit {
                page: 3,
                range: 4..9,
            },
            PdfHit {
                page: 3,
                range: 16..20,
            },
        ];
        assert_eq!(resume_index(&hits, Some((3, 4))), 1);
        assert_eq!(resume_index(&hits, Some((3, 5))), 2);
        assert_eq!(resume_index(&hits, Some((2, 80))), 1);
        assert_eq!(resume_index(&hits, Some((3, 17))), 0);
        assert_eq!(resume_index(&[], Some((3, 4))), 0);
        assert_eq!(resume_index(&hits, None), 0);
    }
}
