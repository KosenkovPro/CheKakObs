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

fn diagnostic((path, reason): &(String, vault::mentions::TargetIssue)) -> String {
    digest_hex(&format!("suggestion-issue/v1\0{}\0{path}", reason.code()))
}

pub(super) fn issue_page(hits: &Suggestions, wanted: &str) -> Option<usize> {
    hits.incomplete_targets
        .iter()
        .position(|row| diagnostic(row) == wanted)
        .map(|i| i / PAGE)
}

impl Panel {
    pub(super) fn issue_anchor(&self) -> Option<String> {
        if let Some(position) = &self.restore {
            return position.issue.clone();
        }
        if self.result.is_none() {
            return self.refresh_issue.clone();
        }
        let hits = self.result.as_ref()?.as_ref().ok()?;
        hits.incomplete_targets
            .get(self.issue_page? * PAGE)
            .map(diagnostic)
    }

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
            issue: self.issue_anchor(),
            choice,
        }
    }

    pub(super) fn restore_choice(&mut self, saved: SuggestionPosition, hits: &Suggestions) {
        self.issue_page = saved.issue.as_deref().and_then(|id| issue_page(hits, id));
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
        saved: &SuggestionPosition,
        cx: &mut Context<Self>,
    ) -> Option<Panel> {
        if !self.workspace.outgoing
            || t.e.read(cx).committed_text() != t.n.text.as_str()
            || !saved.valid()
            || saved.binding != binding(&t.n.path, &t.n.rev, &self.workspace.search.excluded)
        {
            return None;
        }
        let mut panel = self.start_suggestions(t, window, None, cx).ok()?;
        panel.folded = saved.folded;
        panel.restoring_selection = saved.selected;
        panel.restore = Some(saved.clone());
        Some(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vault::mentions::TargetIssue;

    #[test]
    fn diagnostic_position_tracks_the_same_path_and_reason_after_rescan() {
        let mut hits = Suggestions {
            incomplete_targets: (0..=PAGE)
                .map(|n| (format!("Folder/{n}.md"), TargetIssue::AliasHeader))
                .collect(),
            ..Default::default()
        };
        let id = diagnostic(&hits.incomplete_targets[PAGE]);
        assert_eq!(issue_page(&hits, &id), Some(1));
        hits.incomplete_targets.remove(0);
        assert_eq!(issue_page(&hits, &id), Some(0));
        hits.incomplete_targets[PAGE - 1].1 = TargetIssue::ReadNote;
        assert_eq!(issue_page(&hits, &id), None);
    }

    #[test]
    fn previous_suggestion_layouts_are_valid_without_diagnostics() {
        let mut saved: SuggestionPosition = serde_json::from_value(serde_json::json!({
            "binding": "a".repeat(64), "choice": null, "selected": false, "folded": false,
        }))
        .unwrap();
        assert!(saved.valid());
        assert_eq!(saved.issue, None);
        saved.issue = Some("Folder/Note.md".into());
        assert!(!saved.valid());
        saved.issue = Some(diagnostic(&(
            "Folder/Note.md".into(),
            TargetIssue::AliasHeader,
        )));
        assert!(saved.valid());
        assert!(
            !serde_json::to_string(&saved)
                .unwrap()
                .contains("Folder/Note.md")
        );
    }
}
