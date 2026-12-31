use super::*;

/// Keep both file identities stable on Windows through the editor replacement.
/// A failed replacement leaves the verified history record available for retry.
#[must_use]
pub struct ExternalRefresh {
    _input: fs::File,
    _history: Option<fs::File>,
}

/// Only the disk identity and encoding cross the UI boundary. The caller
/// materializes its immutable editor snapshot on a worker, without links.
pub struct ExternalBase {
    path: String,
    revision: String,
    bom: bool,
    crlf: bool,
}

impl Note {
    pub fn external_base(&self) -> ExternalBase {
        ExternalBase {
            path: self.path.clone(),
            revision: self.rev.clone(),
            bom: self.bom,
            crlf: self.crlf,
        }
    }
}

impl ExternalBase {
    pub fn prepare(self, vault: &Vault, text: String, next: &Note) -> Result<ExternalRefresh> {
        let previous = Note {
            path: self.path,
            rev: self.revision,
            bom: self.bom,
            crlf: self.crlf,
            links: Vec::new(),
            text,
        };
        vault.prepare_external_refresh(Some(&previous), next)
    }
}

impl Vault {
    /// Re-key the verified editor base after a committed path change.
    /// This describes the previous bytes at the new path, never an assertion
    /// that those bytes are still on disk. A subsequent read or CAS is required.
    pub fn relocate_editor_base(&self, base: &mut Note, target: &str) -> Result<()> {
        if !self.paths.contains(target) && !self.missing.contains(target) {
            return Err(format!("Нет такой заметки · {target}"));
        }
        let bytes = base.encoded(&base.text)?;
        if self.revision(&base.path, bytes.as_bytes()) != base.rev {
            return Err(format!(
                "Не удалось подтвердить предыдущую версию · {}",
                base.path
            ));
        }
        base.rev = self.revision(target, bytes.as_bytes());
        base.path = target.to_owned();
        Ok(())
    }

    /// Called only when an editor is about to adopt an observed disk revision.
    /// Background probes and ordinary reads never create history records.
    /// Pass None for a buffer already protected by a recovery draft.
    pub fn prepare_external_refresh(
        &self,
        previous: Option<&Note>,
        next: &Note,
    ) -> Result<ExternalRefresh> {
        let path = &next.path;
        let input = access::external_input(&self.checked(path)?)?;
        {
            let bytes = next.encoded(&next.text)?;
            if self.revision(path, bytes.as_bytes()) != next.rev
                || !access::matches_bytes(&input, bytes.as_bytes())?
            {
                return Err(format!("Файл снова изменился · {path}"));
            }
        }
        let mut guard = ExternalRefresh {
            _input: input,
            _history: None,
        };
        let Some(old) = previous else {
            return Ok(guard);
        };
        if old.path != *path {
            return Err("Путь открытой заметки изменился".into());
        }
        if old.rev == next.rev || !self.snapshots_enabled() {
            return Ok(guard);
        }
        let bytes = old.encoded(&old.text)?;
        if self.revision(path, bytes.as_bytes()) != old.rev {
            return Err(format!("Не удалось подтвердить предыдущую версию · {path}"));
        }
        let dir = self.history_dir(path)?;
        let _writer = Self::writer(&dir)?;
        let saved = match recent_copy(&dir, &old.rev, bytes.as_bytes()) {
            Some(copy) => copy,
            None => publish_snapshot(&dir, &old.rev, "md", bytes.as_bytes())?,
        };
        if self.history_dir(path)? != dir {
            return Err("Папка истории изменилась".into());
        }
        let _ = self.index_history_path(path);
        guard._history = Some(saved);
        Ok(guard)
    }
}

// Another instance may have archived this revision immediately before saving.
// Bound the search on the UI thread. A cache miss costs one extra snapshot.
fn recent_copy(dir: &Path, revision: &str, bytes: &[u8]) -> Option<fs::File> {
    for entry in fs::read_dir(dir).ok()?.take(128).flatten() {
        let name = entry.file_name();
        if name.to_str().and_then(crate::retention::version_id) != Some(revision)
            || !entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            continue;
        }
        let Ok(file) = access::pinned_copy(&entry.path()) else {
            continue;
        };
        let age = file.metadata().ok()?.modified().ok()?.elapsed().ok()?;
        if age.as_secs() < 300 && access::matches_bytes(&file, bytes).unwrap_or(false) {
            return Some(file);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removed_editor_keeps_only_recovery_access_in_the_original_vault() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let name = "Источник.md";
        let path = root.path().join(name);
        let raw = "\u{feff}текст\r\n";
        fs::write(&path, raw).unwrap();
        let previous = Vault::open(root.path()).unwrap();
        let base = previous.read(name).unwrap();
        fs::remove_file(&path).unwrap();
        let mut current = Vault::open(root.path()).unwrap();
        let mut unrelated = Vault::open(other.path()).unwrap();
        unrelated.retain_missing_editor(&previous, name);
        assert!(unrelated.history_dir(name).is_err());
        current.retain_missing_editor(&previous, "Другой.md");
        assert!(current.history_dir("Другой.md").is_err());
        current.retain_missing_editor(&previous, name);
        let mut draft = None;
        current
            .preserve_buffer(&base, "поздний ввод\n", &mut draft)
            .unwrap();
        assert!(draft.is_some());
        assert!(!path.exists());
        fs::write(&path, raw).unwrap();
        assert_eq!(current.review_revision(name).unwrap(), base.rev);
        assert!(current.read(name).is_err());
        assert!(current.save(name, &base.rev, "replacement").is_err());
        assert_eq!(fs::read(path).unwrap(), raw.as_bytes());
    }

    #[test]
    fn moved_base_retains_format_and_detects_a_later_rewrite() {
        let root = tempfile::tempdir().unwrap();
        let raw = "\u{feff}---\r\nkey: '07'\r\n---\r\n🧭\r\n";
        let from = "Старая.md";
        let to = "Новая.md";
        fs::write(root.path().join(from), raw).unwrap();
        let mut base = Vault::open(root.path()).unwrap().read(from).unwrap();
        fs::rename(root.path().join(from), root.path().join(to)).unwrap();
        let vault = Vault::open(root.path()).unwrap();
        let mut stale = base.clone();
        stale.text.push('!');
        assert!(vault.relocate_editor_base(&mut stale, to).is_err());
        assert_eq!(stale.path, from);
        assert_eq!(stale.rev, base.rev);
        vault.relocate_editor_base(&mut base, to).unwrap();
        assert_ne!(base.rev, stale.rev);
        assert!(vault.read_if_changed(to, &base.rev).unwrap().is_none());
        fs::write(root.path().join(to), &base.text).unwrap();
        let next = vault.read_if_changed(to, &base.rev).unwrap().unwrap();
        let pin = vault.prepare_external_refresh(Some(&base), &next).unwrap();
        assert_eq!(
            fs::read(&vault.history(to).unwrap()[0].source).unwrap(),
            raw.as_bytes()
        );
        drop(pin);
    }

    #[test]
    fn refresh_preserves_exact_bytes_and_rejects_stale_observations() {
        let root = tempfile::tempdir().unwrap();
        let name = "План.md";
        let path = root.path().join(name);
        let original = "\u{feff}---\r\nkey: '07'\r\n---\r\nЗадача 🧭\r\n";
        let normalized = "---\nkey: '07'\n---\nЗадача 🧭\n";
        fs::write(&path, original).unwrap();
        let vault = Vault::open(root.path()).unwrap();
        let before = vault.read(name).unwrap();
        fs::write(&path, normalized).unwrap();
        let observed = vault.read_if_changed(name, &before.rev).unwrap().unwrap();
        assert_eq!(before.text, observed.text);
        assert!(!before.same_format(&observed));
        assert!(vault.history(name).unwrap().is_empty());

        fs::write(&path, "late change").unwrap();
        assert!(
            vault
                .prepare_external_refresh(Some(&before), &observed)
                .is_err()
        );
        assert!(vault.history(name).unwrap().is_empty());
        let next = vault.read(name).unwrap();
        let mut stale = before.clone();
        stale.text.push('!');
        assert!(vault.prepare_external_refresh(Some(&stale), &next).is_err());
        assert!(vault.history(name).unwrap().is_empty());

        let pin = vault
            .prepare_external_refresh(Some(&before), &next)
            .unwrap();
        let history = vault.history(name).unwrap();
        assert_eq!(history.len(), 1);
        assert!(!history[0].draft);
        assert_eq!(fs::read(&history[0].source).unwrap(), original.as_bytes());
        #[cfg(windows)]
        {
            assert!(fs::write(&path, "changed").is_err());
            assert!(fs::remove_file(&history[0].source).is_err());
        }
        drop(pin);
        drop(
            vault
                .prepare_external_refresh(Some(&before), &next)
                .unwrap(),
        );
        assert_eq!(vault.history(name).unwrap().len(), 1);
        assert_eq!(fs::read_to_string(path).unwrap(), "late change");
    }

    #[test]
    fn disabled_history_still_verifies_external_input_and_protects_drafts() {
        let root = tempfile::tempdir().unwrap();
        let name = "A.md";
        let path = root.path().join(name);
        fs::write(&path, "before").unwrap();
        let vault = Vault::open(root.path()).unwrap();
        let old_settings = vault.workspace().unwrap();
        let mut settings = old_settings.clone();
        settings.recovery_enabled = false;
        vault.save_workspace(&old_settings, &settings).unwrap();
        let old = vault.read(name).unwrap();
        fs::write(&path, "after").unwrap();
        let next = vault.read(name).unwrap();
        assert!(vault.prepare_external_refresh(Some(&old), &old).is_err());
        drop(vault.prepare_external_refresh(Some(&old), &next).unwrap());
        assert!(vault.history(name).unwrap().is_empty());

        let mut slot = None;
        let pin = vault
            .preserve_buffer_pinned(&old, "unsaved", &mut slot)
            .unwrap();
        let draft = slot.unwrap();
        #[cfg(windows)]
        assert!(fs::remove_file(&draft.source).is_err());
        assert!(vault.verify_draft(name, &draft).unwrap());
        drop(pin);
        draft.clear().unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "after");
    }
}
