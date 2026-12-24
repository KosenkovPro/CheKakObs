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
pub struct SearchIndex(Arc<Mutex<State>>);
#[derive(Default, Clone, Copy, Debug)]
pub struct SearchStats {
    pub reads: usize,
    pub skipped: usize,
    pub indexed: usize,
    pub signature_bytes: usize,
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
        self.folders.get_mut(parent)?.remove(name)
    }
}
/// A reading page may use several disjoint path filters. Watch the whole
/// immutable path set, independently of the most recent indexed search.
pub struct QueryWatch {
    stamps: Vec<Option<Stamp>>,
    created: Instant,
}
impl QueryWatch {
    pub(crate) fn stamp_at(&self, i: usize) -> Option<Stamp> {
        self.stamps.get(i).copied().flatten()
    }
    pub fn capture(v: &Vault, cancel: impl Fn() -> bool) -> Option<Self> {
        let mut scan = Scan::default();
        let mut stamps = Vec::with_capacity(v.paths.len());
        for path in v.paths.iter().chain(&v.canvases) {
            if cancel() {
                return None;
            }
            stamps.push(scan.stamp(&v.root, path))
        }
        Some(Self {
            stamps,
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
                .any(|(stamp, path)| cancel() || *stamp != scan.stamp(&v.root, path))
    }
}
#[derive(Default)]
struct Fold(HashMap<char, u32>);
impl Fold {
    // Match regex's Unicode *simple* folding (e.g. final sigma, long s and Kelvin).
    fn code(&mut self, c: char) -> u32 {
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
struct Mask([u64; 32]);
impl Mask {
    fn new(s: &str, fold: &mut Fold) -> Self {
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
    fn contains(&self, other: &Self) -> bool {
        self.0.iter().zip(&other.0).all(|(a, b)| a & b == *b)
    }
}
impl SearchIndex {
    pub fn stats(&self) -> SearchStats {
        self.0.lock().unwrap().stats
    }
    pub fn changed(&self, v: &Vault) -> bool {
        let Ok(state) = self.0.try_lock() else {
            return false;
        };
        if state.root != v.root {
            return false;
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
        state.generation += 1;
        let generation = state.generation;
        let mut stats = SearchStats::default();
        let mut scan = Scan::default();
        let mut mask = None;
        let State {
            documents, fold, ..
        } = &mut *state;
        let result = v.find_with(request, cancel, progress, |path, only_path, literal| {
            if only_path {
                return read(path, true);
            }
            let stamp = scan.stamp(&v.root, path);
            let needle = literal
                .filter(|s| s.chars().nth(2).is_some())
                .map(|s| mask.get_or_insert_with(|| Mask::new(s, fold)));
            let current = documents
                .get_mut(path)
                .filter(|d| Some(d.stamp) == stamp && d.built.elapsed() < LIFETIME);
            if let Some(item) = current {
                item.generation = generation;
                if needle.is_some_and(|m| !item.mask.contains(m)) {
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
                let mask = if text.text.len() > MAX_INPUT {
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
