use super::*;
use std::time::SystemTime;
mod batch;
mod folder;
pub use batch::TreeTrashPlan;

#[derive(Clone, PartialEq, Eq)]
pub struct Deleted {
    pub path: String,
    pub modified: SystemTime,
    source: PathBuf,
    folder_key: Option<[u64; 3]>,
    rev: String,
    key: [u64; 3],
}

impl Deleted {
    fn verify_source(&self, file: &fs::File) -> Result<()> {
        if NoteLock::file_key(file)? != self.key {
            return Err("Запись корзины была заменена. Обновите список".into());
        }
        if file.metadata().and_then(|m| m.modified()).map_err(err)? != self.modified {
            return Err("Запись корзины изменилась. Обновите список".into());
        }
        Ok(())
    }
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
    fn pinned_record(&self, source: &Path) -> Result<(Record, fs::File)> {
        if source.parent() != Some(&self.bin()?) {
            return self.portable_folder_record(source);
        }
        if !source.symlink_metadata().map_err(err)?.is_file() {
            return Err("Недоступная запись корзины".into());
        }
        let (bytes, file) = access::read_pinned(source, u64::MAX)?;
        let r: Record = serde_json::from_slice(&bytes).map_err(err)?;
        if self.revision(&r.path, r.raw.as_bytes()) != r.rev {
            return Err("Повреждённая запись корзины".into());
        }
        Ok((r, file))
    }
    pub fn deleted(&self) -> Result<Vec<Deleted>> {
        self.list_deleted(|| false)
    }
    pub fn list_deleted(&self, cancelled: impl Fn() -> bool) -> Result<Vec<Deleted>> {
        Ok(self.trash_listing(cancelled)?.entries)
    }
    pub fn trash_listing(&self, cancelled: impl Fn() -> bool) -> Result<RecoveryListing<Deleted>> {
        let dir = self.bin()?;
        let mut rows = vec![];
        let mut skipped = 0;
        let mut sources = Vec::new();
        if dir.try_exists().map_err(err)? {
            for item in fs::read_dir(dir).map_err(err)? {
                if cancelled() {
                    return Err("Поиск отменён".into());
                }
                let path = item.map_err(err)?.path();
                if path.extension().is_some_and(|s| s == "json") {
                    sources.push(path);
                }
            }
        }
        self.folder_records(&mut sources, &mut skipped, &cancelled)?;
        for source in sources {
            if cancelled() {
                return Err("Поиск отменён".into());
            }
            let Ok((r, file)) = self.pinned_record(&source) else {
                skipped += 1;
                continue;
            };
            let folder_key = if r.path.ends_with('/') {
                let Ok(key) = self.folder_record_key(&r.path, &r.raw) else {
                    skipped += 1;
                    continue;
                };
                Some(key)
            } else {
                None
            };
            let Ok(key) = NoteLock::file_key(&file) else {
                skipped += 1;
                continue;
            };
            let modified = match file.metadata().and_then(|m| m.modified()) {
                Ok(time) => time,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(err(e)),
            };
            rows.push(Deleted {
                key,
                folder_key,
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
    pub(crate) fn archive_remote_note(&self, path: &str, raw: String) -> Result<fs::File> {
        self.validate_note_path(path)?;
        let rev = self.revision(path, raw.as_bytes());
        Self::decode_note(path, &raw, rev.clone())?;
        self.write_bin_record(path, &rev, raw)
    }
    fn write_bin_record(&self, path: &str, rev: &str, raw: String) -> Result<fs::File> {
        let dir = self.bin()?;
        let bin_error = |e| storage_error("копию в корзине", e);
        fs::create_dir_all(&dir).map_err(bin_error)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(bin_error)?;
        let payload = serde_json::to_vec(&Record {
            path: path.into(),
            rev: rev.into(),
            raw,
        })
        .map_err(err)?;
        write_data(&mut tmp, &payload).map_err(bin_error)?;
        sync_data(tmp.as_file()).map_err(bin_error)?;
        let source = tmp.path().with_extension("json");
        tmp.persist_noclobber(&source)
            .map_err(|e| bin_error(e.error))?;
        let copy = access::pinned_copy(&source)?;
        if self.bin()? != dir || !access::matches_bytes(&copy, &payload)? {
            return Err("Не удалось подтвердить копию в корзине".into());
        }
        Ok(copy)
    }
    pub fn trash(&mut self, path: &str, rev: &str) -> Result<()> {
        self.trash_guarded(path, rev, |_| Ok(()))
    }
    pub(super) fn trash_guarded(
        &mut self,
        path: &str,
        rev: &str,
        verify: impl FnOnce(&Vault) -> Result<()>,
    ) -> Result<()> {
        let lock = NoteLock::acquire(&self.checked(path)?)?;
        self.trash_claimed_guarded(path, rev, lock, verify)
    }
    pub(super) fn trash_claimed(&mut self, path: &str, rev: &str, lock: NoteLock) -> Result<()> {
        self.trash_claimed_guarded(path, rev, lock, |_| Ok(()))
    }
    pub(super) fn trash_claimed_guarded(
        &mut self,
        path: &str,
        rev: &str,
        lock: NoteLock,
        verify: impl FnOnce(&Vault) -> Result<()>,
    ) -> Result<()> {
        let _guard = Self::writer(&self.history_dir(path)?)?;
        let (raw, _) = self.trash_source(path, rev, &lock)?;
        let _archive = self.write_bin_record(path, rev, raw)?;
        if self.changed(path, rev) {
            return Err("Заметка изменилась".into());
        }
        #[cfg(test)]
        interrupt("before-trash");
        self.detach_guarded(path, rev, lock, verify)
    }
    fn trash_source(&self, path: &str, rev: &str, lock: &NoteLock) -> Result<(String, [u64; 3])> {
        let p = self.checked(path)?;
        lock.verify(&p)?;
        if self.destination(path)? != p {
            return Err("Заметка изменилась".into());
        }
        // Validate the exact bytes that go into the bin. A second read could
        // otherwise publish a record mixing one revision with another body.
        let limit = if self.restricted_inputs {
            crate::reader::LIMIT
        } else {
            u64::MAX
        };
        let (bytes, source) = access::read_pinned(&p, limit)?;
        lock.verify_file(&source)?;
        let key = NoteLock::file_key(&source)?;
        let raw = String::from_utf8(bytes).map_err(err)?;
        drop(source);
        let actual = self.revision(path, raw.as_bytes());
        if actual != rev {
            return Err("Заметка изменилась".into());
        }
        Self::decode_note(path, &raw, actual)?;
        access::preflight(&p, &p)?;
        Ok((raw, key))
    }

    pub(super) fn detach_locked(&mut self, path: &str, rev: &str, lock: NoteLock) -> Result<()> {
        self.detach_guarded(path, rev, lock, |_| Ok(()))
    }
    fn detach_guarded(
        &mut self,
        path: &str,
        rev: &str,
        lock: NoteLock,
        verify: impl FnOnce(&Vault) -> Result<()>,
    ) -> Result<()> {
        let p = self.checked(path)?;
        if self.changed(path, rev) || p.metadata().map_err(err)?.permissions().readonly() {
            return Err(format!("Нельзя переместить · {path}"));
        }
        let stage = tempfile::Builder::new()
            .prefix(".ck-trash-")
            .rand_bytes(16)
            .tempdir_in(p.parent().unwrap())
            .map_err(err)?
            .keep();
        let moved = stage.join(p.file_name().ok_or("Нет имени заметки")?);
        let result = access::staged_remove(&p, &moved, Some(&lock), |mut file| {
            #[cfg(test)]
            interrupt("after-trash");
            let mut data = Vec::new();
            std::io::Read::read_to_end(&mut file, &mut data).map_err(err)?;
            if self.revision(path, &data) != rev {
                return Err("Удаление отменено · файл изменился".into());
            }
            verify(self)
        });
        let _ = fs::remove_dir(stage);
        result?;
        if !p.try_exists().unwrap_or(true) {
            self.paths.remove(path);
        }
        Ok(())
    }
    pub(super) fn pinned_deleted_bytes(&self, item: &Deleted) -> Result<(String, fs::File)> {
        let (r, file) = self.pinned_record(&item.source)?;
        item.verify_source(&file)?;
        if item.rev != r.rev || item.path != r.path {
            return Err("Запись изменилась".into());
        }
        Ok((r.raw, file))
    }
    pub fn undelete(&mut self, item: &Deleted) -> Result<String> {
        self.undelete_prepared(item).map(|(path, _)| path)
    }
    pub fn undelete_prepared(&mut self, item: &Deleted) -> Result<(String, Option<Note>)> {
        self.undelete_report(item).map(|(note, _)| note)
    }
    /// Cleanup is best effort. A published note and an unconfirmed cleanup
    /// must never be reported as a failed creation that invites a retry.
    pub fn undelete_report(&mut self, item: &Deleted) -> Result<((String, Option<Note>), bool)> {
        self.undelete_report_to(item, false, None)
    }

    pub(crate) fn undelete_report_to(
        &mut self,
        item: &Deleted,
        force_copy: bool,
        exact: Option<&str>,
    ) -> Result<((String, Option<Note>), bool)> {
        let bin = self.bin()?;
        if item.source.parent() != Some(&bin) && !item.path.ends_with('/') {
            return Err("Недоступная запись корзины".into());
        }
        let _guard = Self::writer(&bin)?;
        let (r, source) = self.pinned_record(&item.source)?;
        item.verify_source(&source)?;
        if item.rev != r.rev || item.path != r.path {
            return Err("Запись изменилась".into());
        }
        if item.path.ends_with('/') {
            return self.restore_folder_record(item, r, source, force_copy, exact, false);
        }
        let confirm = |v: &Self| {
            let (current, file) = v.pinned_deleted_bytes(item)?;
            if current != r.raw {
                return Err("Запись корзины изменилась".into());
            }
            Ok(file)
        };
        let name = if let Some(path) = exact {
            // An explicit choice must never silently become a numbered copy.
            self.validate_recovery_copy(path)?;
            self.require_recovery_name(path)?;
            self.create_recovery_checked(path, &r.raw, confirm)?;
            path.to_owned()
        } else if !force_copy && self.recovery_name_free(&r.path)? {
            self.create_recovery_checked(&r.path, &r.raw, confirm)?;
            r.path.clone()
        } else {
            self.free_copy_checked(&r.path, &r.raw, confirm)?
        };
        let restored = self.checked(&name)?;
        if self.changed(&name, &self.revision(&name, r.raw.as_bytes())) {
            return Err(format!(
                "Файл «{name}» изменился при восстановлении. Запись оставлена в корзине."
            ));
        }
        // Release the read guard only after publication. Deletion obtains a
        // new exclusive handle and verifies the record again before removal.
        drop(source);
        // Hold both identities through cleanup. If a reader blocks deletion
        // or the record is not byte-for-byte our format, retain it in the bin.
        #[cfg(windows)]
        let removed = if let Ok(copy) = access::pinned_copy(&restored)
            && matches!(access::matches_bytes(&copy, r.raw.as_bytes()), Ok(true))
            && let Ok(payload) = serde_json::to_vec(&r)
        {
            access::remove_verified(&item.source, |source| {
                item.verify_source(source)?;
                if !access::matches_bytes(source, &payload)? {
                    return Err("Запись корзины изменилась".into());
                }
                Ok(())
            })
            .is_ok()
        } else {
            false
        };
        // A surviving .json stage remains discoverable in the bin after interruption.
        #[cfg(not(windows))]
        let removed = (|| -> Result<()> {
            let payload = serde_json::to_vec(&r).map_err(err)?;
            let copy = access::pinned_copy(&restored)?;
            if !access::matches_bytes(&copy, r.raw.as_bytes())? {
                return Err("Восстановленная заметка изменилась".into());
            }
            let tmp = tempfile::Builder::new()
                .prefix("restored-")
                .rand_bytes(16)
                .suffix(".json")
                .tempfile_in(&bin)
                .map_err(err)?;
            let stage = tmp.path().to_owned();
            tmp.close().map_err(err)?;
            access::staged_remove(&item.source, &stage, None, |record| {
                item.verify_source(record)?;
                let current = access::pinned_copy(&restored)?;
                if NoteLock::file_key(&current)? != NoteLock::file_key(&copy)?
                    || !access::matches_bytes(record, &payload)?
                    || !access::matches_bytes(&current, r.raw.as_bytes())?
                {
                    return Err("Версия изменилась при очистке корзины".into());
                }
                Ok(())
            })
        })()
        .is_ok();
        Ok((self.prepare_recovered_note(name, &r.raw), removed))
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
    fn restore_keeps_numbered_choice_if_checkpoint_is_cleared_after_preview() {
        let (dir, mut v, rev) = fixture();
        let mut slot = None;
        v.checkpoint(PATH, "unsaved", &mut slot).unwrap();
        v.trash(PATH, &rev).unwrap();
        let item = v.deleted().unwrap().pop().unwrap();
        let preview = v.preview_recovery(&item.clone().into()).unwrap();
        assert!(preview.trash_copy_required());
        slot.unwrap().clear().unwrap();
        assert!(v.recovery_name_free(PATH).unwrap());
        let ((name, _), removed) = v.undelete_preview_report(&item, &preview).unwrap();
        assert!(removed);
        assert_ne!(name, PATH);
        assert!(!dir.path().join(PATH).exists());
        assert_eq!(fs::read(dir.path().join(name)).unwrap(), BASE.as_bytes());
    }

    #[test]
    fn legacy_checkpoint_blocks_explicit_and_automatic_copy_names() {
        let (dir, mut v, rev) = fixture();
        v.trash(PATH, &rev).unwrap();
        let item = v.deleted().unwrap().pop().unwrap();
        let preview = v.preview_recovery(&item.clone().into()).unwrap();
        let first = "Планы/А — копия 1.md";
        let archive = v.recovery_dir("history", &v.root.join(first)).unwrap();
        fs::create_dir_all(&archive).unwrap();
        fs::write(archive.join("draft-1.md"), "unsaved").unwrap();
        assert!(v.recover_note_copy_as(&preview, first).is_err());
        assert_eq!(v.free_copy(PATH, BASE).unwrap(), "Планы/А — копия 2.md");
        assert!(!dir.path().join(first).exists());
        assert_eq!(
            fs::read_to_string(archive.join("draft-1.md")).unwrap(),
            "unsaved"
        );
    }

    #[cfg(windows)]
    #[test]
    fn checkpoint_reserves_alternate_case_on_windows() {
        let (_dir, mut v, rev) = fixture();
        let mut slot = None;
        v.checkpoint(PATH, "unsaved", &mut slot).unwrap();
        v.trash(PATH, &rev).unwrap();
        assert!(!v.recovery_name_free("Планы/а.md").unwrap());
        slot.unwrap().clear().unwrap();
        assert!(v.recovery_name_free("Планы/а.md").unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn open_writer_prevents_save_and_trash_until_released() {
        let (dir, mut v, rev) = fixture();
        let file = dir.path().join(PATH);
        let writer = fs::File::options().write(true).open(&file).unwrap();
        assert!(v.save(PATH, &rev, "edited").is_err());
        assert!(v.trash(PATH, &rev).is_err());
        assert_eq!(fs::read(&file).unwrap(), BASE.as_bytes());
        assert!(v.deleted().unwrap().is_empty());
        drop(writer);
        let updated = v.save(PATH, &rev, "edited").unwrap();
        v.trash(PATH, &updated).unwrap();
        assert!(!file.exists());
        assert_eq!(v.deleted().unwrap().len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn named_stream_is_not_lost_by_save_or_trash() {
        let (dir, mut v, rev) = fixture();
        let file = dir.path().join(PATH);
        let mut stream = file.as_os_str().to_owned();
        stream.push(":ckobs-test");
        let extra = Path::new(&stream);
        // Synthetic NTFS fixture. Never touch the download marker or user files.
        fs::write(extra, b"private metadata").unwrap();
        assert_eq!(v.read(PATH).unwrap().rev, rev);
        assert!(v.save(PATH, &rev, "edited").unwrap_err().contains("поток"));
        assert!(v.trash(PATH, &rev).unwrap_err().contains("поток"));
        assert_eq!(fs::read(extra).unwrap(), b"private metadata");
        assert_eq!(fs::read(file).unwrap(), BASE.as_bytes());
        assert!(v.deleted().unwrap().is_empty());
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
