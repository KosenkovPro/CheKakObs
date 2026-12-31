use super::*;
use crate::mcp_session::digest_hex;
use vault::SuggestionPosition;

fn binding(path: &str, rev: &str, rules: &str) -> String {
    digest_hex(&format!("suggestions/v1\0{path}\0{rev}\0{rules}"))
}

fn choice((path, hit): &(String, vault::mentions::Mention)) -> String {
    let span = hit.source_span();
    candidate(span.start, span.end, path)
}

pub(super) fn candidate(start: usize, end: usize, path: &str) -> String {
    digest_hex(&format!("candidate/v1\0{start}\0{end}\0{path}"))
}

impl Panel {
    pub(crate) fn snapshot(&self) -> SuggestionPosition {
        // Keep the original fingerprint if another layout is saved mid-scan.
        if let Some(position) = &self.restore {
            let mut saved = position.clone();
            saved.folded = self.folded;
            saved.selected = self.restoring_selection && !self.folded;
            return saved;
        }
        let choice = self
            .result
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|hits| hits.items.get(self.resume.unwrap_or(self.offset)))
            .map(choice)
            .or_else(|| self.refresh_position.clone());
        SuggestionPosition {
            binding: binding(&self.path, &self.revision, &self.rules),
            selected: (self.selection.is_some() || self.restoring_selection)
                && choice.is_some()
                && !self.folded,
            folded: self.folded,
            choice,
        }
    }

    pub(super) fn restore_choice(&mut self, saved: SuggestionPosition, hits: &Suggestions) {
        let Some(wanted) = saved.choice else { return };
        // A new alias can change every index, even with an unchanged source.
        let Some(index) = hits.items.iter().position(|row| choice(row) == wanted) else {
            return;
        };
        self.offset = index / PAGE * PAGE;
        self.resume = Some(index);
        if self.restoring_selection && !self.folded {
            self.selection = Some(index);
            self.reveal.set(true);
        }
    }
}

impl Desk {
    pub(crate) fn restore_suggestions(
        &self,
        t: &Tab,
        window: Option<WindowId>,
        saved: SuggestionPosition,
        cx: &mut Context<Self>,
    ) -> Option<Panel> {
        if !self.workspace.outgoing
            || !saved.valid()
            || saved.binding != binding(&t.n.path, &t.n.rev, &self.workspace.search.excluded)
        {
            return None;
        }
        let mut panel = self.start_suggestions(t, window, None, cx).ok()?;
        panel.folded = saved.folded;
        panel.restoring_selection = saved.selected;
        panel.restore = Some(saved);
        Some(panel)
    }
}
