use super::*;
use std::time::SystemTime;
mod browser;
pub use browser::{RecoveryCatalog, RecoveryPreview, RecoveryVersion};

/// Only verified records can be selected. Skipped files stay untouched on disk.
pub struct RecoveryListing<T> {
    pub entries: Vec<T>,
    pub skipped: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HistoryQuery {
    All,
    FirstDraft,
}

/// A read-only view. The revision covers original bytes, including BOM and line endings.
pub struct SnapshotPreview {
    source: Snapshot,
    revision: String,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub(super) source: PathBuf,
    pub draft: bool,
    pub path: String,
    rev: Option<String>,
    pub modified: SystemTime,
    pub bytes: u64,
}

pub struct SnapshotDay {
    pub date: String,
    pub first: usize,
    pub count: usize,
}

impl Snapshot {
    /// Keep original list indices and capture the system zone once per listing.
    pub fn local_days(items: &[Self], cancelled: impl Fn() -> bool) -> Result<Vec<SnapshotDay>> {
        let zone = jiff::tz::TimeZone::system();
        let mut rows = Vec::<SnapshotDay>::new();
        let mut days = std::collections::HashMap::<Option<jiff::civil::Date>, usize>::new();
        for (index, item) in items.iter().enumerate() {
            if cancelled() {
                return Err("Загрузка отменена".into());
            }
            let date = jiff::Timestamp::try_from(item.modified)
                .ok()
                .map(|stamp| stamp.to_zoned(zone.clone()).date());
            if let Some(&row) = days.get(&date) {
                rows[row].count += 1;
            } else {
                days.insert(date, rows.len());
                rows.push(SnapshotDay {
                    date: date.map(|d| d.strftime("%d.%m.%Y").to_string())
                        .unwrap_or_else(|| "Дата неизвестна".into()),
                    first: index,
                    count: 1,
                });
            }
        }
        Ok(rows)
    }

    pub fn local_time(&self) -> String {
        jiff::Timestamp::try_from(self.modified)
            .map(|stamp| {
                stamp
                    .to_zoned(jiff::tz::TimeZone::system())
                    .strftime("%d.%m.%Y %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|_| "Дата неизвестна".into())
    }

    /// A live draft may change contents in place. Never match by time or by note alone.
    pub fn same_entry(&self, other: &Self) -> bool {
        self.source == other.source && self.path == other.path && self.draft == other.draft
    }
}

// Only a live editor may replace or clear the draft it created.
pub struct Draft {
    source: PathBuf,
    digest: blake3::Hash,
    record_digest: blake3::Hash,
    record_size: u64,
    raw_size: usize,
    revision: String,
}

impl Draft {
    /// Last published checkpoint, not a fresh filesystem verification.
    pub fn revision(&self) -> &str {
        &self.revision
    }

    /// Cheap rejection before encoding an editor buffer on the UI thread.
    pub fn matches_size(&self, note: &Note, bytes: usize, line_feeds: usize) -> bool {
        self.raw_size == bytes + usize::from(note.bom) * 3 + usize::from(note.crlf) * line_feeds
    }

    // A cached editor digest says nothing about the current file at this path.
    // Bound the read even if the record is replaced while it is being checked.
    fn intact(&self) -> Result<bool> {
        use std::io::{ErrorKind, Read};
        let meta = match self.source.symlink_metadata() {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(storage_error(DRAFT, e)),
        };
        if !meta.is_file() || meta.len() != self.record_size {
            return Ok(false);
        }
        let file = fs::File::open(&self.source).map_err(|e| storage_error(DRAFT, e))?;
        let mut hash = blake3::Hasher::new();
        hash.update_reader(file.take(self.record_size + 1))
            .map_err(|e| storage_error(DRAFT, e))?;
        Ok(hash.finalize() == self.record_digest)
    }

    pub fn clear(self) -> Result<()> {
        if !self.intact()? {
            return Err("Черновик изменился или исчез. Удаление отменено".into());
        }
        fs::remove_file(self.source).map_err(|e| storage_error(DRAFT, e))
    }
}
#[derive(Serialize, serde::Deserialize)]
struct StoredDraft {
    path: String,
    raw: String,
    rev: String,
}
impl Vault {
    fn draft_dir(&self) -> Result<PathBuf> {
        self.state_dir("drafts", &self.root)
    }
    fn read_draft(&self, source: &Path) -> Result<StoredDraft> {
        if source.parent() != Some(&self.draft_dir()?)
            || !source.symlink_metadata().map_err(err)?.is_file()
        {
            return Err("Недоступный черновик".into());
        }
        let record: StoredDraft =
            serde_json::from_slice(&fs::read(source).map_err(err)?).map_err(err)?;
        if self.revision(&record.path, record.raw.as_bytes()) != record.rev
            || !source
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(&hash(record.path.as_bytes()))
        {
            return Err("Повреждённый черновик".into());
        }
        Ok(record)
    }
    /// Discard only a checkpoint whose original bytes are present in the
    /// published copy. An interrupted cleanup must leave a discoverable draft.
    pub fn discard_copied_draft(
        &self,
        draft: Draft,
        original: &str,
        copy: &str,
        revision: &str,
    ) -> Result<()> {
        let verify = |file: &Path| -> Result<()> {
            let saved = self.read_draft(file)?;
            if saved.path != original
                || blake3::hash(saved.raw.as_bytes()) != draft.digest
                || self.revision(copy, saved.raw.as_bytes()) != revision
                || self.changed(copy, revision)
            {
                return Err("Копия или черновик изменились".into());
            }
            Ok(())
        };
        verify(&draft.source)?;
        let dir = self.draft_dir()?;
        let (file, isolated) = tempfile::Builder::new()
            .prefix(&format!("{}-saved-", hash(original.as_bytes())))
            .suffix(".json")
            .tempfile_in(dir)
            .map_err(err)?
            .keep()
            .map_err(err)?;
        drop(file);
        if let Err(e) = fs::rename(&draft.source, &isolated) {
            let _ = fs::remove_file(isolated);
            return Err(err(e));
        }
        verify(&isolated)?;
        fs::remove_file(isolated).map_err(err)
    }
    pub fn drafts(&self) -> Result<Vec<Snapshot>> {
        Ok(self.draft_listing(|| false)?.entries)
    }
    pub fn draft_listing(&self, cancelled: impl Fn() -> bool) -> Result<RecoveryListing<Snapshot>> {
        self.scan_drafts(None, HistoryQuery::All, &cancelled)
    }
    fn list_drafts(
        &self,
        filter: Option<&str>,
        query: HistoryQuery,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Vec<Snapshot>> {
        Ok(self.scan_drafts(filter, query, cancelled)?.entries)
    }
    fn scan_drafts(
        &self,
        filter: Option<&str>,
        query: HistoryQuery,
        cancelled: &impl Fn() -> bool,
    ) -> Result<RecoveryListing<Snapshot>> {
        let dir = self.draft_dir()?;
        if !dir.try_exists().map_err(err)? {
            return Ok(RecoveryListing {
                entries: vec![],
                skipped: 0,
            });
        }
        let prefix = filter.map(|p| hash(p.as_bytes())).unwrap_or_default();
        let mut rows = vec![];
        let mut skipped = 0;
        for item in fs::read_dir(dir).map_err(err)? {
            if cancelled() {
                return Err("Загрузка отменена".into());
            }
            let item = item.map_err(err)?;
            let source = item.path();
            if !item.file_name().to_string_lossy().starts_with(&prefix)
                || source.extension().is_none_or(|x| x != "json")
            {
                continue;
            }
            let Ok(r) = self.read_draft(&source) else {
                skipped += 1;
                continue;
            };
            if filter.is_some_and(|p| p != r.path) {
                continue;
            }
            let modified = match item.metadata().and_then(|m| m.modified()) {
                Ok(time) => time,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(err(e)),
            };
            rows.push(Snapshot {
                path: r.path,
                source,
                rev: Some(r.rev),
                draft: true,
                bytes: r.raw.len() as u64,
                modified,
            });
            if query == HistoryQuery::FirstDraft {
                break;
            }
        }
        if cancelled() {
            return Err("Загрузка отменена".into());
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
    pub fn recover_draft(&mut self, s: &Snapshot) -> Result<String> {
        let raw = self.draft_bytes(&s.path, s)?;
        let name = if self.destination(&s.path).is_ok() {
            s.path.as_str()
        } else {
            let name = s.path.rsplit('/').next().ok_or("Нет имени")?;
            self.destination(name)?;
            name
        };
        self.free_copy(name, &raw)
    }
    fn draft_bytes(&self, path: &str, s: &Snapshot) -> Result<String> {
        let r = self.read_draft(&s.source)?;
        if r.path != path || Some(&r.rev) != s.rev.as_ref() {
            return Err("Черновик изменился. Обновите список".into());
        }
        Ok(r.raw)
    }
    fn missing_original(&self, path: &str) -> bool {
        self.missing.contains(path)
            && fs::symlink_metadata(self.root.join(path))
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    }

    /// Compare the already loaded alternate revision, including BOM and line endings.
    /// The actual reconnect always reopens the file and checks both paths again.
    pub fn reconnect_match(&self, base: &Note, alternate: &Note) -> bool {
        if base.path == alternate.path || !self.missing_original(&base.path) {
            return false;
        }
        base.encoded(&base.text).is_ok_and(|raw| {
            self.revision(&base.path, raw.as_bytes()) == base.rev
                && self.revision(&alternate.path, raw.as_bytes()) == alternate.rev
        })
    }

    /// Byte equality is an offer to reconnect, never proof of file identity.
    /// Search only during conflict review, never during the periodic rescan.
    pub fn reconnect_candidates(
        &self,
        base: &Note,
        after: Option<&str>,
        limit: usize,
        cancelled: impl Fn() -> bool,
    ) -> Vec<(String, String)> {
        let mut matches = Vec::new();
        if !self.missing_original(&base.path) {
            return matches;
        }
        let Ok(raw) = base.encoded(&base.text) else { return matches };
        if self.revision(&base.path, raw.as_bytes()) != base.rev {
            return matches;
        }
        use std::ops::Bound::{Excluded, Unbounded};
        let lower = after.map_or(Unbounded, Excluded);
        for path in self.paths.range::<str, _>((lower, Unbounded)) {
            if cancelled() || matches.len() >= limit {
                break;
            }
            if fs::symlink_metadata(self.root.join(path))
                .is_ok_and(|m| m.is_file() && m.len() == raw.len() as u64)
                && let Ok(file) = self.checked(path)
                && let Ok(bytes) = fs::read(file)
                && bytes == raw.as_bytes()
            {
                matches.push((path.clone(), self.revision(path, &bytes)));
            }
        }
        matches
    }

    pub fn reconnect_note(
        &self,
        base: &Note,
        path: &str,
        expected: &str,
        dirty: bool,
    ) -> Result<Note> {
        if dirty {
            crate::access::writable(&self.checked(path)?)?;
        }
        let next = self.read(path)?;
        if !self.missing_original(&base.path)
            || next.rev != expected
            || self.revision(&base.path, next.encoded(&next.text)?.as_bytes()) != base.rev
        {
            return Err("Исходный путь или выбранный файл изменился. Обновите сравнение".into());
        }
        Ok(next)
    }

    /// Re-read even a cached checkpoint before detaching its editor.
    pub fn preserve_buffer(&self, n: &Note, text: &str, slot: &mut Option<Draft>) -> Result<()> {
        let raw = n.encoded(text)?;
        self.checkpoint(&n.path, &raw, slot)?;
        let d = slot.as_ref().ok_or("Нет черновика")?;
        let saved = self.read_draft(&d.source)?;
        if saved.path != n.path || saved.raw != raw {
            return Err("Черновик изменился".into());
        }
        Ok(())
    }
    pub fn checkpoint(&self, path: &str, text: &str, slot: &mut Option<Draft>) -> Result<()> {
        self.history_dir(path)?;
        let dir = self.draft_dir()?;
        let prefix = hash(path.as_bytes());
        let digest = blake3::hash(text.as_bytes());
        if let Some(old) = slot {
            if old.source.parent() != Some(&dir)
                || !old
                    .source
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(&prefix)
            {
                return Err("Чужой черновик".into());
            }
            if old.digest == digest && old.intact()? {
                return Ok(());
            }
        }
        fs::create_dir_all(&dir).map_err(|e| storage_error(DRAFT, e))?;
        let mut tmp = tempfile::Builder::new()
            .prefix("writing-")
            .tempfile_in(&dir)
            .map_err(|e| storage_error(DRAFT, e))?;
        let record = StoredDraft {
            path: path.into(),
            raw: text.into(),
            rev: self.revision(path, text.as_bytes()),
        };
        let data = serde_json::to_vec(&record).map_err(err)?;
        write_data(tmp.as_file_mut(), &data)
            .and_then(|_| sync_data(tmp.as_file()))
            .map_err(|e| storage_error(DRAFT, e))?;
        // Recheck immediately before replacement. If another writer changed
        // the record, publish a separate checkpoint and keep both versions.
        let displaced = match slot.as_ref() {
            Some(old) => !old.intact()?,
            None => false,
        };
        let source = if let Some(old) = slot.as_ref().filter(|_| !displaced) {
            tmp.persist(&old.source)
                .map_err(|e| storage_error(DRAFT, e.error))?;
            old.source.clone()
        } else {
            let target = dir.join(format!(
                "{prefix}-{}.json",
                tmp.path().file_name().unwrap().to_string_lossy()
            ));
            tmp.persist_noclobber(&target)
                .map_err(|e| storage_error(DRAFT, e.error))?;
            target
        };
        *slot = Some(Draft {
            source,
            digest,
            record_digest: blake3::hash(&data),
            record_size: data.len() as u64,
            raw_size: text.len(),
            revision: record.rev,
        });
        if displaced {
            return Err(format!("Черновик «{path}» изменился или исчез. Текущий текст сохранён в отдельном черновике"));
        }
        Ok(())
    }

    pub fn history(&self, path: &str) -> Result<Vec<Snapshot>> {
        self.query_history(path, HistoryQuery::All, || false)
    }
    /// FirstDraft is an existence probe. It need not return the newest draft.
    /// Cancellation discards partial lists, including when a tab closes during a scan.
    pub fn query_history(
        &self,
        path: &str,
        query: HistoryQuery,
        cancelled: impl Fn() -> bool,
    ) -> Result<Vec<Snapshot>> {
        self.history_state(path, query, cancelled)
            .map(|(items, _)| items)
    }
    /// The second value flags a pending cleanup. This query is strictly read-only.
    pub fn history_state(
        &self,
        path: &str,
        query: HistoryQuery,
        cancelled: impl Fn() -> bool,
    ) -> Result<(Vec<Snapshot>, bool)> {
        if cancelled() {
            return Err("Загрузка отменена".into());
        }
        let dir = self.history_dir(path)?;
        self.scan_history(path, dir, query, cancelled)
    }
    fn scan_history(
        &self,
        path: &str,
        dir: PathBuf,
        query: HistoryQuery,
        cancelled: impl Fn() -> bool,
    ) -> Result<(Vec<Snapshot>, bool)> {
        if cancelled() {
            return Err("Загрузка отменена".into());
        }
        let entries = self.list_drafts(Some(path), query, &cancelled)?;
        self.scan_archive(path, dir, query, cancelled, entries)
    }
    fn scan_archive(
        &self,
        path: &str,
        dir: PathBuf,
        query: HistoryQuery,
        cancelled: impl Fn() -> bool,
        mut entries: Vec<Snapshot>,
    ) -> Result<(Vec<Snapshot>, bool)> {
        let mut pending = false;
        if (query == HistoryQuery::FirstDraft && !entries.is_empty())
            || !dir.try_exists().map_err(err)?
        {
            return Ok((entries, pending));
        }
        for item in fs::read_dir(dir).map_err(err)? {
            let item = item.map_err(err)?;
            if cancelled() {
                return Err("Загрузка отменена".into());
            }
            // Old profiles used draft-*.md beside history snapshots.
            let name = item.file_name();
            if query == HistoryQuery::All && name.as_encoded_bytes().starts_with(b".ck-expire-") {
                pending |= crate::retention::rollback::pending(&item.path())?;
                continue;
            }
            let draft = name.as_encoded_bytes().starts_with(b"draft-");
            if (query == HistoryQuery::FirstDraft && !draft)
                || Path::new(&name).extension().is_none_or(|x| x != "md")
                || !item.file_type().map_err(err)?.is_file()
            {
                continue;
            }
            let meta = item.metadata().map_err(err)?;
            entries.push(Snapshot {
                source: item.path(),
                path: path.into(),
                rev: None,
                draft,
                modified: meta.modified().map_err(err)?,
                bytes: meta.len(),
            });
            if query == HistoryQuery::FirstDraft {
                break;
            }
        }
        if cancelled() {
            return Err("Загрузка отменена".into());
        }
        entries.sort_by(|a, b| {
            b.modified
                .cmp(&a.modified)
                .then_with(|| a.source.cmp(&b.source))
        });
        Ok((entries, pending))
    }

    fn raw_snapshot(&self, path: &str, s: &Snapshot) -> Result<String> {
        if s.path != path {
            return Err("Чужой снимок".into());
        }
        let dir = self.history_dir(path)?;
        self.read_archive_entry(path, s, &dir)
    }
    fn read_archive_entry(&self, path: &str, s: &Snapshot, dir: &Path) -> Result<String> {
        if s.path != path {
            return Err("Чужой снимок".into());
        }
        if s.rev.is_some() {
            return self.draft_bytes(path, s);
        }
        if s.source.parent() != Some(dir) || !s.source.symlink_metadata().map_err(err)?.is_file() {
            return Err("Чужой снимок".into());
        }
        fs::read_to_string(&s.source).map_err(err)
    }
    fn verified_archive_entry(&self, path: &str, s: &Snapshot, dir: &Path) -> Result<String> {
        let raw = self.read_archive_entry(path, s, dir)?;
        if let Some(expected) = crate::retention::revision_name(s)
            && self.revision(path, raw.as_bytes()) != expected
        {
            return Err("Содержимое снимка не совпадает с исходной версией".into());
        }
        Ok(raw)
    }
    pub fn restore_copy(&mut self, path: &str, s: &Snapshot) -> Result<String> {
        let raw = self.verified_archive_entry(path, s, &self.history_dir(path)?)?;
        self.copy_as_new(path, &raw)
    }
    pub fn snapshot_text(&self, path: &str, s: &Snapshot) -> Result<String> {
        Ok(Self::snapshot_content(s, self.raw_snapshot(path, s)?))
    }
    fn snapshot_content(s: &Snapshot, raw: String) -> String {
        if s.draft && s.rev.is_none() {
            raw
        } else {
            raw.strip_prefix('\u{feff}')
                .unwrap_or(&raw)
                .replace("\r\n", "\n")
        }
    }
    pub fn preview_snapshot(&self, path: &str, s: &Snapshot) -> Result<SnapshotPreview> {
        let raw = self.verified_archive_entry(path, s, &self.history_dir(path)?)?;
        Ok(SnapshotPreview {
            source: s.clone(),
            revision: self.revision(path, raw.as_bytes()),
            text: Self::snapshot_content(s, raw),
        })
    }
    pub fn restore_preview(&mut self, path: &str, preview: &SnapshotPreview) -> Result<String> {
        self.restore_preview_prepared(path, preview)
            .map(|(name, _)| name)
    }

    pub fn restore_preview_prepared(
        &mut self,
        path: &str,
        preview: &SnapshotPreview,
    ) -> Result<(String, Option<Note>)> {
        let raw = self.raw_snapshot(path, &preview.source)?;
        if self.revision(path, raw.as_bytes()) != preview.revision {
            return Err("Снимок изменился. Обновите сравнение".into());
        }
        let name = self.copy_as_new(path, &raw)?;
        Ok(self.prepare_recovered_note(name, &raw))
    }

    // The copy has a new path-specific revision. Never populate the editor
    // from a second read of a pathname another program may already have reused.
    pub(super) fn prepare_recovered_note(&self, name: String, raw: &str) -> (String, Option<Note>) {
        let rev = self.revision(&name, raw.as_bytes());
        let note = if self.changed(&name, &rev) {
            None
        } else {
            Self::decode_note(&name, raw, rev).ok()
        };
        (name, note)
    }

    // Create a sibling without replacing an existing file, even if it appeared after scanning.
    pub fn create_graph_note(&mut self, plan: &crate::graph::MissingPlan) -> Result<()> {
        self.create_checked(plan.destination(), "", None, |vault, _| plan.check(vault))
    }

    pub fn create(&mut self, path: &str, text: &str) -> Result<()> {
        self.create_with_permissions(path, text, None)
    }
    pub(super) fn create_with_permissions(
        &mut self,
        path: &str,
        text: &str,
        source: Option<&Path>,
    ) -> Result<()> {
        self.create_guarded(path, text, source, |_| Ok(()))
    }
    pub(super) fn create_guarded<T>(
        &mut self,
        path: &str,
        text: &str,
        source: Option<&Path>,
        guard: impl FnOnce(&Path) -> Result<T>,
    ) -> Result<T> {
        self.create_checked(path, text, source, |_, file| guard(file))
    }
    fn create_checked<T>(
        &mut self,
        path: &str,
        text: &str,
        source: Option<&Path>,
        guard: impl FnOnce(&Self, &Path) -> Result<T>,
    ) -> Result<T> {
        self.validate_note_path(path)?;
        let claim = self.insert_file(path, text, source, guard)?;
        self.missing.remove(path);
        self.paths.insert(path.into());
        Ok(claim)
    }
    pub fn create_base(&mut self, path: &str) -> Result<()> {
        if !path.to_ascii_lowercase().ends_with(".base") || self.assets.contains(path) {
            return Err("Нужен новый путь .base".into());
        }
        self.insert_file(
            path,
            crate::bases::TABLE_TEMPLATE,
            None,
            |_, _| Ok(()),
        )?;
        self.assets.insert(path.into());
        self.bases.insert(path.into());
        Ok(())
    }
    pub fn create_canvas(&mut self, path: &str) -> Result<()> {
        if !path.to_ascii_lowercase().ends_with(".canvas") || self.is_board(path) {
            return Err("Нужен новый путь .canvas".into());
        }
        self.insert_file(path, "{\"nodes\":[],\"edges\":[]}\n", None, |_, _| Ok(()))?;
        self.canvases.insert(path.into());
        Ok(())
    }
    fn insert_file<T>(
        &mut self,
        path: &str,
        text: &str,
        source: Option<&Path>,
        guard: impl FnOnce(&Self, &Path) -> Result<T>,
    ) -> Result<T> {
        let dest = self.entry_destination(path)?;
        if text.contains('\0') {
            return Err("Недопустимый символ".into());
        }
        let parent = dest.parent().unwrap();
        let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(err)?;
        if let Some(path) = source {
            let original = access::writable(path)?;
            access::compatible(&original, tmp.as_file())?;
            tmp.as_file()
                .set_permissions(original.metadata().map_err(err)?.permissions())
                .map_err(err)?;
        }
        write_bytes(&mut tmp, text.as_bytes())?;
        sync_file(tmp.as_file())?;
        if fs::read(tmp.path()).map_err(err)? != text.as_bytes() {
            return Err("Ошибка записи копии".into());
        }
        let claim = guard(self, tmp.path())?;
        tmp.persist_noclobber(dest).map_err(err)?;
        self.index_folders(path);
        Ok(claim)
    }
    pub(super) fn validate_note_path(&self, path: &str) -> Result<()> {
        if self.root.as_os_str().is_empty()
            || !path.to_ascii_lowercase().ends_with(".md")
            || path.split('/').any(|p| {
                p.trim().is_empty()
                    || p.starts_with('.')
                    || p.ends_with([' ', '.'])
                    || p.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
                    || p.chars().any(char::is_control)
            })
        {
            return Err("Недопустимый путь заметки".into());
        }
        Ok(())
    }
    pub(super) fn destination(&self, path: &str) -> Result<PathBuf> {
        self.validate_note_path(path)?;
        self.entry_destination(path)
    }
    pub(super) fn entry_destination(&self, path: &str) -> Result<PathBuf> {
        self.validate_note_path(&format!("{path}/check.md"))?;
        let dest = self.root.join(path);
        let parent = dest.parent().ok_or("Нет папки")?;
        if parent.canonicalize().map_err(err)? != parent || !parent.starts_with(&self.root) {
            return Err("Папка недоступна".into());
        }
        Ok(dest)
    }
    /// Bind the live buffer to the exact bytes created, even if a watcher
    /// immediately replaces the new file before the next autosave.
    pub fn conflict_copy(&mut self, source: &Note, text: &str) -> Result<Note> {
        self.write_conflict_copy(source, text, |_| Ok(()))
    }

    /// Check the exact disk state shown in the review, including a missing
    /// source that may have reappeared. None means a new review is required.
    pub fn reviewed_copy(
        &mut self,
        source: &Note,
        text: &str,
        expected: &Result<String>,
    ) -> Result<Option<Note>> {
        let mut stale = false;
        let result = self.write_conflict_copy(source, text, |v| {
            if &v.review_revision(&source.path) != expected {
                stale = true;
                return Err("Версия на диске изменилась".into());
            }
            Ok(())
        });
        if stale { Ok(None) } else { result.map(Some) }
    }

    /// The user selected another disk path after a move. Keep the original
    /// buffer's encoding but place the copy beside the selected file, even
    /// when the old parent directory has disappeared.
    pub fn reviewed_moved_copy(
        &mut self,
        source: &Note,
        text: &str,
        destination: &str,
        expected: &str,
    ) -> Result<Option<Note>> {
        if !self.missing_original(&source.path) || !self.paths.contains(destination) {
            return Ok(None);
        }
        let mut template = source.clone();
        template.path = destination.into();
        let mut stale = false;
        let result = self.write_conflict_copy(&template, text, |v| {
            if !v.missing_original(&source.path)
                || v.review_revision(destination).as_deref() != Ok(expected)
            {
                stale = true;
                return Err("Исходный путь или выбранный файл изменился".into());
            }
            Ok(())
        });
        if stale { Ok(None) } else { result.map(Some) }
    }

    pub fn merged_copy(&mut self, source: &Note, text: &str, disk: &str) -> Result<Note> {
        self.reviewed_copy(source, text, &Ok(disk.to_owned()))?
            .ok_or_else(|| "Версия на диске изменилась или недоступна. Обновите сравнение.".into())
    }

    fn write_conflict_copy(
        &mut self,
        source: &Note,
        text: &str,
        guard: impl FnOnce(&Self) -> Result<()>,
    ) -> Result<Note> {
        let raw = source.encoded(text)?;
        if text.contains('\r') || (!source.bom && text.starts_with('\u{feff}')) {
            return Err("Текст изменится при повторном открытии копии".into());
        }
        let path = self.copy_checked(&source.path, &raw, guard)?;
        Ok(Note {
            rev: self.revision(&path, raw.as_bytes()),
            path,
            text: text.into(),
            links: links(text),
            bom: source.bom,
            crlf: source.crlf,
        })
    }
    pub fn copy_as_new(&mut self, path: &str, text: &str) -> Result<String> {
        self.copy_checked(path, text, |_| Ok(()))
    }
    fn copy_checked(
        &mut self,
        path: &str,
        text: &str,
        guard: impl FnOnce(&Self) -> Result<()>,
    ) -> Result<String> {
        if !self.paths.contains(path) && !self.missing.contains(path) {
            return Err("Нет такой заметки".into());
        }
        self.free_copy_checked(path, text, guard)
    }
    pub(super) fn free_copy(&mut self, path: &str, text: &str) -> Result<String> {
        self.free_copy_checked(path, text, |_| Ok(()))
    }
    fn free_copy_checked(
        &mut self,
        path: &str,
        text: &str,
        guard: impl FnOnce(&Self) -> Result<()>,
    ) -> Result<String> {
        let stem = &path[..path.len() - 3];
        for i in 1..=10000 {
            let name = format!("{stem} — копия {i}.md");
            if self.paths.contains(&name)
                || self.missing.contains(&name)
                || self.root.join(&name).try_exists().map_err(err)?
            {
                continue;
            }
            self.create_checked(&name, text, None, |v, _| guard(v))?;
            return Ok(name);
        }
        Err("Не удалось подобрать имя".into())
    }
}

#[cfg(test)]
mod copy_tests {
    use super::*;
    #[test]
    fn recovery_switch_preserves_locks_drafts_and_existing_versions() {
        let root = tempfile::tempdir().unwrap();
        let name = "Книга.md";
        let path = root.path().join(name);
        let original = "\u{feff}---\r\nkey: '07'\r\n---\r\nПервая 🧭\r\n";
        fs::write(&path, original).unwrap();
        let owner = Vault::open(root.path()).unwrap();
        let writer = Vault::open(root.path()).unwrap();
        let previous = owner.workspace().unwrap();
        let mut off = previous.clone();
        off.recovery_enabled = false;
        let old = writer.read(name).unwrap();
        let rev = writer
            .save(name, &old.rev, &old.text.replace("Первая", "Вторая"))
            .unwrap();
        let first = owner.history(name).unwrap().remove(0);
        owner.save_workspace(&previous, &off).unwrap();
        let guard = Vault::writer(&owner.history_dir(name).unwrap()).unwrap();
        assert!(writer.save(name, &rev, "locked").is_err());
        drop(guard);
        assert!(writer.save(name, &old.rev, "stale").is_err());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            original.replace("Первая", "Вторая")
        );
        let mut slot = None;
        writer.checkpoint(name, "Черновик", &mut slot).unwrap();
        let next = writer
            .save(name, &rev, &old.text.replace("Первая", "Третья"))
            .unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            original.replace("Первая", "Третья")
        );
        let rows = Vault::open(root.path()).unwrap().history(name).unwrap();
        assert_eq!(rows.len(), 2);
        let draft = rows.iter().find(|r| r.draft).unwrap();
        assert_eq!(owner.snapshot_text(name, draft).unwrap(), "Черновик");
        assert_eq!(owner.snapshot_text(name, &first).unwrap(), old.text);
        owner.save_workspace(&off, &previous).unwrap();
        writer.save(name, &next, "Четвёртая\n").unwrap();
        let rows = owner.history(name).unwrap();
        assert_eq!(rows.len(), 3);
        assert!(
            rows.iter()
                .any(|r| !r.draft && owner.snapshot_text(name, r).unwrap().contains("Третья"))
        );
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }
    #[test]
    fn history_probe_supports_both_draft_formats_and_cancellation() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("A.md"), "A").unwrap();
        fs::write(root.path().join("B.md"), "B").unwrap();
        let v = Vault::open(root.path()).unwrap();
        let dir = v.history_dir("A.md").unwrap();
        fs::create_dir_all(&dir).unwrap();
        for n in 0..24 {
            fs::write(dir.join(format!("{n}.md")), "old").unwrap();
        }
        let probe = || {
            v.query_history("A.md", HistoryQuery::FirstDraft, || false)
                .unwrap()
        };
        let mut other = None;
        v.checkpoint("B.md", "Other", &mut other).unwrap();
        fs::write(dir.join("draft-x.part"), "incomplete").unwrap();
        fs::create_dir(dir.join("draft-folder.md")).unwrap();
        assert!(probe().is_empty());
        fs::write(dir.join("draft-1.md"), "Legacy").unwrap();
        let legacy = probe();
        assert_eq!(legacy.len(), 1);
        assert_eq!(v.snapshot_text("A.md", &legacy[0]).unwrap(), "Legacy");
        let mut slot = None;
        v.checkpoint("A.md", "New", &mut slot).unwrap();
        let current = probe();
        assert_eq!(current.len(), 1);
        assert_eq!(v.snapshot_text("A.md", &current[0]).unwrap(), "New");
        for query in [HistoryQuery::FirstDraft, HistoryQuery::All] {
            assert!(v.query_history("A.md", query, || true).is_err());
        }
        let steps = std::cell::Cell::new(0);
        assert!(
            v.query_history("A.md", HistoryQuery::All, || {
                steps.set(steps.get() + 1);
                steps.get() >= 9
            })
            .is_err()
        );
        assert_eq!(steps.get(), 9);
        assert_eq!(v.history("A.md").unwrap().len(), 26);
        slot.unwrap().clear().unwrap();
        other.unwrap().clear().unwrap();
    }
    #[test]
    #[ignore = "Run with a dedicated LOCALAPPDATA for synthetic history"]
    fn measure_large_history() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("A.md"), "original").unwrap();
        let v = Vault::open(d.path()).unwrap();
        let dir = v.history_dir("A.md").unwrap();
        fs::create_dir_all(&dir).unwrap();
        for i in 0..10000 {
            fs::write(dir.join(format!("{i:05}.md")), "Снимок\n").unwrap();
        }
        let mut slot = None;
        for draft in [false, true] {
            if draft {
                v.checkpoint("A.md", "Черновик", &mut slot).unwrap();
            }
            for i in 0..10 {
                let mut times = [0; 2];
                for j in [i % 2, 1 - i % 2] {
                    let query = [HistoryQuery::All, HistoryQuery::FirstDraft][j];
                    let start = std::time::Instant::now();
                    let items = v.query_history("A.md", query, || false).unwrap();
                    times[j] = start.elapsed().as_micros();
                    assert_eq!(
                        items.len(),
                        if j == 0 { 10000 } else { 0 } + usize::from(draft)
                    );
                    assert_eq!(items.iter().any(|e| e.draft), draft);
                }
                println!("history_us,{draft},{i},{},{}", times[0], times[1]);
            }
        }
        assert_eq!(fs::read(d.path().join("A.md")).unwrap(), b"original");
        slot.unwrap().clear().unwrap();
    }
    #[test]
    fn preview_requires_the_same_snapshot_bytes() {
        let d = tempfile::tempdir().unwrap();
        let original = "\u{feff}---\r\ncustom: '007' # сохранить\r\n---\r\nТекст 🧭\r\n";
        let path = "A.md";
        fs::write(d.path().join(path), original).unwrap();
        fs::write(d.path().join("B.md"), "B").unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        let old = v.read(path).unwrap();
        v.save(path, &old.rev, "После\n").unwrap();
        let snap = v.history(path).unwrap().remove(0);
        let view = v.preview_snapshot(path, &snap).unwrap();
        assert_eq!(view.text, old.text);
        assert!(v.restore_preview("B.md", &view).is_err());
        fs::write(&snap.source, &view.text).unwrap();
        assert_eq!(v.snapshot_text(path, &snap).unwrap(), view.text);
        assert!(v.restore_preview(path, &view).is_err());
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 2);
        fs::write(&snap.source, original).unwrap();
        let copy = v.restore_preview(path, &view).unwrap();
        assert_eq!(fs::read_to_string(d.path().join(copy)).unwrap(), original);
        assert_eq!(v.read(path).unwrap().text, "После\n");
        let mut slot = None;
        v.checkpoint(path, "old", &mut slot).unwrap();
        let draft = v
            .history(path)
            .unwrap()
            .into_iter()
            .find(|s| s.draft)
            .unwrap();
        let view = v.preview_snapshot(path, &draft).unwrap();
        v.checkpoint(path, "new", &mut slot).unwrap();
        assert!(v.restore_preview(path, &view).is_err());
        let mut other = None;
        v.checkpoint(path, "other", &mut other).unwrap();
        let latest = v.history(path).unwrap();
        assert_eq!(
            latest.iter().filter(|item| item.same_entry(&draft)).count(),
            1
        );
        let fresh = latest.iter().find(|item| item.same_entry(&draft)).unwrap();
        assert_eq!(v.preview_snapshot(path, fresh).unwrap().text, "new");
        assert_eq!(fresh.local_time().len(), 19);
        slot.unwrap().clear().unwrap();
        assert!(
            !v.history(path)
                .unwrap()
                .iter()
                .any(|item| item.same_entry(&draft))
        );
        other.unwrap().clear().unwrap();
    }
    #[test]
    fn merge_refuses_a_corrupt_cached_draft() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("A.md"), "a").unwrap();
        let v = Vault::open(d.path()).unwrap();
        let n = v.read("A.md").unwrap();
        let mut slot = None;
        v.preserve_buffer(&n, "edit", &mut slot).unwrap();
        let original = slot.as_ref().unwrap().source.clone();
        fs::write(&original, "corrupt").unwrap();
        assert!(v.preserve_buffer(&n, "edit", &mut slot).is_err());
        assert_ne!(slot.as_ref().unwrap().source, original);
        assert_eq!(fs::read(&original).unwrap(), b"corrupt");
        v.preserve_buffer(&n, "edit", &mut slot).unwrap();
        slot.unwrap().clear().unwrap();
        fs::remove_file(original).unwrap();
    }
    #[test]
    fn changed_draft_is_not_overwritten_or_cleared() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("A.md"), "disk").unwrap();
        let v = Vault::open(d.path()).unwrap();
        let mut first = None;
        let mut second = None;
        v.checkpoint("A.md", "one", &mut first).unwrap();
        v.checkpoint("A.md", "two", &mut second).unwrap();
        let displaced = first.as_ref().unwrap().source.clone();
        let other = fs::read(&second.as_ref().unwrap().source).unwrap();
        assert_eq!(other.len() as u64, first.as_ref().unwrap().record_size);
        fs::write(&displaced, &other).unwrap();
        assert!(v.checkpoint("A.md", "three", &mut first).is_err());
        assert_eq!(fs::read(&displaced).unwrap(), other);
        let fresh = first.as_ref().unwrap().source.clone();
        assert_ne!(fresh, displaced);
        assert_eq!(v.read_draft(&fresh).unwrap().raw, "three");
        fs::write(&fresh, &other).unwrap();
        assert!(first.unwrap().clear().is_err());
        assert_eq!(fs::read(&fresh).unwrap(), other);
        assert_eq!(fs::read(d.path().join("A.md")).unwrap(), b"disk");
        second.unwrap().clear().unwrap();
        fs::remove_file(displaced).unwrap();
        fs::remove_file(fresh).unwrap();
    }

    #[test]
    fn conflict_buffer_keeps_format_and_revision() {
        let d = tempfile::tempdir().unwrap();
        let original = d.path().join("A.md");
        fs::write(&original, "\u{feff}[[Old]]\r\n").unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        let source = v.read("A.md").unwrap();
        fs::write(&original, [0xff, 0xfe]).unwrap();
        let n = v.conflict_copy(&source, "[[New]]\n").unwrap();
        let file = d.path().join(&n.path);
        assert_eq!(fs::read_to_string(&file).unwrap(), "\u{feff}[[New]]\r\n");
        assert_eq!(n.rev, v.read(&n.path).unwrap().rev);
        assert_eq!(n.links, links("[[New]]\n"));
        fs::write(&file, "changed").unwrap();
        assert!(v.save(&n.path, &n.rev, "later").is_err());
        assert_eq!(fs::read_to_string(file).unwrap(), "changed");
        assert_eq!(fs::read(original).unwrap(), [0xff, 0xfe]);
    }
    #[test]
    fn conflict_copy_reserves_missing_tabs_and_checks_round_trip() {
        let d = tempfile::tempdir().unwrap();
        let reserved = "A — копия 1.md";
        for name in ["A.md", reserved] {
            fs::write(d.path().join(name), "source").unwrap();
        }
        let v = Vault::open(d.path()).unwrap();
        fs::remove_file(d.path().join(reserved)).unwrap();
        let mut v = v.rescan(&[reserved.into()]).unwrap().unwrap();
        let source = v.read("A.md").unwrap();
        assert!(v.conflict_copy(&source, "\u{feff}bad").is_err());
        assert!(v.conflict_copy(&source, "bad\r\n").is_err());
        assert_eq!(
            v.conflict_copy(&source, "ok").unwrap().path,
            "A — копия 2.md"
        );
        assert!(!d.path().join(reserved).exists());
    }
}
