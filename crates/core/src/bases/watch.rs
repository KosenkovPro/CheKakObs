use super::{File, Result, Vault};
use crate::index::{Scan, Stamp};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Changes received while a table is busy, hidden or holding an editor.
/// After a large batch use the existing complete content comparison.
#[derive(Clone, Default)]
pub struct RowWrites {
    paths: std::collections::BTreeSet<String>,
    all: bool,
}
impl RowWrites {
    pub fn record(&mut self, paths: &std::collections::BTreeSet<String>) {
        if self.all {
            return;
        }
        for path in paths {
            self.paths.insert(path.clone());
            if self.paths.len() > 4096 {
                self.invalidate_all();
                break;
            }
        }
    }

    /// The watcher lost a batch. Keep the full comparison queued even if
    /// further individual hints arrive before the view is ready.
    pub fn invalidate_all(&mut self) {
        self.paths.clear();
        self.all = true;
    }

    pub fn pending(&self) -> bool {
        self.all || !self.paths.is_empty()
    }
}

struct Dependency {
    path: String,
    stamp: Option<Stamp>,
    hash: Option<blake3::Hash>,
    full: bool,
}
impl Dependency {
    fn changed(&self, v: &Vault) -> bool {
        if v.is_board(&self.path) {
            return v.board_bytes(&self.path).ok().map(|b| blake3::hash(&b)) != self.hash;
        }
        File::source(&self.path, v, self.full)
            .ok()
            .map(|s| blake3::hash(s.as_bytes()))
            != self.hash
    }
}

/// Includes rows rejected by filters and files that failed to parse. The
/// containing vault's index generation is checked separately by the caller.
#[derive(Default)]
pub struct RowWatch {
    pub(super) language: Option<crate::UiLanguage>,
    host: Option<Dependency>,
    stamps: Vec<(String, Option<Stamp>)>,
    clock: Option<(jiff::Zoned, bool)>,
    inputs: Vec<Dependency>,
    cursor: AtomicUsize,
}
impl RowWatch {
    pub(super) fn merge_rows(&mut self, other: Self) {
        self.stamps.extend(other.stamps);
        self.inputs.extend(other.inputs);
    }
    pub(super) fn matches_row(&self, v: &Vault, path: &str) -> bool {
        self.inputs
            .iter()
            .find(|dep| dep.path == path)
            .is_some_and(|dep| dep.hash.is_some() && !dep.changed(v))
    }
    /// Navigation follows a displayed file identity, not its position in a
    /// freshly sorted query. Check just that file and the host on the UI thread.
    pub fn navigation_changed(&self, v: &Vault, path: &str) -> bool {
        if !(v.contains_note(path)
            || v.is_board(path)
            || v.is_base(path)
            || v.local_media(path).is_some())
        {
            return true;
        }
        self.row_changed(v, path)
    }

    pub(super) fn has_file_stamp(&self, path: &str) -> bool {
        self.stamps
            .iter()
            .any(|(p, stamp)| p == path && stamp.is_some())
    }

    pub(super) fn row_changed(&self, v: &Vault, path: &str) -> bool {
        if v.canonical_file(path).is_err()
            || self.host.as_ref().is_some_and(|host| host.changed(v))
            || self.context_changed(v)
        {
            return true;
        }
        let mut scan = Scan::default();
        self.stamps
            .iter()
            .any(|(p, stamp)| p == path && scan.stamp(&v.root, p) != *stamp)
            || self.inputs.iter().any(|dep| {
                dep.path == path && (scan.stamp(&v.root, path) != dep.stamp || dep.changed(v))
            })
    }

    pub(super) fn start_clock(&mut self, now: &jiff::Zoned, minute: bool) {
        self.clock = Some((now.clone(), minute));
    }
    pub(super) fn metadata(&mut self, file: &mut File<'_>, v: &Vault, scan: &mut Scan) {
        if !v.paths.contains(file.path)
            && !v.assets.contains(file.path)
            && !v.canvases.contains(file.path)
            && !v.bases.contains(file.path)
        {
            return;
        }
        file.stamp = scan.stamp(&v.root, file.path);
        self.stamps.push((file.path.to_owned(), file.stamp));
    }
    pub(super) fn load(
        &mut self,
        file: &mut File<'_>,
        v: &Vault,
        tags: bool,
        links: bool,
        mut scan: Option<&mut Scan>,
    ) -> Result<()> {
        let canvas = links && v.is_board(file.path);
        if !canvas && !v.paths.contains(file.path) {
            return Ok(());
        }
        let stamp = scan.as_mut().and_then(|s| s.stamp(&v.root, file.path));
        let full = tags || links;
        let raw = if canvas {
            v.board_bytes(file.path)
        } else {
            File::source(file.path, v, full).map(String::into_bytes)
        };
        let dep = Dependency {
            path: file.path.into(),
            stamp,
            hash: raw.as_ref().ok().map(|s| blake3::hash(s)),
            full,
        };
        if scan.is_some() {
            self.inputs.push(dep)
        } else {
            self.host = Some(dep)
        }
        let raw = raw?;
        if canvas {
            file.collect_board(v.decode_board(file.path, &raw)?)
        } else {
            file.parse(std::str::from_utf8(&raw).map_err(crate::err)?, tags, links)
        }
    }
    pub fn changed(&self, v: &Vault, cancel: impl Fn() -> bool) -> bool {
        self.check_changes(v, cancel, false, None)
    }

    /// Check every written dependency even if a directory scan reports the
    /// same timestamps. This includes filtered-out rows and linked formulas.
    pub fn changed_after_writes(
        &self,
        v: &Vault,
        writes: &RowWrites,
        cancel: impl Fn() -> bool,
    ) -> bool {
        self.check_changes(v, cancel, writes.all, Some(writes))
    }

    /// An explicit export must not rely on the background poller's rolling
    /// sample when an input changed without changing its size or timestamps.
    pub fn changed_for_export(&self, v: &Vault, cancel: impl Fn() -> bool) -> bool {
        self.check_changes(v, cancel, true, None)
    }

    fn check_changes(
        &self,
        v: &Vault,
        cancel: impl Fn() -> bool,
        complete: bool,
        writes: Option<&RowWrites>,
    ) -> bool {
        if cancel() {
            return false;
        }
        if self.host.as_ref().is_some_and(|host| host.changed(v)) {
            return true;
        }
        if self.context_changed(v) {
            return true;
        }
        self.check_files(v, cancel, complete, writes)
    }

    fn context_changed(&self, v: &Vault) -> bool {
        if self
            .language
            .is_some_and(|language| v.base_language() != language)
        {
            return true;
        }
        if let Some((then, minute)) = &self.clock {
            let now = super::temporal::clock();
            if now.date() != then.date()
                || (*minute
                    && now.timestamp().as_second().div_euclid(60)
                        != then.timestamp().as_second().div_euclid(60))
            {
                return true;
            }
        }
        false
    }

    fn check_files(
        &self,
        v: &Vault,
        cancel: impl Fn() -> bool,
        complete: bool,
        writes: Option<&RowWrites>,
    ) -> bool {
        let mut scan = Scan::default();
        for (path, stamp) in &self.stamps {
            if cancel() {
                return false;
            }
            if scan.stamp(&v.root, path) != *stamp {
                return true;
            }
        }
        if self.inputs.is_empty() {
            return false;
        }
        for dep in &self.inputs {
            if cancel() {
                return false;
            }
            if scan.stamp(&v.root, &dep.path) != dep.stamp
                || (!complete
                    && writes.is_some_and(|w| w.paths.contains(&dep.path))
                    && dep.changed(v))
            {
                return true;
            }
        }
        if complete {
            return self.inputs.iter().any(|dep| cancel() || dep.changed(v));
        }
        // Check a rolling sample of the actual bytes even on filesystems
        // where a rewrite can preserve file size and all reported timestamps.
        let count = self.inputs.len().min(4);
        let first = self.cursor.fetch_add(count, Ordering::Relaxed);
        (0..count)
            .any(|n| !cancel() && self.inputs[first.wrapping_add(n) % self.inputs.len()].changed(v))
    }
}
