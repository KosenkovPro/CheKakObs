use super::*;

pub(super) fn base(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("base"))
}
fn limit(name: &str) -> u64 {
    if base(name) { 1 << 20 } else { 8 << 20 }
}
fn extension(name: &str) -> &'static str {
    if base(name) { "base" } else { "canvas" }
}
pub(super) fn path(name: &str) -> bool {
    base(name)
        || name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("canvas"))
}

fn revision<'a>(file: &'a Path, name: &str) -> Option<&'a str> {
    let (rev, nonce) = file
        .file_name()?
        .to_str()?
        .strip_suffix(extension(name))?
        .strip_suffix('.')?
        .split_once('-')?;
    (rev.len() == 64
        && rev.bytes().all(|b| b.is_ascii_hexdigit())
        && nonce.len() == 6
        && nonce.bytes().all(|b| b.is_ascii_alphanumeric()))
    .then_some(rev)
}

impl Vault {
    pub(crate) fn archived_document_fields(&self, name: &str, raw: &str) -> Result<String> {
        if base(name) {
            self.archived_base_fields(raw)
        } else {
            self.archived_canvas_fields(name, raw)
        }
    }

    pub(super) fn structured_recovery_dir(&self, name: &str) -> Result<PathBuf> {
        self.validate_entry_path(name)?;
        if !path(name) {
            return Err("Нужен путь .canvas или .base".into());
        }
        self.recovery_dir(
            if base(name) {
                "base-history"
            } else {
                "canvas-history"
            },
            &self.root.join(name),
        )
    }
    pub(super) fn structured_listing(
        &self,
        name: &str,
        cancelled: impl Fn() -> bool,
    ) -> Result<RecoveryListing<RecoveryVersion>> {
        let dir = self.structured_recovery_dir(name)?;
        let mut list = RecoveryListing {
            entries: Vec::new(),
            skipped: 0,
        };
        if !dir.try_exists().map_err(err)? {
            return Ok(list);
        }
        for entry in fs::read_dir(dir).map_err(err)? {
            if cancelled() {
                return Err("Поиск отменён".into());
            }
            let entry = entry.map_err(err)?;
            let source = entry.path();
            if source.extension().is_none_or(|ext| ext != extension(name)) {
                continue;
            }
            if revision(&source, name).is_none() || !entry.file_type().is_ok_and(|t| t.is_file()) {
                list.skipped += 1;
                continue;
            }
            let meta = entry.metadata().map_err(err)?;
            if meta.len() > limit(name) {
                list.skipped += 1;
                continue;
            }
            list.entries
                .push(RecoveryVersion(Source::Structured(Snapshot {
                    source,
                    path: name.to_owned(),
                    rev: None,
                    draft: false,
                    bytes: meta.len(),
                    modified: meta.modified().map_err(err)?,
                })));
        }
        list.entries
            .sort_by_key(|r| std::cmp::Reverse(r.modified()));
        Ok(list)
    }

    pub(super) fn archived_structured_raw(&self, s: &Snapshot) -> Result<(String, fs::File)> {
        let dir = self.structured_recovery_dir(&s.path)?;
        let changed = "Снимок документа изменился или недоступен";
        if s.source.parent() != Some(&dir) || s.bytes > limit(&s.path) {
            return Err(changed.into());
        }
        let rev = revision(&s.source, &s.path).ok_or(changed)?;
        let (bytes, file) = access::read_pinned(&s.source, limit(&s.path))?;
        let meta = file.metadata().map_err(err)?;
        if meta.len() != s.bytes || meta.modified().map_err(err)? != s.modified {
            return Err(changed.into());
        }
        let raw = String::from_utf8(bytes).map_err(err)?;
        if raw.len() as u64 != s.bytes || self.revision(&s.path, raw.as_bytes()) != rev {
            return Err(changed.into());
        }
        Ok((raw, file))
    }

    pub(super) fn archived_structured_preview(
        &self,
        item: &RecoveryVersion,
        s: &Snapshot,
    ) -> Result<RecoveryPreview> {
        let (text, _pin) = self.archived_structured_raw(s)?;
        let fields = self.archived_document_fields(&s.path, &text)?;
        let dest = if self.entry_destination(&s.path).is_ok() {
            &s.path
        } else {
            s.path.rsplit('/').next().ok_or("Нет имени")?
        };
        self.entry_destination(dest)?;
        Ok(RecoveryPreview {
            revision: self.revision(&s.path, text.as_bytes()),
            source: item.clone(),
            dest: dest.to_owned(),
            structured_fields: Some(fields),
            original_available: false,
            comparison: None,
            text,
        })
    }

    pub(super) fn validate_structured_copy(&self, original: &str, name: &str) -> Result<()> {
        self.validate_entry_path(name)?;
        if name.len() > 4096 || !name.split('/').all(crate::new_vault::windows_name) {
            return Err("Выберите имя копии, допустимое на всех системах".into());
        }
        if !path(name)
            || base(name) != base(original)
            || self.document_kind_at(name).is_some()
            || self.folders.contains(&format!("{name}/"))
            || self.is_other_file(name)
        {
            return Err("Нужно свободное имя с исходным расширением".into());
        }
        Ok(())
    }

    pub fn recover_canvas_copy(
        &mut self,
        preview: &RecoveryPreview,
        exact: Option<&str>,
        reviewed: bool,
    ) -> Result<String> {
        if preview.is_base_snapshot() {
            return Err("Выберите снимок холста".into());
        }
        self.recover_structured_copy(preview, exact, reviewed)
    }

    pub fn recover_structured_copy(
        &mut self,
        preview: &RecoveryPreview,
        exact: Option<&str>,
        reviewed: bool,
    ) -> Result<String> {
        self.recover_structured_copy_guarded(preview, exact, reviewed, |_| Ok(()))
    }

    pub(crate) fn recover_structured_copy_guarded(
        &mut self,
        preview: &RecoveryPreview,
        exact: Option<&str>,
        reviewed: bool,
        guard: impl FnOnce(&Vault) -> Result<()>,
    ) -> Result<String> {
        let Source::Structured(s) = &preview.source.0 else {
            return Err("Выберите снимок Canvas или Bases".into());
        };
        let (raw, _pin) = self.verified_recovery_text(preview)?;
        let fields = self.archived_document_fields(&s.path, &raw)?;
        if !reviewed || preview.text != raw || preview.structured_fields.as_ref() != Some(&fields) {
            return Err("Подтвердите проверку полей снимка документа".into());
        }
        let name = if let Some(name) = exact {
            self.validate_structured_copy(&s.path, name)?;
            self.available_document_path(name.to_owned())?
        } else {
            let (stem, ext) = preview.dest.rsplit_once('.').ok_or("Нет расширения")?;
            let mut selected = None;
            for n in 1..=10000 {
                let name =
                    crate::recovery::numbered_copy(stem, &format!(" (recovered {n}).{ext}"))?;
                if self.validate_structured_copy(&s.path, &name).is_ok() {
                    let file = self.entry_destination(&name)?;
                    match fs::symlink_metadata(file) {
                        Ok(_) => continue,
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                            selected = Some(name);
                            break;
                        }
                        Err(e) => return Err(err(e)),
                    }
                }
            }
            selected.ok_or("Выберите имя копии документа")?
        };
        let check_parent = |v: &Vault| -> Result<()> {
            let mut parent = v.root.clone();
            let mut parts = name.split('/');
            parts.next_back();
            for component in parts {
                parent.push(component);
                if !access::plain_directory(&parent)? {
                    return Err("Папка копии перемещена или недоступна".into());
                }
            }
            Ok(())
        };
        check_parent(self)?;
        self.insert_file(&name, &raw, None, |v, _| {
            check_parent(v)?;
            v.verified_recovery_text(preview)?;
            guard(v)
        })?;
        if base(&name) {
            self.bases.insert(name.clone());
            self.assets.insert(name.clone());
        } else {
            self.canvases.insert(name.clone());
        }
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deleted_canvas_requires_review_and_preserves_archived_bytes() {
        let root = tempfile::tempdir().unwrap();
        let name = "Карта.canvas";
        let live = root.path().join(name);
        let raw = "\u{feff}{\"future\":1.00,\"nodes\":[{\"id\":\"a\",\"x\":0,\"y\":0,\"width\":80,\"height\":90,\"type\":\"text\",\"text\":\"Порт\",\"extra\":true}]}\r\n";
        fs::write(&live, raw).unwrap();
        let mut v = Vault::open(root.path()).unwrap();
        let board = v.board(name).unwrap();
        let plan = v
            .plan_card_text(&board.card_draft(name, "a").unwrap(), "Маяк")
            .unwrap();
        v.apply_card(&plan, true).unwrap();
        let rows = v.recovery_versions(name, || false).unwrap();
        let before = v.preview_recovery(&rows[0]).unwrap();
        let (changes, _) = v.recovery_disk_changes(&before).unwrap();
        assert!(changes.text.contains("Порт") && changes.text.contains("Маяк"));
        assert!(v.recover_canvas_copy(&before, Some(name), true).is_err());
        assert_eq!(
            fs::read_to_string(&live).unwrap(),
            raw.replace("Порт", "Маяк")
        );
        fs::remove_file(&live).unwrap();
        let mut v = Vault::open(root.path()).unwrap();
        assert!(
            v.recovery_paths(|| false)
                .unwrap()
                .iter()
                .any(|p| p == name)
        );
        let rows = v.recovery_versions(name, || false).unwrap();
        assert_eq!(rows.len(), 1);
        let preview = v.preview_recovery(&rows[0]).unwrap();
        assert_eq!(preview.text, raw);
        assert!(!v.can_compare_recovery_disk(&preview));
        assert!(v.recovery_disk_changes(&preview).is_err());
        let fields = preview.canvas_fields().unwrap();
        assert!(fields.contains("future") && fields.contains("extra"));
        assert!(v.recover_canvas_copy(&preview, None, false).is_err());
        assert!(v.recover_preview_copy_as(&preview, "bad.md").is_err());
        assert!(
            v.recover_canvas_copy(&preview, Some("../bad.canvas"), true)
                .is_err()
        );
        let copy = v.recover_canvas_copy(&preview, None, true).unwrap();
        assert!(v.is_board(&copy));
        assert_eq!(fs::read(root.path().join(&copy)).unwrap(), raw.as_bytes());
        assert!(!live.exists());
        let Source::Structured(s) = &rows[0].0 else {
            panic!()
        };
        fs::write(&s.source, raw.replace("1.00", "2.00")).unwrap();
        assert!(
            v.recover_canvas_copy(&preview, Some("stale.canvas"), true)
                .is_err()
        );
        assert!(!root.path().join("stale.canvas").exists());
    }
}
