//! Reviewed single-file operations on indexed opaque attachments.
//! Keep structured formats on their own editing paths.
use super::*;

pub struct AttachmentPlan {
    root: PathBuf,
    path: String,
    old: Stamp,
    key: [u64; 3],
    destination: Option<String>,
}

fn unambiguous_name(v: &Vault, path: &str) -> bool {
    let leaf = path.rsplit('/').next().unwrap();
    v.attachment_candidates(leaf).next().is_none()
        && v.paths.candidates(&format!("{leaf}.md")).is_empty()
}

impl AttachmentPlan {
    pub fn review(
        v: &Vault,
        path: &str,
        duplicate: bool,
        lang: UiLanguage,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self> {
        if !v.assets.contains(path) || !supported(path) {
            return Err("Недоступное вложение".into());
        }
        v.validate_entry_path(path)?;
        let source = v.canonical_file(path)?;
        let mut file = access::pinned_copy(&source)?;
        let before = file.metadata().map_err(err)?;
        let mut digest = blake3::Hasher::new();
        let mut buffer = vec![0; 128 * 1024];
        loop {
            if cancelled() {
                return Err("Просмотр закрыт".into());
            }
            let n = file.read(&mut buffer).map_err(err)?;
            if n == 0 {
                break;
            }
            digest.update(&buffer[..n]);
            if digest.count() > before.len() {
                return Err("Вложение изменилось".into());
            }
        }
        if digest.count() != before.len()
            || file.metadata().map_err(err)?.modified().ok() != before.modified().ok()
        {
            return Err("Вложение изменилось".into());
        }
        let rev = digest.finalize().to_hex().to_string();
        let old = Stamp {
            digest: rev.clone(),
            rev,
            length: usize::try_from(before.len()).map_err(err)?,
        };
        let mut destination = None;
        if duplicate {
            let (stem, ext) = path.rsplit_once('.').ok_or("Нет расширения")?;
            for i in 1..=10000 {
                if cancelled() {
                    return Err("Просмотр закрыт".into());
                }
                let candidate = format!("{stem} — {} {i}.{ext}", lang.text("копия", "copy"));
                if unambiguous_name(v, &candidate)
                    && !v.entry_destination(&candidate)?.try_exists().map_err(err)?
                {
                    destination = Some(candidate);
                    break;
                }
            }
            if destination.is_none() {
                return Err("Нет свободного имени для вложения".into());
            }
        }
        Ok(Self {
            root: v.root.clone(),
            path: path.into(),
            old,
            key: NoteLock::file_key(&file)?,
            destination,
        })
    }

    pub fn revision(&self) -> &str {
        &self.old.rev
    }
    pub fn bytes(&self) -> usize {
        self.old.length
    }
    pub fn destination(&self) -> Option<&str> {
        self.destination.as_deref()
    }

    pub(crate) fn key(&self) -> [u64; 3] {
        self.key
    }

    pub(crate) fn claim_removal(&self, v: &Vault) -> Result<NoteLock> {
        if self.destination.is_some() || self.root != v.root || !v.assets.contains(&self.path) {
            return Err("Проверьте хранилище и исходный путь".into());
        }
        let file = v.canonical_file(&self.path)?;
        let lock = NoteLock::acquire(&file)?;
        if lock.key()? != self.key || file.metadata().map_err(err)?.permissions().readonly() {
            return Err(format!(
                "Вложение заменено или защищено от записи · {}",
                self.path
            ));
        }
        verify(v, &self.path, Some(&self.old))?;
        Ok(lock)
    }

    pub(crate) fn archive_removal(&self, v: &Vault, lock: NoteLock) -> Result<PreparedRemoval> {
        PreparedRemoval::archive(v, &self.path, &self.old, lock)
    }

    pub(crate) fn verify_removal(&self, v: &Vault, prepared: &PreparedRemoval) -> Result<()> {
        prepared.verify(v, &self.path, &self.old)
    }

    pub(crate) fn finish_removal(&self, v: &mut Vault, prepared: PreparedRemoval) -> Result<()> {
        prepared.finish(v, &self.path, &self.old, || Ok(()))?;
        v.assets.remove(&self.path);
        Ok(())
    }

    pub fn commit(&self, v: &mut Vault) -> Result<String> {
        if self.root != v.root || !v.assets.contains(&self.path) || !supported(&self.path) {
            return Err("Проверьте хранилище и исходный путь".into());
        }
        if let Some(target) = &self.destination {
            let source = v.canonical_file(&self.path)?;
            let _guard = access::pinned_copy(&source)?;
            publish_new(v, target, &source, &self.old, |v| {
                let fresh = v.rescan(&[])?;
                if !unambiguous_name(fresh.as_ref().unwrap_or(v), target) {
                    return Err("Имя копии больше не уникально. Запросите дубликат заново".into());
                }
                Ok(())
            })
        } else {
            let lock = self.claim_removal(v)?;
            let prepared = self.archive_removal(v, lock)?;
            self.verify_removal(v, &prepared)?;
            self.finish_removal(v, prepared)?;
            Ok(self.path.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_attachment_copy_and_archive_reject_replacements_and_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let path = "Счёт #1.pdf";
        let file = dir.path().join(path);
        let source = b"%PDF-1.7\n\x00\xff";
        fs::write(&file, source).unwrap();
        fs::write(other.path().join(path), source).unwrap();
        fs::write(dir.path().join("X.canvas"), "{}").unwrap();
        fs::write(dir.path().join("X.base"), "views: []").unwrap();
        let mut v = Vault::open(dir.path()).unwrap();
        let review = |v: &Vault, duplicate| {
            AttachmentPlan::review(v, path, duplicate, UiLanguage::En, || false).unwrap()
        };
        assert!(AttachmentPlan::review(&v, path, false, UiLanguage::Ru, || true).is_err());
        for structured in ["X.canvas", "X.base"] {
            assert!(
                AttachmentPlan::review(&v, structured, true, UiLanguage::En, || false).is_err()
            );
            assert!(
                AttachmentPlan::review(&v, structured, false, UiLanguage::En, || false).is_err()
            );
        }
        let copy = review(&v, true);
        let remove = review(&v, false);
        assert!(
            remove
                .commit(&mut Vault::open(other.path()).unwrap())
                .is_err()
        );
        let target = dir.path().join(copy.destination().unwrap());
        fs::write(&target, b"other").unwrap();
        assert!(copy.commit(&mut v).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"other");
        let copy = review(&v, true);
        let created = copy.commit(&mut v).unwrap();
        assert_eq!(Some(created.as_str()), copy.destination());
        assert_eq!(fs::read(dir.path().join(&created)).unwrap(), source);
        let next = review(&v, true);
        fs::write(&file, b"%PDF-1.7\n\x00\xfe").unwrap();
        assert!(next.commit(&mut v).is_err());
        assert!(!dir.path().join(next.destination().unwrap()).exists());
        assert!(remove.commit(&mut v).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"%PDF-1.7\n\x00\xfe");
        fs::write(&file, source).unwrap();
        assert_eq!(remove.commit(&mut v).unwrap(), path);
        assert!(!file.exists());
        let mut reopened = Vault::open(dir.path()).unwrap();
        assert!(
            reopened
                .recovery_paths(|| false)
                .unwrap()
                .iter()
                .any(|p| p == path)
        );
        let versions = reopened.recovery_versions(path, || false).unwrap();
        let preview = reopened.preview_recovery(&versions[0]).unwrap();
        assert!(preview.can_restore_attachment());
        fs::write(&file, b"new").unwrap();
        assert!(reopened.restore_attachment(&preview).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"new");
        fs::remove_file(&file).unwrap();
        reopened.restore_attachment(&preview).unwrap();
        assert_eq!(fs::read(file).unwrap(), source);
    }
}
