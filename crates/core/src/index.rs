//! Incremental in-memory trigram signatures. A positive always goes through
//! the caller's reader and the regular search matcher. No note bodies retained.
use super::*;
use regex_syntax::hir::{ClassUnicode, ClassUnicodeRange};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

const MAX_FILES: usize = 200_000;
const MAX_INPUT: usize = 1 << 20;
pub(crate) const LIFETIME: Duration = Duration::from_secs(300);

#[derive(Default, Clone)]
pub struct SearchIndex(
    Arc<Mutex<State>>,
    Arc<Mutex<Vec<std::sync::Weak<PanelQuery>>>>,
    Arc<Writes>,
);

// A search holds State for its whole scan. Writers only touch this short
// queue, so an autosave never has to wait for an unrelated search to finish.
#[derive(Default)]
struct Writes {
    pending: Mutex<PendingWrites>,
    epoch: std::sync::atomic::AtomicU64,
}

#[derive(Default)]
struct PendingWrites {
    reset: bool,
    paths: BTreeSet<String>,
    // Unlike the mask queue, this history survives unrelated searches.
    // A worker snapshots it briefly to check each panel's own candidates.
    panels: Arc<PanelChanges>,
}

#[derive(Default, Clone)]
struct PanelChanges {
    reset_at: u64,
    latest: HashMap<Arc<str>, u64>,
}

mod rebuild;
pub use rebuild::SearchBuild;
mod panels;
pub use panels::PanelQuery;
use panels::PanelWatch;
#[derive(Default, Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchStats {
    pub reads: usize,
    pub skipped: usize,
    pub indexed: usize,
    pub signature_bytes: usize,
    /// Full reads whose searchable text still matches the existing signature.
    pub reused: usize,
}
#[derive(Default)]
struct State {
    root: PathBuf,
    documents: HashMap<String, Document>,
    stats: SearchStats,
    fold: Fold,
    generation: u64,
}
struct Document {
    stamp: Stamp,
    built: Instant,
    mask: Mask,
    content: Option<blake3::Hash>,
    generation: u64,
}
#[derive(PartialEq, Eq, Clone, Copy)]
pub(super) struct Stamp {
    pub(super) modified: SystemTime,
    pub(super) created: Option<SystemTime>,
    pub(super) size: u64,
    #[cfg(unix)]
    change: (i64, i64, u64),
}
impl Stamp {
    /// A targeted observation after a notification cannot reuse a folder
    /// enumeration that might predate the change.
    fn current(v: &Vault, path: &str) -> Option<Self> {
        let metadata = fs::symlink_metadata(v.checked_entry(path).ok()?).ok()?;
        if !metadata.is_file() {
            return None;
        }
        Self::new(metadata)
    }
    pub(super) fn new(m: fs::Metadata) -> Option<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            modified: m.modified().ok()?,
            created: m.created().ok(),
            size: m.len(),
            #[cfg(unix)]
            change: (m.ctime(), m.ctime_nsec(), m.ino()),
        })
    }
}

// Read directory metadata once per folder, on demand. On Windows this uses
// the timestamps already returned by enumeration. Missing metadata is a miss.
#[derive(Default)]
pub(super) struct Scan {
    folders: HashMap<String, HashMap<String, Stamp>>,
}
impl Scan {
    pub(super) fn time(&mut self, root: &Path, path: &str, created: bool) -> Option<SystemTime> {
        let stamp = self.stamp(root, path)?;
        if created {
            stamp.created
        } else {
            Some(stamp.modified)
        }
    }
    pub(super) fn stamp(&mut self, root: &Path, path: &str) -> Option<Stamp> {
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        if !self.folders.contains_key(parent) {
            let mut files = HashMap::new();
            let dir = root.join(parent);
            if dir.canonicalize().is_ok_and(|d| d == dir)
                && let Ok(entries) = fs::read_dir(dir)
            {
                for entry in entries.flatten() {
                    if let Ok(name) = entry.file_name().into_string()
                        && !name.starts_with('.')
                        && let Ok(m) = entry.metadata()
                        && m.is_file()
                        && !m.is_symlink()
                        && let Some(s) = Stamp::new(m)
                    {
                        files.insert(name, s);
                    }
                }
            }
            self.folders.insert(parent.to_owned(), files);
        }
        self.folders.get(parent)?.get(name).copied()
    }
}
/// A reading page may use several disjoint path filters. Watch the whole
/// immutable path set, independently of the most recent indexed search.
pub struct QueryWatch {
    stamps: Vec<Option<Stamp>>,
    excluded: Vec<bool>,
    created: Instant,
}
impl QueryWatch {
    pub(crate) fn stamp_at(&self, i: usize) -> Option<Stamp> {
        self.stamps.get(i).copied().flatten()
    }
    pub fn capture(v: &Vault, cancel: impl Fn() -> bool) -> Option<Self> {
        Self::capture_excluding(v, &Exclusions::default(), cancel)
    }

    pub(crate) fn capture_excluding(
        v: &Vault,
        rules: &Exclusions,
        cancel: impl Fn() -> bool,
    ) -> Option<Self> {
        let mut scan = Scan::default();
        let mut stamps = Vec::with_capacity(v.paths.len() + v.canvases.len());
        let mut excluded = Vec::new();
        for path in v.paths.iter().chain(&v.canvases) {
            if cancel() {
                return None;
            }
            if !rules.is_empty() {
                let skip = rules.matches(path);
                excluded.push(skip);
                if skip {
                    // Preserve positional lookup without watching this source.
                    stamps.push(None);
                    continue;
                }
            }
            stamps.push(scan.stamp(&v.root, path))
        }
        Some(Self {
            stamps,
            excluded,
            created: Instant::now(),
        })
    }
    /// The caller replaces the watch when the Vault instance changes.
    pub fn changed(&self, v: &Vault, cancel: impl Fn() -> bool) -> bool {
        let mut scan = Scan::default();
        self.created.elapsed() >= LIFETIME
            || self.stamps.len() != v.paths.len() + v.canvases.len()
            || self
                .stamps
                .iter()
                .zip(v.paths.iter().chain(&v.canvases))
                .enumerate()
                .any(|(i, (stamp, path))| {
                    cancel() || (!self.excluded_at(i) && *stamp != scan.stamp(&v.root, path))
                })
    }

    pub(crate) fn excluded_at(&self, i: usize) -> bool {
        self.excluded.get(i).copied().unwrap_or(false)
    }
}
#[derive(Default)]
pub(super) struct Fold(HashMap<char, u32>);
impl Fold {
    pub(super) fn text(&mut self, text: &str) -> String {
        text.chars()
            .map(|c| char::from_u32(self.code(c)).unwrap_or(c))
            .collect()
    }

    // Match regex's Unicode *simple* folding (e.g. final sigma, long s and Kelvin).
    pub(super) fn code(&mut self, c: char) -> u32 {
        if c.is_ascii() {
            return c.to_ascii_uppercase() as u32;
        }
        if let Some(code) = self.0.get(&c) {
            return *code;
        }
        let mut class = ClassUnicode::new([ClassUnicodeRange::new(c, c)]);
        class.case_fold_simple();
        let code = class.ranges()[0].start() as u32;
        if self.0.len() < 65536 {
            self.0.insert(c, code);
        }
        code
    }
}
#[derive(Default)]
pub(super) struct Mask([u64; 32]);
impl Mask {
    pub(super) fn new(s: &str, fold: &mut Fold) -> Self {
        let mut mask = Self::default();
        let mut a = 0;
        let mut b = 0;
        for (i, c) in s.chars().enumerate() {
            let code = fold.code(c);
            if i >= 2 {
                let triple = (a << 42) | (b << 21) | code as u64;
                let bits = (triple ^ (triple >> 29)).wrapping_mul(0x9e3779b97f4a7c15);
                for k in [bits >> 53, (bits >> 36) & 2047] {
                    mask.0[k as usize / 64] |= 1 << (k % 64);
                }
            }
            a = b;
            b = code as u64;
        }
        mask
    }
    pub(super) fn contains(&self, other: &Self) -> bool {
        self.0.iter().zip(&other.0).all(|(a, b)| a & b == *b)
    }
    pub(super) fn merge(&mut self, other: &Self) {
        for (word, extra) in self.0.iter_mut().zip(&other.0) {
            *word |= extra;
        }
    }
}
impl Vault {
    /// Only for subscribing to changes in the opened vault. Incoming names
    /// are cache keys, never authority to read a file outside the vault index.
    pub fn index_watch_root(&self) -> &Path {
        &self.root
    }

    /// Indexed Markdown paths, excluding files retained only by orphaned editors.
    pub fn indexed_note_count(&self) -> usize {
        self.paths.len()
    }

    pub fn indexed_folder(&self, relative: &str) -> bool {
        self.folders.contains(&format!("{relative}/"))
    }
}

impl SearchIndex {
    /// A lost event can hide a rewrite that preserved all timestamps.
    /// Queue the reset without blocking on the current reader.
    pub fn invalidate_all(&self) {
        let mut pending = self.2.pending.lock().unwrap();
        pending.paths.clear();
        pending.reset = true;
        let epoch = self
            .2
            .epoch
            .fetch_add(1, std::sync::atomic::Ordering::Release)
            + 1;
        pending.panels = Arc::new(PanelChanges {
            reset_at: epoch,
            ..Default::default()
        });
    }

    /// A known edit wins over a matching length and creation/modification time.
    /// Queuing under a separate lock also covers an in-flight scan which adds
    /// its old mask *after* the save. The next reader drains before consulting it.
    pub fn invalidate_paths(&self, paths: &BTreeSet<String>) {
        if paths.is_empty() {
            return;
        }
        let mut pending = self.2.pending.lock().unwrap();
        if !pending.reset {
            for path in paths {
                pending.paths.insert(path.clone());
                if pending.paths.len() > 4096 {
                    pending.paths.clear();
                    pending.reset = true;
                    break;
                }
            }
        }
        let epoch = self
            .2
            .epoch
            .fetch_add(1, std::sync::atomic::Ordering::Release)
            + 1;
        let changes = Arc::make_mut(&mut pending.panels);
        for path in paths {
            changes.latest.insert(Arc::from(path.as_str()), epoch);
            if changes.latest.len() > 4096 {
                // Older panels must refresh even if we forgot a relevant path.
                changes.latest.clear();
                changes.reset_at = epoch;
                break;
            }
        }
    }

    pub fn write_epoch(&self) -> u64 {
        self.2.epoch.load(std::sync::atomic::Ordering::Acquire)
    }

    fn expire_pending(&self, state: &mut State) -> u64 {
        let (reset, paths, epoch) = {
            let mut pending = self.2.pending.lock().unwrap();
            (
                std::mem::take(&mut pending.reset),
                std::mem::take(&mut pending.paths),
                self.write_epoch(),
            )
        };
        if reset {
            state.documents.clear();
        } else {
            for path in paths {
                state.documents.remove(&path);
            }
        }
        epoch
    }

    /// Fork after known writes without blocking the UI on an in-flight query.
    /// Old jobs keep their own state and cannot republish a stale negative mask.
    pub fn after_rewrite(&self, changed: &BTreeSet<String>) -> Self {
        let Ok(mut guard) = self.0.try_lock() else {
            return Self::default();
        };
        let mut state = std::mem::take(&mut *guard);
        self.expire_pending(&mut state);
        for path in changed {
            state.documents.remove(path);
        }
        state.stats = SearchStats {
            indexed: state.documents.len(),
            signature_bytes: state.documents.len() * std::mem::size_of::<Mask>(),
            ..Default::default()
        };
        Self(
            Arc::new(Mutex::new(state)),
            Default::default(),
            Default::default(),
        )
    }

    pub fn stats(&self) -> SearchStats {
        self.0.lock().unwrap().stats
    }
    /// Status requests must never queue behind an active full-vault scan.
    pub fn try_stats(&self, v: &Vault) -> Option<SearchStats> {
        let state = self.0.try_lock().ok()?;
        (state.root == v.root).then_some(state.stats)
    }

    pub fn changed(&self, v: &Vault) -> bool {
        let Ok(state) = self.0.try_lock() else {
            return false;
        };
        if state.root != v.root {
            return false;
        }
        {
            let pending = self.2.pending.lock().unwrap();
            if pending.reset || !pending.paths.is_empty() {
                return true;
            }
        }
        let mut scan = Scan::default();
        state.documents.iter().any(|(path, item)| {
            item.generation == state.generation
                && (item.built.elapsed() >= LIFETIME
                    || scan.stamp(&v.root, path) != Some(item.stamp))
        })
    }
    pub fn find(
        &self,
        v: &Vault,
        query: &str,
        offset: usize,
        case: bool,
        cancel: impl Fn() -> bool,
        progress: impl FnMut(&Results),
    ) -> Results {
        self.find_request(v, SearchRequest::new(query, offset, case), cancel, progress)
    }
    pub fn find_request(
        &self,
        v: &Vault,
        request: SearchRequest<'_>,
        cancel: impl Fn() -> bool,
        progress: impl FnMut(&Results),
    ) -> Results {
        self.run(v, request, cancel, progress, |path, only_path| {
            v.search_document(path, only_path)
        })
    }
    pub(super) fn run(
        &self,
        v: &Vault,
        request: SearchRequest<'_>,
        cancel: impl Fn() -> bool,
        progress: impl FnMut(&Results),
        read: impl Fn(&str, bool) -> Option<search::SearchDocument>,
    ) -> Results {
        self.run_watched(v, request, cancel, progress, read, None)
    }

    fn run_watched(
        &self,
        v: &Vault,
        request: SearchRequest<'_>,
        cancel: impl Fn() -> bool,
        progress: impl FnMut(&Results),
        read: impl Fn(&str, bool) -> Option<search::SearchDocument>,
        mut watch: Option<&mut PanelWatch>,
    ) -> Results {
        let mut state = self.0.lock().unwrap();
        if cancel() {
            return Results::default();
        }
        if state.root != v.root {
            *state = State {
                root: v.root.clone(),
                ..State::default()
            };
        }
        let epoch = self.expire_pending(&mut state);
        if let Some(panel) = watch.as_deref_mut() {
            panel.begin(epoch);
        }
        let mut observed = epoch;
        let mut changes = None;
        state.generation += 1;
        let generation = state.generation;
        let mut stats = SearchStats::default();
        let by_date = matches!(
            request.order,
            Some(
                SearchOrder::ModifiedNewest
                    | SearchOrder::ModifiedOldest
                    | SearchOrder::CreatedNewest
                    | SearchOrder::CreatedOldest
            )
        );
        let mut filter = None;
        let State {
            documents, fold, ..
        } = &mut *state;
        let result = v.find_with(request, cancel, progress, |path, only_path, expr, scan| {
            let Some(scan) = scan else {
                if !only_path {
                    stats.reads += 1;
                }
                return read(path, only_path);
            };
            if only_path && !by_date {
                return read(path, true);
            }
            // The folder may have been enumerated before an autosave or
            // watcher notification. Preserve the pending queue for later
            // queries, including entries we already passed in this scan.
            if self.write_epoch() != observed {
                let pending = self.2.pending.lock().unwrap();
                observed = self.write_epoch();
                changes = Some(pending.panels.clone());
            }
            let invalidated = changes.as_ref().is_some_and(|log| {
                log.reset_at > epoch || log.latest.get(path).is_some_and(|at| *at > epoch)
            });
            let stamp = if invalidated && !by_date && watch.is_some() {
                Stamp::current(v, path)
            } else {
                scan.stamp(&v.root, path)
            };
            if let Some(panel) = watch.as_deref_mut() {
                // Date sorting observed metadata before visiting any candidates.
                panel.observe(path, stamp, if by_date { epoch } else { observed });
            }
            if only_path {
                return read(path, true);
            }
            if invalidated {
                stats.reads += 1;
                return read(path, false);
            }
            let current = documents
                .get_mut(path)
                .filter(|d| Some(d.stamp) == stamp && d.built.elapsed() < LIFETIME);
            if let Some(item) = current {
                item.generation = generation;
                if filter
                    .get_or_insert_with(|| expr.compile(fold))
                    .as_ref()
                    .is_some_and(|f| !f.possible(&item.mask))
                {
                    if let Some(panel) = watch.as_deref_mut() {
                        panel.include_age(item.built);
                    }
                    stats.skipped += 1;
                    return None;
                }
            }
            stats.reads += 1;
            let Some(text) = read(path, false) else {
                documents.remove(path);
                return None;
            };
            if let Some(stamp) = stamp
                && (documents.len() < MAX_FILES || documents.contains_key(path))
            {
                // A positive candidate is always reread and matched. Only
                // reuse the Unicode trigram computation, never prior hits.
                // Oversized documents all use the same pass-through mask.
                let content =
                    (text.text.len() <= MAX_INPUT).then(|| blake3::hash(text.text.as_bytes()));
                if let Some(item) = documents.get_mut(path)
                    && item.content == content
                {
                    item.stamp = stamp;
                    item.built = Instant::now();
                    item.generation = generation;
                    stats.reused += 1;
                    return Some(text);
                }
                let mask = if content.is_none() {
                    Mask([u64::MAX; 32])
                } else {
                    Mask::new(&text.text, fold)
                };
                documents.insert(
                    path.into(),
                    Document {
                        stamp,
                        built: Instant::now(),
                        mask,
                        content,
                        generation,
                    },
                );
            } else {
                documents.remove(path);
            }
            Some(text)
        });
        documents.retain(|p, d| d.generation == generation || v.paths.contains(p) || v.is_board(p));
        stats.indexed = documents.len();
        stats.signature_bytes = stats.indexed * std::mem::size_of::<Mask>();
        state.stats = stats;
        result
    }
}
