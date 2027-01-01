use super::*;

impl Workspace {
    pub fn automatic_expiry(&self) -> Option<Retention> {
        self.auto_retention.filter(|policy| {
            self.recovery_enabled && *policy == self.retention && *policy != Retention::Unlimited
        })
    }
}

#[derive(Default, Clone, Copy, Debug)]
pub struct ExpirySummary {
    pub removed: usize,
    pub bytes: u64,
    pub skipped: usize,
}

impl Vault {
    /// Only current indexed Markdown paths are eligible. Missing notes, old
    /// paths, trash, drafts and structured documents never enter the plan.
    pub fn expire_closed_history(
        &self,
        policy: Retention,
        open: &BTreeSet<String>,
        cancelled: impl Fn() -> bool,
    ) -> Result<ExpirySummary> {
        let period = policy.period()?;
        if self.workspace()?.automatic_expiry() != Some(policy) {
            return Err(CHANGED.into());
        }
        let at = SystemTime::now();
        let parent = crate::profile::root()?.join("history");
        let mut report = ExpirySummary::default();
        for path in self.paths.iter() {
            if cancelled() {
                break;
            }
            if open.contains(path) {
                continue;
            }
            // Probe the hashed directory first. Avoid opening every note and
            // rescanning the draft catalog for paths with no expired history.
            let expected = parent.join(hash(self.root.join(path).to_string_lossy().as_bytes()));
            let mut inspect = || -> Result<()> {
                if !expected.try_exists().map_err(err)? {
                    return Ok(());
                }
                let dir = self.cleanup_dir(path)?;
                let (items, pending) =
                    self.scan_archive(path, dir, HistoryQuery::All, &cancelled, Vec::new())?;
                if pending {
                    return Err(CHANGED.into());
                }
                if !items
                    .iter()
                    .filter(|s| revision_name(s).is_some())
                    .skip(1)
                    .any(|s| at.duration_since(s.modified).is_ok_and(|age| age >= period))
                {
                    return Ok(());
                }
                if cancelled() {
                    return Ok(());
                }
                let plan = self.history_plan_at(path, policy, at)?;
                let removed = self.apply_expiry(&plan, true, &cancelled)?;
                report.removed += removed;
                report.bytes = report.bytes.saturating_add(plan.bytes());
                Ok(())
            };
            if inspect().is_err() && !cancelled() {
                if self.workspace()?.automatic_expiry() != Some(policy) {
                    return Err(CHANGED.into());
                }
                report.skipped += 1;
            }
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::retention::tests::{NOTE, fixture};
    #[test]
    fn automatic_expiry_needs_current_consent_and_skips_open_notes() {
        let (root, v) = fixture();
        let data = fs::read(root.path().join(NOTE)).unwrap();
        let off = v.workspace().unwrap();
        let week = Retention::Week;
        let none = BTreeSet::new();
        assert!(v.expire_closed_history(week, &none, || false).is_err());
        let enabled = Workspace {
            auto_retention: Some(week),
            ..off.clone()
        };
        v.save_workspace(&off, &enabled).unwrap();
        let open = BTreeSet::from([NOTE.to_owned()]);
        assert_eq!(
            v.expire_closed_history(week, &open, || false)
                .unwrap()
                .removed,
            0
        );
        assert_eq!(
            v.expire_closed_history(week, &none, || true)
                .unwrap()
                .removed,
            0
        );
        let plan = v.plan_history_cleanup(NOTE, week).unwrap();
        v.save_workspace(&enabled, &off).unwrap();
        assert!(v.apply_expiry(&plan, true, || false).is_err());
        assert_eq!(v.history(NOTE).unwrap().len(), 4);
        v.save_workspace(&off, &enabled).unwrap();
        let report = v.expire_closed_history(week, &none, || false).unwrap();
        assert_eq!(report.removed, 3);
        assert_eq!(report.skipped, 0);
        assert_eq!(v.history(NOTE).unwrap().len(), 1);
        assert_eq!(fs::read(root.path().join(NOTE)).unwrap(), data);
    }
}
