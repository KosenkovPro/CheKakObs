use super::*;

impl Cmd {
    // Desktop automation must use the PDF export token and explicit clipboard
    // confirmation, even when the action was reached through a palette row.
    pub(crate) fn pdf_clipboard_format(&self) -> Option<&'static str> {
        match self {
            Self::Pdf("copy-mark") => Some("annotation-link"),
            Self::Pdf(
                key @ ("copy-text" | "page-text" | "quote" | "copy" | "page-uri" | "area"
                | "selection-link" | "selection-embed" | "region-link" | "region-embed"
                | "selection-uri" | "region-uri" | "annotation-uri"),
            ) => Some(*key),
            _ => None,
        }
    }
}

impl Pdf {
    pub(crate) fn command_toggles(&self) -> Option<(bool, bool, bool, bool)> {
        self.active.as_ref()?;
        Some((
            self.sidebar.is_some(),
            self.browse_annotations,
            self.region.is_some(),
            self.continuous(),
        ))
    }
}

impl Desk {
    pub(crate) fn pdf_command_enabled(&self, action: &str) -> bool {
        let pdf = &self.pdf;
        let Some(t) = pdf.active.as_ref() else {
            return false;
        };
        if self.review.is_some()
            || self.move_progress.is_some()
            || pdf.entry.is_some()
            || self.active_file_parked(&t.path)
            || self
                .file_openings
                .pending(&t.path, Some(&Arc::downgrade(&self.main_links[0].group)))
        {
            return false;
        }
        let page = pdf.get(t);
        let find = pdf.find.as_ref();
        let text = find.filter(|f| !f.pending && f.error.is_none());
        let geometry = page.is_some_and(|p| p.geometry.is_some());
        match action {
            "find" | "sidebar" | "annotations" | "continuous" | "spread-odd" | "spread-even"
            | "spread-single" => true,
            "region" => pdf.region.is_some() || page.is_some(),
            "history-back" | "history-forward" => {
                pdf.history_available(action == "history-forward")
            }
            "home" => t.page > 1,
            "end" => page.is_some_and(|p| t.page < p.count),
            "left" | "right" => page.is_some_and(|p| {
                pdf.spread()
                    .turn(t.page, p.count, action == "left")
                    .is_some()
            }),
            "enter" | "zoom-percent" | "copy" | "page-uri" => page.is_some(),
            "pageup" | "pagedown" => matches!(
                pdf.reading_step(action == "pageup", true),
                Some(paging::Step::Turn(_) | paging::Step::Scroll(_))
            ),
            "+" => page.is_some() && vault::PdfState::zoom_percent(pdf.zoom) != Some(400),
            "-" => page.is_some() && pdf.zoom != 0,
            "0" => page.is_some() && pdf.zoom != 0,
            "adapt-theme" => true,
            "fit-height" => page.is_some() && pdf.zoom != vault::PdfState::FIT_HEIGHT,
            "fit-width" => page.is_some() && pdf.zoom != vault::PdfState::FIT_WIDTH,
            "actual-size" => page.is_some() && vault::PdfState::zoom_percent(pdf.zoom) != Some(100),
            "previous-mark" | "next-mark" => page.is_some_and(|p| !p.annotations.is_empty()),
            "copy-mark" | "annotation-uri" => t
                .annotation()
                .is_some_and(|id| page.is_some_and(|p| p.annotations.iter().any(|a| a.id == id))),
            "region-link" | "region-embed" | "region-uri" => {
                geometry
                    && pdf.region.as_ref().map_or_else(
                        || pdf.linked_region(t).is_some(),
                        |r| r.selected().is_some(),
                    )
            }
            "close-find" => find.is_some(),
            "search-options" | "match-case" | "whole-words" | "diacritics" | "highlight-all" => {
                find.is_some_and(|f| f.can_change_options())
            }
            "show-results" | "hide-results" | "results-previous" | "results-next"
            | "results-current" => text.is_some_and(|f| f.result_command_enabled(action)),
            "prev-hit" | "next-hit" => text.is_some_and(|f| !f.hits.is_empty()),
            "copy-text" => text.and_then(|f| f.text(t.page)).is_some(),
            "quote" => text.is_some_and(|f| f.selection_ready() && f.text(t.page).is_some()),
            "page-text" => find.is_some_and(|f| f.has_page_text(t.page)),
            "selection-link" | "selection-embed" | "selection-uri" => {
                text.and_then(|f| f.selection_points(t.page)).is_some()
            }
            "area" => geometry && text.and_then(|f| f.selected_rect(t.page)).is_some(),
            "clear-selection" | "reveal-selection" => {
                find.and_then(|f| f.selection_page()).is_some()
            }
            _ => false,
        }
    }

    pub(crate) fn run_pdf_command(&mut self, action: &str, w: &mut Window, cx: &mut Context<Self>) {
        if !self.pdf_command_enabled(action)
            || cx.has_active_drag()
            || self
                .pdf
                .find
                .as_ref()
                .is_some_and(|f| f.input.read(cx).is_composing())
        {
            return;
        }
        self.view_focus.focus(w, cx);
        self.pdf_key(action, w, cx);
    }
}
