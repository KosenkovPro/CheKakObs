//! Manual, per-note expiry of verified CheKakObs history only.
use super::*;
pub(crate) mod rollback;
use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, serde::Deserialize)]
pub enum Retention {
    #[default]
    Unlimited,
    Week,
    Month,
    Quarter,
    Year,
}
impl Retention {
    pub fn next_period(self) -> Self {
        match self {
            Self::Unlimited => Self::Week,
            Self::Week => Self::Month,
            Self::Month => Self::Quarter,
            Self::Quarter => Self::Year,
            Self::Year => Self::Unlimited,
        }
    }
    pub fn label_in(self, lang: crate::UiLanguage) -> &'static str {
        lang.text(
            self.label(),
            match self {
                Self::Unlimited => "Unlimited",
                Self::Week => "7 days",
                Self::Month => "30 days",
                Self::Quarter => "90 days",
                Self::Year => "365 days",
            },
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Unlimited => "Бессрочно",
            Self::Week => "7 дней",
            Self::Month => "30 дней",
            Self::Quarter => "90 дней",
            Self::Year => "365 дней",
        }
    }
    fn period(self) -> Result<Duration> {
        let days = match self {
            Self::Unlimited => return Err("Установлен бессрочный срок хранения".into()),
            Self::Week => 7,
            Self::Month => 30,
            Self::Quarter => 90,
            Self::Year => 365,
        };
        Ok(Duration::from_secs(days * 86400))
    }
}

pub struct HistoryPlan {
    path: String,
    rev: String,
    dir: PathBuf,
    policy: Retention,
    at: SystemTime,
    entries: Vec<Snapshot>,
}
impl HistoryPlan {
    pub fn entries(&self) -> &[Snapshot] {
        &self.entries
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn revision(&self) -> &str {
        &self.rev
    }
    pub fn retention(&self) -> Retention {
        self.policy
    }
    pub fn bytes(&self) -> u64 {
        self.entries.iter().map(|s| s.bytes).sum()
    }
}

// Only the revision-nonce pattern emitted by write_note is eligible.
// Draft JSON, draft-*.md, partial copies and unrecognized files stay untouched.
pub(crate) fn revision_name(s: &Snapshot) -> Option<&str> {
    if s.draft || s.source.extension()? != "md" {
        return None;
    }
    version_id(s.source.file_name()?.to_str()?)
}
pub(super) fn version_id(name: &str) -> Option<&str> {
    let (rev, nonce) = name.strip_suffix(".md")?.split_once('-')?;
    (rev.len() == 64
        && rev.bytes().all(|b| b.is_ascii_hexdigit())
        && nonce.len() == 6
        && nonce.bytes().all(|b| b.is_ascii_alphanumeric()))
    .then_some(rev)
}

const CHANGED: &str = "История или заметка изменилась. Проверьте список заново";
impl Vault {
    fn cleanup_dir(&self, path: &str) -> Result<PathBuf> {
        let dir = self.history_dir(path)?;
        // Do not follow a redirected profile subdirectory for destructive operations.
        let expected = crate::profile::root()?
            .join("history")
            .join(hash(self.root.join(path).to_string_lossy().as_bytes()));
        if dir != expected {
            return Err("Папка истории перенаправлена".into());
        }
        Ok(dir)
    }
    fn check_version(&self, path: &str, s: &Snapshot, file: &Path) -> Result<()> {
        if !file.symlink_metadata().map_err(err)?.is_file() {
            return Err(CHANGED.into());
        }
        self.check_version_handle(path, s, &fs::File::open(file).map_err(err)?)
    }
    fn check_version_handle(&self, path: &str, s: &Snapshot, file: &fs::File) -> Result<()> {
        use std::io::Read;
        let meta = file.metadata().map_err(err)?;
        if !meta.is_file()
            || meta.modified().map_err(err)? != s.modified
            || meta.len() != s.bytes
            || meta.permissions().readonly()
        {
            return Err(CHANGED.into());
        }
        let mut bytes = Vec::new();
        file.take(s.bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(err)?;
        if bytes.len() as u64 != s.bytes
            || self.revision(path, &bytes) != revision_name(s).ok_or(CHANGED)?
        {
            return Err(CHANGED.into());
        }
        Ok(())
    }
    pub fn plan_history_cleanup(&self, path: &str, policy: Retention) -> Result<HistoryPlan> {
        self.history_plan_at(path, policy, SystemTime::now())
    }
    fn history_plan_at(
        &self,
        path: &str,
        policy: Retention,
        at: SystemTime,
    ) -> Result<HistoryPlan> {
        let period = policy.period()?;
        if self.workspace()?.retention != policy {
            return Err("Срок хранения изменился. Откройте настройки заново".into());
        }
        let rev = self.read(path)?.rev;
        let dir = self.cleanup_dir(path)?;
        let mut entries = Vec::new();
        let mut kept = false;
        let (items, pending) = self.history_state(path, HistoryQuery::All, || false)?;
        if pending {
            return Err("Сначала восстановите историю после прерванной очистки".into());
        }
        for s in items {
            if revision_name(&s).is_none() {
                continue;
            }
            if s.source.parent() != Some(&dir) {
                return Err(CHANGED.into());
            }
            let expired = at.duration_since(s.modified).is_ok_and(|age| age >= period);
            if !kept || expired {
                self.check_version(path, &s, &s.source)?;
            }
            if kept && expired {
                entries.push(s)
            }
            kept = true;
        }
        Ok(HistoryPlan {
            dir,
            rev,
            path: path.to_owned(),
            policy,
            at,
            entries,
        })
    }
    pub fn apply_history_cleanup(&self, plan: &HistoryPlan) -> Result<usize> {
        if plan.entries.is_empty() {
            return Ok(0);
        }
        let path = &plan.path;
        if self.cleanup_dir(path)? != plan.dir || SystemTime::now() < plan.at {
            return Err(CHANGED.into());
        }
        let _guard = Self::writer(&plan.dir)?;
        let _settings = Self::writer(&self.state_dir("workspace", &self.root)?)?;
        // Freeze the cutoff at preview time. Never widen the confirmed set.
        let current = self.history_plan_at(path, plan.policy, plan.at)?;
        if plan.rev != current.rev
            || plan.dir != current.dir
            || plan.entries.len() != current.entries.len()
            || !plan
                .entries
                .iter()
                .zip(&current.entries)
                .all(|(a, b)| a.same_entry(b) && a.modified == b.modified && a.bytes == b.bytes)
        {
            return Err(CHANGED.into());
        }
        // Detect unsupported streams, links and busy snapshots before sealing
        // the journal. Each entry is guarded again when actually removed.
        #[cfg(windows)]
        for snapshot in &plan.entries {
            drop(access::draft_handle(&snapshot.source)?);
        }
        let stage = tempfile::Builder::new()
            .prefix(".ck-expire-")
            .tempdir_in(&plan.dir)
            .map_err(err)?
            .keep();
        let journal = match self.seal_history(plan, &stage) {
            Ok(file) => file,
            Err(e) => {
                let _ = fs::remove_dir(&stage);
                return Err(e);
            }
        };
        #[cfg(windows)]
        let sealed = self.guard_history_journal(path, &journal)?;
        #[cfg(test)]
        trash::interrupt("expiry-sealed");
        let mut count = 0;
        for s in &plan.entries {
            if let Err(e) = self.expire_one(plan, s, &stage) {
                let _ = fs::remove_dir(&stage);
                return Err(format!("Очистка прервана. Можно восстановить историю. {e}"));
            }
            count += 1;
            #[cfg(test)]
            trash::interrupt("expiry-removed");
        }
        #[cfg(test)]
        trash::interrupt("expiry-before-commit");
        #[cfg(windows)]
        {
            access::dispose(&sealed)?;
            drop(sealed);
        }
        #[cfg(not(windows))]
        fs::remove_file(journal).map_err(err)?;
        #[cfg(test)]
        trash::interrupt("expiry-committed");
        let _ = fs::remove_dir(stage);
        Ok(count)
    }
    fn expire_one(&self, plan: &HistoryPlan, s: &Snapshot, stage: &Path) -> Result<()> {
        if self.cleanup_dir(&plan.path)? != plan.dir || stage.canonicalize().map_err(err)? != stage
        {
            return Err(CHANGED.into());
        }
        let moved = stage.join(s.source.file_name().ok_or(CHANGED)?);
        if moved.try_exists().map_err(err)? {
            return Err(CHANGED.into());
        }
        access::staged_remove(&s.source, &moved, None, |file| {
            #[cfg(test)]
            trash::interrupt("expiry-moved");
            self.check_version_handle(&plan.path, s, file)
        })
    }
}

#[cfg(test)]
mod faults;
#[cfg(test)]
mod tests {
    use super::*;
    pub(super) const NOTE: &str = "Тест.md";
    fn age(file: &Path, days: u64) {
        fs::File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(days * 86400))
            .unwrap();
    }
    pub(super) fn fixture() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(NOTE),
            "\u{feff}---\r\ncustom: '007'\r\n---\r\nстарое\r\n",
        )
        .unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let settings = v.workspace().unwrap();
        assert!(v.plan_history_cleanup(NOTE, Retention::Unlimited).is_err());
        let next = Workspace {
            retention: Retention::Week,
            ..settings.clone()
        };
        v.save_workspace(&settings, &next).unwrap();
        for i in 0..4 {
            v.save(NOTE, &v.read(NOTE).unwrap().rev, &format!("правка {i}\n"))
                .unwrap();
        }
        let items = v.history(NOTE).unwrap();
        for (i, s) in items.iter().enumerate() {
            age(&s.source, 10 + i as u64)
        }
        (dir, v)
    }
    #[test]
    fn only_confirmed_old_versions_are_removed() {
        let (root, v) = fixture();
        let original = fs::read(root.path().join(NOTE)).unwrap();
        let dir = v.history_dir(NOTE).unwrap();
        let mut slot = None;
        v.checkpoint(NOTE, "черновик", &mut slot).unwrap();
        let draft = v.drafts().unwrap().remove(0);
        age(&draft.source, 70);
        for name in ["draft-legacy.md", "unknown.md", "unfinished.part"] {
            fs::write(dir.join(name), name).unwrap();
            age(&dir.join(name), 60);
        }
        let plan = v.plan_history_cleanup(NOTE, Retention::Week).unwrap();
        assert_eq!(plan.entries().len(), 3);
        assert!(plan.bytes() > 0);
        let lock = Vault::writer(&dir).unwrap();
        assert!(v.apply_history_cleanup(&plan).is_err());
        drop(lock);
        let (other_root, other) = fixture();
        assert!(other.apply_history_cleanup(&plan).is_err());
        assert_eq!(other.history(NOTE).unwrap().len(), 4);
        drop(other_root);
        assert_eq!(v.apply_history_cleanup(&plan).unwrap(), 3);
        assert!(v.apply_history_cleanup(&plan).is_err());
        assert!(
            v.plan_history_cleanup(NOTE, Retention::Week)
                .unwrap()
                .entries()
                .is_empty()
        );
        assert_eq!(v.history(NOTE).unwrap().len(), 4);
        for name in ["draft-legacy.md", "unknown.md", "unfinished.part"] {
            assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), name);
        }
        assert_eq!(v.snapshot_text(NOTE, &draft).unwrap(), "черновик");
        v.checkpoint(NOTE, "новый", &mut slot).unwrap();
        slot.unwrap().clear().unwrap();
        assert_eq!(fs::read(root.path().join(NOTE)).unwrap(), original);
    }
    #[test]
    fn stale_selection_note_and_policy_fail_before_removal() {
        let (root, v) = fixture();
        let plan = v.plan_history_cleanup(NOTE, Retention::Week).unwrap();
        let s = plan.entries().last().unwrap();
        let raw = fs::read(&s.source).unwrap();
        let write = |bytes: &[u8]| {
            fs::write(&s.source, bytes).unwrap();
            fs::File::options()
                .write(true)
                .open(&s.source)
                .unwrap()
                .set_modified(s.modified)
                .unwrap();
        };
        write(&vec![b'x'; raw.len()]);
        assert!(v.apply_history_cleanup(&plan).is_err());
        write(&raw);
        let file = root.path().join(NOTE);
        let text = fs::read(&file).unwrap();
        fs::write(&file, "снаружи").unwrap();
        assert!(v.apply_history_cleanup(&plan).is_err());
        fs::write(&file, text).unwrap();
        let settings = v.workspace().unwrap();
        let next = Workspace {
            retention: Retention::Month,
            ..settings.clone()
        };
        v.save_workspace(&settings, &next).unwrap();
        assert!(v.apply_history_cleanup(&plan).is_err());
        assert!(
            v.plan_history_cleanup(NOTE, Retention::Month)
                .unwrap()
                .entries()
                .is_empty()
        );
        assert_eq!(v.history(NOTE).unwrap().len(), 4);
    }
}
