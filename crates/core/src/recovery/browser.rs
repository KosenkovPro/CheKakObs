//! Vault-local discovery and non-destructive recovery, including old paths.
use super::*;
use crate::pair::media;

#[derive(Clone)]
enum Source {
    History(Snapshot),
    Trash(Deleted),
    Media(media::Saved),
}
#[derive(Clone)]
pub struct RecoveryVersion(Source);
impl From<Deleted> for RecoveryVersion {
    fn from(item: Deleted) -> Self {
        Self(Source::Trash(item))
    }
}
impl From<Snapshot> for RecoveryVersion {
    fn from(item: Snapshot) -> Self {
        Self(Source::History(item))
    }
}
impl RecoveryVersion {
    pub fn path(&self) -> &str {
        match &self.0 {
            Source::History(s) => &s.path,
            Source::Trash(t) => &t.path,
            Source::Media(m) => &m.path,
        }
    }
    fn modified(&self) -> SystemTime {
        match &self.0 {
            Source::History(s) => s.modified,
            Source::Trash(t) => t.modified,
            Source::Media(m) => m.modified,
        }
    }
    pub fn interrupted(&self) -> bool {
        matches!(&self.0, Source::History(s) if s.interrupted())
    }
    pub fn kind(&self) -> &'static str {
        match &self.0 {
            Source::History(s) if s.draft => "draft",
            Source::History(_) => "snapshot",
            Source::Trash(_) => "trash",
            Source::Media(_) => "attachment",
        }
    }
    pub fn timestamp(&self) -> Option<String> {
        jiff::Timestamp::try_from(self.modified())
            .ok()
            .map(|t| t.to_string())
    }
    pub fn label(&self) -> String {
        self.label_in(crate::UiLanguage::Ru)
    }
    pub fn label_in(&self, lang: crate::UiLanguage) -> String {
        let kind = match self.kind() {
            "draft" if self.interrupted() => lang.text("Прерванная запись", "Interrupted draft"),
            "draft" => lang.text("Черновик", "Draft"),
            "snapshot" => lang.text("Снимок", "Snapshot"),
            "trash" => lang.text("Корзина", "Trash"),
            _ => lang.text("Вложение", "Attachment"),
        };
        let date = jiff::Timestamp::try_from(self.modified())
            .map(|t| {
                t.to_zoned(jiff::tz::TimeZone::system())
                    .strftime("%d.%m.%Y %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|_| lang.text("Дата неизвестна", "Unknown date").into());
        format!("{date} · {kind}")
    }
}
#[derive(Clone)]
pub struct RecoveryPreview {
    source: RecoveryVersion,
    revision: String,
    dest: String,
    original_available: bool,
    pub comparison: Option<DraftComparison>,
    pub text: String,
}
impl RecoveryPreview {
    pub fn attachment(&self) -> bool {
        matches!(self.source.0, Source::Media(_))
    }
    pub fn can_restore_attachment(&self) -> bool {
        self.attachment() && self.original_available
    }
    pub fn trash_copy_required(&self) -> bool {
        matches!(self.source.0, Source::Trash(_))
            && self.original_folder()
            && !self.original_available
    }
    pub fn original_folder(&self) -> bool {
        self.dest == self.source.path()
    }
    pub fn folder(&self) -> &str {
        self.folder_path().unwrap_or("Корень хранилища")
    }
    pub fn folder_path(&self) -> Option<&str> {
        self.dest.rsplit_once('/').map(|(folder, _)| folder)
    }
}
/// A vault-scoped snapshot of recovery metadata. No file contents are cached.
/// Preview and restore always re-read the selected source.
pub struct RecoveryCatalog {
    root: PathBuf,
    paths: Vec<String>,
    renamed: std::collections::BTreeMap<String, String>,
    drafts: std::collections::BTreeMap<String, Vec<Snapshot>>,
    trash: std::collections::BTreeMap<String, Vec<Deleted>>,
    skipped: usize,
}

impl RecoveryCatalog {
    pub fn paths(&self) -> &[String] {
        &self.paths
    }
    pub fn renamed_to(&self, path: &str) -> Option<&str> {
        self.renamed.get(path).map(String::as_str)
    }
    pub fn matches_path(&self, path: &str, query: &str) -> bool {
        query.is_empty()
            || path.to_lowercase().contains(query)
            || self
                .renamed_to(path)
                .is_some_and(|p| p.to_lowercase().contains(query))
    }
    pub fn skipped(&self) -> usize {
        self.skipped
    }
}

impl Vault {
    // One immutable hint per path, outside the vault. Never use a hint as
    // a filesystem address. Recompute the archive key from a valid note name.
    pub(crate) fn index_history_path(&self, path: &str) -> Result<()> {
        self.validate_recovery_path(path)?;
        if path.len() > 32768 {
            return Err("Слишком длинный путь".into());
        }
        let dir = self.recovery_dir("history-paths", &self.root)?;
        let name = format!("{}.path", hash(path.as_bytes()));
        if dir.join(&name).try_exists().map_err(err)? {
            return Ok(());
        }
        fs::create_dir_all(&dir).map_err(err)?;
        let dir = self.recovery_dir("history-paths", &self.root)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(err)?;
        write_data(tmp.as_file_mut(), path.as_bytes()).map_err(err)?;
        tmp.as_file().sync_all().map_err(err)?;
        tmp.persist_noclobber(dir.join(name))
            .map_err(|e| err(e.error))?;
        Ok(())
    }
    fn archive_for_recovery(&self, path: &str) -> Result<PathBuf> {
        self.validate_note_path(path)?;
        self.recovery_dir("history", &self.root.join(path))
    }
    fn validate_recovery_path(&self, path: &str) -> Result<()> {
        if media::supported(path) {
            self.validate_note_path(&format!("{path}/check.md"))
        } else {
            self.validate_note_path(path)
        }
    }
    pub(crate) fn recovery_dir(&self, section: &str, key: &Path) -> Result<PathBuf> {
        let dir = self.state_dir(section, key)?;
        let expected = crate::profile::root()?
            .join(section)
            .join(hash(key.to_string_lossy().as_bytes()));
        if dir != expected {
            return Err("Папка истории перенаправлена".into());
        }
        Ok(dir)
    }
    pub fn recovery_paths(&self, cancelled: impl Fn() -> bool) -> Result<Vec<String>> {
        Ok(self.recovery_catalog(cancelled)?.paths)
    }
    pub fn recovery_catalog(&self, cancelled: impl Fn() -> bool) -> Result<RecoveryCatalog> {
        let mut catalog = RecoveryCatalog {
            root: self.root.clone(),
            paths: Vec::new(),
            renamed: Default::default(),
            drafts: Default::default(),
            trash: Default::default(),
            skipped: 0,
        };
        let mut paths = BTreeSet::new();
        let dir = self.recovery_dir("history-paths", &self.root)?;
        if dir.try_exists().map_err(err)? {
            for entry in fs::read_dir(dir).map_err(err)? {
                if cancelled() {
                    return Err("Поиск отменён".into());
                }
                let entry = entry.map_err(err)?;
                if entry.path().extension().is_none_or(|x| x != "path") {
                    continue;
                }
                if !entry.file_type().is_ok_and(|t| t.is_file())
                    || !entry.metadata().is_ok_and(|m| m.len() <= 32768)
                {
                    catalog.skipped += 1;
                    continue;
                }
                let Ok(path) = crate::access::read_copy_limited(&entry.path(), 32768)
                    .and_then(|bytes| String::from_utf8(bytes).map_err(err))
                else {
                    catalog.skipped += 1;
                    continue;
                };
                if entry.file_name()
                    == std::ffi::OsStr::new(&format!("{}.path", hash(path.as_bytes())))
                    && self.validate_recovery_path(&path).is_ok()
                {
                    paths.insert(path);
                } else {
                    catalog.skipped += 1;
                }
            }
        }
        // Old snapshots only have hashed directories. Probe known paths under
        // this vault, without walking any other vault's history.
        let probe = self.recovery_dir("history", &self.root)?;
        let parent = probe.parent().ok_or("Недоступна папка истории")?;
        match self.history_path_hints() {
            Ok(hints) => catalog.renamed = hints,
            Err(_) => catalog.skipped += 1,
        }
        for path in self
            .paths
            .iter()
            .chain(&self.missing)
            .chain(catalog.renamed.keys())
        {
            if cancelled() {
                return Err("Поиск отменён".into());
            }
            if !paths.contains(path)
                && self.validate_note_path(path).is_ok()
                && parent
                    .join(hash(self.root.join(path).to_string_lossy().as_bytes()))
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_dir())
            {
                paths.insert(path.clone());
            }
        }
        let drafts = self.draft_listing(&cancelled)?;
        catalog.skipped += drafts.skipped;
        for item in drafts.entries {
            if cancelled() {
                return Err("Поиск отменён".into());
            }
            if self.validate_note_path(&item.path).is_ok() {
                paths.insert(item.path.clone());
                catalog
                    .drafts
                    .entry(item.path.clone())
                    .or_default()
                    .push(item);
            } else {
                catalog.skipped += 1;
            }
        }
        let trash = self.trash_listing(&cancelled)?;
        catalog.skipped += trash.skipped;
        for item in trash.entries {
            if cancelled() {
                return Err("Поиск отменён".into());
            }
            if self.validate_note_path(&item.path).is_ok() {
                paths.insert(item.path.clone());
                catalog
                    .trash
                    .entry(item.path.clone())
                    .or_default()
                    .push(item);
            } else {
                catalog.skipped += 1;
            }
        }
        catalog.renamed.retain(|old, _| paths.contains(old));
        catalog.paths = paths.into_iter().collect();
        Ok(catalog)
    }
    pub fn recovery_versions(
        &self,
        path: &str,
        cancelled: impl Fn() -> bool,
    ) -> Result<Vec<RecoveryVersion>> {
        Ok(self.recovery_listing(path, None, cancelled)?.entries)
    }
    pub fn recovery_listing(
        &self,
        path: &str,
        catalog: Option<&RecoveryCatalog>,
        cancelled: impl Fn() -> bool,
    ) -> Result<RecoveryListing<RecoveryVersion>> {
        if cancelled() {
            return Err("Поиск отменён".into());
        }
        if catalog.is_some_and(|c| c.root != self.root) {
            return Err("Список версий относится к другому хранилищу".into());
        }
        if media::supported(path) {
            return Ok(RecoveryListing {
                entries: media::saved_versions(self, path, cancelled)?
                    .into_iter()
                    .map(|m| RecoveryVersion(Source::Media(m)))
                    .collect(),
                skipped: 0,
            });
        }
        let dir = self.archive_for_recovery(path)?;
        let (drafts, trash, skipped) = if let Some(index) = catalog {
            (
                index.drafts.get(path).cloned().unwrap_or_default(),
                index.trash.get(path).cloned().unwrap_or_default(),
                index.skipped,
            )
        } else {
            // Exact path lookup also works for old archives with no path hint.
            let drafts = self.scan_drafts(Some(path), HistoryQuery::All, &cancelled, u64::MAX)?;
            let trash = self.trash_listing(&cancelled)?;
            (
                drafts.entries,
                trash.entries,
                drafts.skipped + trash.skipped,
            )
        };
        let (items, _) = self.scan_archive(path, dir, HistoryQuery::All, &cancelled, drafts)?;
        let mut entries: Vec<_> = items.into_iter().map(RecoveryVersion::from).collect();
        for t in trash {
            if cancelled() {
                return Err("Поиск отменён".into());
            }
            if t.path == path {
                entries.push(t.into());
            }
        }
        entries.sort_by_key(|r| std::cmp::Reverse(r.modified()));
        Ok(RecoveryListing { entries, skipped })
    }
    // Destinations of recovered copies are absent from the live index, so
    // history_dir (which requires a known note) cannot answer this question.
    #[cfg(not(windows))]
    fn checkpoint_reserves(&self, path: &str) -> Result<bool> {
        crate::pair::has_draft(self, path)
    }

    #[cfg(windows)]
    fn checkpoint_reserves(&self, path: &str) -> Result<bool> {
        let dir = self.draft_dir()?;
        if !dir.try_exists().map_err(err)? {
            return Ok(false);
        }
        let wanted = hash(path.as_bytes());
        let key = crate::pair::path_key(path);
        for entry in fs::read_dir(dir).map_err(err)? {
            let entry = entry.map_err(err)?;
            let source = entry.path();
            if source.extension().is_none_or(|ext| ext != "json") {
                if self
                    .legacy_staging_note(&source)
                    .is_some_and(|p| crate::pair::path_key(&p) == key)
                {
                    return Ok(true);
                }
                continue;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(&wanted) {
                return Ok(true);
            }
            if !entry.file_type().map_err(err)?.is_file() {
                continue;
            }
            // StoredDraft writes path first. Read only the header, even for
            // multi-megabyte buffers. Older layouts use the verified reader.
            let stored = Self::draft_path_hint(access::pinned_copy(&source)?);
            if let Some(other) = stored.or_else(|| self.read_draft(&source).ok().map(|d| d.path))
                && name.starts_with(&hash(other.as_bytes()))
                && crate::pair::path_key(&other) == key
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn recovery_draft_exists(&self, path: &str) -> Result<bool> {
        if self.checkpoint_reserves(path)? {
            return Ok(true);
        }
        self.legacy_draft_exists(path)
    }

    pub(crate) fn legacy_draft_exists(&self, path: &str) -> Result<bool> {
        let dir = self.archive_for_recovery(path)?;
        let (legacy, _) =
            self.scan_archive(path, dir, HistoryQuery::FirstDraft, || false, Vec::new())?;
        Ok(!legacy.is_empty())
    }

    fn recovery_name_syntax(&self, path: &str) -> Result<()> {
        self.validate_note_path(path)?;
        if path.len() > 4096 || !path.split('/').all(crate::new_vault::windows_name) {
            return Err("Недопустимый путь для восстановления в Windows".into());
        }
        Ok(())
    }

    /// The trash index can still contain the original after an interrupted
    /// removal. A missing editor, a draft or any live directory entry reserves
    /// its name independently of the cached list of files.
    pub(crate) fn recovery_name_free(&self, path: &str) -> Result<bool> {
        self.recovery_name_syntax(path)?;
        let dest = self.destination(path)?;
        let mut parent = self.root.clone();
        let mut components = path.split('/');
        components.next_back();
        for part in components {
            parent.push(part);
            if !access::plain_directory(&parent)? {
                return Err("Выберите существующую папку без перенаправлений".into());
            }
        }
        match dest.symlink_metadata() {
            Ok(_) => return Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(err(e)),
        }
        self.note_reservation_free(path)
    }

    // Journal previews may precede creation of the target directory.
    pub(crate) fn note_reservation_free(&self, path: &str) -> Result<bool> {
        if self.missing.contains(path) {
            return Ok(false);
        }
        #[cfg(windows)]
        if !self.missing.is_empty() {
            let key = crate::pair::path_key(path);
            if self
                .missing
                .iter()
                .any(|name| crate::pair::path_key(name) == key)
            {
                return Ok(false);
            }
        }
        Ok(!self.recovery_draft_exists(path)?)
    }

    pub(crate) fn require_recovery_name(&self, path: &str) -> Result<()> {
        if !self.recovery_name_free(path)? {
            return Err("Путь занят или связан с черновиком. Выберите новое имя .md".into());
        }
        Ok(())
    }

    /// Scan reservations after staging, before the final source check.
    /// Keep the reviewed file open through no-clobber publication.
    pub(crate) fn create_recovery_checked<T>(
        &mut self,
        path: &str,
        raw: &str,
        guard: impl FnOnce(&Self) -> Result<T>,
    ) -> Result<T> {
        self.create_checked(path, raw, None, |v, _| {
            v.require_recovery_name(path)?;
            let claim = guard(v)?;
            if !v.note_reservation_free(path)? {
                return Err("Во время записи появился черновик".into());
            }
            Ok(claim)
        })
    }

    pub(crate) fn recovery_raw(&self, item: &RecoveryVersion) -> Result<(String, fs::File)> {
        let path = item.path();
        let dir = self.archive_for_recovery(path)?;
        match &item.0 {
            Source::Media(_) => Err("Вложение не является текстом".into()),
            Source::Trash(t) => self.pinned_deleted_bytes(t),
            Source::History(s) => self.verified_archive_entry(path, s, &dir),
        }
    }
    pub fn undelete_preview_report(
        &mut self,
        item: &Deleted,
        preview: &RecoveryPreview,
    ) -> Result<((String, Option<Note>), bool)> {
        if !matches!(&preview.source.0, Source::Trash(shown) if shown == item)
            || !preview.original_folder()
        {
            return Err("Повторно выберите запись в корзине".into());
        }
        self.undelete_report_to(item, preview.trash_copy_required(), None)
    }

    /// Restore a reviewed trash record to an exact unused Markdown path.
    /// The original parent can be missing. Cleanup follows verified creation.
    pub fn undelete_preview_as(
        &mut self,
        preview: &RecoveryPreview,
        path: &str,
    ) -> Result<((String, Option<Note>), bool)> {
        let Source::Trash(item) = &preview.source.0 else {
            return Err("Повторно выберите запись в корзине".into());
        };
        self.undelete_report_to(item, false, Some(path))
    }

    pub fn preview_recovery(&self, item: &RecoveryVersion) -> Result<RecoveryPreview> {
        self.preview_recovery_inner(item, false)
    }

    pub fn preview_recovery_with_disk(&self, item: &RecoveryVersion) -> Result<RecoveryPreview> {
        self.preview_recovery_inner(item, true)
    }

    fn preview_recovery_inner(
        &self,
        item: &RecoveryVersion,
        compare: bool,
    ) -> Result<RecoveryPreview> {
        if let Source::Media(m) = &item.0 {
            let (revision, text) = m.preview(self)?;
            let dest = if self.entry_destination(&m.path).is_ok() {
                &m.path
            } else {
                m.path.rsplit('/').next().ok_or("Нет имени")?
            };
            self.entry_destination(dest)?;
            return Ok(RecoveryPreview {
                source: item.clone(),
                revision,
                dest: dest.to_owned(),
                original_available: m.original_available(self),
                comparison: None,
                text,
            });
        }
        let (raw, _) = self.recovery_raw(item)?;
        let path = item.path();
        let dest = if self.destination(path).is_ok() {
            path
        } else {
            path.rsplit('/').next().ok_or("Нет имени")?
        };
        self.destination(dest)?;
        let revision = self.revision(path, raw.as_bytes());
        let text = raw
            .strip_prefix('\u{feff}')
            .unwrap_or(&raw)
            .replace("\r\n", "\n");
        Ok(RecoveryPreview {
            source: item.clone(),
            revision,
            dest: dest.to_owned(),
            comparison: if compare && matches!(&item.0, Source::History(s) if s.draft) {
                self.compare_draft(path, &raw, &text)
            } else {
                None
            },
            original_available: matches!(item.0, Source::Trash(_))
                && dest == path
                && self.recovery_name_free(path).unwrap_or(false),
            text,
        })
    }
    pub fn restore_attachment(&mut self, preview: &RecoveryPreview) -> Result<String> {
        if let Source::Media(m) = &preview.source.0
            && preview.can_restore_attachment()
        {
            return m.restore_original(self);
        }
        Err("Для восстановления по исходному пути выберите отсутствующее вложение".into())
    }
    /// Syntax and cached names only. Publication rechecks the live filesystem.
    pub fn validate_preview_copy(&self, preview: &RecoveryPreview, path: &str) -> Result<()> {
        match &preview.source.0 {
            Source::Media(m) => m.validate_copy(self, path),
            _ => self.validate_recovery_copy(path),
        }
    }

    pub fn recover_preview_copy_as(
        &mut self,
        preview: &RecoveryPreview,
        path: &str,
    ) -> Result<String> {
        match &preview.source.0 {
            Source::Media(m) => m.restore_as(self, path),
            _ => self
                .recover_note_copy_as(preview, path)
                .map(|(name, _)| name),
        }
    }

    pub fn recover_preview_copy(&mut self, preview: &RecoveryPreview) -> Result<String> {
        if let Source::Media(m) = &preview.source.0 {
            return m.restore(self, &preview.dest);
        }
        self.recover_note_copy_prepared(preview)
            .map(|(name, _)| name)
    }
    fn verified_recovery_text(&self, preview: &RecoveryPreview) -> Result<(String, fs::File)> {
        let (raw, file) = self.recovery_raw(&preview.source)?;
        if self.revision(preview.source.path(), raw.as_bytes()) != preview.revision {
            return Err("Версия изменилась. Откройте её заново".into());
        }
        Ok((raw, file))
    }

    /// Check only the index and syntax on the UI thread. The writer also
    /// validates the parent directory and publishes without overwriting.
    pub fn validate_recovery_copy(&self, path: &str) -> Result<()> {
        self.recovery_name_syntax(path)?;
        if self.paths.contains(path) || self.missing.contains(path) {
            return Err("Путь уже занят или связан с пропавшей заметкой".into());
        }
        Ok(())
    }

    pub fn recover_note_copy_as(
        &mut self,
        preview: &RecoveryPreview,
        path: &str,
    ) -> Result<(String, Option<Note>)> {
        self.validate_recovery_copy(path)?;
        self.require_recovery_name(path)?;
        let (raw, _source) = self.verified_recovery_text(preview)?;
        self.create_recovery_checked(path, &raw, |v| {
            // Recheck the selected version after writing the temporary file.
            v.verified_recovery_text(preview).map(|_| ())
        })?;
        Ok(self.prepare_recovered_note(path.to_owned(), &raw))
    }

    pub fn recover_note_copy_prepared(
        &mut self,
        preview: &RecoveryPreview,
    ) -> Result<(String, Option<Note>)> {
        let (raw, _source) = self.verified_recovery_text(preview)?;
        self.destination(&preview.dest)?;
        let name = self.free_copy(&preview.dest, &raw)?;
        Ok(self.prepare_recovered_note(name, &raw))
    }
}
