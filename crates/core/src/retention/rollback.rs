//! A sealed journal is the rollback point. Its removal commits the confirmed batch.
//! Scanning history never writes. Recovery is explicit and can itself be retried.
use super::*;
use std::io::{BufRead, BufReader};

const BAD: &str = "Не удалось проверить журнал очистки. Исходные данные оставлены в профиле";
const OCCUPIED: &str = "В истории уже есть другой файл с таким именем. Журнал сохранён";

#[derive(Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    name: String,
    modified: SystemTime,
    raw: String,
}

fn digest_name(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

fn valid_stage(stage: &Path) -> bool {
    stage
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix(".ck-expire-"))
        .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
}

// Restrict every path component before considering the contents of the profile.
pub(super) fn sources(stage: &Path) -> Result<Vec<PathBuf>> {
    if !valid_stage(stage)
        || !stage.symlink_metadata().is_ok_and(|m| m.is_dir())
        || stage.canonicalize().map_err(err)? != stage
    {
        return Ok(vec![]);
    }
    let mut files = Vec::new();
    for file in fs::read_dir(stage).map_err(err)? {
        let file = file.map_err(err)?;
        let name = file.file_name();
        let Some(name) = name.to_str() else { continue };
        if (name.strip_suffix(".rollback").is_some_and(digest_name) || version_id(name).is_some())
            && file.file_type().map_err(err)?.is_file()
        {
            files.push(file.path());
        }
    }
    // Discard any still-isolated copy only after restoration. Keep the journal last.
    files.sort_by_key(|file| file.extension().is_some_and(|e| e == "rollback"));
    Ok(files)
}

pub(crate) fn pending(stage: &Path) -> Result<bool> {
    Ok(!sources(stage)?.is_empty())
}

impl Vault {
    pub(super) fn seal_history(&self, plan: &HistoryPlan, stage: &Path) -> Result<PathBuf> {
        let mut tmp = tempfile::NamedTempFile::new_in(stage).map_err(err)?;
        let mut hash = blake3::Hasher::new();
        for (s, expected) in plan.entries.iter().zip(&plan.keys) {
            let (bytes, file) = access::read_pinned(&s.source, s.bytes)?;
            if NoteLock::file_key(&file)? != *expected
                || file.metadata().and_then(|m| m.modified()).map_err(err)? != s.modified
                || bytes.len() as u64 != s.bytes
            {
                return Err(CHANGED.into());
            }
            let raw = String::from_utf8(bytes).map_err(err)?;
            if self.revision(plan.path(), raw.as_bytes()) != revision_name(s).ok_or(CHANGED)? {
                return Err(CHANGED.into());
            }
            let record = Record {
                name: s
                    .source
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or(CHANGED)?
                    .into(),
                modified: s.modified,
                raw,
            };
            let mut line = serde_json::to_vec(&record).map_err(err)?;
            line.push(b'\n');
            write_bytes(&mut tmp, &line)?;
            hash.update(&line);
        }
        sync_file(tmp.as_file())?;
        let journal = stage.join(format!("{}.rollback", hash.finalize().to_hex()));
        tmp.persist_noclobber(&journal).map_err(err)?;
        Ok(journal)
    }

    // Read the sealed journal from the same handle that will commit the batch.
    // Windows denies competing writers. Unix also rechecks the named file
    // and change time before each removal and the full digest at commit.
    pub(super) fn guard_history_journal(&self, path: &str, file: &Path) -> Result<fs::File> {
        #[cfg(windows)]
        let handle = access::draft_handle(file)?;
        #[cfg(not(windows))]
        let handle = access::pinned_copy(file)?;
        #[cfg(unix)]
        handle.try_lock_shared().map_err(err)?;
        #[cfg(unix)]
        let before = access::change_stamp(&handle)?;
        self.read_backup_handle(path, file, &handle, |_| Ok(()))?;
        #[cfg(unix)]
        if before != access::change_stamp(&handle)? {
            return Err(BAD.into());
        }
        Ok(handle)
    }

    // Keep an interrupted commit discoverable by the regular rollback scan.
    #[cfg(not(windows))]
    pub(super) fn retire_backup(
        &self,
        path: &str,
        file: &Path,
        expected: &fs::File,
        restoring: bool,
    ) -> Result<()> {
        let dir = self.cleanup_dir(path)?;
        if file.parent().and_then(Path::parent) != Some(dir.as_path()) {
            return Err(BAD.into());
        }
        let stage = tempfile::Builder::new()
            .prefix(".ck-expire-")
            .tempdir_in(&dir)
            .map_err(err)?
            .keep();
        let moved = stage.join(file.file_name().ok_or(BAD)?);
        let result = access::staged_remove(file, &moved, None, |input| {
            if NoteLock::file_key(input)? != NoteLock::file_key(expected)? {
                return Err(BAD.into());
            }
            self.read_backup_handle(path, file, input, |row| {
                if restoring && !already_present(&dir, &row)? {
                    return Err(BAD.into());
                }
                Ok(())
            })
        });
        let _ = fs::remove_dir(stage);
        result
    }

    fn read_backup(
        &self,
        path: &str,
        file: &Path,
        visit: impl FnMut(Record) -> Result<()>,
    ) -> Result<()> {
        if !file.symlink_metadata().map_err(err)?.is_file()
            || file.canonicalize().map_err(err)? != file
        {
            return Err(BAD.into());
        }
        self.read_backup_handle(path, file, &access::pinned_copy(file)?, visit)
    }

    fn read_backup_handle(
        &self,
        path: &str,
        file: &Path,
        mut handle: &fs::File,
        mut visit: impl FnMut(Record) -> Result<()>,
    ) -> Result<()> {
        let check = |row: &Record| -> Result<()> {
            if version_id(&row.name) != Some(&self.revision(path, row.raw.as_bytes())) {
                return Err(BAD.into());
            }
            Ok(())
        };
        if file.extension().is_some_and(|e| e == "md") {
            // Also support snapshots left by versions predating the journal.
            let mut raw = String::new();
            std::io::Read::read_to_string(&mut handle, &mut raw).map_err(err)?;
            let row = Record {
                name: file.file_name().and_then(|n| n.to_str()).ok_or(BAD)?.into(),
                modified: handle.metadata().map_err(err)?.modified().map_err(err)?,
                raw,
            };
            check(&row)?;
            return visit(row);
        }
        let mut input = BufReader::new(handle);
        let mut hash = blake3::Hasher::new();
        let mut line = Vec::new();
        let mut names = BTreeSet::new();
        loop {
            line.clear();
            if input.read_until(b'\n', &mut line).map_err(err)? == 0 {
                break;
            }
            hash.update(&line);
            let record: Record = serde_json::from_slice(&line).map_err(|_| BAD)?;
            check(&record)?;
            if !names.insert(record.name.clone()) {
                return Err(BAD.into());
            }
            visit(record)?;
        }
        if names.is_empty()
            || file.file_stem().and_then(|s| s.to_str()) != Some(hash.finalize().to_hex().as_str())
        {
            return Err(BAD.into());
        }
        Ok(())
    }

    pub fn recover_history_cleanup(&self, path: &str) -> Result<usize> {
        let dir = self.cleanup_dir(path)?;
        if !dir.try_exists().map_err(err)? {
            return Ok(0);
        }
        let _guard = Self::writer(&dir)?;
        let mut files = Vec::new();
        for stage in fs::read_dir(&dir).map_err(err)? {
            files.extend(sources(&stage.map_err(err)?.path())?);
        }
        let mut count = 0;
        // Preflight the entire set before publishing any missing file.
        for file in &files {
            self.read_backup(path, file, |row| already_present(&dir, &row).map(|_| ()))?;
        }
        for file in &files {
            self.read_backup(path, file, |row| {
                if already_present(&dir, &row)? {
                    return Ok(());
                }
                let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(err)?;
                write_bytes(&mut tmp, row.raw.as_bytes())?;
                tmp.as_file().set_modified(row.modified).map_err(err)?;
                sync_file(tmp.as_file())?;
                if fs::read(tmp.path()).map_err(err)? != row.raw.as_bytes() {
                    return Err(BAD.into());
                }
                tmp.persist_noclobber(dir.join(&row.name)).map_err(err)?;
                #[cfg(test)]
                trash::interrupt("expiry-restore");
                count += 1;
                Ok(())
            })?;
        }
        for file in files {
            let restored = |row: Record| -> Result<()> {
                if already_present(&dir, &row)? {
                    Ok(())
                } else {
                    Err(BAD.into())
                }
            };
            #[cfg(windows)]
            access::remove_verified(&file, |handle| {
                self.read_backup_handle(path, &file, handle, restored)
            })?;
            #[cfg(not(windows))]
            {
                let handle = access::pinned_copy(&file)?;
                self.read_backup_handle(path, &file, &handle, restored)?;
                self.retire_backup(path, &file, &handle, true)?;
            }
            if let Some(stage) = file.parent() {
                let _ = fs::remove_dir(stage);
            }
        }
        Ok(count)
    }
}

fn already_present(dir: &Path, row: &Record) -> Result<bool> {
    let target = dir.join(&row.name);
    match target.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Ok(m)
            if m.is_file()
                && access::matches_bytes(&access::pinned_copy(&target)?, row.raw.as_bytes())? =>
        {
            Ok(true)
        }
        _ => Err(OCCUPIED.into()),
    }
}
