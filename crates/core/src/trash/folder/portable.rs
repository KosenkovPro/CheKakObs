//! A folder travels with its inventory. No absolute host path is stored.
use super::*;

const FILE: &str = ".chekakobs-folder.json";
const MAX_RECORD: u64 = 32 * 1024 * 1024;

fn slot_name(value: &str) -> bool {
    value
        .strip_prefix(PREFIX)
        .is_some_and(|id| id.len() == 16 && id.bytes().all(|c| c.is_ascii_alphanumeric()))
}

fn revision(path: &str, raw: &str) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"CheKakObs folder v1\0");
    h.update(path.as_bytes());
    h.update(&[0]);
    h.update(raw.as_bytes());
    h.finalize().to_string()
}

impl Manifest {
    pub(super) fn publish(&self, slot: &Path, path: &str) -> Result<fs::File> {
        let raw = serde_json::to_string(self).map_err(err)?;
        let payload = serde_json::to_vec(&Record {
            path: path.into(),
            rev: revision(path, &raw),
            raw,
        })
        .map_err(err)?;
        if payload.len() as u64 > MAX_RECORD {
            return Err("Описание папки превышает 32 МиБ".into());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(slot).map_err(err)?;
        write_bytes(&mut tmp, &payload)?;
        sync_file(tmp.as_file())?;
        let source = slot.join(FILE);
        tmp.persist_noclobber(&source).map_err(err)?;
        let copy = access::pinned_copy(&source)?;
        if !access::matches_bytes(&copy, &payload)? {
            return Err("Не удалось сохранить описание папки".into());
        }
        Ok(copy)
    }
}

impl Vault {
    pub(in crate::trash) fn folder_records(
        &self,
        sources: &mut Vec<PathBuf>,
        skipped: &mut usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let bin = self.root.join(".trash");
        if !matches!(access::plain_directory(&bin), Ok(true)) {
            return Ok(());
        }
        let Ok(entries) = fs::read_dir(&bin) else {
            *skipped += 1;
            return Ok(());
        };
        for entry in entries {
            if cancelled() {
                return Err("Поиск отменён".into());
            }
            let Ok(entry) = entry else {
                *skipped += 1;
                continue;
            };
            if !entry.file_name().to_str().is_some_and(slot_name) {
                continue;
            }
            let dir = entry.path();
            if !matches!(access::plain_directory(&dir), Ok(true)) {
                *skipped += 1;
                continue;
            }
            let path = dir.join(FILE);
            match path.symlink_metadata() {
                Ok(meta) if meta.is_file() => sources.push(path),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                _ => *skipped += 1,
            }
        }
        Ok(())
    }

    pub(in crate::trash) fn portable_folder_record(
        &self,
        source: &Path,
    ) -> Result<(Record, fs::File)> {
        let bad = "Повреждено описание папки в корзине";
        let slot = source.parent().ok_or(bad)?;
        let bin = self.root.join(".trash");
        let name = slot
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| slot_name(s))
            .ok_or(bad)?;
        if slot.parent() != Some(bin.as_path())
            || source != slot.join(FILE)
            || !access::plain_directory(&bin)?
            || !access::plain_directory(slot)?
            || !source.symlink_metadata().map_err(err)?.is_file()
            || source.canonicalize().map_err(err)? != source
        {
            return Err(bad.into());
        }
        let (bytes, file) = access::read_pinned(source, MAX_RECORD)?;
        let r: Record = serde_json::from_slice(&bytes).map_err(err)?;
        if !r.path.ends_with('/')
            || r.rev != revision(&r.path, &r.raw)
            || serde_json::to_vec(&r).map_err(err)? != bytes
        {
            return Err(bad.into());
        }
        let m: Manifest = serde_json::from_str(&r.raw).map_err(err)?;
        if m.slot != name || m.origin.is_none() || !m.files.get("").is_some_and(String::is_empty) {
            return Err(bad.into());
        }
        m.payload(self, &r.path)?;
        Ok((r, file))
    }
}
