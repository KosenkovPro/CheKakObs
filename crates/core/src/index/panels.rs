//! A panel lives until its query is replaced or its window closes. Embedded
//! queries share masks, but must never replace a panel's observation set.
use super::*;
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

/// One token per panel request. The index only keeps weak references.
#[derive(Default)]
pub struct PanelQuery {
    cancelled: AtomicBool,
    watch: OnceLock<PanelWatch>,
}

impl PanelQuery {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

pub(super) struct PanelWatch {
    write_epoch: u64,
    root: PathBuf,
    oldest: Instant,
    paths: String,
    files: Vec<(usize, Option<Stamp>)>,
}

impl PanelWatch {
    pub(super) fn observe(&mut self, path: &str, stamp: Option<Stamp>) {
        // Keep misses too. A malformed Canvas or unreadable file can become
        // searchable again without any change in the vault's path set.
        // One contiguous path buffer avoids a heap allocation per candidate.
        self.paths.push_str(path);
        self.files.push((self.paths.len(), stamp));
    }

    pub(super) fn include_age(&mut self, built: Instant) {
        self.oldest = self.oldest.min(built);
    }
}

impl SearchIndex {
    pub fn find_panel(
        &self,
        v: &Vault,
        request: SearchRequest<'_>,
        owner: &Arc<PanelQuery>,
        progress: impl FnMut(&Results),
    ) -> Results {
        let mut watch = PanelWatch {
            write_epoch: self.write_epoch(),
            root: v.root.clone(),
            oldest: Instant::now(),
            paths: String::new(),
            files: Vec::new(),
        };
        let result = self.run_watched(
            v,
            request,
            || owner.cancelled(),
            progress,
            |path, only_path| v.search_document(path, only_path),
            Some(&mut watch),
        );
        let mut panels = self.1.lock().unwrap();
        panels.retain(|p| p.strong_count() > 0);
        if !owner.cancelled() && !watch.files.is_empty() && owner.watch.set(watch).is_ok() {
            panels.push(Arc::downgrade(owner));
        }
        result
    }

    pub fn changed_panels(&self, v: &Vault) -> Vec<Arc<PanelQuery>> {
        let panels = {
            let mut active = self.1.lock().unwrap();
            active.retain(|p| p.strong_count() > 0);
            active.clone()
        };
        let (epoch, changes) = {
            let pending = self.2.pending.lock().unwrap();
            (self.write_epoch(), pending.panels.clone())
        };
        // One directory enumeration per folder, even for overlapping windows.
        let mut scan = Scan::default();
        panels
            .iter()
            .filter_map(|p| p.upgrade())
            .filter(|owner| {
                let Some(panel) = owner.watch.get() else {
                    return false;
                };
                let mut start = 0;
                !owner.cancelled()
                    && panel.root == v.root
                    && (panel.write_epoch < changes.reset_at
                        || panel.oldest.elapsed() >= LIFETIME
                        || panel.files.iter().any(|&(end, old)| {
                            let path = &panel.paths[start..end];
                            start = end;
                            (panel.write_epoch < epoch
                                && changes
                                    .latest
                                    .get(path)
                                    .is_some_and(|&e| e > panel.write_epoch))
                                || scan.stamp(&v.root, path) != old
                        }))
                    && !owner.cancelled()
            })
            .collect()
    }
}
