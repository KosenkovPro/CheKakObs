use super::{File, Result, Vault};
use crate::index::{Scan, Stamp};
use std::sync::atomic::{AtomicUsize, Ordering};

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
    host: Option<Dependency>,
    stamps: Vec<(String, Option<Stamp>)>,
    clock: Option<(jiff::Zoned, bool)>,
    inputs: Vec<Dependency>,
    cursor: AtomicUsize,
}
impl RowWatch {
    pub(super) fn matches_row(&self, v: &Vault, path: &str) -> bool {
        self.inputs
            .iter()
            .find(|dep| dep.path == path)
            .is_some_and(|dep| dep.hash.is_some() && !dep.changed(v))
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
        if cancel() {
            return false;
        }
        if self.host.as_ref().is_some_and(|host| host.changed(v)) {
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
            if scan.stamp(&v.root, &dep.path) != dep.stamp {
                return true;
            }
        }
        // Check a rolling sample of the actual bytes even on filesystems
        // where a rewrite can preserve file size and all reported timestamps.
        let count = self.inputs.len().min(4);
        let first = self.cursor.fetch_add(count, Ordering::Relaxed);
        (0..count)
            .any(|n| !cancel() && self.inputs[first.wrapping_add(n) % self.inputs.len()].changed(v))
    }
}
