//! Local Markdown recovery is separate from the read-only MCP reader.
//! A restore can only create a new file, never consume an archive or draft.
use super::*;

pub struct NoteHistory {
    reader: VaultReader,
}

impl NoteHistory {
    pub fn open(root: &Path, reader: &VaultReader) -> Result<Self> {
        let BodyEditor(mut owner) = BodyEditor::open(root, reader)?;
        owner.index.root = owner.root.clone();
        Ok(Self { reader: owner })
    }

    pub fn trash(&self) -> Result<RecoveryListing<Deleted>> {
        self.reader.check()?;
        let rows = self.reader.index.trash_listing(|| false)?;
        self.reader.check()?;
        Ok(rows)
    }

    pub fn paths(&mut self) -> Result<RecoveryCatalog> {
        self.reader.refresh(|| false)?;
        let catalog = self.reader.index.recovery_catalog(|| false)?;
        self.reader.check()?;
        Ok(catalog)
    }

    pub fn versions(&self, path: &str) -> Result<RecoveryListing<RecoveryVersion>> {
        self.reader.check()?;
        if path.len() > 4096 {
            return Err(UNAVAILABLE.into());
        }
        let v = &self.reader.index;
        v.validate_note_path(path)?;
        let mut list = v.recovery_listing(path, None, || false)?;
        if !v.workspace()?.recovery_enabled {
            list.entries.retain(|entry| entry.kind() != "snapshot");
        }
        self.reader.check()?;
        Ok(list)
    }

    pub fn read(&self, item: &RecoveryVersion) -> Result<String> {
        self.reader.check()?;
        let v = &self.reader.index;
        if item.kind() == "snapshot" && !v.workspace()?.recovery_enabled {
            return Err("История версий отключена".into());
        }
        let (raw, _pin) = v.recovery_raw(item)?;
        if raw.len() > LIMIT as usize {
            return Err("Версия больше 8 МиБ".into());
        }
        Vault::decode_note(item.path(), &raw, String::new())?;
        self.reader.check()?;
        Ok(raw)
    }

    pub fn current(&mut self, path: &str) -> Result<String> {
        self.reader.select(path)?;
        let file = self.reader.index.checked(path)?;
        let (bytes, _pin) = access::read_pinned(&file, LIMIT)?;
        let raw = String::from_utf8(bytes).map_err(err)?;
        Vault::decode_note(path, &raw, String::new())?;
        self.reader.check()?;
        Ok(raw)
    }

    pub fn copy_token(&self, item: &RecoveryVersion, to: &str, raw: &str) -> Result<String> {
        self.reader.check()?;
        let v = &self.reader.index;
        v.require_recovery_name(to)?;
        let mut hash = v.revision_hasher(item.path());
        hash.update(b"ckobs-history-copy-v1\0");
        for value in [item.kind(), &item.timestamp().unwrap_or_default(), to, raw] {
            hash.update(&(value.len() as u64).to_le_bytes());
            hash.update(value.as_bytes());
        }
        Ok(hash.finalize().to_hex().to_string())
    }

    pub fn restore(
        &mut self,
        item: &RecoveryVersion,
        to: &str,
        token: &str,
        raw: &str,
    ) -> Result<()> {
        if raw.len() > LIMIT as usize || token != self.copy_token(item, to, raw)? {
            return Err("Версия или путь изменились. Повторите предпросмотр".into());
        }
        Vault::decode_note(item.path(), raw, String::new())?;
        let owner = self.reader.for_plan()?;
        self.reader.index.create_recovery_checked(to, raw, |v| {
            owner.check()?;
            if item.kind() == "snapshot" && !v.workspace()?.recovery_enabled {
                return Err("История версий отключена".into());
            }
            let (now, pin) = v.recovery_raw(item)?;
            if now != raw {
                return Err("Версия изменилась во время восстановления".into());
            }
            owner.check()?;
            Ok(pin)
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_copy_preserves_source_and_never_replaces_a_live_note() {
        let folder = tempfile::Builder::new()
            .prefix("ckobs-history-")
            .tempdir()
            .unwrap();
        let original = "\u{feff}---\r\nkey: '07'\r\n---\r\nТекст\r\n";
        let path = "Заметка.md";
        fs::write(folder.path().join(path), original).unwrap();
        let mut v = Vault::open(folder.path()).unwrap();
        let saved = v
            .save(path, &v.read(path).unwrap().rev, "current\n")
            .unwrap();
        let reader = VaultReader::open(folder.path()).unwrap();
        let mut history = NoteHistory::open(folder.path(), &reader).unwrap();
        let item = history.versions(path).unwrap().entries.remove(0);
        let raw = history.read(&item).unwrap();
        assert_eq!(raw, original);
        let to = "Копия.md";
        let token = history.copy_token(&item, to, &raw).unwrap();
        let legacy = v.recovery_dir("history", &v.root.join("Draft.md")).unwrap();
        fs::create_dir_all(&legacy).unwrap();
        fs::write(legacy.join("draft-1.md"), "retained").unwrap();
        assert!(history.copy_token(&item, "Draft.md", &raw).is_err());
        assert!(history.copy_token(&item, path, &raw).is_err());
        assert!(history.copy_token(&item, "NUL.md", &raw).is_err());
        assert!(history.restore(&item, "Other.md", &token, &raw).is_err());
        assert!(history.restore(&item, to, &token, "changed").is_err());
        history.restore(&item, to, &token, &raw).unwrap();
        assert!(history.restore(&item, to, &token, &raw).is_err());
        assert_eq!(
            fs::read(folder.path().join(to)).unwrap(),
            original.as_bytes()
        );
        assert_eq!(v.read(path).unwrap().rev, saved);
        v.trash(path, &saved).unwrap();
        let deleted = history
            .versions(path)
            .unwrap()
            .entries
            .into_iter()
            .find(|entry| entry.kind() == "trash")
            .unwrap();
        let data = history.read(&deleted).unwrap();
        let token = history.copy_token(&deleted, path, &data).unwrap();
        history.restore(&deleted, path, &token, &data).unwrap();
        assert_eq!(history.read(&deleted).unwrap(), data);
        assert_eq!(history.current(path).unwrap(), data);
    }
}
