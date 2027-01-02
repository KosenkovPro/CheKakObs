//! Two local Markdown trees with optional media. Plan first, revalidate before each write.
use super::*;
mod activity;
pub(crate) mod media;
pub mod webdav;
pub use activity::{Batch, Entry, History};

pub fn local_version_time(seconds: u64) -> String {
    i64::try_from(seconds)
        .ok()
        .and_then(|s| jiff::Timestamp::from_second(s).ok())
        .map(|t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}
mod markdown;
mod merge;
mod moves;
pub use moves::MoveHint;
mod move_links;
pub use move_links::{MoveLinkEntry, MoveLinks};
mod progress;
pub use media::{AttachmentPlan, supported as attachment_path};
pub use merge::{Merge, PendingMerge};
pub use progress::{Phase, Progress, Status, SyncState};
use std::collections::BTreeMap;

#[derive(Default, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
struct Base {
    common: BTreeMap<String, String>,
    pending: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    transfers: BTreeMap<String, Transfer>,
}

// A retry is only proposed if a verified source has the intended bytes and
// the destination is still in its pre-write state. No file contents are logged.
#[derive(Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
struct Transfer {
    expected: String,
    // Removal after a confirmed move is never an ordinary retry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    move_to: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    merge: bool,
    // Root order is canonical, independent of which vault opens the pair.
    before: [Option<String>; 2],
}
impl Transfer {
    fn new(expected: String, copies: &[Option<Stamp>; 2], reversed: bool, merge: bool) -> Self {
        let mut before = copies.each_ref().map(|s| s.as_ref().map(|v| v.rev.clone()));
        if reversed {
            before.swap(0, 1);
        }
        Self {
            expected,
            move_to: None,
            before,
            merge,
        }
    }
    fn unchanged(&self, copies: &[Option<Stamp>; 2], reversed: bool) -> bool {
        copies.iter().enumerate().all(|(side, stamp)| {
            let canonical = if reversed { 1 - side } else { side };
            stamp.as_ref().map(|s| &s.rev) == self.before[canonical].as_ref()
        })
    }

    fn source(&self, copies: &[Option<Stamp>; 2], reversed: bool) -> Option<usize> {
        if self.move_to.is_some() {
            return None;
        }
        (0..2).find(|&i| {
            let other = 1 - i;
            digest(&copies[i]) == Some(&self.expected)
                && copies[other].as_ref().map(|s| &s.rev)
                    == self.before[if reversed { i } else { other }].as_ref()
        })
    }
}
impl Base {
    fn prune_transfers(&mut self) {
        self.transfers.retain(|path, _| self.pending.contains(path));
    }
}
#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    digest: String,
    rev: String,
    length: usize,
}
#[derive(Clone, PartialEq, Eq)]
pub struct Row {
    path: String,
    copies: [Option<Stamp>; 2],
    issue: Option<String>,
    conflict: bool,
    known: bool,
    interrupted: bool,
    resume_from: Option<usize>,
    interrupted_merge: bool,
    pending_removal: bool,
    choice: Option<usize>,
    keep: Option<String>,
    merged: Option<String>,
    staged: Option<Box<merge::Staged>>,
    decision: Decision,
    paused: bool,
    movement: Option<MoveHint>,
    staged_move: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Decision {
    Automatic,
    Manual,
    Retained,
    Recheck,
}

impl Row {
    fn confirm_removal(&self, current: &Vault, peer: &Vault, scope: &Scope) -> Result<()> {
        if &Scope::load(current, peer)? != scope {
            return Err("Изменились настройки синхронизации".into());
        }
        for tree in [current, peer] {
            if tree.root.canonicalize().map_err(err)? != tree.root || has_draft(tree, &self.path)? {
                return Err(format!("Проверьте папку и черновики · {}", self.path));
            }
            if self.staged_move {
                let name = &self.movement().ok_or("Обновите сравнение")?.new_path;
                if has_draft(tree, name)? {
                    return Err(format!("Есть черновик · {name}"));
                }
            }
        }
        ensure_missing(peer, &self.path)?;
        ensure_missing(current, &self.path)
    }

    pub fn retained(&self) -> bool {
        self.decision == Decision::Retained
    }
    pub fn needs_recheck(&self) -> bool {
        self.decision == Decision::Recheck
    }
    pub fn manual(&self) -> bool {
        matches!(self.decision, Decision::Manual | Decision::Retained)
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn attachment(&self) -> bool {
        media::supported(&self.path)
    }
    pub fn selected(&self) -> bool {
        !self.paused && (self.choice.is_some() || self.merged.is_some())
    }
    pub fn paused(&self) -> bool {
        self.paused
    }
    pub fn merged(&self) -> Option<&str> {
        self.merged.as_deref()
    }
    pub fn transfer_bytes(&self) -> u64 {
        if self.paused {
            return 0;
        }
        if let Some(data) = &self.merged {
            return 2 * data.len() as u64;
        }
        let Some(i) = self.choice else { return 0 };
        let size = |n: usize| self.copies[n].as_ref().map_or(0, |s| s.length as u64);
        size(i)
            + if self.keep.is_some() {
                2 * size(1 - i)
            } else {
                0
            }
    }
    pub fn interrupted(&self) -> bool {
        self.interrupted
    }
    pub fn interrupted_merge(&self) -> bool {
        self.interrupted_merge
    }
    // A single, explicit retry may revisit a skipped row, but must never
    // replace a staged merge, paused operation, or another selected direction.
    pub fn can_retry_row(&self) -> bool {
        self.interrupted
            && self.issue.is_none()
            && !self.selected()
            && !self.paused
            && self.staged.is_none()
            && self.keep.is_none()
            && self.resume_from.is_some()
    }
    pub fn retry_candidate(&self) -> bool {
        self.decision == Decision::Automatic && self.can_retry_row()
    }
    pub fn resume_from(&self) -> Option<usize> {
        self.resume_from
    }
    pub fn conflict(&self) -> bool {
        self.conflict
    }
    pub fn issue(&self) -> Option<&str> {
        self.issue.as_deref()
    }
    pub fn move_removal_blocked(&self) -> bool {
        self.pending_removal && self.movement.is_none() && self.copies.iter().any(Option::is_none)
    }
    pub fn available(&self, i: usize) -> bool {
        i < 2
            && self.issue.is_none()
            && (self.copies[i].is_some()
                || (self.known && !self.move_removal_blocked() && self.copies[1 - i].is_some()))
    }
    pub fn source(&self) -> Option<usize> {
        self.choice
    }
    pub fn sizes(&self) -> [Option<usize>; 2] {
        self.copies.each_ref().map(|s| s.as_ref().map(|n| n.length))
    }
    pub fn kept(&self) -> Option<&str> {
        self.keep.as_deref()
    }
    pub fn deleting(&self) -> bool {
        !self.paused && self.would_delete()
    }
    pub fn would_delete(&self) -> bool {
        self.choice.is_some_and(|i| self.copies[i].is_none())
    }
    pub fn action(&self) -> &str {
        if self.merged.is_some() {
            return "Объединить в обеих папках";
        }
        if self.keep.is_some() {
            return "Сохранить обе";
        }
        if let Some(reason) = self.issue() {
            return reason;
        }
        match (self.choice, self.would_delete()) {
            (None, _) => "Пропустить",
            (Some(0), true) if self.attachment() => "Удалить во второй · копия в истории",
            (Some(_), true) if self.attachment() => "Удалить в местной · копия в истории",
            (Some(0), true) => "В корзину второй папки",
            (Some(_), true) => "В местную корзину",
            (Some(0), false) => "Местная → вторая",
            (Some(_), false) => "Вторая → местная",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Image,
    Pdf,
    Audio,
    Video,
}

#[derive(Default, Clone, PartialEq, Eq, Debug, Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Selection {
    pub excluded: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub excluded_files: String,
    pub disabled: BTreeSet<MediaKind>,
}
// Normalize comparison keys only. Keep the original spelling for I/O,
// revision journals, encrypted object names and displayed paths.
pub(crate) fn path_key(path: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    // One conservative comparison key for exclusions, collisions and all
    // transports. Keep the original spelling for paths and journal entries.
    if path.is_ascii() {
        return path.to_ascii_uppercase();
    }
    path.nfc()
        .flat_map(char::to_lowercase)
        .flat_map(char::to_uppercase)
        .nfc()
        .collect()
}

/// One confirmed network operation can span several journal transactions,
/// including a Git publish after staging, a move and subsequent link repairs.
/// Keep the exclusion policy stable until the caller finishes all phases.
pub struct TransferScope<'a> {
    local: &'a Vault,
    selection: &'a Selection,
    _lock: fs::File,
}

impl Vault {
    // Separate from the workspace writer: changing unrelated UI preferences
    // must not be blocked by a long transfer. Never wait for another vault.
    pub(super) fn pair_lock(&self) -> Result<fs::File> {
        let dir = self.state_dir("pair-operation", &self.root)?;
        Self::writer(&dir).map_err(|error| {
            format!(
                "Не удалось заблокировать настройки синхронизации. Проверьте другие окна · {error}"
            )
        })
    }

    pub fn transfer_scope<'a>(&'a self, selection: &'a Selection) -> Result<TransferScope<'a>> {
        let lock = self.pair_lock()?;
        let current = self.workspace()?;
        if !current.pairing || current.pair_selection != *selection {
            return Err("Настройки синхронизации изменились. Повторите сравнение".into());
        }
        Ok(TransferScope {
            local: self,
            selection,
            _lock: lock,
        })
    }
}

/// Local rules only. A peer can add further exclusions, and media still
/// require the attachment switch for the specific synchronization session.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PathStatus {
    Markdown,
    Attachment,
    ExcludedFolder,
    ExcludedFile,
    DisabledMedia,
    Unsupported,
}

impl Selection {
    pub fn path_status(&self, path: &str) -> Result<PathStatus> {
        if path.is_empty()
            || path.len() > 4096
            || path.contains('\\')
            || path.chars().any(char::is_control)
            || !path.split('/').all(|part| {
                !part.is_empty() && !part.starts_with('.') && crate::new_vault::windows_name(part)
            })
        {
            return Err("Укажите относительный путь к файлу через /".into());
        }
        let scope = Scope::from_selection(self)?;
        if let Some(reason) = scope.exclusion(path) {
            return Ok(reason);
        }
        Ok(if media::supported(path) {
            PathStatus::Attachment
        } else if path
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("md"))
        {
            PathStatus::Markdown
        } else {
            PathStatus::Unsupported
        })
    }

    pub fn is_empty(&self) -> bool {
        self.excluded.is_empty() && self.excluded_files.is_empty() && self.disabled.is_empty()
    }
    pub fn folders(&self) -> Result<BTreeSet<String>> {
        Self::paths(&self.excluded, false)
    }
    pub fn files(&self) -> Result<BTreeSet<String>> {
        Self::paths(&self.excluded_files, true)
    }
    fn paths(raw: &str, files: bool) -> Result<BTreeSet<String>> {
        let mut names = BTreeSet::new();
        if raw.len() > 16384 {
            return Err("Список исключений синхронизации длиннее 16 КиБ".into());
        }
        if raw.trim().is_empty() {
            return Ok(names);
        }
        for item in raw.split('|') {
            if files && item.contains(['*', '?']) {
                return Err("Укажите точные пути файлов без масок * или ?".into());
            }
            if files && item.trim().ends_with('/') {
                return Err("Для файла укажите полный относительный путь без / в конце".into());
            }
            let path = item.trim().strip_suffix('/').unwrap_or(item.trim());
            if path.contains(['\\', ':'])
                || path.chars().any(char::is_control)
                || path.split('/').any(|p| {
                    p.is_empty() || p.starts_with('.') || p.trim() != p || p.ends_with('.')
                })
            {
                return Err(
                    "Укажите пути через / без скрытых и пустых частей. Разделитель путей — |"
                        .into(),
                );
            }
            names.insert(path_key(path));
        }
        Ok(names)
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    files: BTreeSet<String>,
    folders: BTreeSet<String>,
    disabled: BTreeSet<MediaKind>,
}
impl Scope {
    fn from_selection(selection: &Selection) -> Result<Self> {
        Ok(Self {
            folders: selection.folders()?,
            files: selection.files()?,
            disabled: selection.disabled.clone(),
        })
    }

    fn load(a: &Vault, b: &Vault) -> Result<Self> {
        let left = a.workspace()?.pair_selection;
        let right = b.workspace()?.pair_selection;
        let mut folders = left.folders()?;
        folders.extend(right.folders()?);
        let mut files = left.files()?;
        files.extend(right.files()?);
        Ok(Self {
            files,
            folders,
            disabled: left.disabled.union(&right.disabled).copied().collect(),
        })
    }
    fn excludes(&self, path: &str) -> bool {
        self.exclusion(path).is_some()
    }

    fn exclusion(&self, path: &str) -> Option<PathStatus> {
        if media::category(path).is_some_and(|kind| self.disabled.contains(&kind)) {
            return Some(PathStatus::DisabledMedia);
        }
        if self.folders.is_empty() && self.files.is_empty() {
            return None;
        }
        let key = path_key(path);
        if self.files.contains(&key) {
            return Some(PathStatus::ExcludedFile);
        }
        key.match_indices('/')
            .any(|(i, _)| self.folders.contains(&key[..i]))
            .then_some(PathStatus::ExcludedFolder)
    }
}

/// The same roots and exclusions as a pair scan. No file contents or names
/// are collected by the notification filter.
pub struct WatchScope {
    roots: [PathBuf; 2],
    scope: Scope,
    attachments: bool,
}

impl WatchScope {
    pub fn roots(&self) -> &[PathBuf; 2] {
        &self.roots
    }

    pub fn matches_plan(&self, plan: &Pair) -> bool {
        self.roots == plan.roots && self.scope == plan.scope && self.attachments == plan.attachments
    }

    pub fn includes(&self, relative: &Path, directory: bool) -> bool {
        if relative.as_os_str().is_empty() {
            return true;
        }
        let Some(path) = crate::file_paths::disk_relative(relative) else {
            return false;
        };
        if path.split('/').any(|p| p.starts_with('.') || p.is_empty()) {
            return false;
        }
        if directory {
            return !self.scope.excludes(&format!("{path}/"));
        }
        (relative
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            || (self.attachments && media::supported(&path)))
            && !self.scope.excludes(&path)
    }
}

pub struct Pair {
    reversed: bool,
    scope: Scope,
    excluded: usize,
    roots: [PathBuf; 2],
    dir: PathBuf,
    old: Base,
    next: Base,
    rows: Vec<Row>,
    equal: usize,
    attachments: bool,
}

pub(crate) fn drafts(v: &Vault) -> Result<BTreeSet<String>> {
    let mut keys = BTreeSet::new();
    visit_drafts(v, |key| {
        keys.insert(key.to_owned());
        false
    })?;
    Ok(keys)
}
pub(crate) fn has_draft(v: &Vault, path: &str) -> Result<bool> {
    let wanted = hash(path.as_bytes());
    visit_drafts(v, |key| key == wanted)
}
fn visit_drafts(v: &Vault, mut matches: impl FnMut(&str) -> bool) -> Result<bool> {
    // A corrupt draft still reserves its note. Never ignore it due to a JSON parse error.
    let dir = v.state_dir("drafts", &v.root)?;
    if dir.try_exists().map_err(err)? {
        for entry in fs::read_dir(dir).map_err(err)? {
            let entry = entry.map_err(err)?;
            let name = entry.file_name();
            if let Some(path) = v.legacy_staging_note(&entry.path())
                && matches(&hash(path.as_bytes()))
            {
                return Ok(true);
            }
            if let Some((key, _)) = name.to_string_lossy().split_once('-')
                && entry.path().extension().is_some_and(|ext| ext == "json")
                && matches(key)
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
fn ensure_missing(v: &Vault, path: &str) -> Result<()> {
    let mut dest = v.root.clone();
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        dest.push(part);
        match dest.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Ok(m)
                if parts.peek().is_some()
                    && m.is_dir()
                    && dest.canonicalize().map_err(err)? == dest => {}
            _ => return Err("Путь занят или недоступен".into()),
        }
    }
    Err("Обновите список файлов".into())
}
fn stamp(v: &Vault, path: &str) -> Result<Option<Stamp>> {
    scan_stamp(v, path, None)
}
fn scan_stamp(v: &Vault, path: &str, progress: Option<&Progress>) -> Result<Option<Stamp>> {
    if media::supported(path) {
        return media::stamp(v, path);
    }
    Ok(markdown::inspect(v, path, v.paths.contains(path), false, progress)?.map(|(s, _)| s))
}
fn digest(s: &Option<Stamp>) -> Option<&String> {
    s.as_ref().map(|s| &s.digest)
}

impl Vault {
    pub fn pair_watch_scope(&self, other: &Path, attachments: bool) -> Result<WatchScope> {
        let local = Self::canonical_vault_root(&self.root)?;
        let peer = Self::canonical_vault_root(other)?;
        if local != self.root || peer.starts_with(&local) || local.starts_with(&peer) {
            return Err("Выберите две отдельные папки".into());
        }
        let scope = Scope::load(
            self,
            &Vault {
                root: peer.clone(),
                ..Vault::default()
            },
        )?;
        Ok(WatchScope {
            roots: [local, peer],
            scope,
            attachments,
        })
    }

    pub fn pair(&self, other: &Path) -> Result<Pair> {
        self.pair_with_attachments(other, false)
    }
    pub fn pair_with_attachments(&self, other: &Path, attachments: bool) -> Result<Pair> {
        self.scan_pair(other, attachments, &Progress::default())
    }
    pub fn scan_pair(&self, other: &Path, attachments: bool, progress: &Progress) -> Result<Pair> {
        let local = Vault::open_interruptible(&self.root, || progress.check())?;
        if local.root != self.root {
            return Err("Местная папка изменилась".into());
        }
        let peer = Vault::open_interruptible(other, || progress.check())?;
        Self::compare_opened(&local, &peer, attachments, progress)
    }
    fn compare_opened(
        local: &Vault,
        peer: &Vault,
        attachments: bool,
        progress: &Progress,
    ) -> Result<Pair> {
        progress.check()?;
        if peer.root.starts_with(&local.root) || local.root.starts_with(&peer.root) {
            return Err("Выберите две отдельные папки".into());
        }
        let roots = [local.root.clone(), peer.root.clone()];
        let mut keys = roots
            .each_ref()
            .map(|p| hash(p.as_os_str().as_encoded_bytes()));
        let reversed = keys[0] > keys[1];
        keys.sort();
        let key = keys.join("-");
        let dir = local.state_dir("pairs", Path::new(&key))?;
        if dir != peer.state_dir("pairs", Path::new(&key))? {
            return Err("Недоступен профиль".into());
        }
        let old: Base = preferences::read(&dir)?;
        let mut next = old.clone();
        let scope = Scope::load(local, peer)?;
        let mut excluded = 0;
        next.pending
            .retain(|p| (!attachments && media::supported(p)) || scope.excludes(p));
        let mut rows = Vec::new();
        let mut equal = 0;
        let mut blocked = drafts(local)?;
        blocked.extend(drafts(peer)?);
        let all: BTreeSet<_> = local
            .paths
            .iter()
            .chain(&peer.paths)
            .chain(
                local
                    .assets
                    .iter()
                    .chain(&peer.assets)
                    .filter(|p| attachments && media::supported(p)),
            )
            .chain(old.common.keys())
            .chain(&old.pending)
            .filter(|p| attachments || !media::supported(p))
            .collect();
        let mut directories = BTreeMap::new();
        for folder in local.folders.iter().chain(&peer.folders) {
            progress.check()?;
            let folder = folder.trim_end_matches('/');
            let spelling = directories.entry(path_key(folder)).or_insert(Some(folder));
            if *spelling != Some(folder) {
                *spelling = None;
            }
        }
        let mut names = BTreeSet::new();
        let mut ambiguous = BTreeSet::new();
        for path in &all {
            progress.check()?;
            let key = path_key(path);
            if !names.insert(key.clone()) || directories.contains_key(&key) {
                ambiguous.insert(key);
            }
        }
        // An old common entry may belong to a now-excluded path. Require
        // fresh equality from this scan, including draft and collision checks.
        let mut destinations: BTreeMap<_, _> = old
            .transfers
            .values()
            .filter_map(|t| t.move_to.as_deref().map(|name| (name, false)))
            .collect();
        let total = all.len();
        for (i, path) in all.into_iter().enumerate() {
            progress.check()?;
            if scope.excludes(path) {
                excluded += 1;
                continue;
            }
            progress.update(Phase::Comparing, i, total, path);
            let mut row = Row {
                path: path.clone(),
                copies: [None, None],
                issue: None,
                known: old.common.contains_key(path),
                interrupted: old.pending.contains(path),
                resume_from: None,
                pending_removal: old.pending.contains(path)
                    && old.transfers.get(path).is_some_and(|t| t.move_to.is_some()),
                interrupted_merge: old.pending.contains(path)
                    && old.transfers.get(path).is_some_and(|t| t.merge),
                choice: None,
                keep: None,
                merged: None,
                staged: None,
                decision: Decision::Automatic,
                paused: false,
                movement: None,
                staged_move: false,
                conflict: false,
            };
            let result = (|| -> Result<_> {
                if ambiguous.contains(&path_key(path)) {
                    return Err("Совпадение путей после нормализации Unicode и регистра".into());
                }
                for (end, _) in path.match_indices('/') {
                    let parent = &path[..end];
                    let key = path_key(parent);
                    if names.contains(&key)
                        || directories
                            .get(&key)
                            .is_some_and(|spelling| *spelling != Some(parent))
                    {
                        return Err(format!("Различия в написании или типе папки · {parent}"));
                    }
                }
                if !blocked.is_empty() && blocked.contains(&hash(path.as_bytes())) {
                    return Err("Есть черновик".into());
                }
                Ok([
                    scan_stamp(local, path, Some(progress))?,
                    scan_stamp(peer, path, Some(progress))?,
                ])
            })();
            progress.check()?;
            let copies = match result {
                Ok(c) => c,
                Err(e) => {
                    row.issue = Some(e);
                    if old.pending.contains(path) {
                        next.pending.insert(path.clone());
                    }
                    rows.push(row);
                    continue;
                }
            };
            let a = digest(&copies[0]);
            let b = digest(&copies[1]);
            if a == b {
                if let Some(d) = a {
                    if let Some(verified) = destinations.get_mut(path.as_str()) {
                        *verified = true;
                    }
                    next.common.insert(path.clone(), d.clone());
                    equal += 1
                } else {
                    next.common.remove(path);
                }
                continue;
            }
            let base = old.common.get(path);
            let source = if row.interrupted {
                row.resume_from = old
                    .transfers
                    .get(path)
                    .and_then(|t| t.source(&copies, reversed));
                next.pending.insert(path.clone());
                None
            } else if a == base {
                Some(1)
            } else if b == base {
                Some(0)
            } else {
                None
            };
            row.conflict = source.is_none();
            // A missing file never propagates automatically.
            row.choice = source.filter(|&i| copies[i].is_some());
            row.copies = copies;
            rows.push(row);
        }
        progress.update(Phase::Comparing, total, total, "");
        progress.check()?;
        next.prune_transfers();
        rows.sort_by_key(|r| {
            (
                !r.interrupted,
                !r.conflict,
                r.issue.is_some(),
                r.choice.is_some(),
            )
        });
        moves::detect(&mut rows, &old, &next, reversed, progress)?;
        moves::recover(&mut rows, &old, &next, reversed, &destinations, progress)?;
        Ok(Pair {
            reversed,
            scope,
            excluded,
            roots,
            dir,
            old,
            next,
            rows,
            equal,
            attachments,
        })
    }
}
impl Pair {
    pub fn reconciled(&self) -> usize {
        self.old.pending.len() - self.next.pending.len()
    }
    pub fn deferred(&self) -> usize {
        self.next.pending.len() - self.rows.iter().filter(|r| r.interrupted).count()
    }
    /// Consume the previous in-memory plan only after a successful scan.
    /// Automatic directions always come from the new comparison. A changed
    /// manual choice is held back even if the scanner suggested a direction.
    pub fn retain_choices(&mut self, previous: Pair) -> usize {
        if self.roots != previous.roots || self.dir != previous.dir {
            return 0;
        }
        let mut decisions: BTreeMap<_, _> = previous
            .rows
            .into_iter()
            .filter(|r| r.manual() || r.needs_recheck())
            .map(|r| (r.path.clone(), r))
            .collect();
        for index in 0..self.rows.len() {
            let current = &self.rows[index];
            let Some(old) = decisions.remove(&current.path) else {
                continue;
            };
            let path = &current.path;
            let reusable = old.manual()
                && current.issue.is_none()
                && current.copies == old.copies
                && current.movement == old.movement
                && current.conflict == old.conflict
                && current.interrupted == old.interrupted
                && current.resume_from == old.resume_from
                && self.old.common.get(path) == previous.old.common.get(path)
                && self.old.transfers.get(path) == previous.old.transfers.get(path)
                && old.choice.is_none_or(|i| current.available(i));
            // Recheck the conflict-copy name against the new directory listing.
            let reusable = reusable && (old.keep.is_none() || self.keep_both(index).is_ok());
            let row = &mut self.rows[index];
            if reusable {
                row.choice = old.choice;
                row.paused = old.paused;
                row.staged_move = old.staged_move;
                row.merged = old.merged;
                row.staged = old.staged;
                row.decision = Decision::Retained;
            } else {
                row.choice = None;
                row.keep = None;
                row.merged = None;
                row.staged = None;
                row.decision = Decision::Recheck;
            }
        }
        // Files now equal or outside the active scope are absent from this scan.
        decisions.len()
    }
    pub fn retry_row(&mut self, index: usize) -> bool {
        let Some(row) = self.rows.get(index).filter(|r| r.can_retry_row()) else {
            return false;
        };
        self.choose(index, row.resume_from);
        true
    }
    pub fn select_retries(&mut self) -> usize {
        let mut count = 0;
        for row in &mut self.rows {
            if row.retry_candidate() {
                row.choice = row.resume_from;
                row.decision = Decision::Manual;
                count += 1;
            }
        }
        count
    }
    pub fn excluded(&self) -> usize {
        self.excluded
    }
    pub fn excluded_files(&self) -> usize {
        self.scope.files.len()
    }
    pub fn excluded_folders(&self) -> usize {
        self.scope.folders.len()
    }
    pub fn disabled_media(&self) -> &BTreeSet<MediaKind> {
        &self.scope.disabled
    }
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }
    pub fn equal(&self) -> usize {
        self.equal
    }
    pub fn peer(&self) -> &Path {
        &self.roots[1]
    }
    /// Only changes this plan. Keep the chosen direction, conflict copy and
    /// merge decisions intact, including on a refresh of unchanged inputs.
    pub fn set_paused(&mut self, index: usize, paused: bool) -> bool {
        let Some(row) = self.rows.get_mut(index) else {
            return false;
        };
        if row.issue.is_some() || row.paused == paused || (paused && !row.selected()) {
            return false;
        }
        row.paused = paused;
        row.decision = Decision::Manual;
        true
    }
    pub fn choose(&mut self, index: usize, source: Option<usize>) {
        if let Some(row) = self.rows.get_mut(index)
            && row.issue.is_none()
            && source.is_none_or(|i| row.available(i))
        {
            row.merged = None;
            row.staged = None;
            row.paused = false;
            // A recorded removal cannot be detached from its copy by
            // picking a direction manually instead of using stage_move.
            row.staged_move = row.movement().is_some_and(|h| {
                row.interrupted && row.path == h.old_path && source == Some(h.source)
            });
            row.choice = source;
            row.decision = Decision::Manual;
            row.keep = None
        }
    }
    pub fn keep_both(&mut self, index: usize) -> Result<()> {
        let row = self.rows.get(index).ok_or("Нет строки")?;
        if !row.conflict || row.copies.iter().any(Option::is_none) {
            return Err("Нет двух версий".into());
        }
        let (stem, ext) = row.path.rsplit_once('.').ok_or("Нет расширения")?;
        let name = format!("{stem} (конфликт).{ext}");
        if self.scope.excludes(&name) {
            return Err(format!("Копия исключена из синхронизации · {name}"));
        }
        let key = path_key(&name);
        if self.rows.iter().any(|r| path_key(&r.path) == key)
            || self.next.common.keys().any(|path| path_key(path) == key)
        {
            return Err(format!("Имя занято · {name}"));
        }
        let row = &mut self.rows[index];
        row.merged = None;
        row.staged = None;
        row.paused = false;
        row.choice = Some(0);
        row.keep = Some(name);
        row.decision = Decision::Manual;
        Ok(())
    }
    pub fn can_apply(&self) -> bool {
        (self.old != self.next || self.rows.iter().any(Row::selected)) && !self.move_blocked()
    }
    pub fn compare(&self, index: usize) -> Result<[Option<String>; 2]> {
        let row = self.rows.get(index).ok_or("Нет строки")?;
        if row.issue.is_some() {
            return Err("Недоступно".into());
        }
        if row.attachment() {
            return Ok(row.copies.each_ref().map(|copy| {
                copy.as_ref()
                    .map(|s| format!("Вложение · {} Б\nBLAKE3\n{}", s.length, s.digest))
            }));
        }
        let mut values = [None, None];
        for (i, root) in self.roots.iter().enumerate() {
            if root.canonicalize().map_err(err)? != *root || !root.is_dir() {
                return Err("Папка изменилась".into());
            }
            let v = Vault {
                root: root.clone(),
                ..Vault::default()
            };
            values[i] = Self::verified_at(&v, row, i, row.copies[i].is_some())?;
        }
        Ok(values)
    }
    fn verified(v: &Vault, row: &Row, i: usize) -> Result<Option<String>> {
        Self::verified_at(v, row, i, v.paths.contains(&row.path))
    }
    fn verified_at(v: &Vault, row: &Row, i: usize, present: bool) -> Result<Option<String>> {
        let now = markdown::inspect(v, &row.path, present, true, None)?;
        if now.as_ref().map(|s| &s.0) != row.copies[i].as_ref() {
            return Err(format!("Изменение после просмотра · {}", row.path));
        }
        Ok(now.map(|s| s.1))
    }
    pub fn apply(&self) -> Result<usize> {
        self.apply_with_progress(&Progress::default())
    }
    pub fn apply_with_progress(&self, progress: &Progress) -> Result<usize> {
        self.execute(progress, |_| Ok(()))
    }
    #[cfg(test)]
    fn run(&self, after: impl FnMut(usize) -> Result<()>) -> Result<usize> {
        self.execute(&Progress::default(), after)
    }
    fn checked_trees(&self, progress: &Progress) -> Result<[Vault; 2]> {
        let trees = [
            Vault::open_interruptible(&self.roots[0], || progress.check())?,
            Vault::open_interruptible(&self.roots[1], || progress.check())?,
        ];
        if trees[0].root != self.roots[0] || trees[1].root != self.roots[1] {
            return Err("Папки изменились после просмотра".into());
        }
        let current = Vault::compare_opened(&trees[0], &trees[1], self.attachments, progress)?;
        if current.scope != self.scope
            || current.roots != self.roots
            || current.dir != self.dir
            || current.old != self.old
            || current.next != self.next
            || current.rows.len() != self.rows.len()
            || current.rows.iter().zip(&self.rows).any(|(a, b)| {
                a.path != b.path
                    || a.issue != b.issue
                    || a.copies != b.copies
                    || a.movement != b.movement
            })
        {
            return Err("Папки изменились после просмотра. Обновите список".into());
        }
        Ok(trees)
    }
    fn execute(
        &self,
        progress: &Progress,
        mut after: impl FnMut(usize) -> Result<()>,
    ) -> Result<usize> {
        progress.check()?;
        if self.move_blocked() {
            return Err("Для переноса сначала выберите копирование по новому пути".into());
        }
        if !self.can_apply() {
            return Ok(0);
        }
        let _guard = Vault::writer(&self.dir.join("operation"))?;
        let mut trees = self.checked_trees(progress)?;
        let transfer = progress.transfer_guard(&trees[0])?;
        // Both vaults can be open in other processes or paired with a third
        // directory. Re-read the union after acquiring both nonblocking locks.
        let _policy = [trees[0].pair_lock()?, trees[1].pair_lock()?];
        if Scope::load(&trees[0], &trees[1])? != self.scope {
            return Err("Исключения изменились. Повторите сравнение".into());
        }
        let total = self.rows.iter().filter(|r| r.selected()).count();
        progress.update(Phase::Preparing, 0, total, "");
        let mut journal = self.next.clone();
        for row in self.rows.iter().filter(|r| r.selected()) {
            progress.check()?;
            journal.pending.insert(row.path.clone());
            journal.transfers.remove(&row.path);
            if row.staged_move {
                let hint = row.movement().ok_or("Обновите сравнение")?;
                let expected = digest(&row.copies[1 - hint.source]).ok_or("Нет исходной версии")?;
                let mut transfer =
                    Transfer::new(expected.clone(), &row.copies, self.reversed, false);
                transfer.move_to = Some(hint.new_path.clone());
                journal.transfers.insert(row.path.clone(), transfer);
            } else if let Some(name) = row.kept() {
                // Both copies of the alternate version must exist before
                // replacing the primary. Never offer a blind primary retry.
                let expected = digest(&row.copies[1]).ok_or("Нет второй версии")?.clone();
                journal.transfers.insert(
                    name.to_owned(),
                    Transfer::new(expected, &[None, None], self.reversed, false),
                );
            } else {
                let target = row
                    .merged()
                    .map(|data| hash(data.as_bytes()))
                    .or_else(|| row.choice.and_then(|i| digest(&row.copies[i]).cloned()));
                if let Some(expected) = target {
                    journal.transfers.insert(
                        row.path.clone(),
                        Transfer::new(
                            expected,
                            &row.copies,
                            self.reversed,
                            row.merged().is_some()
                                || (row.interrupted_merge
                                    && row.choice.is_some()
                                    && row.choice == row.resume_from),
                        ),
                    );
                }
            }
        }
        for name in self
            .rows
            .iter()
            .filter(|r| r.selected())
            .filter_map(Row::kept)
        {
            progress.check()?;
            for v in &trees {
                if stamp(v, name)?.is_some() || has_draft(v, name)? {
                    return Err(format!("Имя занято · {name}"));
                }
            }
            journal.pending.insert(name.into());
        }
        transfer.check()?;
        if journal != self.old {
            preferences::store(&self.dir, &self.old, &journal)?
        }
        let mut completed = 0;
        // Unprocessed actions retain their recovery records on a controlled stop.
        let mut next = journal.clone();
        for row in self.rows.iter().filter(|row| row.selected()) {
            if transfer.stopping() {
                break;
            }
            progress.update(Phase::Writing, completed, total, &row.path);
            if let Some(data) = row.merged() {
                let result = Self::write_merge(&trees, row, data)?;
                next.pending.remove(&row.path);
                next.common.insert(row.path.clone(), result);
                completed += 1;
                after(completed)?;
                continue;
            }
            let Some(from) = row.choice else { continue };
            let to = 1 - from;
            let path = &row.path;
            for v in &trees {
                if has_draft(v, path)? || v.root.canonicalize().map_err(err)? != v.root {
                    return Err(format!("Проверьте папку и черновики · {path}"));
                }
            }
            if row.attachment() {
                media::apply(&mut trees, row, from, &self.scope)?;
                if let Some(name) = row.kept() {
                    next.common.insert(
                        name.into(),
                        digest(&row.copies[to]).ok_or("Нет копии")?.clone(),
                    );
                    next.pending.remove(name);
                }
            } else {
                let _kept = if let Some(name) = row.kept() {
                    let other = Self::verified(&trees[to], row, to)?.ok_or("Нет второй версии")?;
                    for v in &mut trees {
                        if has_draft(v, name)? {
                            return Err(format!("Есть черновик · {name}"));
                        }
                        v.create(name, &other)?;
                    }
                    let prior = row.copies[to].as_ref().ok_or("Нет второй версии")?;
                    let copies = Self::hold_copies(&trees, name, prior)?;
                    next.common.insert(name.into(), prior.digest.clone());
                    Some(copies)
                } else {
                    None
                };
                Self::verified(&trees[to], row, to)?;
                let raw = Self::verified(&trees[from], row, from)?;
                match (raw, &row.copies[to]) {
                    (Some(data), old) => {
                        let [left, right] = &mut trees;
                        let (dest, source) = if to == 0 {
                            (left, right)
                        } else {
                            (right, left)
                        };
                        let prior = row.copies[from].as_ref().ok_or("Нет исходной версии")?;
                        let lock = NoteLock::acquire(&source.checked(path)?)?;
                        let guard = markdown::Counterpart::open(
                            source,
                            path,
                            &lock,
                            &prior.digest,
                            prior.length,
                            false,
                        )?;
                        if let Some(old) = old {
                            dest.write_document_guarded(
                                path,
                                &old.rev,
                                None,
                                DocumentKind::Note,
                                |_| Ok(data),
                                |_| guard.verify(dest),
                            )?;
                        } else {
                            for (n, _) in path.match_indices('/') {
                                let folder = &path[..n];
                                if !dest.folders.contains(&path[..=n]) {
                                    dest.create_folder(folder)?
                                }
                            }
                            dest.create_recovery_checked(path, &data, |v| guard.verify(v))?;
                        }
                    }
                    (None, Some(old)) => {
                        let _copies = Self::hold_move_destination(row, &trees)?;
                        let [left, right] = &mut trees;
                        let (dest, peer) = if to == 0 {
                            (left, right)
                        } else {
                            (right, left)
                        };
                        dest.trash_guarded(path, &old.rev, |current| {
                            row.confirm_removal(current, peer, &self.scope)
                        })?;
                    }
                    (None, None) => return Err("Нет файла".into()),
                }
                Self::verified(&trees[from], row, from)?;
                if let Some(name) = row.kept() {
                    next.pending.remove(name);
                }
            }
            if digest(&stamp(&trees[to], path)?) != digest(&row.copies[from]) {
                return Err(format!("Проверьте результат · {path}"));
            }
            next.pending.remove(path);
            if let Some(d) = digest(&row.copies[from]) {
                next.common.insert(path.clone(), d.clone());
            } else {
                next.common.remove(path);
            }
            completed += 1;
            after(completed)?;
        }
        progress.update(Phase::Finishing, completed, total, "");
        next.prune_transfers();
        if next != journal {
            preferences::store(&self.dir, &journal, &next)?
        }
        if completed < total {
            return progress.interrupted();
        }
        Ok(completed)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> (tempfile::TempDir, Vault, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("A");
        let b = temp.path().join("B");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        (temp, Vault::open(&a).unwrap(), b)
    }
    #[test]
    fn pause_survives_reopen_and_invalidates_inflight_batch() {
        let (_temp, local, peer) = sample();
        fs::write(local.root.join("A.md"), "A").unwrap();
        fs::write(local.root.join("B.md"), "B").unwrap();
        let initial = local.sync_state().unwrap();
        let paused = local.set_sync_paused(initial, true).unwrap();
        assert!(
            Vault::open(&local.root)
                .unwrap()
                .sync_state()
                .unwrap()
                .paused
        );
        assert!(local.set_sync_paused(initial, false).is_err());
        assert!(!Vault::open(&peer).unwrap().sync_state().unwrap().paused);
        let plan = local.pair(&peer).unwrap();
        assert!(plan.can_apply());
        assert!(plan.apply().is_err());
        assert_eq!(fs::read_dir(&peer).unwrap().count(), 0);
        let running = local.set_sync_paused(paused, false).unwrap();
        let progress = local.sync_transfer().unwrap();
        let result = plan.execute(&progress, |count| {
            assert_eq!(count, 1);
            let stop = local.set_sync_paused(running, true)?;
            local.set_sync_paused(stop, false)?;
            Ok(())
        });
        assert!(result.is_err());
        assert!(progress.status().stopped);
        assert_eq!(progress.status().done, 1);
        assert_eq!(
            peer.join("A.md").exists() as u8 + peer.join("B.md").exists() as u8,
            1
        );
        assert!(!local.sync_state().unwrap().paused);
    }

    #[test]
    fn late_peer_change_restores_staged_note_verbatim() {
        let (_temp, mut a, _) = sample();
        let raw = "\u{feff}---\r\nkey: yes\r\n---\r\ntext\r\n";
        let path = "Old.md";
        a.create(path, raw).unwrap();
        let rev = a.revision(path, raw.as_bytes());
        let error = a
            .trash_guarded(path, &rev, |tree| {
                assert!(!tree.root.join(path).exists());
                Err("peer changed".into())
            })
            .unwrap_err();
        assert_eq!(error, "peer changed");
        assert_eq!(fs::read(a.root.join(path)).unwrap(), raw.as_bytes());
        assert!(a.paths.contains(path));
    }

    #[cfg(windows)]
    #[test]
    fn both_destinations_exclude_writers_until_retirement() {
        let (_temp, a, b) = sample();
        let trees = [a, Vault::open(&b).unwrap()];
        for name in ["New.md", "New.pdf"] {
            let bytes = b"copy";
            let expected = Stamp {
                digest: hash(bytes),
                rev: String::new(),
                length: bytes.len(),
            };
            for v in &trees {
                fs::write(v.root.join(name), bytes).unwrap();
            }
            let write = |v: &Vault| fs::File::options().write(true).open(v.root.join(name));
            let writer = write(&trees[1]).unwrap();
            assert!(Pair::hold_copies(&trees, name, &expected).is_err());
            drop(writer);
            let held = Pair::hold_copies(&trees, name, &expected).unwrap();
            for v in &trees {
                assert!(write(v).is_err());
                assert!(fs::remove_file(v.root.join(name)).is_err());
            }
            drop(held);
            fs::write(b.join(name), b"edit").unwrap();
            assert!(Pair::hold_copies(&trees, name, &expected).is_err());
        }
    }

    #[test]
    fn projected_links_follow_selected_versions_in_both_folders() {
        let (_t, a, b) = sample();
        for (path, text) in [
            ("Left.md", "left"),
            ("Right.md", "right"),
            ("Index.md", "[[Left]]"),
            ("Other.md", "[[Right]]"),
        ] {
            fs::write(a.root.join(path), text).unwrap();
        }
        a.pair(&b).unwrap().apply().unwrap();
        fs::rename(a.root.join("Left.md"), a.root.join("NewLeft.md")).unwrap();
        fs::rename(b.join("Right.md"), b.join("NewRight.md")).unwrap();
        fs::write(a.root.join("Index.md"), "[[NewLeft]]").unwrap();
        let mut plan = a.pair(&b).unwrap();
        let index = |name: &str| plan.rows().iter().position(|r| r.path() == name).unwrap();
        let (left, right, incoming) = (index("Left.md"), index("Right.md"), index("Index.md"));
        plan.stage_move(left).unwrap();
        plan.stage_move(right).unwrap();
        let report = plan.inspect_plan_links(&Progress::default()).unwrap();
        assert_eq!(report.planned_moves, [1, 1]);
        assert!(
            report
                .entries
                .iter()
                .any(|e| e.side == 0 && e.path == "Other.md" && e.changes == 1)
        );
        assert!(!report.entries.iter().any(|e| e.path == "Index.md"));
        assert!(plan.set_paused(incoming, true));
        let paused = plan.inspect_plan_links(&Progress::default()).unwrap();
        assert!(
            paused
                .entries
                .iter()
                .any(|e| e.side == 1 && e.path == "Index.md" && e.changes == 1)
        );
        assert_eq!(fs::read_to_string(b.join("Index.md")).unwrap(), "[[Left]]");
        assert!(!a.root.join("NewRight.md").exists());
        fs::write(b.join("NewRight.md"), "external").unwrap();
        assert!(plan.inspect_plan_links(&Progress::default()).is_err());
    }

    #[test]
    fn move_link_preview_rebases_relative_links_and_does_not_apply() {
        let (_t, a, b) = sample();
        let raw = "\u{feff}[read](Other.md)\r\n";
        let inbound = "[[Old#Title|see]]\n".repeat(6) + "\n~~~\n[[Old]]\n~~~\n";
        fs::write(a.root.join("Old.md"), raw).unwrap();
        fs::write(a.root.join("Other.md"), "other").unwrap();
        fs::write(a.root.join("Index.md"), &inbound).unwrap();
        a.pair(&b).unwrap().apply().unwrap();
        fs::create_dir(a.root.join("dir")).unwrap();
        fs::rename(a.root.join("Old.md"), a.root.join("dir/New.md")).unwrap();
        let plan = a.pair(&b).unwrap();
        let report = plan.inspect_move(0, &Progress::default()).unwrap();
        assert_eq!(report.scanned, 3);
        assert!(
            report
                .entries
                .iter()
                .any(|e| e.moved_note && e.changes == 1)
        );
        let entry = report
            .entries
            .iter()
            .find(|e| e.path == "Index.md")
            .unwrap();
        assert_eq!(entry.changes, 6);
        assert!(entry.truncated);
        assert_eq!(entry.examples.len(), 4);
        assert!(!b.join("dir").exists());
        assert_eq!(fs::read_to_string(b.join("Old.md")).unwrap(), raw);
        assert_eq!(fs::read_to_string(b.join("Index.md")).unwrap(), inbound);
        let stop = Progress::default();
        stop.stop();
        assert!(plan.inspect_move(0, &stop).is_err());
        fs::write(b.join("Old.md"), "changed").unwrap();
        assert!(plan.inspect_move(1, &Progress::default()).is_err());
    }
    #[test]
    fn attachment_moves_project_embeds_and_archive_old_paths() {
        for source in 0..2 {
            let (_t, a, b) = sample();
            let roots = [&a.root, &b];
            let bytes = b"%PDF-1.7\n\x00\xff";
            let text = "![[Old.pdf]]\n[read](Old.pdf)\n";
            fs::write(a.root.join("Old.pdf"), bytes).unwrap();
            fs::write(a.root.join("Index.md"), text).unwrap();
            a.pair_with_attachments(&b, true).unwrap().apply().unwrap();
            fs::create_dir(roots[source].join("Docs")).unwrap();
            fs::rename(
                roots[source].join("Old.pdf"),
                roots[source].join("Docs/New.pdf"),
            )
            .unwrap();
            let mut plan = a.pair_with_attachments(&b, true).unwrap();
            assert_eq!(plan.rows().len(), 2);
            assert_eq!(plan.rows()[0].path(), "Docs/New.pdf");
            assert!(!plan.rows()[1].selected());
            let preview = plan.inspect_move(1, &Progress::default()).unwrap();
            assert_eq!(
                (preview.scanned, preview.skipped, preview.changes),
                (1, 0, 2)
            );
            assert_eq!(preview.entries[0].path, "Index.md");
            plan.stage_move(0).unwrap();
            assert!(plan.set_paused(0, true));
            assert!(plan.move_blocked());
            assert!(plan.set_paused(0, false));
            let report = plan.inspect_plan_links(&Progress::default()).unwrap();
            assert_eq!(report.planned_moves[1 - source], 1);
            assert_eq!(report.changes, 2);
            assert_eq!(plan.apply(), Ok(2));
            for root in roots {
                assert!(!root.join("Old.pdf").exists());
                assert_eq!(fs::read(root.join("Docs/New.pdf")).unwrap(), bytes);
                assert_eq!(fs::read_to_string(root.join("Index.md")).unwrap(), text);
            }
            let dest = Vault::open(roots[1 - source]).unwrap();
            let versions = dest.recovery_versions("Old.pdf", || false).unwrap();
            assert!(
                dest.preview_recovery(&versions[0])
                    .unwrap()
                    .can_restore_attachment()
            );
        }
    }

    #[test]
    fn attachment_move_never_pairs_an_excluded_endpoint() {
        for excluded in ["Old.png", "New.png"] {
            let (_t, a, b) = sample();
            fs::write(a.root.join("Old.png"), b"original").unwrap();
            a.pair_with_attachments(&b, true).unwrap().apply().unwrap();
            fs::rename(a.root.join("Old.png"), a.root.join("New.png")).unwrap();
            let old = a.workspace().unwrap();
            let mut next = old.clone();
            next.pair_selection.excluded_files = excluded.into();
            a.save_workspace(&old, &next).unwrap();
            let mut plan = a.pair_with_attachments(&b, true).unwrap();
            assert_eq!(plan.rows().len(), 1);
            assert!(plan.rows()[0].movement().is_none());
            assert!(plan.stage_move(0).is_err());
            assert!(!plan.rows()[0].deleting());
            plan.apply().unwrap();
            assert_eq!(fs::read(b.join("Old.png")).unwrap(), b"original");
            assert_eq!(b.join("New.png").exists(), excluded == "Old.png");
        }
    }

    #[test]
    fn attachment_moves_require_same_category_and_intact_destination() {
        let (_t, a, b) = sample();
        fs::write(a.root.join("Old.png"), b"original").unwrap();
        a.pair_with_attachments(&b, true).unwrap().apply().unwrap();
        fs::rename(a.root.join("Old.png"), a.root.join("New.mp3")).unwrap();
        let other = a.pair_with_attachments(&b, true).unwrap();
        assert!(other.rows().iter().all(|r| r.movement().is_none()));
        fs::rename(a.root.join("New.mp3"), a.root.join("New.png")).unwrap();
        let mut plan = a.pair_with_attachments(&b, true).unwrap();
        plan.stage_move(1).unwrap();
        assert!(
            plan.run(|n| {
                if n == 1 {
                    fs::write(b.join("New.png"), b"external").unwrap();
                }
                Ok(())
            })
            .is_err()
        );
        assert_eq!(fs::read(b.join("Old.png")).unwrap(), b"original");
        assert_eq!(fs::read(b.join("New.png")).unwrap(), b"external");
    }

    #[test]
    fn move_requires_verified_copy_in_both_directions() {
        for source in 0..2 {
            let (_t, a, b) = sample();
            let paths = [&a.root, &b];
            let bytes = "\u{feff}---\r\nid: 007\r\n---\r\nТекст\r\n";
            fs::write(a.root.join("Old.md"), bytes).unwrap();
            a.pair(&b).unwrap().apply().unwrap();
            fs::create_dir(paths[source].join("dir")).unwrap();
            fs::rename(
                paths[source].join("Old.md"),
                paths[source].join("dir/New.md"),
            )
            .unwrap();
            let mut plan = a.pair(&b).unwrap();
            assert_eq!(plan.rows().len(), 2);
            assert_eq!(plan.rows()[0].path(), "dir/New.md");
            assert_eq!(plan.rows()[1].movement().unwrap().source, source);
            assert!(!plan.rows()[1].selected());
            plan.stage_move(source).unwrap();
            assert!(plan.set_paused(0, true));
            assert!(plan.move_blocked());
            assert!(plan.apply().is_err());
            assert!(paths[1 - source].join("Old.md").exists());
            assert!(plan.set_paused(0, false));
            let mut fresh = a.pair(&b).unwrap();
            fresh.retain_choices(plan);
            assert!(fresh.rows()[1].staged_move());
            assert_eq!(fresh.apply(), Ok(2));
            for root in paths {
                assert!(!root.join("Old.md").exists());
                assert_eq!(fs::read_to_string(root.join("dir/New.md")).unwrap(), bytes);
            }
        }
    }

    #[test]
    fn interrupted_batch_recovers_uncopied_move_and_never_retries_deletion() {
        for reverse in [false, true] {
            let (_t, a, b) = sample();
            for name in ["A", "B"] {
                fs::write(a.root.join(format!("{name}.md")), name).unwrap();
            }
            a.pair(&b).unwrap().apply().unwrap();
            for name in ["A", "B"] {
                fs::rename(
                    a.root.join(format!("{name}.md")),
                    a.root.join(format!("{name}2.md")),
                )
                .unwrap();
            }
            let mut plan = a.pair(&b).unwrap();
            for name in ["A.md", "B.md"] {
                let i = plan.rows().iter().position(|r| r.path() == name).unwrap();
                plan.stage_move(i).unwrap();
            }
            assert!(plan.run(|_| Err("stop after first copy".into())).is_err());
            let reopen = || {
                if reverse {
                    Vault::open(&b).unwrap().pair(&a.root).unwrap()
                } else {
                    a.pair(&b).unwrap()
                }
            };
            let mut fresh = reopen();
            assert_eq!(fresh.move_candidates(), 2);
            let new = fresh.rows().iter().position(Row::can_retry_row).unwrap();
            let hint = fresh.rows()[new].movement().unwrap().clone();
            assert!(!hint.copied);
            assert_eq!(hint.source, usize::from(reverse));
            let old = fresh
                .rows()
                .iter()
                .position(|r| r.path() == hint.old_path)
                .unwrap();
            assert!(new < old);
            fresh.choose(old, Some(hint.source));
            assert!(fresh.move_blocked());
            assert!(fresh.apply().is_err());
            fresh.stage_move(new).unwrap();
            assert!(!fresh.move_blocked());
            assert!(fresh.set_paused(new, true));
            assert!(fresh.move_blocked());
            let mut retry = reopen();
            assert_eq!(retry.select_retries(), 1);
            assert!(!retry.rows().iter().any(Row::deleting));
            assert_eq!(retry.apply(), Ok(1));
            assert!(b.join("A.md").exists() && b.join("B.md").exists());
            let mut finish = reopen();
            assert_eq!(finish.rows().len(), 2);
            for i in 0..2 {
                assert!(finish.rows()[i].movement().unwrap().copied);
                finish.stage_move(i).unwrap();
            }
            assert_eq!(finish.apply(), Ok(2));
            assert!(!b.join("A.md").exists() && !b.join("B.md").exists());
            assert_eq!(fs::read(b.join("A2.md")).unwrap(), b"A");
            assert_eq!(fs::read(b.join("B2.md")).unwrap(), b"B");
        }
    }

    #[test]
    fn interrupted_move_reopens_from_either_root_without_retrying_removal() {
        for ext in ["md", "png"] {
            for reverse in [false, true] {
                let (_t, a, b) = sample();
                let old = format!("Old.{ext}");
                let new = format!("New.{ext}");
                fs::write(a.root.join(&old), "original").unwrap();
                a.pair_with_attachments(&b, true).unwrap().apply().unwrap();
                fs::rename(a.root.join(&old), a.root.join(&new)).unwrap();
                let mut plan = a.pair_with_attachments(&b, true).unwrap();
                plan.stage_move(0).unwrap();
                assert!(plan.run(|_| Err("stop after copy".into())).is_err());
                assert!(b.join(&old).exists());
                let mut fresh = if reverse {
                    Vault::open(&b)
                        .unwrap()
                        .pair_with_attachments(&a.root, true)
                        .unwrap()
                } else {
                    a.pair_with_attachments(&b, true).unwrap()
                };
                assert_eq!(fresh.rows().len(), 1);
                assert_eq!(fresh.move_candidates(), 1);
                let hint = fresh.rows()[0].movement().unwrap();
                assert!(hint.copied);
                assert_eq!(hint.source, usize::from(reverse));
                assert_eq!(fresh.select_retries(), 0);
                assert!(!fresh.rows()[0].selected());
                fresh.stage_move(0).unwrap();
                assert!(!fresh.move_blocked());
                assert!(fresh.rows()[0].deleting());
                assert_eq!(fresh.apply(), Ok(1));
                assert!(!b.join(&old).exists());
                for path in [&a.root, &b] {
                    assert_eq!(fs::read(path.join(&new)).unwrap(), b"original");
                }
            }
        }
    }

    #[test]
    fn interrupted_move_requires_both_destinations_in_the_current_scope() {
        let (_t, a, b) = sample();
        fs::write(a.root.join("Old.md"), "original").unwrap();
        a.pair(&b).unwrap().apply().unwrap();
        fs::rename(a.root.join("Old.md"), a.root.join("New.md")).unwrap();
        let mut plan = a.pair(&b).unwrap();
        plan.stage_move(0).unwrap();
        assert!(plan.run(|_| Err("stop after copy".into())).is_err());
        let mut fresh = a.pair(&b).unwrap();
        fresh.stage_move(0).unwrap();
        let old = a.workspace().unwrap();
        let mut excluded = old.clone();
        excluded.pair_selection.excluded_files = "New.md".into();
        a.save_workspace(&old, &excluded).unwrap();
        assert!(fresh.apply().is_err());
        let mut restricted = a.pair(&b).unwrap();
        assert_eq!(restricted.move_candidates(), 0);
        assert!(restricted.rows()[0].move_removal_blocked());
        assert!(restricted.rows()[0].available(1));
        restricted.choose(0, Some(0));
        assert!(!restricted.rows()[0].selected());
        a.save_workspace(&excluded, &old).unwrap();
        fs::write(b.join("New.md"), "other").unwrap();
        assert_eq!(a.pair(&b).unwrap().move_candidates(), 0);
        assert!(fresh.apply().is_err());
        assert_eq!(fs::read(b.join("Old.md")).unwrap(), b"original");
    }

    #[test]
    fn move_ignores_duplicate_destinations_and_preserves_old_on_race() {
        let (_t, a, b) = sample();
        fs::write(a.root.join("Old.md"), "one").unwrap();
        a.pair(&b).unwrap().apply().unwrap();
        fs::rename(a.root.join("Old.md"), a.root.join("New.md")).unwrap();
        fs::write(a.root.join("Duplicate.md"), "one").unwrap();
        assert!(
            a.pair(&b)
                .unwrap()
                .rows()
                .iter()
                .all(|r| r.movement().is_none())
        );
        fs::remove_file(a.root.join("Duplicate.md")).unwrap();
        let mut plan = a.pair(&b).unwrap();
        plan.stage_move(0).unwrap();
        assert!(
            plan.run(|n| {
                if n == 1 {
                    fs::write(b.join("New.md"), "other").unwrap();
                }
                Ok(())
            })
            .is_err()
        );
        assert_eq!(fs::read_to_string(b.join("Old.md")).unwrap(), "one");
        assert_eq!(fs::read_to_string(b.join("New.md")).unwrap(), "other");
    }

    #[test]
    fn paused_conflict_copy_stays_out_of_pending_journal() {
        let (_t, a, b) = sample();
        fs::write(a.root.join("Conflict.md"), "left").unwrap();
        fs::write(b.join("Conflict.md"), "right").unwrap();
        fs::write(a.root.join("Transfer.md"), "one").unwrap();
        let mut plan = a.pair(&b).unwrap();
        let i = plan.rows().iter().position(|r| r.conflict()).unwrap();
        plan.keep_both(i).unwrap();
        let name = plan.rows()[i].kept().unwrap().to_owned();
        assert!(plan.set_paused(i, true));
        assert_eq!(plan.apply(), Ok(1));
        assert!(!a.root.join(&name).exists() && !b.join(&name).exists());
        assert!(!a.pair(&b).unwrap().old.pending.contains(&name));
    }

    #[test]
    fn pair_line_merge_requires_review_and_survives_staging() {
        use crate::comparison::BlockChoice::Inline;
        let (_temp, a, b) = sample();
        let path = "Notes.md";
        let encode = |body: &str| format!("\u{feff}---\r\nid: 007\r\n---\r\n{body}\r\n");
        fs::write(a.root.join(path), encode("red and green")).unwrap();
        assert_eq!(a.pair(&b).unwrap().apply(), Ok(1));
        let local = Vault::open(&a.root).unwrap();
        let note = local.read(path).unwrap();
        local
            .save(path, &note.rev, &note.text.replace("red", "blue"))
            .unwrap();
        fs::write(b.join(path), encode("red and gold")).unwrap();
        let mut plan = local.pair(&b).unwrap();
        let mut m = plan.merge(0, &plan.compare(0).unwrap()).unwrap();
        m.choose_independent();
        assert_eq!(m.remaining(), 1);
        assert!(m.can_merge_line(0));
        assert!(m.select(0, Some(Inline)));
        assert_eq!(m.undo_choice(false), Some(0));
        assert_eq!(m.remaining(), 1);
        assert_eq!(m.undo_choice(true), Some(0));
        let text = encode("blue and gold");
        assert_eq!(m.preview().unwrap(), text);
        plan.stage_merge(0, &m).unwrap();
        let staged = plan.merge(0, &plan.compare(0).unwrap()).unwrap();
        assert_eq!(staged.choice(0), Some(Inline));
        assert_eq!(staged.preview().unwrap(), text);
        assert_eq!(
            fs::read_to_string(b.join(path)).unwrap(),
            encode("red and gold")
        );
        assert_eq!(
            fs::read_to_string(a.root.join(path)).unwrap(),
            encode("blue and green")
        );
    }

    #[test]
    fn simultaneous_pair_insertions_preserve_order_through_review_and_apply() {
        use crate::comparison::BlockChoice::{DiskThenLocal, LocalThenDisk};
        let (_temp, a, b) = sample();
        let path = "Notes.md";
        let encode = |middle: &str| format!("\u{feff}---\r\nid: 007\r\n---\r\nA\r\n{middle}B\r\n");
        fs::write(a.root.join(path), encode("")).unwrap();
        assert_eq!(a.pair(&b).unwrap().apply(), Ok(1));
        let local = Vault::open(&a.root).unwrap();
        let note = local.read(path).unwrap();
        local
            .save(path, &note.rev, &note.text.replace("A\n", "A\nодин\n"))
            .unwrap();
        fs::write(b.join(path), encode("два\r\n")).unwrap();
        let mut plan = local.pair(&b).unwrap();
        let mut m = plan.merge(0, &plan.compare(0).unwrap()).unwrap();
        assert!(m.can_combine(0));
        m.choose_independent();
        assert_eq!(m.remaining(), 1);
        assert!(m.select(0, Some(LocalThenDisk)));
        assert_eq!(m.preview().unwrap(), encode("один\r\nдва\r\n"));
        assert!(m.select(0, Some(DiskThenLocal)));
        assert_eq!(m.undo_choice(false), Some(0));
        assert_eq!(m.choice(0), Some(LocalThenDisk));
        assert_eq!(m.undo_choice(true), Some(0));
        let expected = encode("два\r\nодин\r\n");
        assert_eq!(m.preview().unwrap(), expected);
        plan.stage_merge(0, &m).unwrap();
        let staged = *plan.rows()[0].staged_token().unwrap();
        let mut refreshed = local.pair(&b).unwrap();
        assert_eq!(refreshed.retain_choices(plan), 0);
        let plan = refreshed;
        assert_eq!(plan.rows()[0].staged_token(), Some(&staged));
        let mut restored = plan.merge(0, &plan.compare(0).unwrap()).unwrap();
        assert_eq!(restored.choice(0), Some(DiskThenLocal));
        restored.select(0, Some(LocalThenDisk));
        assert!(restored.differs_from_plan());
        restored.restore_plan();
        assert!(!restored.differs_from_plan());
        assert_eq!(restored.preview().unwrap(), expected);
        {
            let trees = plan.checked_trees(&Progress::default()).unwrap();
            let _busy = NoteLock::acquire(&trees[1].checked(path).unwrap()).unwrap();
            assert!(Pair::write_merge(&trees, &plan.rows()[0], &expected).is_err());
            assert_eq!(
                fs::read_to_string(local.root.join(path)).unwrap(),
                encode("один\r\n")
            );
            assert_eq!(fs::read_to_string(b.join(path)).unwrap(), encode("два\r\n"));
        }
        assert_eq!(plan.apply(), Ok(1));
        for root in [&local.root, &b] {
            assert_eq!(fs::read_to_string(root.join(path)).unwrap(), expected);
        }
    }

    #[test]
    fn archived_ancestor_suggests_only_independent_pair_changes() {
        let (_temp, a, b) = sample();
        let path = "Notes.md";
        let encode = |body: &str| {
            format!(
                "\u{feff}---\r\nid: 007\r\n---\r\n{}",
                body.replace('\n', "\r\n")
            )
        };
        let original = encode("one\nseparator\ntwo\nother\nthree\n");
        fs::write(a.root.join(path), &original).unwrap();
        assert_eq!(a.pair(&b).unwrap().apply(), Ok(1));
        let local = Vault::open(&a.root).unwrap();
        let note = local.read(path).unwrap();
        local
            .save(
                path,
                &note.rev,
                &note.text.replace("one", "local").replace("three", "mine"),
            )
            .unwrap();
        let peer = encode("one\nseparator\npeer\nother\ntheirs\n");
        fs::write(b.join(path), &peer).unwrap();
        let mut plan = local.pair(&b).unwrap();
        let mut m = plan.merge(0, &plan.compare(0).unwrap()).unwrap();
        assert!(m.has_ancestor());
        assert_eq!((m.sections(), m.auto_count(), m.remaining()), (3, 2, 3));
        assert_eq!(m.suggested_peer(0), Some(false));
        assert_eq!(m.suggested_peer(1), Some(true));
        assert_eq!(m.suggested_peer(2), None);
        let pending = m.pending_summary();
        assert_eq!(
            (pending.local_only, pending.peer_only, pending.uncertain),
            (1, 1, 1)
        );
        assert_eq!(pending.total(), m.remaining());
        assert_eq!(m.next_peer_edit(2), Some(1));
        assert_eq!(m.next_uncertain(0), Some(2));
        assert_eq!(m.next_omission(0), None);
        m.choose_independent();
        assert_eq!(m.next_peer_edit(0), None);
        assert_eq!(m.pending_summary().total(), 1);
        assert_eq!(m.next_pending(0), Some(2));
        assert_eq!(
            m.preview().unwrap(),
            encode("local\nseparator\npeer\nother\nmine\n")
        );
        assert_eq!(m.undo_choice(false), Some(0));
        assert_eq!(m.remaining(), 3);
        assert_eq!(m.undo_choice(true), Some(0));
        m.choose(2, Some(true));
        plan.stage_merge(0, &m).unwrap();
        let restored = plan.merge(0, &plan.compare(0).unwrap()).unwrap();
        assert_eq!(restored.preview().unwrap(), m.preview().unwrap());
        assert_eq!(fs::read_to_string(b.join(path)).unwrap(), peer);
        assert_eq!(
            fs::read_to_string(local.root.join(path)).unwrap(),
            encode("local\nseparator\ntwo\nother\nmine\n")
        );
        assert_eq!(plan.apply(), Ok(1));
        for root in [&local.root, &b] {
            assert_eq!(
                fs::read_to_string(root.join(path)).unwrap(),
                encode("local\nseparator\npeer\nother\ntheirs\n")
            );
        }
    }

    #[test]
    fn pair_without_verified_ancestor_preserves_manual_review() {
        let (_temp, a, b) = sample();
        let path = "NoArchive.md";
        fs::write(a.root.join(path), "common\nline\n").unwrap();
        a.pair(&b).unwrap().apply().unwrap();
        fs::write(a.root.join(path), "mine\nline\n").unwrap();
        fs::write(b.join(path), "common\ntheirs\n").unwrap();
        let plan = a.pair(&b).unwrap();
        let mut m = plan.merge(0, &plan.compare(0).unwrap()).unwrap();
        assert!(!m.has_ancestor());
        m.choose_independent();
        assert!(!m.can_undo());
        assert_eq!(m.auto_count(), 0);
        assert_eq!(m.preview().unwrap(), "mine\nline\n");
    }

    #[test]
    fn paused_merge_survives_refresh_but_not_changed_inputs() {
        let (_t, a, b) = sample();
        fs::write(a.root.join("Merge.md"), "left\nshared\nlocal\n").unwrap();
        fs::write(b.join("Merge.md"), "right\nshared\npeer\n").unwrap();
        let mut p = a.pair(&b).unwrap();
        let mut m = p.merge(0, &p.compare(0).unwrap()).unwrap();
        p.stage_merge(0, &m).unwrap();
        assert_eq!(p.selected_pending().uncertain, 2);
        assert!(p.rows()[0].selected_pending_merge());
        let pending = p.merge(0, &p.compare(0).unwrap()).unwrap();
        assert!(pending.restored());
        assert_eq!(pending.next_pending(0), Some(0));
        assert!(p.set_paused(0, true));
        assert!(!p.rows()[0].selected_pending_merge());
        assert_eq!(p.selected_pending().total(), 0);
        assert!(p.set_paused(0, false));
        m.choose_remaining(true);
        p.stage_merge(0, &m).unwrap();
        assert_eq!(p.selected_pending().total(), 0);
        let saved = *p.rows()[0].staged_token().unwrap();
        assert!(p.set_paused(0, true));
        let mut next = a.pair(&b).unwrap();
        next.retain_choices(p);
        assert!(next.rows()[0].paused());
        assert_eq!(next.rows()[0].staged_token(), Some(&saved));
        let restored = next.merge(0, &next.compare(0).unwrap()).unwrap();
        assert_eq!(restored.preview().unwrap(), m.preview().unwrap());
        fs::write(b.join("Merge.md"), "external\n").unwrap();
        let mut changed = a.pair(&b).unwrap();
        changed.retain_choices(next);
        assert!(changed.rows()[0].needs_recheck());
        assert!(!changed.rows()[0].selected());
        assert!(!changed.set_paused(0, false));
        assert!(changed.rows()[0].staged_token().is_none());
    }
    #[test]
    fn paused_actions_preserve_choices_and_skip_writes() {
        let (_t, a, b) = sample();
        fs::write(a.root.join("A.md"), "one").unwrap();
        fs::write(a.root.join("B.md"), "two").unwrap();
        let mut p = a.pair(&b).unwrap();
        let i = p.rows().iter().position(|r| r.path() == "A.md").unwrap();
        assert!(p.set_paused(i, true));
        assert!(!p.set_paused(i, true));
        assert_eq!(p.rows()[i].transfer_bytes(), 0);
        let mut next = a.pair(&b).unwrap();
        assert_eq!(next.retain_choices(p), 0);
        assert!(next.rows()[i].paused());
        assert!(next.set_paused(i, false));
        assert_eq!(next.rows()[i].transfer_bytes(), 3);
        assert!(next.set_paused(i, true));
        assert_eq!(next.apply(), Ok(1));
        assert!(!b.join("A.md").exists());
        assert_eq!(fs::read_to_string(b.join("B.md")).unwrap(), "two");
        fs::remove_file(a.root.join("B.md")).unwrap();
        let mut plan = a.pair(&b).unwrap();
        let j = plan.rows().iter().position(|r| r.path() == "B.md").unwrap();
        plan.choose(j, Some(0));
        assert!(plan.set_paused(j, true));
        assert!(plan.rows()[j].would_delete() && !plan.rows()[j].deleting());
        assert!(plan.set_paused(j, false));
        assert!(plan.rows()[j].deleting());
        plan.choose(j, None);
        assert!(!plan.set_paused(j, true));
    }
    #[test]
    fn roundtrip_and_history() {
        let (_t, a, b) = sample();
        fs::create_dir(a.root.join("dir")).unwrap();
        let raw = "\u{feff}---\r\nid: 007\r\n---\r\nA\r\n";
        fs::write(a.root.join("dir/One.md"), raw).unwrap();
        fs::write(b.join("Two.md"), "B").unwrap();
        fs::write(b.join(".hidden.md"), "secret").unwrap();
        let p = a.pair(&b).unwrap();
        assert_eq!(p.rows().len(), 2);
        assert_eq!(p.apply(), Ok(2));
        assert_eq!(fs::read_to_string(b.join("dir/One.md")).unwrap(), raw);
        assert_eq!(fs::read_to_string(a.root.join("Two.md")).unwrap(), "B");
        assert!(!a.root.join(".hidden.md").exists());
        let reverse = Vault::open(&b).unwrap().pair(&a.root).unwrap();
        assert_eq!(reverse.equal(), 2);
        assert!(!reverse.can_apply());
        assert_eq!(reverse.apply(), Ok(0));
        fs::write(b.join("Two.md"), "New").unwrap();
        let p = a.pair(&b).unwrap();
        assert_eq!(p.rows()[0].source(), Some(1));
        assert_eq!(p.apply(), Ok(1));
        let local = Vault::open(&a.root).unwrap();
        let history = local.history("Two.md").unwrap();
        assert_eq!(local.snapshot_text("Two.md", &history[0]).unwrap(), "B");
        assert!(p.apply().is_err());
    }
    #[test]
    fn exact_exclusions_apply_from_both_sides_and_invalidate_old_plan() {
        let (_temp, a, b) = sample();
        fs::write(a.root.join("Left.md"), "private").unwrap();
        fs::write(b.join("Right.md"), "private").unwrap();
        fs::write(a.root.join("Left2.md"), "shared").unwrap();
        let stale = a.pair(&b).unwrap();
        let peer = Vault::open(&b).unwrap();
        for (vault, files) in [(&a, "left.MD | Docs/Guide.pdf"), (&peer, "RIGHT.md")] {
            let old = vault.workspace().unwrap();
            let mut next = old.clone();
            next.pair_selection.excluded_files = files.into();
            vault.save_workspace(&old, &next).unwrap();
        }
        assert!(stale.apply().is_err());
        let scope = a.pair_watch_scope(&b, true).unwrap();
        assert!(!scope.includes(Path::new("docs/Guide.PDF"), false));
        assert!(scope.includes(Path::new("docs/Guide2.PDF"), false));
        let plan = a.pair(&b).unwrap();
        assert_eq!(plan.excluded_files(), 3);
        assert_eq!(plan.excluded(), 2);
        assert_eq!(plan.apply(), Ok(1));
        assert!(b.join("Left2.md").exists());
        assert!(!a.root.join("Right.md").exists());
        assert!(!b.join("Left.md").exists());
    }

    #[test]
    fn exact_exclusions_guard_conflict_names_and_reject_patterns() {
        let (_temp, a, b) = sample();
        let old = a.workspace().unwrap();
        let mut next = old.clone();
        for invalid in ["*.md", "dir/", "../file.md", "a.md||b.md", ".obsidian/x.md"] {
            next.pair_selection.excluded_files = invalid.into();
            assert!(a.save_workspace(&old, &next).is_err());
        }
        next.pair_selection.excluded_files = "One (конфликт).md".into();
        a.save_workspace(&old, &next).unwrap();
        fs::write(a.root.join("One.md"), "left").unwrap();
        fs::write(b.join("One.md"), "right").unwrap();
        let mut plan = a.pair(&b).unwrap();
        assert!(plan.keep_both(0).is_err());
        assert!(plan.rows()[0].kept().is_none());
    }

    #[test]
    fn normalized_parent_collisions_and_exclusions_agree() {
        let selection = Selection {
            excluded: "ΟΣ".into(),
            excluded_files: "Straße.md".into(),
            ..Default::default()
        };
        let scope = Scope::from_selection(&selection).unwrap();
        assert!(scope.excludes("ος/Note.md"));
        assert!(scope.excludes("οσ/Note.md"));
        assert!(scope.excludes("STRASSE.MD"));
        let (_temp, a, b) = sample();
        fs::create_dir(a.root.join("Café")).unwrap();
        fs::create_dir(b.join("Cafe\u{301}")).unwrap();
        fs::write(a.root.join("Café/One.md"), "one").unwrap();
        fs::write(b.join("Cafe\u{301}/Two.md"), "two").unwrap();
        let plan = a.pair(&b).unwrap();
        assert_eq!(plan.rows().iter().filter(|r| r.issue.is_some()).count(), 2);
    }

    #[test]
    fn watched_paths_respect_scope_and_hidden_directories() {
        let (_temp, a, b) = sample();
        let mut scope = a.pair_watch_scope(&b, true).unwrap();
        assert!(scope.matches_plan(&a.pair_with_attachments(&b, true).unwrap()));
        assert!(!scope.matches_plan(&a.pair(&b).unwrap()));
        scope.scope.folders.insert(path_key("private"));
        scope.scope.disabled.insert(MediaKind::Pdf);
        assert!(!scope.includes(Path::new("Private"), true));
        assert!(!scope.includes(Path::new("Private/sub/a.md"), false));
        assert!(scope.includes(Path::new("Private2/sub/a.MD"), false));
        assert!(!scope.includes(Path::new("folder/.obsidian/example.md"), false));
        assert!(!scope.includes(Path::new("docs/guide.PDF"), false));
        assert!(scope.includes(Path::new("docs/photo.png"), false));
        assert!(!scope.includes(Path::new("docs/untouched.canvas"), false));
        assert!(a.pair_watch_scope(&a.root, true).is_err());
    }

    #[test]
    fn attachment_removal_is_explicit_and_restores_without_overwriting() {
        let (_temp, a, b) = sample();
        let path = "Пример #1.pdf";
        let bytes = b"%PDF-1.7\n\x00\xff";
        fs::write(a.root.join(path), bytes).unwrap();
        let initial = a.pair_with_attachments(&b, true).unwrap();
        assert!(!initial.rows()[0].available(1));
        assert_eq!(initial.apply(), Ok(1));
        fs::remove_file(b.join(path)).unwrap();
        let mut plan = a.pair_with_attachments(&b, true).unwrap();
        assert!(!plan.rows()[0].selected());
        assert!(plan.rows()[0].available(1));
        plan.choose(0, Some(1));
        assert!(plan.rows()[0].deleting());
        assert!(plan.set_paused(0, true));
        assert!(!plan.rows()[0].deleting());
        assert!(plan.set_paused(0, false));
        assert_eq!(plan.apply(), Ok(1));
        assert!(!a.root.join(path).exists());
        let mut local = Vault::open(&a.root).unwrap();
        assert!(
            local
                .recovery_paths(|| false)
                .unwrap()
                .iter()
                .any(|name| name == path)
        );
        let versions = local.recovery_versions(path, || false).unwrap();
        let preview = local.preview_recovery(&versions[0]).unwrap();
        assert!(preview.can_restore_attachment());
        fs::write(a.root.join(path), b"external").unwrap();
        assert!(local.restore_attachment(&preview).is_err());
        assert_eq!(fs::read(a.root.join(path)).unwrap(), b"external");
        fs::remove_file(a.root.join(path)).unwrap();
        assert_eq!(local.restore_attachment(&preview).unwrap(), path);
        assert_eq!(fs::read(a.root.join(path)).unwrap(), bytes);
        assert!(
            !local
                .preview_recovery(&versions[0])
                .unwrap()
                .can_restore_attachment()
        );
        assert!(local.restore_attachment(&preview).is_err());
    }

    #[test]
    fn attachment_removal_rejects_stale_source_or_destination() {
        let (_temp, a, b) = sample();
        let path = "photo.png";
        fs::write(b.join(path), b"one").unwrap();
        a.pair_with_attachments(&b, true).unwrap().apply().unwrap();
        fs::remove_file(a.root.join(path)).unwrap();
        let mut plan = a.pair_with_attachments(&b, true).unwrap();
        plan.choose(0, Some(0));
        fs::write(a.root.join(path), b"new").unwrap();
        assert!(plan.apply().is_err());
        assert_eq!(fs::read(b.join(path)).unwrap(), b"one");
        fs::remove_file(a.root.join(path)).unwrap();
        fs::write(b.join(path), b"two").unwrap();
        assert!(plan.apply().is_err());
        assert_eq!(fs::read(b.join(path)).unwrap(), b"two");
    }

    #[test]
    fn deletion_requires_choice_and_is_recoverable() {
        let (_t, a, b) = sample();
        fs::write(a.root.join("One.md"), "A").unwrap();
        a.pair(&b).unwrap().apply().unwrap();
        fs::remove_file(b.join("One.md")).unwrap();
        let mut p = a.pair(&b).unwrap();
        assert!(!p.rows()[0].conflict());
        assert!(!p.can_apply());
        p.choose(0, Some(1));
        assert!(p.rows()[0].deleting());
        assert_eq!(p.apply(), Ok(1));
        let mut local = Vault::open(&a.root).unwrap();
        assert!(!a.root.join("One.md").exists());
        local.undelete(&local.deleted().unwrap()[0]).unwrap();
        assert_eq!(a.pair(&b).unwrap().apply(), Ok(1));
        fs::write(a.root.join("One.md"), "edited").unwrap();
        fs::remove_file(b.join("One.md")).unwrap();
        let mut p = a.pair(&b).unwrap();
        assert!(p.rows()[0].conflict());
        assert!(!p.can_apply());
        p.choose(0, Some(0));
        assert_eq!(p.apply(), Ok(1));
        assert_eq!(fs::read_to_string(b.join("One.md")).unwrap(), "edited");
    }
    #[test]
    fn concurrent_change_and_conflict_copy() {
        let (_t, a, b) = sample();
        for dir in [&a.root, &b] {
            fs::write(dir.join("One.md"), "start").unwrap()
        }
        let p = a.pair(&b).unwrap();
        assert!(p.can_apply());
        p.apply().unwrap();
        fs::write(a.root.join("One.md"), "left").unwrap();
        let stale = a.pair(&b).unwrap();
        fs::write(b.join("One.md"), "right").unwrap();
        assert!(stale.apply().is_err());
        let mut p = a.pair(&b).unwrap();
        assert!(p.rows()[0].conflict());
        assert_eq!(
            p.compare(0).unwrap(),
            [Some("left".into()), Some("right".into())]
        );
        assert!(!p.can_apply());
        p.keep_both(0).unwrap();
        assert_eq!(p.apply(), Ok(1));
        for dir in [&a.root, &b] {
            assert_eq!(fs::read_to_string(dir.join("One.md")).unwrap(), "left");
            assert_eq!(
                fs::read_to_string(dir.join("One (конфликт).md")).unwrap(),
                "right"
            );
        }
        assert!(!a.pair(&b).unwrap().can_apply());
    }
    #[test]
    fn missing_copy_and_partial_write() {
        let (_t, a, b) = sample();
        fs::write(a.root.join("Only.md"), "unique").unwrap();
        let mut p = a.pair(&b).unwrap();
        p.choose(0, Some(1));
        assert_eq!(p.rows()[0].source(), Some(0));
        WRITE_LIMIT.set(3);
        let result = p.apply();
        WRITE_LIMIT.set(usize::MAX);
        assert!(result.is_err());
        assert!(!b.join("Only.md").exists());
        assert_eq!(p.apply(), Ok(1));
        for n in ["2.md", "3.md"] {
            fs::write(a.root.join(n), "one").unwrap()
        }
        let p = a.pair(&b).unwrap();
        assert!(
            p.run(|_| {
                fs::write(a.root.join("3.md"), "two").unwrap();
                Ok(())
            })
            .is_err()
        );
        assert!(!b.join("3.md").exists());
        assert!(a.pair(&b).unwrap().rows()[0].conflict());
    }
    #[test]
    fn path_preview_uses_the_transfer_rules() {
        let selection = Selection {
            excluded: "Été".into(),
            excluded_files: "План.md".into(),
            disabled: [MediaKind::Audio].into(),
        };
        use PathStatus::*;
        for (path, status) in [
            ("E\u{301}te\u{301}/A.md", ExcludedFolder),
            ("ПЛАН.MD", ExcludedFile),
            ("Other/План.md", Markdown),
            ("a.Mp3", DisabledMedia),
            ("a.PDF", Attachment),
            ("Other.canvas", Unsupported),
        ] {
            assert_eq!(selection.path_status(path).unwrap(), status);
        }
        for path in ["../A.md", ".obsidian/a.md", "C:/A.md", "A//B.md", "A/"] {
            assert!(selection.path_status(path).is_err());
        }
    }

    #[test]
    fn pair_policy_is_stable_across_local_and_remote_writes() {
        let (_temp, a, b) = sample();
        let peer = Vault::open(&b).unwrap();
        for path in ["1.md", "2.md"] {
            fs::write(a.root.join(path), path).unwrap();
        }
        let plan = a.pair(&b).unwrap();
        let settings = a.workspace().unwrap();
        let guard = a.transfer_scope(&settings.pair_selection).unwrap();
        assert!(plan.apply().is_err());
        assert!(!b.join("1.md").exists());
        drop(guard);
        plan.run(|count| {
            if count == 1 {
                for tree in [&a, &peer] {
                    let before = tree.workspace()?;
                    let mut changed = before.clone();
                    changed.pair_selection.excluded_files = "2.md".into();
                    assert!(tree.save_workspace(&before, &changed).is_err());
                    assert!(tree.transfer_scope(&before.pair_selection).is_err());
                    let mut unrelated = before.clone();
                    unrelated.indent = if before.indent == 2 { 4 } else { 2 };
                    tree.save_workspace(&before, &unrelated)?;
                }
            }
            Ok(())
        })
        .unwrap();
        assert!(b.join("2.md").exists());
        let before = a.workspace().unwrap();
        let mut changed = before.clone();
        changed.pair_selection.excluded_files = "2.md".into();
        a.save_workspace(&before, &changed).unwrap();
        assert!(a.transfer_scope(&before.pair_selection).is_err());
        assert!(a.transfer_scope(&changed.pair_selection).is_ok());
    }

    #[test]
    fn interrupted_merge_retry_requires_intact_destination_in_either_order() {
        let (_temp, a, b) = sample();
        let path = "Merge.md";
        let original = "right\nshared\npeer\n";
        let result = "right\nshared\nlocal\n";
        fs::write(a.root.join(path), "left\nshared\nlocal\n").unwrap();
        fs::write(b.join(path), original).unwrap();
        let mut plan = a.pair(&b).unwrap();
        let mut m = plan.merge(0, &plan.compare(0).unwrap()).unwrap();
        m.choose(0, Some(true));
        m.choose(1, Some(false));
        plan.stage_merge(0, &m).unwrap();
        assert_eq!(plan.rows()[0].merged(), Some(result));
        // Stop after the actual transfer journal has been written.
        {
            let _busy = NoteLock::acquire(&b.join(path)).unwrap();
            assert!(plan.apply().is_err());
        }
        let interrupted = a.pair(&b).unwrap();
        assert!(interrupted.rows()[0].interrupted_merge());
        assert!(!interrupted.rows()[0].can_retry_row());
        // Simulate just the first successful publication, then reopen in reverse.
        fs::write(a.root.join(path), result).unwrap();
        let mut forward = a.pair(&b).unwrap();
        assert_eq!(forward.rows()[0].resume_from(), Some(0));
        forward.choose(0, None);
        assert_eq!(forward.select_retries(), 0);
        assert!(forward.retry_row(0));
        assert!(!forward.retry_row(0));
        let peer = Vault::open(&b).unwrap();
        let mut reverse = peer.pair(&a.root).unwrap();
        assert_eq!(reverse.rows()[0].resume_from(), Some(1));
        assert!(reverse.retry_row(0));
        fs::write(b.join(path), "external\n").unwrap();
        assert!(reverse.apply().is_err());
        let mut changed = peer.pair(&a.root).unwrap();
        assert!(!changed.retry_row(0));
        assert_eq!(fs::read_to_string(b.join(path)).unwrap(), "external\n");
        fs::write(b.join(path), original).unwrap();
        let mut current = peer.pair(&a.root).unwrap();
        assert!(current.retry_row(0));
        assert_eq!(current.apply(), Ok(1));
        assert_eq!(fs::read_to_string(b.join(path)).unwrap(), result);
        assert!(!a.pair(&b).unwrap().can_apply());
    }

    #[test]
    fn interruption_and_retry() {
        let (_t, a, b) = sample();
        for name in ["1.md", "2.md"] {
            fs::write(a.root.join(name), name).unwrap()
        }
        let p = a.pair(&b).unwrap();
        assert!(p.run(|_| Err("interrupted".into())).is_err());
        assert!(b.join("1.md").exists() && !b.join("2.md").exists());
        let mut retry = Vault::open(&a.root).unwrap().pair(&b).unwrap();
        assert_eq!(retry.equal(), 1);
        assert!(retry.rows()[0].conflict());
        retry.choose(0, Some(0));
        assert_eq!(retry.apply(), Ok(1));
        assert!(!a.pair(&b).unwrap().can_apply());
    }
    #[test]
    fn guard_drafts_unsupported_and_nested() {
        let (_t, mut a, b) = sample();
        assert!(a.pair(&a.root).is_err());
        fs::create_dir(a.root.join("dir")).unwrap();
        assert!(a.pair(&a.root.join("dir")).is_err());
        fs::write(b.join("Bad.md"), [255, 0]).unwrap();
        a.create("Draft.md", "A").unwrap();
        let p = a.pair(&b).unwrap();
        let mut slot = None;
        a.checkpoint("Draft.md", "B", &mut slot).unwrap();
        assert!(p.apply().is_err());
        let p = a.pair(&b).unwrap();
        assert_eq!(p.rows().len(), 2);
        assert!(p.rows().iter().all(|r| r.issue().is_some()));
        assert!(!p.can_apply());
        assert!(!b.join("Draft.md").exists() && !a.root.join("Bad.md").exists());
    }
}
