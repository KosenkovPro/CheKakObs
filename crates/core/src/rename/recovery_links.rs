use super::*;

pub struct RecoveryLinks {
    pub changes: Vec<String>,
    pub warnings: Vec<String>,
}

impl Vault {
    /// Build a preview only. The rename planner resolves targets in the current
    /// index, but no rename journal or edits to other documents are generated.
    pub fn preview_moved_links(
        &self,
        base: &Note,
        destination: &str,
        local: &str,
        selection: &crate::comparison::PreviewPlan,
        cancelled: impl Fn() -> bool,
    ) -> Option<(String, RecoveryLinks)> {
        if !self.paths.contains(destination) || !self.missing.contains(&base.path) {
            return None;
        }
        let mut disk = Vec::new();
        let text = selection.render_tracked(local, &cancelled, |r| disk.push(r))?;
        if cancelled() {
            return None;
        }
        let source = Note {
            text,
            path: base.path.clone(),
            rev: base.rev.clone(),
            links: vec![],
            bom: base.bom,
            crlf: base.crlf,
        };
        let mut plan = RenamePlan {
            from: base.path.clone(),
            to: destination.into(),
            rev: String::new(),
            raw: String::new(),
            batch: Default::default(),
            tree: None,
            edits: vec![],
            dependencies: Default::default(),
            matches: vec![],
            warnings: vec![],
            details: vec![],
        };
        // Any output line touched by a disk fragment (including a join in
        // the middle of a line) keeps the disk spelling. Unchanged common
        // lines use the original directory only on explicit request.
        let mut next = 0;
        let names = (Names::new(self, Some(&plan)), Names::new(self, None));
        let (output, _) = self.rewrite_selected_links(
            self,
            &source,
            &mut plan,
            &names,
            LinkMode::Recovery,
            |line| {
                if cancelled() {
                    return false;
                }
                while disk.get(next).is_some_and(|r| r.end <= line.start) {
                    next += 1;
                }
                disk.get(next).is_none_or(|r| r.start >= line.end)
            },
        );
        if cancelled() {
            return None;
        }
        let mixed = selection.merged_blocks();
        if mixed > 0 {
            plan.warnings.insert(0, format!(
                "Блоков с правками из обеих версий — {mixed}. Проверьте относительные ссылки в них вручную. Их адреса оставлены без изменений."
            ));
        }
        Some((
            output,
            RecoveryLinks {
                changes: plan.details,
                warnings: plan.warnings,
            },
        ))
    }
}
