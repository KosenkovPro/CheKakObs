use super::*;
use std::time::SystemTime;

#[derive(Clone, PartialEq, Eq)]
pub struct Deleted {
    pub path: String,
    pub modified: SystemTime,
    source: PathBuf,
    rev: String,
}

#[derive(Serialize, serde::Deserialize)]
struct Record {
    path: String,
    rev: String,
    raw: String,
}

impl Vault {
    fn bin(&self) -> Result<PathBuf> {
        self.state_dir("trash", &self.root)
    }
    fn record(&self, source: &Path) -> Result<Record> {
        if source.parent() != Some(&self.bin()?)
            || !source.symlink_metadata().map_err(err)?.is_file()
        {
            return Err("Недоступная запись корзины".into());
        }
        let r: Record = serde_json::from_slice(&fs::read(source).map_err(err)?).map_err(err)?;
        if self.revision(&r.path, r.raw.as_bytes()) != r.rev {
            return Err("Повреждённая запись корзины".into());
        }
        Ok(r)
    }
    pub fn deleted(&self) -> Result<Vec<Deleted>> {
        self.list_deleted(|| false)
    }
    pub fn list_deleted(&self, cancelled: impl Fn() -> bool) -> Result<Vec<Deleted>> {
        Ok(self.trash_listing(cancelled)?.entries)
    }
    pub fn trash_listing(&self, cancelled: impl Fn() -> bool) -> Result<RecoveryListing<Deleted>> {
        let dir = self.bin()?;
        if !dir.try_exists().map_err(err)? {
            return Ok(RecoveryListing {
                entries: vec![],
                skipped: 0,
            });
        }
        let mut rows = vec![];
        let mut skipped = 0;
        for item in fs::read_dir(dir).map_err(err)? {
            if cancelled() {
                return Err("Поиск отменён".into());
            }
            let item = item.map_err(err)?;
            let source = item.path();
            if source.extension().is_none_or(|s| s != "json") {
                continue;
            }
            let Ok(r) = self.record(&source) else {
                skipped += 1;
                continue;
            };
            let modified = match item.metadata().and_then(|m| m.modified()) {
                Ok(time) => time,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(err(e)),
            };
            rows.push(Deleted {
                path: r.path,
                rev: r.rev,
                modified,
                source,
            });
        }
        if cancelled() {
            return Err("Поиск отменён".into());
        }
        rows.sort_by(|a, b| {
            b.modified
                .cmp(&a.modified)
                .then_with(|| a.source.cmp(&b.source))
        });
        Ok(RecoveryListing {
            entries: rows,
            skipped,
        })
    }
    pub fn trash(&mut self, path: &str, rev: &str) -> Result<()> {
        let lock = NoteLock::acquire(&self.checked(path)?)?;
        self.trash_claimed(path, rev, lock)
    }
    pub(super) fn trash_claimed(&mut self, path: &str, rev: &str, lock: NoteLock) -> Result<()> {
        let _guard = Self::writer(&self.history_dir(path)?)?;
        let p = self.checked(path)?;
        lock.verify(&p)?;
        if self.destination(path)? != p || self.read(path)?.rev != rev {
            return Err("Заметка изменилась".into());
        }
        access::preflight(&p, &p)?;
        let raw = fs::read_to_string(&p).map_err(err)?;
        let dir = self.bin()?;
        fs::create_dir_all(&dir).map_err(err)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(err)?;
        let payload = serde_json::to_vec(&Record {
            path: path.into(),
            rev: rev.into(),
            raw,
        })
        .map_err(err)?;
        write_bytes(&mut tmp, &payload)?;
        sync_file(tmp.as_file())?;
        let source = tmp.path().with_extension("json");
        tmp.persist_noclobber(&source).map_err(err)?;
        if self.record(&source)?.rev != rev || self.changed(path, rev) {
            return Err("Заметка изменилась".into());
        }
        #[cfg(test)]
        interrupt("before-trash");
        self.detach_locked(path, rev, lock)
    }
    pub(super) fn detach_locked(&mut self, path: &str, rev: &str, lock: NoteLock) -> Result<()> {
        let p = self.checked(path)?;
        if self.changed(path, rev) || p.metadata().map_err(err)?.permissions().readonly() {
            return Err(format!("Нельзя переместить · {path}"));
        }
        access::writable(&p)?;
        // Never unlink the original name after checking it. Isolate the moved file
        // and keep unexpected bytes even if a different writer recreates the note.
        lock.verify(&p)?;
        let stage = tempfile::Builder::new()
            .prefix(".ck-trash-")
            .tempdir_in(p.parent().unwrap())
            .map_err(err)?
            .keep();
        let moved = stage.join("note.md");
        if let Err(e) = fs::rename(&p, &moved) {
            let _ = fs::remove_dir(stage);
            return Err(err(e));
        }
        drop(lock);
        #[cfg(test)]
        interrupt("after-trash");
        if !moved.symlink_metadata().is_ok_and(|m| m.is_file())
            || !fs::read(&moved).is_ok_and(|data| self.revision(path, &data) == rev)
        {
            if fs::hard_link(&moved, &p).is_ok() {
                let _ = fs::remove_file(&moved);
                let _ = fs::remove_dir(stage);
                return Err("Удаление отменено · файл изменился".into());
            }
            return Err(format!("Внешняя версия сохранена в {}", moved.display()));
        }
        let _ = fs::remove_file(moved);
        let _ = fs::remove_dir(stage);
        if !p.try_exists().unwrap_or(true) {
            self.paths.remove(path);
        }
        Ok(())
    }
    pub(super) fn deleted_bytes(&self, item: &Deleted) -> Result<String> {
        let r = self.record(&item.source)?;
        if item.rev != r.rev || item.path != r.path {
            return Err("Запись изменилась".into());
        }
        Ok(r.raw)
    }
    pub fn undelete(&mut self, item: &Deleted) -> Result<String> {
        self.undelete_prepared(item).map(|(path, _)| path)
    }
    pub fn undelete_prepared(&mut self, item: &Deleted) -> Result<(String, Option<Note>)> {
        let bin = self.bin()?;
        if item.source.parent() != Some(&bin) {
            return Err("Недоступная запись корзины".into());
        }
        let _guard = Self::writer(&bin)?;
        let r = self.record(&item.source)?;
        if item.rev != r.rev || item.path != r.path {
            return Err("Запись изменилась".into());
        }
        let dest = self.destination(&r.path)?;
        let name = if dest.try_exists().map_err(err)? {
            self.free_copy(&r.path, &r.raw)?
        } else {
            self.create(&r.path, &r.raw)?;
            r.path.clone()
        };
        let restored = self.checked(&name)?;
        if self.changed(&name, &self.revision(&name, r.raw.as_bytes())) {
            return Err(format!(
                "Файл «{name}» изменился при восстановлении. Запись оставлена в корзине."
            ));
        }
        // Never unlink the public record by its old name after publishing the
        // note. The isolated file remains discoverable if cleanup is interrupted.
        if self.deleted_bytes(item).is_ok_and(|raw| raw == r.raw)
            && let Ok(tmp) = tempfile::Builder::new()
                .prefix("restored-")
                .suffix(".json")
                .tempfile_in(&bin)
            && let Ok((file, stage)) = tmp.keep()
        {
            drop(file);
            if fs::rename(&item.source, &stage).is_ok() {
                if self.record(&stage).is_ok_and(|moved| {
                    moved.path == r.path && moved.rev == r.rev && moved.raw == r.raw
                }) && fs::read(&restored).is_ok_and(|bytes| bytes == r.raw.as_bytes())
                {
                    let _ = fs::remove_file(stage);
                }
            } else {
                let _ = fs::remove_file(stage);
            }
        }
        Ok(self.prepare_recovered_note(name, &r.raw))
    }
}

#[cfg(test)]
pub(super) fn interrupt(point: &str) {
    if std::env::var("CK_TEST_INTERRUPT").as_deref() == Ok(point) {
        std::process::exit(53)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const PATH: &str = "Планы/А.md";
    const BASE: &str = "\u{feff}---\r\nkey: текст\r\n---\r\nмаяк";
    fn fixture() -> (tempfile::TempDir, Vault, String) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("Планы")).unwrap();
        fs::write(dir.path().join(PATH), BASE).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let rev = v.read(PATH).unwrap().rev;
        (dir, v, rev)
    }
    #[test]
    fn rescan_keeps_recovery_without_resurrecting_files() {
        let (dir, mut v, rev) = fixture();
        assert!(v.rescan(&[]).unwrap().is_none());
        let copy = v.duplicate(PATH, &rev).unwrap();
        assert_eq!(fs::read_to_string(dir.path().join(copy)).unwrap(), BASE);
        fs::rename(dir.path().join(PATH), dir.path().join("Moved.md")).unwrap();
        fs::write(dir.path().join("New.md"), "new").unwrap();
        let mut next = v.rescan(&[PATH.into()]).unwrap().unwrap();
        assert!(next.read("Moved.md").is_ok());
        assert_eq!(next.read("New.md").unwrap().text, "new");
        assert!(next.read(PATH).is_err());
        assert!(next.save(PATH, &rev, "local").is_err());
        next.checkpoint(PATH, "local", &mut None).unwrap();
        let item = next.history(PATH).unwrap().pop().unwrap();
        let local = next.restore_copy(PATH, &item).unwrap();
        assert_eq!(next.read(&local).unwrap().text, "local");
        assert!(!dir.path().join(PATH).exists());
    }
    #[test]
    fn partial_writes_never_publish_truncated_data() {
        let (dir, mut v, rev) = fixture();
        let mut slot = None;
        v.checkpoint(PATH, "previous", &mut slot).unwrap();
        WRITE_LIMIT.set(2);
        assert!(v.checkpoint(PATH, "changed", &mut slot).is_err());
        assert!(v.create("new.md", "new").is_err());
        assert!(v.trash(PATH, &rev).is_err());
        assert!(v.deleted().unwrap().is_empty());
        assert!(!dir.path().join("new.md").exists());
        for limit in [2, 12] {
            WRITE_LIMIT.set(limit);
            assert!(v.save(PATH, &rev, "edited").is_err());
            assert_eq!(fs::read_to_string(dir.path().join(PATH)).unwrap(), BASE);
            let rows = v.history(PATH).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(v.snapshot_text(PATH, &rows[0]).unwrap(), "previous");
        }
        WRITE_LIMIT.set(usize::MAX);
        v.save(PATH, &rev, "edited").unwrap();
        assert_eq!(v.read(PATH).unwrap().text, "edited");
    }
    #[test]
    fn failed_sync_preserves_previous_versions() {
        let (dir, mut v, rev) = fixture();
        let mut slot = None;
        v.checkpoint(PATH, "previous", &mut slot).unwrap();
        FAIL_SYNC.set(Some(0));
        assert!(v.checkpoint(PATH, "edited", &mut slot).is_err());
        FAIL_SYNC.set(Some(0));
        assert!(v.create("new.md", "new").is_err());
        assert!(!dir.path().join("new.md").exists());
        FAIL_SYNC.set(Some(0));
        assert!(v.trash(PATH, &rev).is_err());
        assert!(v.deleted().unwrap().is_empty());
        for fail in [0, 1] {
            FAIL_SYNC.set(Some(fail));
            assert!(v.save(PATH, &rev, "edited").is_err());
            assert_eq!(fs::read_to_string(dir.path().join(PATH)).unwrap(), BASE);
            let rows = v.history(PATH).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(v.snapshot_text(PATH, &rows[0]).unwrap(), "previous");
        }
        v.save(PATH, &rev, "edited").unwrap();
        assert_eq!(v.read(PATH).unwrap().text, "edited");
    }
    #[test]
    fn collision_and_integrity() {
        let (dir, mut v, rev) = fixture();
        let (_other, mut other, _) = fixture();
        v.trash(PATH, &rev).unwrap();
        let mut v = Vault::open(dir.path()).unwrap();
        let item = v.deleted().unwrap().pop().unwrap();
        assert!(other.undelete(&item).is_err());
        fs::write(dir.path().join(PATH), "new").unwrap();
        let copy = v.undelete(&item).unwrap();
        assert_ne!(copy, PATH);
        assert_eq!(fs::read_to_string(dir.path().join(copy)).unwrap(), BASE);
        assert_eq!(fs::read_to_string(dir.path().join(PATH)).unwrap(), "new");
        assert!(v.deleted().unwrap().is_empty());
        assert!(v.undelete(&item).is_err());
    }
    #[test]
    fn reject_unsafe_delete() {
        let (dir, mut v, rev) = fixture();
        let file = dir.path().join(PATH);
        let perm = file.metadata().unwrap().permissions();
        let mut ro = perm.clone();
        ro.set_readonly(true);
        fs::set_permissions(&file, ro).unwrap();
        assert!(v.trash(PATH, &rev).is_err());
        fs::set_permissions(&file, perm).unwrap();
        let guard = Vault::writer(&v.history_dir(PATH).unwrap()).unwrap();
        assert!(v.trash(PATH, &rev).is_err());
        drop(guard);
        fs::write(&file, "new").unwrap();
        assert!(v.trash(PATH, &rev).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "new");
        assert!(v.deleted().unwrap().is_empty());
        let rev = v.read(PATH).unwrap().rev;
        v.trash(PATH, &rev).unwrap();
        let item = v.deleted().unwrap().pop().unwrap();
        fs::write(&item.source, "{}").unwrap();
        assert!(v.undelete(&item).is_err());
        assert!(!file.exists());
    }
    #[test]
    fn interrupted_writes() {
        if let Some(dir) = std::env::var_os("CK_TEST_CHILD_DIR") {
            let mut v = Vault::open(Path::new(&dir)).unwrap();
            let rev = v.read(PATH).unwrap().rev;
            if std::env::var("CK_TEST_INTERRUPT")
                .unwrap()
                .ends_with("save")
            {
                v.checkpoint(PATH, "edited", &mut None).unwrap();
                v.save(PATH, &rev, "edited").unwrap();
            } else {
                v.trash(PATH, &rev).unwrap()
            }
            panic!("fault injection missed");
        }
        for point in ["before-save", "after-save", "before-trash", "after-trash"] {
            let (dir, _, _) = fixture();
            let exit = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "trash::tests::interrupted_writes"])
                .env("CK_TEST_CHILD_DIR", dir.path())
                .env("CK_TEST_INTERRUPT", point)
                .status()
                .unwrap();
            assert_eq!(exit.code(), Some(53));
            let mut v = Vault::open(dir.path()).unwrap();
            let file = dir.path().join(PATH);
            if point.ends_with("save") {
                let history = v.history(PATH).unwrap();
                assert!(
                    history
                        .iter()
                        .any(|s| s.draft && v.snapshot_text(PATH, s).unwrap() == "edited")
                );
                assert!(
                    history
                        .iter()
                        .any(|s| !s.draft && fs::read_to_string(&s.source).unwrap() == BASE)
                );
                assert_eq!(
                    fs::read_to_string(file).unwrap(),
                    if point == "before-save" {
                        BASE
                    } else {
                        "\u{feff}edited"
                    }
                );
            } else {
                assert_eq!(file.exists(), point == "before-trash");
                let item = v.deleted().unwrap().pop().unwrap();
                let restored = v.undelete(&item).unwrap();
                assert_eq!(fs::read_to_string(dir.path().join(restored)).unwrap(), BASE);
                assert_eq!(fs::read_to_string(file).unwrap(), BASE);
            }
        }
    }
}
