//! Local Markdown, Canvas and Bases recovery is separate from the read-only MCP reader.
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

    /// Local CLI only. Never consume a trash entry or merge into a live folder.
    pub fn folder(
        &mut self,
        item: &Deleted,
        to: Option<&str>,
        confirm: Option<&str>,
    ) -> Result<(String, Option<String>)> {
        self.reader.check()?;
        if !item.path.ends_with('/') {
            return Err("Выберите папку в корзине".into());
        }
        let (tree, token) = self.reader.index.folder_copy_preview(item, to)?;
        self.reader.check()?;
        if let Some(expected) = confirm {
            let path = to.ok_or("Укажите новый путь папки")?;
            if token.as_deref() != Some(expected) {
                return Err("Запись или путь изменились. Повторите просмотр".into());
            }
            self.reader.index.copy_folder_record(item, Some(path))?;
            return Ok((tree, None));
        }
        Ok((tree, token))
    }

    fn refresh_documents(&mut self) -> Result<()> {
        let (boards, bases) = self.reader.refresh_local(
            || false,
            |v| {
                (
                    std::mem::take(&mut v.canvases),
                    std::mem::take(&mut v.bases),
                )
            },
        )?;
        self.reader.index.bases = bases;
        self.reader.index.restricted_inputs = true;
        self.reader.index.canvases = boards;
        Ok(())
    }

    pub fn paths(&mut self) -> Result<RecoveryCatalog> {
        self.refresh_documents()?;
        let catalog = self.reader.index.recovery_catalog(|| false)?;
        self.reader.check()?;
        Ok(catalog)
    }

    pub fn validate_path(&self, path: &str) -> Result<()> {
        self.reader.check()?;
        if path.len() > 4096 {
            return Err(UNAVAILABLE.into());
        }
        self.reader.index.validate_note_path(path)
    }

    pub fn validate_sync_text(&self, path: &str, raw: &str) -> Result<()> {
        self.validate_path(path)?;
        if raw.len() > LIMIT as usize {
            return Err("Версия больше 8 МиБ".into());
        }
        Vault::decode_note(path, raw, String::new())?;
        Ok(())
    }

    pub fn is_canvas_path(path: &str) -> bool {
        path.rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("canvas"))
    }

    pub fn is_structured_path(path: &str) -> bool {
        Self::is_canvas_path(path)
            || path
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("base"))
    }

    /// Resolve file= against both live files and archived paths. A deleted
    /// document sharing a basename with a live one requires an exact path.
    pub fn archive_file(&mut self, file: &str) -> Result<(String, usize)> {
        if !safe_name(file) {
            return Err(UNAVAILABLE.into());
        }
        self.validate_archive_path(file)?;
        let catalog = self.paths()?;
        let key = crate::file_paths::key(file);
        let v = &self.reader.index;
        let mut selected: Option<&str> = None;
        for path in catalog
            .paths()
            .iter()
            .chain(&v.paths)
            .chain(&v.canvases)
            .chain(&v.bases)
        {
            let name = if file.contains('/') {
                path.as_str()
            } else {
                path.rsplit('/').next().unwrap_or_default()
            };
            if crate::file_paths::key(name) != key || !safe_name(path) {
                continue;
            }
            if selected.is_some_and(|p| p != path.as_str()) {
                return Err("Несколько документов с таким именем. Укажите точный path".into());
            }
            selected = Some(path.as_str());
        }
        let path = selected.ok_or("Документ не найден. Укажите точный path")?;
        self.validate_archive_path(path)?;
        Ok((path.to_owned(), catalog.skipped()))
    }

    pub fn validate_archive_path(&self, path: &str) -> Result<()> {
        if !Self::is_structured_path(path) {
            return self.validate_path(path);
        }
        self.reader.check()?;
        if !safe_name(path) {
            return Err(UNAVAILABLE.into());
        }
        self.reader.index.validate_entry_path(path)
    }

    pub fn versions(&self, path: &str) -> Result<RecoveryListing<RecoveryVersion>> {
        self.validate_archive_path(path)?;
        let v = &self.reader.index;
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
        if Self::is_structured_path(item.path()) {
            v.archived_document_fields(item.path(), &raw)?;
        } else {
            Vault::decode_note(item.path(), &raw, String::new())?;
        }
        self.reader.check()?;
        Ok(raw)
    }

    pub fn current(&mut self, path: &str) -> Result<String> {
        if Self::is_structured_path(path) {
            self.validate_archive_path(path)?;
            self.refresh_documents()?;
            let v = &self.reader.index;
            let raw = if Self::is_canvas_path(path) {
                String::from_utf8(v.board_bytes(path)?).map_err(err)?
            } else {
                v.read_definition(path)?
            };
            v.archived_document_fields(path, &raw)?;
            self.reader.check()?;
            return Ok(raw);
        }
        self.reader.select(path)?;
        let file = self.reader.index.checked(path)?;
        let (bytes, _pin) = access::read_pinned(&file, LIMIT)?;
        let raw = String::from_utf8(bytes).map_err(err)?;
        Vault::decode_note(path, &raw, String::new())?;
        self.reader.check()?;
        Ok(raw)
    }

    pub fn copy_token(&self, item: &RecoveryVersion, to: &str, raw: &str) -> Result<String> {
        self.validate_path(item.path())?;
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

    fn structured_plan(
        &self,
        item: &RecoveryVersion,
        to: &str,
        raw: &str,
    ) -> Result<(RecoveryPreview, String)> {
        self.reader.check()?;
        let v = &self.reader.index;
        if !v.workspace()?.recovery_enabled {
            return Err("История версий отключена".into());
        }
        let preview = v.preview_recovery(item)?;
        let fields = preview
            .structured_fields()
            .ok_or("Выберите снимок Canvas или Bases")?;
        if preview.text != raw || !safe_name(to) {
            return Err("Проверьте версию и имя копии документа".into());
        }
        v.validate_preview_copy(&preview, to)?;
        v.available_document_path(to.to_owned())?;
        let mut hash = v.revision_hasher(item.path());
        if preview.is_base_snapshot() {
            hash.update(b"ckobs-base-history-copy-v1\0");
        } else {
            hash.update(b"ckobs-canvas-history-copy-v1\0");
        }
        for value in [
            item.kind(),
            &item.timestamp().unwrap_or_default(),
            to,
            raw,
            fields,
        ] {
            hash.update(&(value.len() as u64).to_le_bytes());
            hash.update(value.as_bytes());
        }
        self.reader.check()?;
        Ok((preview, hash.finalize().to_hex().to_string()))
    }

    pub fn preview_canvas_copy(
        &self,
        item: &RecoveryVersion,
        to: &str,
        raw: &str,
    ) -> Result<(String, String)> {
        if !Self::is_canvas_path(item.path()) {
            return Err("Выберите снимок холста".into());
        }
        self.preview_structured_copy(item, to, raw)
    }

    pub fn restore_canvas(
        &mut self,
        item: &RecoveryVersion,
        to: &str,
        token: &str,
        raw: &str,
        reviewed: bool,
    ) -> Result<()> {
        if !Self::is_canvas_path(item.path()) {
            return Err("Выберите снимок холста".into());
        }
        self.restore_structured(item, to, token, raw, reviewed)
    }

    pub fn preview_structured_copy(
        &self,
        item: &RecoveryVersion,
        to: &str,
        raw: &str,
    ) -> Result<(String, String)> {
        let (preview, token) = self.structured_plan(item, to, raw)?;
        Ok((
            preview
                .structured_fields()
                .ok_or("Выберите снимок Canvas или Bases")?
                .to_owned(),
            token,
        ))
    }

    pub fn restore_structured(
        &mut self,
        item: &RecoveryVersion,
        to: &str,
        token: &str,
        raw: &str,
        reviewed: bool,
    ) -> Result<()> {
        let (preview, expected) = self.structured_plan(item, to, raw)?;
        if token != expected {
            return Err("Версия или путь изменились. Повторите предпросмотр".into());
        }
        let owner = self.reader.for_plan()?;
        self.reader
            .index
            .recover_structured_copy_guarded(&preview, Some(to), reviewed, |v| {
                owner.check()?;
                if !v.workspace()?.recovery_enabled {
                    return Err("История версий отключена".into());
                }
                owner.check()
            })?;
        Ok(())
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
    fn deleted_base_history_preserves_yaml_and_requires_a_reviewed_copy() {
        let folder = tempfile::Builder::new()
            .prefix("CKReader-")
            .tempdir()
            .unwrap();
        let root = folder.path();
        let path = "Мой план.base";
        let raw = "\u{feff}future: 007\r\nviews:\r\n  - type: table\r\n    name: First\r\n    order: [file.name]\r\n  - type: table\r\n    name: Other\r\n    custom: true\r\n";
        fs::write(root.join(path), raw).unwrap();
        let v = Vault::open(root).unwrap();
        let doc = v.base(path, 0, || false).unwrap();
        let plan = v.plan_base_rename(path, &doc, "Second").unwrap();
        v.apply_base_rename(&plan, true).unwrap();
        let reader = VaultReader::open(root).unwrap();
        let mut history = NoteHistory::open(root, &reader).unwrap();
        let item = history.versions(path).unwrap().entries.remove(0);
        let preview = v.preview_recovery(&item).unwrap();
        assert!(preview.is_base_snapshot());
        assert!(preview.canvas_fields().is_none());
        assert!(v.recovery_disk_changes(&preview).is_ok());
        assert!(history.current(path).unwrap().contains("Second"));
        fs::remove_file(root.join(path)).unwrap();
        let catalog = history.paths().unwrap();
        assert!(catalog.paths().iter().any(|p| p == path));
        assert!(catalog.matches_path(path, "МОИ\u{306}"));
        assert_eq!(
            history.archive_file("МОИ\u{306} план.base").unwrap().0,
            path
        );
        fs::create_dir(root.join("Other")).unwrap();
        fs::write(root.join("Other").join(path), raw).unwrap();
        assert!(history.archive_file(path).is_err());
        assert_eq!(
            history.archive_file("Other/Мой план.base").unwrap().0,
            "Other/Мой план.base"
        );
        assert_eq!(history.read(&item).unwrap(), raw);
        assert!(
            history
                .preview_structured_copy(&item, "bad.canvas", raw)
                .is_err()
        );
        assert!(
            history
                .preview_structured_copy(&item, "CON.base", raw)
                .is_err()
        );
        let to = "Копия.base";
        let (fields, token) = history.preview_structured_copy(&item, to, raw).unwrap();
        assert!(fields.contains("future") && fields.contains("custom"));
        assert!(
            history
                .restore_structured(&item, to, &token, raw, false)
                .is_err()
        );
        assert!(
            history
                .restore_structured(&item, "Other.base", &token, raw, true)
                .is_err()
        );
        history
            .restore_structured(&item, to, &token, raw, true)
            .unwrap();
        assert_eq!(fs::read(root.join(to)).unwrap(), raw.as_bytes());
        assert!(
            history
                .restore_structured(&item, to, &token, raw, true)
                .is_err()
        );
        assert!(!root.join(path).exists());
        assert!(Vault::open(root).unwrap().is_base(to));
    }

    #[test]
    fn canvas_history_requires_review_and_binds_the_copy_destination() {
        let folder = tempfile::Builder::new()
            .prefix("ckobs-cli-canvas-")
            .tempdir()
            .unwrap();
        let root = folder.path();
        let path = "Схема.canvas";
        let original = "\u{feff}{\"future\":1.00,\"nodes\":[{\"id\":\"a\",\"x\":0,\"y\":0,\"width\":80,\"height\":90,\"type\":\"text\",\"text\":\"Порт\",\"extra\":true}]}\r\n";
        fs::write(root.join(path), original).unwrap();
        let v = Vault::open(root).unwrap();
        let board = v.board(path).unwrap();
        let plan = v
            .plan_card_text(&board.card_draft(path, "a").unwrap(), "Маяк")
            .unwrap();
        v.apply_card(&plan, true).unwrap();
        let reader = VaultReader::open(root).unwrap();
        let mut history = NoteHistory::open(root, &reader).unwrap();
        assert!(history.paths().unwrap().paths().iter().any(|p| p == path));
        assert_eq!(
            history.current(path).unwrap(),
            original.replace("Порт", "Маяк")
        );
        assert!(history.validate_sync_text(path, original).is_err());
        assert!(history.versions(".obsidian/private.canvas").is_err());
        let item = history.versions(path).unwrap().entries.remove(0);
        let raw = history.read(&item).unwrap();
        assert_eq!(raw, original);
        let to = "Копия.canvas";
        assert!(history.copy_token(&item, "bad.md", &raw).is_err());
        assert!(
            history
                .preview_structured_copy(&item, "bad.md", &raw)
                .is_err()
        );
        assert!(history.preview_structured_copy(&item, path, &raw).is_err());
        let (fields, token) = history.preview_structured_copy(&item, to, &raw).unwrap();
        assert!(fields.contains("future") && fields.contains("extra"));
        assert!(
            history
                .restore_structured(&item, to, &token, &raw, false)
                .is_err()
        );
        assert!(
            history
                .restore_structured(&item, to, &token, "{}", true)
                .is_err()
        );
        assert!(
            history
                .restore_structured(&item, "Other.canvas", &token, &raw, true)
                .is_err()
        );
        assert!(!root.join(to).exists());
        fs::remove_file(root.join(path)).unwrap();
        let mut fresh = NoteHistory::open(root, &reader).unwrap();
        let item = fresh.versions(path).unwrap().entries.remove(0);
        fresh
            .restore_structured(&item, to, &token, &raw, true)
            .unwrap();
        assert!(
            fresh
                .restore_structured(&item, to, &token, &raw, true)
                .is_err()
        );
        assert_eq!(fs::read(root.join(to)).unwrap(), original.as_bytes());
        assert!(!root.join(path).exists());
        assert_eq!(fresh.read(&item).unwrap(), original);
    }

    #[test]
    fn explicit_note_filename_includes_deleted_archive_names() {
        let folder = tempfile::Builder::new()
            .prefix("CKReader-")
            .tempdir()
            .unwrap();
        let root = folder.path();
        fs::create_dir(root.join("Old")).unwrap();
        let path = "Old/Note.md";
        fs::write(root.join(path), "before").unwrap();
        let vault = Vault::open(root).unwrap();
        vault
            .save(path, &vault.read(path).unwrap().rev, "after")
            .unwrap();
        fs::remove_file(root.join(path)).unwrap();
        let reader = VaultReader::open(root).unwrap();
        let mut history = NoteHistory::open(root, &reader).unwrap();
        assert_eq!(history.archive_file("note.md").unwrap().0, path);
        fs::write(root.join("Note.md"), "different").unwrap();
        assert!(history.archive_file("Note.md").is_err());
        assert_eq!(history.archive_file(path).unwrap().0, path);
        assert!(history.archive_file(".obsidian/Note.md").is_err());
    }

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
