use super::{File, Result, Vault};
use crate::index::{Scan, Stamp};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Dependency {
    path: String,
    stamp: Option<Stamp>,
    hash: Option<blake3::Hash>,
    tags: bool,
}
impl Dependency {
    fn changed(&self, v: &Vault) -> bool {
        File::source(&self.path, v, self.tags)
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
    inputs: Vec<Dependency>,
    cursor: AtomicUsize,
}
impl RowWatch {
    pub(super) fn load(
        &mut self,
        file: &mut File<'_>,
        v: &Vault,
        tags: bool,
        mut scan: Option<&mut Scan>,
    ) -> Result<()> {
        if !v.paths.contains(file.path) {
            return Ok(());
        }
        let stamp = scan.as_mut().and_then(|s| s.stamp(&v.root, file.path));
        let raw = File::source(file.path, v, tags);
        let dep = Dependency {
            path: file.path.into(),
            stamp,
            hash: raw.as_ref().ok().map(|s| blake3::hash(s.as_bytes())),
            tags,
        };
        if scan.is_some() {
            self.inputs.push(dep)
        } else {
            self.host = Some(dep)
        }
        file.parse(&raw?, tags)
    }
    pub fn changed(&self, v: &Vault, cancel: impl Fn() -> bool) -> bool {
        if cancel() {
            return false;
        }
        if self.host.as_ref().is_some_and(|host| host.changed(v)) {
            return true;
        }
        if self.inputs.is_empty() {
            return false;
        }
        let mut scan = Scan::default();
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
