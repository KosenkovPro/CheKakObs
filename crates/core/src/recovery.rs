use super::*;
use std::time::SystemTime;
mod browser;
mod interval;
pub use interval::{SnapshotClock, SnapshotInterval};
mod draft_status;
pub use draft_status::{DraftComparison, DraftDiskState, DraftReport};
mod replacements;
pub use replacements::StagingKind;
mod external;
pub use external::{ExternalBase, ExternalRefresh};

pub(super) fn publish_snapshot(
    history: &Path,
    rev: &str,
    extension: &str,
    bytes: &[u8],
) -> Result<fs::File> {
    let mut copy = tempfile::Builder::new()
        .prefix(&format!("{rev}-"))
        .suffix(".part")
        .tempfile_in(history)
        .map_err(|e| storage_error(HISTORY, e))?;
    write_data(copy.as_file_mut(), bytes)
        .and_then(|_| sync_data(copy.as_file()))
        .map_err(|e| storage_error(HISTORY, e))?;
    if !access::matches_bytes(&copy.reopen().map_err(err)?, bytes)? {
        return Err("Ошибка записи истории".into());
    }
    let snapshot = copy.path().with_extension(extension);
    copy.persist_noclobber(&snapshot)
        .map_err(|e| storage_error(HISTORY, e.error))?;
    let saved = access::pinned_copy(&snapshot)?;
    if !access::matches_bytes(&saved, bytes)? {
        return Err("Опубликованный снимок истории изменился. Сохранение отменено".into());
    }
    Ok(saved)
}
pub use browser::{RecoveryCatalog, RecoveryChanges, RecoveryPreview, RecoveryVersion};

/// Only generated names may be shortened. Preserve the folder, suffix and
/// extension on filesystems counting UTF-8 bytes or UTF-16 code units.
fn numbered_copy(stem: &str, suffix: &str) -> Result<String> {
    use unicode_segmentation::UnicodeSegmentation;
    let split = stem.rfind('/').map_or(0, |i| i + 1);
    let (parent, leaf) = stem.split_at(split);
    let room = 255usize
        .min(4096usize.saturating_sub(parent.len()))
        .saturating_sub(suffix.len());
    let mut end = leaf.len();
    if end > room {
        end = leaf
            .grapheme_indices(true)
            .map(|(i, cluster)| i + cluster.len())
            .take_while(|&n| n <= room)
            .last()
            .unwrap_or(0);
    }
    let short = if end == leaf.len() {
        leaf
    } else {
        leaf[..end].trim_end_matches([' ', '.'])
    };
    if short.is_empty() {
        return Err("Для копии нужно более короткое имя или путь".into());
    }
    Ok(format!("{parent}{short}{suffix}"))
}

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

// Older releases used tempfile's six random characters without a path
// prefix. Accept only that exact layout, never arbitrary profile files.
fn legacy_staging(path: &Path) -> bool {
    path.file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("writing-"))
        .is_some_and(|id| id.len() == 6 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
}

impl Snapshot {
    pub fn interrupted(&self) -> bool {
        self.draft
            && (legacy_staging(&self.source)
                || self
                    .source
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name.get(64..)
                            .is_some_and(|tail| tail.starts_with("-pending-"))
                    }))
    }

    pub fn version_label(&self, lang: crate::UiLanguage) -> &'static str {
        if self.interrupted() {
            lang.text("Прерванная запись", "Interrupted draft")
        } else if self.draft {
            lang.text("Черновик", "Draft")
        } else {
            lang.text("Версия", "Version")
        }
    }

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
                    date: date
                        .map(|d| d.strftime("%d.%m.%Y").to_string())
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

/// Keeps the last verified copy of a closed editor alive through a workspace
/// replacement. It may be the source itself or a private recovery record.
#[must_use]
pub struct ParkedNoteGuard {
    note: String,
    pin: RecoveryPin,
}

impl ParkedNoteGuard {
    /// Repeat at the session boundary after saving the layout or pinning other notes.
    pub fn verify(&self) -> Result<()> {
        self.pin
            .verify()
            .map_err(|reason| format!("{} · {reason}", self.note))
    }
}

/// Verified on-disk recovery record held during an editor handoff.
pub type PinnedDraft = RecoveryPin;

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
        use std::io::ErrorKind;
        let meta = match self.source.symlink_metadata() {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(storage_error(DRAFT, e)),
        };
        if !meta.is_file() || meta.len() != self.record_size {
            return Ok(false);
        }
        let guard = RecoveryPin::open(&self.source)?;
        let matches = self.matches_record(&guard.file)?;
        guard.verify()?;
        Ok(matches)
    }

    fn matches_record(&self, file: &fs::File) -> Result<bool> {
        use std::io::Read;
        let mut hash = blake3::Hasher::new();
        hash.update_reader(file.take(self.record_size + 1))
            .map_err(|e| storage_error(DRAFT, e))?;
        Ok(hash.finalize() == self.record_digest)
    }

    pub fn clear(self) -> Result<()> {
        self.clear_if(|| Ok(()))
    }

    fn clear_if(&self, check: impl FnOnce() -> Result<()>) -> Result<()> {
        let changed = "Черновик изменился или исчез. Удаление отменено";
        #[cfg(windows)]
        return access::remove_verified(&self.source, |file| {
            if !self.matches_record(file)? {
                return Err(changed.into());
            }
            check()
        });
        #[cfg(not(windows))]
        {
            // Do not move an already displaced record even temporarily.
            // Recheck the isolated bytes below to cover changes after this read.
            if !self.intact()? {
                return Err(changed.into());
            }
            // Isolate under another discoverable draft name. If a replacement
            // arrives during the final check it must not be unlinked.
            let prefix = self
                .source
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.split_once('-'))
                .map(|(key, _)| key)
                .ok_or("Недопустимое имя черновика")?;
            let isolated = self
                .source
                .with_file_name(format!("{prefix}-saved-{:032x}.json", fastrand::u128(..)));
            access::staged_remove(&self.source, &isolated, None, |file| {
                #[cfg(unix)]
                let stamp = access::change_stamp(file)?;
                if !self.matches_record(file)? {
                    return Err(changed.into());
                }
                check()?;
                #[cfg(unix)]
                if stamp != access::change_stamp(file)? {
                    return Err(changed.into());
                }
                Ok(())
            })
        }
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
    // A pre-publication record from an older client has no filename key.
    // Reserve its declared note even when the last write was truncated.
    // This bounded header hint never authorizes a read or a restore.
    pub(super) fn legacy_staging_note(&self, source: &Path) -> Option<String> {
        if !legacy_staging(source) || source.parent()? != self.draft_dir().ok()? {
            return None;
        }
        let path = Self::draft_path_hint(access::pinned_copy(source).ok()?)?;
        self.validate_note_path(&path).ok()?;
        Some(path)
    }

    fn draft_path_hint(file: fs::File) -> Option<String> {
        use std::io::Read;
        let mut reader = std::io::BufReader::new(file.take(6 * 4096 + 64));
        let mut header = [0; 8];
        reader.read_exact(&mut header).ok()?;
        if &header != br#"{"path":"# {
            return None;
        }
        serde_json::Deserializer::from_reader(reader)
            .into_iter::<String>()
            .next()?
            .ok()
    }

    #[cfg(any(windows, target_os = "macos", test))]
    fn read_draft(&self, source: &Path) -> Result<StoredDraft> {
        self.pinned_draft(source).map(|(draft, _)| draft)
    }
    fn pinned_draft(&self, source: &Path) -> Result<(StoredDraft, fs::File)> {
        self.pinned_draft_limit(source, u64::MAX)
    }
    fn pinned_draft_limit(&self, source: &Path, limit: u64) -> Result<(StoredDraft, fs::File)> {
        self.held_draft(source, limit)
            .map(|(record, pin)| (record, pin.file))
    }

    fn held_draft(&self, source: &Path, limit: u64) -> Result<(StoredDraft, RecoveryPin)> {
        if source.parent() != Some(&self.draft_dir()?)
            || !source.symlink_metadata().map_err(err)?.is_file()
        {
            return Err("Недоступный черновик".into());
        }
        let (bytes, file) = access::read_held(source, limit)?;
        let record: StoredDraft = serde_json::from_slice(&bytes).map_err(err)?;
        if self.revision(&record.path, record.raw.as_bytes()) != record.rev {
            return Err("Повреждённый черновик".into());
        }
        if legacy_staging(source) {
            // The revision covers the vault root, exact relative path and raw
            // bytes. Validate the recovered path before presenting any action.
            self.validate_note_path(&record.path)?;
        } else if !source
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(&hash(record.path.as_bytes()))
        {
            return Err("Повреждённый черновик".into());
        }
        Ok((record, file))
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
        self.check_draft_owner(original, &draft)?;
        let published = RecoveryPin::open(&self.checked(copy)?)?;
        let (saved, guard) = self.held_draft(&draft.source, draft.record_size)?;
        if saved.path != original
            || blake3::hash(saved.raw.as_bytes()) != draft.digest
            || self.revision(copy, saved.raw.as_bytes()) != revision
            || self.changed(copy, revision)
        {
            return Err("Копия или черновик изменились".into());
        }
        guard.verify()?;
        drop(guard);
        published.verify()?;
        draft.clear_if(|| {
            if self.changed(copy, revision) {
                return Err("Копия изменилась. Черновик сохранён".into());
            }
            published.verify()
        })
    }

    /// A successful write can become stale before the editor receives it.
    /// Keep ownership on a disk conflict. A cleanup warning instead means
    /// the note is current but the old record could not be retired.
    pub fn retire_checkpoint(
        &self,
        note: &Note,
        slot: &mut Option<Draft>,
    ) -> Result<Option<String>> {
        use std::io::Read;
        let Some(draft) = slot.as_ref() else {
            return Ok(None);
        };
        self.check_draft_owner(&note.path, draft)?;
        let published = RecoveryPin::open(&self.checked(&note.path)?)?;
        let limit = (note.text.len() as u64).saturating_mul(2).saturating_add(3);
        let mut digest = self.revision_hasher(&note.path);
        digest
            .update_reader((&published.file).take(limit.saturating_add(1)))
            .map_err(err)?;
        if digest.finalize().to_hex().as_str() != note.rev {
            return Err(format!("Файл изменился извне · {}", note.path));
        }
        published.verify()?;
        let warning = draft.clear_if(|| published.verify()).err();
        // Keep ownership if a late change prevented checkpoint retirement.
        if warning.is_some() {
            published.verify()?;
        }
        *slot = None;
        Ok(warning)
    }

    /// Check the exact published bytes without changing a live checkpoint.
    pub fn verify_draft(&self, path: &str, draft: &Draft) -> Result<bool> {
        self.check_draft_owner(path, draft)?;
        draft.intact()
    }

    fn check_draft_owner(&self, path: &str, draft: &Draft) -> Result<()> {
        if draft.source.parent() != Some(&self.draft_dir()?)
            || !draft
                .source
                .file_name()
                .is_some_and(|s| s.to_string_lossy().starts_with(&hash(path.as_bytes())))
        {
            return Err("Черновик не относится к этой заметке".into());
        }
        Ok(())
    }

    pub fn drafts(&self) -> Result<Vec<Snapshot>> {
        Ok(self.draft_listing(|| false)?.entries)
    }
    pub fn draft_listing(&self, cancelled: impl Fn() -> bool) -> Result<RecoveryListing<Snapshot>> {
        self.scan_drafts(None, HistoryQuery::All, &cancelled, u64::MAX)
    }
    fn list_drafts(
        &self,
        filter: Option<&str>,
        query: HistoryQuery,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Vec<Snapshot>> {
        Ok(self
            .scan_drafts(filter, query, cancelled, u64::MAX)?
            .entries)
    }
    fn scan_drafts(
        &self,
        filter: Option<&str>,
        query: HistoryQuery,
        cancelled: &impl Fn() -> bool,
        record_limit: u64,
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
            let legacy = legacy_staging(&source);
            if !legacy
                && (!item.file_name().to_string_lossy().starts_with(&prefix)
                    || source.extension().is_none_or(|x| x != "json"))
            {
                continue;
            }
            let Ok((r, pinned)) = self.pinned_draft_limit(&source, record_limit) else {
                // A legacy staging name alone cannot identify a filtered note.
                if !legacy || filter.is_none() {
                    skipped += 1;
                }
                continue;
            };
            if filter.is_some_and(|p| p != r.path) {
                continue;
            }
            let modified = match pinned.metadata().and_then(|m| m.modified()) {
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
        let (raw, _source) = self.pinned_draft_bytes(&s.path, s)?;
        let name = if self.destination(&s.path).is_ok() {
            s.path.as_str()
        } else {
            let name = s.path.rsplit('/').next().ok_or("Нет имени")?;
            self.destination(name)?;
            name
        };
        self.free_copy(name, &raw)
    }
    fn pinned_draft_bytes(&self, path: &str, s: &Snapshot) -> Result<(String, fs::File)> {
        let (r, file) = self.pinned_draft(&s.source)?;
        if r.path != path || Some(&r.rev) != s.rev.as_ref() {
            return Err("Черновик изменился. Обновите список".into());
        }
        Ok((r.raw, file))
    }
    fn missing_original(&self, path: &str) -> bool {
        self.missing.contains(path) && self.confirmed_absent(path, true)
    }

    /// The index can suggest a different spelling, never authorize a write.
    pub fn case_replacement_hint(&self, original: &str) -> Option<String> {
        if !self.missing.contains(original) || self.paths.contains(original) {
            return None;
        }
        self.paths.lookup(original)
    }

    fn moved_source_current(&self, original: &str, destination: &str) -> bool {
        if self.missing_original(original) {
            return true;
        }
        self.case_replacement_hint(original).as_deref() == Some(destination)
            && self.validate_note_path(original).is_ok()
            && self.validate_note_path(destination).is_ok()
            && self.checked(destination).is_ok()
            && self.same_entry_alias(original, destination)
    }

    /// A differently spelled path that still opens is only an alias if both
    /// spellings identify the same regular file with exactly one directory
    /// entry. A folded key alone cannot distinguish two files on Linux.
    pub(crate) fn same_entry_alias(&self, original: &str, destination: &str) -> bool {
        if original == destination
            || crate::file_paths::key(original) != crate::file_paths::key(destination)
            || self.validate_entry_path(original).is_err()
            || self.validate_entry_path(destination).is_err()
            || !matches!(access::plain_directory(&self.root), Ok(true))
        {
            return false;
        }
        let plain = |relative: &str| {
            let mut path = self.root.clone();
            let mut parts = relative.split('/').peekable();
            while let Some(component) = parts.next() {
                path.push(component);
                let m = path.symlink_metadata().ok()?;
                let ordinary = if parts.peek().is_some() {
                    m.is_dir()
                } else {
                    m.is_file()
                };
                if m.is_symlink() || !ordinary {
                    return None;
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                    if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                        return None;
                    }
                }
            }
            Some(path)
        };
        let (Some(old), Some(current)) = (plain(original), plain(destination)) else {
            return false;
        };
        // The caller may already be holding the reviewed target open with
        // write access. Request read access and allow that existing handle.
        #[cfg(windows)]
        let opened = {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
            if old.canonicalize().ok().as_ref() != Some(&current) {
                return false;
            }
            fs::File::options()
                .read(true)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&current)
        };
        #[cfg(not(windows))]
        let opened = access::external_input(&current);
        let Ok(file) = opened else {
            return false;
        };
        crate::reader::unique(&file)
            && same_file::Handle::from_file(file).is_ok_and(|handle| {
                same_file::Handle::from_path(&old).is_ok_and(|alias| alias == handle)
                    && same_file::Handle::from_path(&current).is_ok_and(|now| now == handle)
            })
    }

    /// Compare the already loaded alternate revision, including BOM and line endings.
    /// The actual reconnect always reopens the file and checks both paths again.
    pub fn reconnect_match(&self, base: &Note, alternate: &Note) -> bool {
        if base.path == alternate.path || !self.moved_source_current(&base.path, &alternate.path) {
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
        let Ok(raw) = base.encoded(&base.text) else {
            return matches;
        };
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
                && let Ok(input) = access::external_input(&file)
                && matches!(access::matches_bytes(&input, raw.as_bytes()), Ok(true))
            {
                matches.push((path.clone(), self.revision(path, raw.as_bytes())));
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
        self.hold_reconnect(base, path, expected, dirty)
            .map(|(note, _)| note)
    }

    /// Keep the reviewed destination stable through layout persistence and
    /// the editor handoff. A dirty editor must be able to save this file.
    pub fn hold_reconnect(
        &self,
        base: &Note,
        path: &str,
        expected: &str,
        dirty: bool,
    ) -> Result<(Note, impl Sized + use<>)> {
        let target = self.checked(path)?;
        let input = if dirty {
            access::final_input(&target)?
        } else {
            access::external_input(&target)?
        };
        let raw = base.encoded(&base.text)?;
        if self.revision(&base.path, raw.as_bytes()) != base.rev
            || self.revision(path, raw.as_bytes()) != expected
            || !access::matches_bytes(&input, raw.as_bytes())?
            || self.checked(path)? != target
            || same_file::Handle::from_file(input.try_clone().map_err(err)?).map_err(err)?
                != same_file::Handle::from_path(&target).map_err(err)?
            || !self.moved_source_current(&base.path, path)
        {
            return Err("Исходный путь или выбранный файл изменился. Обновите сравнение".into());
        }
        let next = Self::decode_note(path, &raw, expected.to_owned())?;
        Ok((next, input))
    }

    /// The watcher can lag behind a deletion or replacement. Never write the
    /// cached base back into the vault while leaving a read-only mirror.
    pub fn pin_parked_note(&self, n: &Note, slot: &mut Option<Draft>) -> Result<ParkedNoteGuard> {
        let parked = |pin| ParkedNoteGuard {
            note: n.path.clone(),
            pin,
        };
        if let Ok(path) = self.review_path(&n.path)
            && let Ok(pin) = self.hold_note_at(n, &path)
        {
            return Ok(parked(pin));
        }
        let raw = n.encoded(&n.text)?;
        if self.revision(&n.path, raw.as_bytes()) != n.rev {
            return Err("Исходную версию нельзя восстановить без изменения байтов".into());
        }
        // A missing, damaged or unrelated slot is not ours to replace.
        // Reuse a matching record under its read guard, otherwise publish
        // independently and leave the previous slot intact on failure.
        if let Some(old) = slot.as_ref()
            && old.revision() == n.rev
            && self.check_draft_owner(&n.path, old).is_ok()
            && let Ok((saved, pin)) = self.held_draft(&old.source, old.record_size)
            && saved.path == n.path
            && saved.rev == n.rev
            && saved.raw == raw
        {
            return Ok(parked(pin));
        }
        let mut fresh = None;
        let draft = self.pin_encoded_buffer(n, &raw, &mut fresh)?;
        *slot = fresh;
        Ok(parked(draft))
    }

    /// Re-read even a cached checkpoint before detaching its editor.
    pub fn preserve_buffer(&self, n: &Note, text: &str, slot: &mut Option<Draft>) -> Result<()> {
        self.preserve_buffer_pinned(n, text, slot).map(drop)
    }
    pub fn preserve_buffer_pinned(
        &self,
        n: &Note,
        text: &str,
        slot: &mut Option<Draft>,
    ) -> Result<PinnedDraft> {
        self.pin_encoded_buffer(n, &n.encoded(text)?, slot)
    }
    fn pin_encoded_buffer(
        &self,
        n: &Note,
        raw: &str,
        slot: &mut Option<Draft>,
    ) -> Result<PinnedDraft> {
        self.checkpoint(&n.path, raw, slot)?;
        let d = slot.as_ref().ok_or("Нет черновика")?;
        let (saved, guard) = self.held_draft(&d.source, d.record_size)?;
        if saved.path != n.path || saved.raw != raw || saved.rev != d.revision {
            return Err("Черновик изменился".into());
        }
        guard.verify()?;
        Ok(guard)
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
            if old.digest == digest && matches!(old.intact(), Ok(true)) {
                return Ok(());
            }
        }
        fs::create_dir_all(&dir).map_err(|e| storage_error(DRAFT, e))?;
        // The temporary record already reserves the path and remains
        // discoverable on a crash before persist_noclobber. Windows pinned
        // readers cannot see partial bytes while the writer is alive.
        let staging = format!("{prefix}-pending-");
        let mut tmp = tempfile::Builder::new()
            .prefix(&staging)
            .suffix(".json")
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
        let staged = tmp.reopen().map_err(|e| storage_error(DRAFT, e))?;
        if !access::matches_bytes(&staged, &data)? {
            return Err("Не удалось подтвердить содержимое нового черновика".into());
        }
        drop(staged);
        // Keep the stable record name for history comparisons when possible.
        // An unreadable, displaced or locked record must not prevent a new
        // checkpoint. Report the failure only after publishing the new slot.
        let publish_separately = |tmp: tempfile::NamedTempFile| -> Result<PathBuf> {
            let tail = tmp
                .path()
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix(&staging))
                .ok_or("Недопустимое имя временного черновика")?;
            let target = dir.join(format!("{prefix}-writing-{tail}"));
            tmp.persist_noclobber(&target)
                .map_err(|e| storage_error(DRAFT, e.error))?;
            Ok(target)
        };
        #[cfg(windows)]
        let (source, warning) = {
            let published = publish_separately(tmp)?;
            let current = access::draft_handle(&published)?;
            if !access::matches_bytes(&current, &data)? {
                return Err("Не удалось подтвердить опубликованный черновик".into());
            }
            if let Some(old) = slot.as_ref() {
                // Both names are discoverable after a crash. Remove the old
                // object only after the new one is durable, verified and held.
                let restored = old
                    .clear_if(|| Ok(()))
                    .and_then(|()| access::rename_verified(&current, &old.source));
                match restored {
                    Ok(()) => (old.source.clone(), None),
                    Err(message) => (published, Some(message)),
                }
            } else {
                (published, None)
            }
        };
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "android"))]
        let (source, warning) = {
            use rustix::fs::{CWD, RenameFlags, renameat_with};
            let published = publish_separately(tmp)?;
            let current = RecoveryPin::open(&published)?;
            if !access::matches_bytes(&current.file, &data)? {
                return Err("Не удалось подтвердить опубликованный черновик".into());
            }
            current.verify()?;
            if let Some(old) = slot.as_ref() {
                let restored = old.clear_if(|| current.verify()).and_then(|()| {
                    current.verify()?;
                    renameat_with(
                        CWD,
                        published.as_path(),
                        CWD,
                        old.source.as_path(),
                        RenameFlags::NOREPLACE,
                    )
                    .map_err(err)
                });
                match restored {
                    Ok(()) => {
                        access::unique_input(&old.source, &current.file)?;
                        (old.source.clone(), None)
                    }
                    Err(reason) => (published, Some(reason)),
                }
            } else {
                (published, None)
            }
        };
        #[cfg(not(any(
            windows,
            target_os = "linux",
            target_os = "macos",
            target_os = "android"
        )))]
        let (source, warning) = match slot.as_ref() {
            None => (publish_separately(tmp)?, None),
            Some(old) => match old.intact() {
                Ok(true) => match tmp.persist(&old.source) {
                    Ok(_) => (old.source.clone(), None),
                    Err(e) => (
                        publish_separately(e.file)?,
                        Some(storage_error(DRAFT, e.error)),
                    ),
                },
                Ok(false) => (
                    publish_separately(tmp)?,
                    Some("Запись изменилась или исчезла".into()),
                ),
                Err(e) => (publish_separately(tmp)?, Some(e)),
            },
        };
        *slot = Some(Draft {
            source,
            digest,
            record_digest: blake3::hash(&data),
            record_size: data.len() as u64,
            raw_size: text.len(),
            revision: record.rev,
        });
        if let Some(reason) = warning {
            return Err(format!(
                "Не удалось обновить черновик «{path}» · {reason}. Текущий текст сохранён в отдельном черновике"
            ));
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
    pub(super) fn scan_archive(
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
        self.pinned_archive_entry(path, s, &dir).map(|(raw, _)| raw)
    }
    fn pinned_archive_entry(
        &self,
        path: &str,
        s: &Snapshot,
        dir: &Path,
    ) -> Result<(String, fs::File)> {
        if s.path != path {
            return Err("Чужой снимок".into());
        }
        if s.rev.is_some() {
            return self.pinned_draft_bytes(path, s);
        }
        if s.source.parent() != Some(dir) || !s.source.symlink_metadata().map_err(err)?.is_file() {
            return Err("Чужой снимок".into());
        }
        let (bytes, file) = access::read_pinned(&s.source, u64::MAX)?;
        Ok((String::from_utf8(bytes).map_err(err)?, file))
    }
    fn verified_archive_entry(
        &self,
        path: &str,
        s: &Snapshot,
        dir: &Path,
    ) -> Result<(String, fs::File)> {
        let (raw, file) = self.pinned_archive_entry(path, s, dir)?;
        if let Some(expected) = crate::retention::revision_name(s)
            && self.revision(path, raw.as_bytes()) != expected
        {
            return Err("Содержимое снимка не совпадает с исходной версией".into());
        }
        Ok((raw, file))
    }
    pub fn restore_copy(&mut self, path: &str, s: &Snapshot) -> Result<String> {
        let (raw, _source) = self.verified_archive_entry(path, s, &self.history_dir(path)?)?;
        self.copy_as_new(path, &raw)
    }
    /// Only archived originals can supply a synchronization ancestor. Compare
    /// the digest before decoding, including the original BOM and line endings.
    pub(crate) fn archived_pair_text(&self, path: &str, expected: &str) -> Option<String> {
        use std::io::Read;
        let dir = self.history_dir(path).ok()?;
        let (items, _) = self
            .scan_archive(path, dir.clone(), HistoryQuery::All, || false, Vec::new())
            .ok()?;
        let mut budget = 32_000_000u64;
        for entry in items
            .into_iter()
            .filter(|s| !s.draft && s.bytes <= 2_000_000)
            .take(100)
        {
            if entry.bytes > budget {
                break;
            }
            budget -= entry.bytes;
            if entry.source.parent() != Some(&dir)
                || !entry
                    .source
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.len() == entry.bytes)
            {
                continue;
            }
            let Ok(file) = access::pinned_copy(&entry.source) else {
                continue;
            };
            let mut raw = String::new();
            if file.take(entry.bytes + 1).read_to_string(&mut raw).is_ok()
                && raw.len() as u64 == entry.bytes
                && hash(raw.as_bytes()) == expected
            {
                return Some(raw);
            }
        }
        None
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
        let (raw, _) = self.verified_archive_entry(path, s, &self.history_dir(path)?)?;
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
        let (raw, _source) =
            self.verified_archive_entry(path, &preview.source, &self.history_dir(path)?)?;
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
        self.create_recovery_checked(plan.destination(), "", |vault| plan.check(vault))
    }

    pub fn create(&mut self, path: &str, text: &str) -> Result<()> {
        // Ordinary creation must not adopt a missing editor or a recovery
        // checkpoint. Rename and rollback use their own verified source guards.
        self.create_recovery_checked(path, text, |_| Ok(()))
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
    pub(super) fn create_checked<T>(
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
        self.insert_file(path, crate::bases::TABLE_TEMPLATE, None, |_, _| Ok(()))?;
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
        self.stage_file(
            path,
            text,
            |tmp| {
                if let Some(path) = source {
                    let original = access::writable(path)?;
                    access::compatible(&original, tmp)?;
                    tmp.set_permissions(original.metadata().map_err(err)?.permissions())
                        .map_err(err)?;
                    #[cfg(not(windows))]
                    access::compatible_mode(&original, tmp)?;
                }
                Ok(())
            },
            guard,
        )
    }

    fn stage_file<T>(
        &mut self,
        path: &str,
        text: &str,
        prepare: impl FnOnce(&fs::File) -> Result<()>,
        guard: impl FnOnce(&Self, &Path) -> Result<T>,
    ) -> Result<T> {
        let dest = self.entry_destination(path)?;
        if text.contains('\0') {
            return Err("Недопустимый символ".into());
        }
        let parent = dest.parent().unwrap();
        #[cfg(windows)]
        let _parents = access::pin_parents(&self.root, &dest)?;
        let copy_error = |e| storage_error("новый файл в хранилище", e);
        let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(copy_error)?;
        prepare(tmp.as_file())?;
        write_data(tmp.as_file_mut(), text.as_bytes()).map_err(copy_error)?;
        sync_data(tmp.as_file()).map_err(copy_error)?;
        if !access::matches_bytes(&tmp.reopen().map_err(copy_error)?, text.as_bytes())? {
            return Err("Ошибка записи копии".into());
        }
        #[cfg(unix)]
        let before = access::change_stamp(tmp.as_file())?;
        let claim = guard(self, tmp.path())?;
        // Directory creation, source and recovery checks may yield to another
        // process. Publish only the same file that passed the byte comparison.
        if self.entry_destination(path)? != dest {
            return Err("Изменился путь назначения".into());
        }
        #[cfg(unix)]
        {
            access::unique_input(tmp.path(), tmp.as_file())?;
            if before != access::change_stamp(tmp.as_file())? {
                return Err("Подготовленная копия изменилась".into());
            }
        }
        #[cfg(windows)]
        if !crate::reader::unique(tmp.as_file())
            || !access::matches_bytes(&tmp.reopen().map_err(copy_error)?, text.as_bytes())?
        {
            return Err("Подготовленная копия изменилась".into());
        }
        tmp.persist_noclobber(dest)
            .map_err(|e| copy_error(e.error))?;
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
    /// Check the name without opening or probing any file during a picker render.
    pub fn validate_entry_path(&self, path: &str) -> Result<()> {
        self.validate_note_path(&format!("{path}/check.md"))
    }

    pub(super) fn entry_destination(&self, path: &str) -> Result<PathBuf> {
        self.validate_entry_path(path)?;
        let dest = self.root.join(path);
        let parent = dest.parent().ok_or("Нет папки")?;
        if parent.canonicalize().map_err(err)? != parent || !parent.starts_with(&self.root) {
            return Err("Папка недоступна".into());
        }
        Ok(dest)
    }
    /// Bind the live buffer to the exact bytes created, even if a watcher
    /// immediately replaces the new file before the next autosave.
    /// Keep a published rescue copy stable until the editor adopts it.
    pub fn hold_conflict_copy(&self, copy: &Note) -> Result<RecoveryPin> {
        self.hold_note_at(copy, &self.checked(&copy.path)?)
    }

    fn hold_note_at(&self, copy: &Note, path: &Path) -> Result<RecoveryPin> {
        use std::io::Read;
        let guard = RecoveryPin::open(path)?;
        let mut digest = self.revision_hasher(&copy.path);
        let limit = (copy.text.len() as u64).saturating_mul(2).saturating_add(4);
        digest
            .update_reader((&guard.file).take(limit))
            .map_err(err)?;
        if digest.finalize().to_hex().as_str() != copy.rev {
            return Err("Созданная копия изменилась".into());
        }
        guard.verify()?;
        Ok(guard)
    }

    pub fn conflict_copy(&mut self, source: &Note, text: &str) -> Result<Note> {
        self.write_conflict_copy(source, text, false, |_| Ok(()))
    }

    /// A moved comparison also depends on the old path remaining absent.
    /// This is a preflight only. Publication must repeat the check after staging.
    pub fn review_is_current(
        &self,
        original: &str,
        alternate: Option<&str>,
        expected: &Result<String>,
    ) -> bool {
        match alternate {
            // Equal I/O errors do not establish that the same bytes were reviewed.
            // Only confirmed absence can stand in for a missing revision.
            None if expected.is_err() => {
                self.confirmed_absent(original, true) && &self.review_revision(original) == expected
            }
            None => &self.review_revision(original) == expected,
            Some(path) => {
                expected.is_ok()
                    && self.moved_source_current(original, path)
                    && self.paths.contains(path)
                    && &self.review_revision(path) == expected
            }
        }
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
        let result = self.write_conflict_copy(source, text, false, |v| {
            match expected {
                Ok(rev) => {
                    if let Ok((actual, file)) = v.pinned_review_revision(&source.path)
                        && actual == *rev
                    {
                        return Ok(Some(file));
                    }
                }
                Err(_) if v.review_is_current(&source.path, None, expected) => return Ok(None),
                Err(_) => {}
            }
            stale = true;
            Err("Версия на диске изменилась".into())
        });
        if stale { Ok(None) } else { result.map(Some) }
    }

    /// A failed read or a missing index row is not evidence of deletion.
    /// This diagnostic only checks known notes and never authorizes a write.
    pub fn note_absent(&self, path: &str) -> bool {
        self.confirmed_absent(path, true)
    }

    /// Only a genuinely absent ancestor permits a copy in the vault root.
    /// Permission errors, files in place of directories and redirects do not.
    pub fn missing_copy_folder(&self, path: &str) -> bool {
        self.confirmed_absent(path, false)
    }

    fn confirmed_absent(&self, path: &str, include_file: bool) -> bool {
        if (!self.paths.contains(path) && !self.missing.contains(path))
            || self.validate_note_path(path).is_err()
            || !matches!(access::plain_directory(&self.root), Ok(true))
        {
            return false;
        }
        let mut dir = self.root.clone();
        let mut parts = path.split('/');
        parts.next_back();
        for part in parts {
            dir.push(part);
            match access::plain_directory(&dir) {
                Ok(true) => {}
                Ok(false) => return true,
                Err(_) => return false,
            }
        }
        include_file
            && self
                .root
                .join(path)
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    }

    pub fn reviewed_root_copy(
        &mut self,
        source: &Note,
        text: &str,
        expected: &Result<String>,
    ) -> Result<Option<Note>> {
        let current = |v: &Self| {
            expected.is_err()
                && v.missing_copy_folder(&source.path)
                && v.review_is_current(&source.path, None, expected)
        };
        if !current(self) {
            return Ok(None);
        }
        let mut stale = false;
        let result = self.write_conflict_copy(source, text, true, |v| {
            if !current(v) {
                stale = true;
                return Err("Исходная папка изменилась".into());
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
        if !self.moved_source_current(&source.path, destination)
            || !self.paths.contains(destination)
        {
            return Ok(None);
        }
        let mut template = source.clone();
        template.path = destination.into();
        let mut stale = false;
        let result = self.write_conflict_copy(&template, text, false, |v| {
            if let Ok((actual, file)) = v.pinned_review_revision(destination)
                && actual == expected
                && v.moved_source_current(&source.path, destination)
            {
                return Ok(file);
            }
            stale = true;
            Err("Исходный путь или выбранный файл изменился".into())
        });
        if stale { Ok(None) } else { result.map(Some) }
    }

    pub fn merged_copy(&mut self, source: &Note, text: &str, disk: &str) -> Result<Note> {
        self.reviewed_copy(source, text, &Ok(disk.to_owned()))?
            .ok_or_else(|| "Версия на диске изменилась или недоступна. Обновите сравнение.".into())
    }

    fn write_conflict_copy<T>(
        &mut self,
        source: &Note,
        text: &str,
        in_root: bool,
        guard: impl FnOnce(&Self) -> Result<T>,
    ) -> Result<Note> {
        let raw = source.encoded(text)?;
        if text.contains('\r') || (!source.bom && text.starts_with('\u{feff}')) {
            return Err("Текст изменится при повторном открытии копии".into());
        }
        let path = if in_root {
            let (_, name) = source.path.rsplit_once('/').ok_or("Нет исходной папки")?;
            self.free_copy_checked(name, &raw, guard)?
        } else {
            self.copy_checked(&source.path, &raw, guard)?
        };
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
    fn copy_checked<T>(
        &mut self,
        path: &str,
        text: &str,
        guard: impl FnOnce(&Self) -> Result<T>,
    ) -> Result<String> {
        if !self.paths.contains(path) && !self.missing.contains(path) {
            return Err("Нет такой заметки".into());
        }
        self.free_copy_checked(path, text, guard)
    }
    pub(super) fn free_copy(&mut self, path: &str, text: &str) -> Result<String> {
        self.free_copy_checked(path, text, |_| Ok(()))
    }
    pub(super) fn free_copy_checked<T>(
        &mut self,
        path: &str,
        text: &str,
        guard: impl FnOnce(&Self) -> Result<T>,
    ) -> Result<String> {
        let name = self.free_copy_name(path)?;
        self.create_recovery_checked(&name, text, guard)?;
        Ok(name)
    }

    pub fn duplicate_closed_note(&mut self, path: &str) -> Result<String> {
        if !self.contains_note(path) {
            return Err("Выберите заметку".into());
        }
        let lock = NoteLock::acquire(&self.checked(path)?)?;
        self.duplicate_checked(path, |v, source, bytes| {
            lock.verify_file(source)?;
            let raw = std::str::from_utf8(bytes).map_err(err)?;
            Self::decode_note(path, raw, v.revision(path, bytes))?;
            Ok(())
        })
    }

    pub fn duplicate(&mut self, path: &str, rev: &str) -> Result<String> {
        self.duplicate_checked(path, |v, _, bytes| {
            if v.revision(path, bytes) != rev {
                return Err("Заметка изменилась".into());
            }
            Ok(())
        })
    }

    fn duplicate_checked(
        &mut self,
        path: &str,
        check: impl FnOnce(&Self, &fs::File, &[u8]) -> Result<()>,
    ) -> Result<String> {
        if self.recovery_draft_exists(path)? {
            return Err("Сначала проверьте черновик заметки".into());
        }
        let input = self.checked(path)?;
        let limit = if self.restricted_inputs {
            crate::reader::LIMIT
        } else {
            u64::MAX
        };
        let (bytes, source) = access::read_pinned(&input, limit)?;
        if self.restricted_inputs && !crate::reader::unique(&source) {
            return Err("Не подтверждён файл заметки".into());
        }
        check(self, &source, &bytes)?;
        let raw = std::str::from_utf8(&bytes).map_err(err)?;
        let name = self.free_copy_name(path)?;
        // Compare inherited Windows permissions before writing any note bytes.
        // Keep the original open through publication, including the final
        // destination reservation check. Copy raw BOM, YAML and line endings.
        self.stage_file(
            &name,
            raw,
            |tmp| access::compatible(&source, tmp),
            |v, _| {
                v.require_recovery_name(&name)?;
                if v.recovery_draft_exists(path)? {
                    return Err("Во время копирования появился черновик заметки".into());
                }
                let current = access::pinned_copy(&v.checked(path)?)?;
                if NoteLock::file_key(&current)? != NoteLock::file_key(&source)? {
                    return Err("Исходный файл заменён".into());
                }
                #[cfg(not(windows))]
                if !access::matches_bytes(&current, &bytes)? {
                    return Err("Заметка изменилась".into());
                }
                Ok(current)
            },
        )?;
        self.paths.insert(name.clone());
        Ok(name)
    }

    fn free_copy_name(&self, path: &str) -> Result<String> {
        self.validate_note_path(path)?;
        let stem = &path[..path.len() - 3];
        for i in 1..=10000 {
            let name = numbered_copy(stem, &format!(" — копия {i}.md"))?;
            if self.paths.contains(&name) || !self.recovery_name_free(&name)? {
                continue;
            }
            return Ok(name);
        }
        Err("Не удалось подобрать имя".into())
    }
}

#[cfg(test)]
mod copy_tests {
    use super::*;
    #[test]
    fn generated_copy_names_preserve_folders_and_complete_graphemes() {
        let leaf = "и\u{306}🧭".repeat(31);
        for suffix in [
            " — копия 1.md",
            " (recovered 12).base",
            " (recovered 10000).canvas",
        ] {
            let path = numbered_copy(&format!("Планы/{leaf}"), suffix).unwrap();
            let name = path.strip_prefix("Планы/").unwrap();
            assert!(name.len() <= 255 && name.encode_utf16().count() <= 255);
            let shortened = name.strip_suffix(suffix).unwrap();
            assert!(leaf.starts_with(shortened));
            assert!(shortened.ends_with('🧭') || shortened.ends_with("и\u{306}"));
        }
    }

    #[test]
    fn closed_note_copy_and_trash_preserve_source_and_reject_stale_reviews() {
        let root = tempfile::tempdir().unwrap();
        let name = "Книга.md";
        let path = root.path().join(name);
        let original = "\u{feff}---\r\nkey: '07'\r\n---\r\nПервая 🧭\r\n";
        fs::write(&path, original).unwrap();
        let mut v = Vault::open(root.path()).unwrap();
        let copy = v.duplicate_closed_note(name).unwrap();
        assert_ne!(name, copy);
        assert_eq!(
            fs::read(root.path().join(&copy)).unwrap(),
            original.as_bytes()
        );
        let plan = crate::TreeTrashPlan::review_closed_note(&v, name, || false).unwrap();
        assert!(!plan.is_folder());
        fs::write(&path, "Изменено").unwrap();
        assert!(plan.commit(&mut v).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "Изменено");
        let mut slot = None;
        v.checkpoint(name, "Черновик", &mut slot).unwrap();
        assert!(v.duplicate_closed_note(name).is_err());
        assert!(crate::TreeTrashPlan::review_closed_note(&v, name, || false).is_err());
        let plan = crate::TreeTrashPlan::review_closed_note(&v, &copy, || false).unwrap();
        assert_eq!(plan.commit(&mut v).unwrap(), 1);
        assert!(!root.path().join(&copy).exists());
        assert_eq!(fs::read_to_string(&path).unwrap(), "Изменено");
        assert_eq!(v.deleted().unwrap().len(), 1);
    }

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
    #[cfg(windows)]
    #[test]
    fn draft_name_reclaimed_during_publication_is_not_overwritten() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = "Смена.md";
        fs::write(dir.path().join(path), "disk").unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let mut previous = None;
        let mut published = None;
        v.checkpoint(path, "old", &mut previous).unwrap();
        v.checkpoint(path, "new", &mut published).unwrap();
        let old = previous.unwrap();
        let fresh = published.unwrap();
        let stable = old.source.clone();
        let guard = access::draft_handle(&fresh.source).unwrap();
        assert!(fresh.matches_record(&guard).unwrap());
        old.clear().unwrap();
        let other = StoredDraft {
            path: path.into(),
            raw: "external".into(),
            rev: v.revision(path, b"external"),
        };
        let mut file = fs::File::create_new(&stable).unwrap();
        file.write_all(&serde_json::to_vec(&other).unwrap())
            .unwrap();
        drop(file);
        assert!(access::rename_verified(&guard, &stable).is_err());
        drop(guard);
        assert_eq!(v.read_draft(&stable).unwrap().raw, "external");
        assert_eq!(v.read_draft(&fresh.source).unwrap().raw, "new");
        assert_eq!(
            v.history(path).unwrap().iter().filter(|s| s.draft).count(),
            2
        );
        fresh.clear().unwrap();
        fs::remove_file(stable).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn locked_draft_keeps_both_versions_and_verifies_only_the_current_owner() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("A.md"), "disk").unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let mut slot = None;
        v.checkpoint("A.md", "old", &mut slot).unwrap();
        let original = slot.as_ref().unwrap();
        assert!(v.verify_draft("A.md", original).unwrap());
        assert!(v.verify_draft("B.md", original).is_err());
        let path = original.source.clone();
        let guard = fs::File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&path)
            .unwrap();
        assert!(v.checkpoint("A.md", "new", &mut slot).is_err());
        let fresh = slot.unwrap();
        assert_ne!(fresh.source, path);
        assert!(v.verify_draft("A.md", &fresh).unwrap());
        assert_eq!(v.read_draft(&fresh.source).unwrap().raw, "new");
        drop(guard);
        assert_eq!(v.read_draft(&path).unwrap().raw, "old");
        let published = fresh.source.clone();
        fresh.clear().unwrap();
        assert!(!published.exists());
        fs::remove_file(path).unwrap();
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

    #[cfg(unix)]
    #[test]
    fn parked_session_rechecks_source_and_fallback_before_exit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.md");
        fs::write(&path, "original").unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let note = v.read("A.md").unwrap();
        let mut slot = None;
        let guard = v.pin_parked_note(&note, &mut slot).unwrap();
        guard.verify().unwrap();
        fs::rename(&path, dir.path().join("moved.md")).unwrap();
        fs::write(&path, "external").unwrap();
        assert!(guard.verify().is_err());
        let guard = v.pin_parked_note(&note, &mut slot).unwrap();
        guard.verify().unwrap();
        let saved = slot.as_ref().unwrap().source.clone();
        fs::remove_file(&saved).unwrap();
        assert!(guard.verify().is_err());
        let guard = v.pin_parked_note(&note, &mut slot).unwrap();
        guard.verify().unwrap();
        assert_eq!(
            v.read_draft(&slot.as_ref().unwrap().source).unwrap().raw,
            "original"
        );
        assert_eq!(fs::read(&path).unwrap(), b"external");
        drop(guard);
        slot.unwrap().clear().unwrap();
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn failed_retirement_with_occupied_name_keeps_both_drafts_visible() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("A.md"), "disk").unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let mut first = None;
        let mut second = None;
        v.checkpoint("A.md", "one", &mut first).unwrap();
        v.checkpoint("A.md", "two", &mut second).unwrap();
        let original = first.unwrap();
        let incoming = second.unwrap();
        assert!(
            original
                .clear_if(|| {
                    fs::rename(&incoming.source, &original.source).unwrap();
                    Err("Сеанс изменился".into())
                })
                .is_err()
        );
        assert_eq!(v.read_draft(&original.source).unwrap().raw, "two");
        let records = v.drafts().unwrap();
        let mut bodies = records
            .iter()
            .map(|s| v.read_draft(&s.source).unwrap().raw)
            .collect::<Vec<_>>();
        bodies.sort();
        assert_eq!(bodies, ["one", "two"]);
        for entry in records {
            fs::remove_file(entry.source).unwrap();
        }
    }

    #[test]
    fn parked_note_handoff_keeps_the_exact_base_without_recreating_a_missing_note() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.md");
        let raw = "\u{feff}---\r\nid: 007\r\n---\r\nТекст\r\n";
        fs::write(&path, raw).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let note = v.read("A.md").unwrap();
        let mut slot = None;
        let guard = v.pin_parked_note(&note, &mut slot).unwrap();
        assert!(slot.is_none());
        #[cfg(windows)]
        assert!(fs::OpenOptions::new().write(true).open(&path).is_err());
        drop(guard);

        fs::remove_file(&path).unwrap();
        let guard = v.pin_parked_note(&note, &mut slot).unwrap();
        let file = slot.as_ref().unwrap().source.clone();
        let saved = v.read_draft(&file).unwrap();
        assert_eq!(saved.rev, note.rev);
        assert_eq!(saved.raw, raw);
        assert!(!path.exists());
        #[cfg(windows)]
        assert!(fs::OpenOptions::new().write(true).open(&file).is_err());
        drop(guard);

        fs::write(&path, [0xff, 0xfe]).unwrap();
        fs::remove_file(&file).unwrap();
        drop(v.pin_parked_note(&note, &mut slot).unwrap());
        assert_eq!(
            v.read_draft(&slot.as_ref().unwrap().source).unwrap().raw,
            raw
        );
        assert_eq!(fs::read(&path).unwrap(), [0xff, 0xfe]);
        slot.unwrap().clear().unwrap();
    }

    #[test]
    fn parked_note_handoff_fails_when_no_copy_can_be_verified() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.md");
        fs::write(&path, "original").unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let note = v.read("A.md").unwrap();
        let drafts = v.draft_dir().unwrap();
        fs::create_dir_all(drafts.parent().unwrap()).unwrap();
        // Obstruct only this temporary vault's private recovery directory.
        let blocker = fs::File::create_new(&drafts).unwrap();
        fs::remove_file(&path).unwrap();
        let mut slot = None;
        assert!(v.pin_parked_note(&note, &mut slot).is_err());
        assert!(slot.is_none() && !path.exists());
        drop(blocker);
        fs::remove_file(drafts).unwrap();
        drop(v.pin_parked_note(&note, &mut slot).unwrap());
        slot.unwrap().clear().unwrap();
    }

    #[test]
    fn parked_note_rejects_an_inconsistent_base_before_replacing_a_draft() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.md");
        fs::write(&path, "original").unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let mut note = v.read("A.md").unwrap();
        let mut slot = None;
        v.checkpoint("A.md", "other edits", &mut slot).unwrap();
        let saved = slot.as_ref().unwrap().source.clone();
        fs::write(&path, "external").unwrap();
        note.text.push('!');
        assert!(v.pin_parked_note(&note, &mut slot).is_err());
        assert_eq!(slot.as_ref().unwrap().source, saved);
        note.text.pop();
        drop(v.pin_parked_note(&note, &mut slot).unwrap());
        assert_ne!(slot.as_ref().unwrap().source, saved);
        assert_eq!(v.read_draft(&saved).unwrap().raw, "other edits");
        assert_eq!(fs::read_to_string(path).unwrap(), "external");
        slot.unwrap().clear().unwrap();
        fs::remove_file(saved).unwrap();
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
    #[cfg(windows)]
    #[test]
    fn recovery_holds_verified_history_and_published_note() {
        let d = tempfile::tempdir().unwrap();
        let original = "\u{feff}Версия\r\n";
        let path = "A.md";
        fs::write(d.path().join(path), original).unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        let note = v.read(path).unwrap();
        v.save(path, &note.rev, "Следующая\n").unwrap();
        let snap = v.history(path).unwrap().remove(0);
        let (raw, guard) = v
            .verified_archive_entry(path, &snap, &v.history_dir(path).unwrap())
            .unwrap();
        assert_eq!(raw, original);
        assert!(
            fs::OpenOptions::new()
                .write(true)
                .open(&snap.source)
                .is_err()
        );
        assert!(fs::rename(&snap.source, snap.source.with_extension("tmp")).is_err());
        drop(guard);
        let copy = v.conflict_copy(&note, &note.text).unwrap();
        let destination = d.path().join(&copy.path);
        let held = v.hold_conflict_copy(&copy).unwrap();
        assert!(
            fs::OpenOptions::new()
                .write(true)
                .open(&destination)
                .is_err()
        );
        drop(held);
        fs::write(&destination, &note.text).unwrap();
        assert!(v.hold_conflict_copy(&copy).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn held_copy_detects_identical_replacement_before_adoption() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("A.md"), "old").unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        let note = v.read("A.md").unwrap();
        let copy = v.conflict_copy(&note, "edited").unwrap();
        let pin = v.hold_conflict_copy(&copy).unwrap();
        pin.verify().unwrap();
        let path = d.path().join(&copy.path);
        let moved = d.path().join("moved.md");
        fs::rename(&path, &moved).unwrap();
        fs::copy(moved, path).unwrap();
        assert!(pin.verify().is_err());
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn retiring_a_draft_keeps_a_new_arrival_at_the_original_name() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("A.md"), "old").unwrap();
        let v = Vault::open(d.path()).unwrap();
        let note = v.read("A.md").unwrap();
        let mut slot = None;
        drop(
            v.preserve_buffer_pinned(&note, "edited", &mut slot)
                .unwrap(),
        );
        let draft = slot.unwrap();
        draft
            .clear_if(|| {
                fs::write(&draft.source, b"replacement").unwrap();
                Ok(())
            })
            .unwrap();
        assert_eq!(fs::read(&draft.source).unwrap(), b"replacement");
        fs::remove_file(draft.source).unwrap();
    }

    #[test]
    fn missing_parent_can_be_rescued_only_while_absent() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("Old");
        let path = "Old/A.md";
        let original = "\u{feff}---\r\nkey: '07'\r\n---\r\nТекст\r\n";
        fs::create_dir(&dir).unwrap();
        fs::write(d.path().join(path), original).unwrap();
        fs::write(d.path().join("A — копия 1.md"), "busy").unwrap();
        let v = Vault::open(d.path()).unwrap();
        let note = v.read(path).unwrap();
        fs::rename(&dir, d.path().join("Moved")).unwrap();
        let mut v = v.rescan(&[path.into()]).unwrap().unwrap();
        let disk = v.review_revision(path);
        assert!(v.missing_copy_folder(path));
        let copy = v
            .reviewed_root_copy(&note, &note.text, &disk)
            .unwrap()
            .unwrap();
        assert_eq!(copy.path, "A — копия 2.md");
        assert_eq!(
            fs::read_to_string(d.path().join(copy.path)).unwrap(),
            original
        );
        fs::create_dir(&dir).unwrap();
        assert!(
            v.reviewed_root_copy(&note, &note.text, &disk)
                .unwrap()
                .is_none()
        );
        assert!(!d.path().join("A — копия 3.md").exists());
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
