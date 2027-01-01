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
    // Store one boundary per notification burst, not an epoch per file.
    epochs: Vec<(usize, u64)>,
}

impl PanelWatch {
    pub(super) fn begin(&mut self, epoch: u64) {
        self.paths.clear();
        self.files.clear();
        self.epochs.clear();
        self.write_epoch = epoch;
        self.oldest = Instant::now();
    }

    pub(super) fn observe(&mut self, path: &str, stamp: Option<Stamp>, epoch: u64) {
        if self.epochs.last().map_or(self.write_epoch, |&(_, e)| e) != epoch {
            self.epochs.push((self.files.len(), epoch));
        }
        // Keep misses too. A malformed Canvas or unreadable file can become
        // searchable again without any change in the vault's path set.
        // One contiguous path buffer avoids a heap allocation per candidate.
        self.paths.push_str(path);
        self.files.push((self.paths.len(), stamp));
    }

    /// Check only known writes, without a second directory walk. A change
    /// already covered by a fresh read must not restart a long-running query.
    fn needs_correction(&mut self, index: &SearchIndex, owner: &PanelQuery) -> bool {
        if self.files.is_empty() || owner.cancelled() || self.write_epoch == index.write_epoch() {
            return false;
        }
        let (end_epoch, log) = {
            let pending = index.2.pending.lock().unwrap();
            (index.write_epoch(), pending.panels.clone())
        };
        if log.reset_at > self.write_epoch {
            return true;
        }
        let mut epochs = self.epochs.iter().peekable();
        let mut epoch = self.write_epoch;
        let mut start = 0;
        for (i, &(end, _)) in self.files.iter().enumerate() {
            if owner.cancelled() {
                return false;
            }
            if let Some(&(_, next)) = epochs.next_if(|(at, _)| *at == i) {
                epoch = next;
            }
            if log
                .latest
                .get(&self.paths[start..end])
                .is_some_and(|&write| write > epoch)
            {
                return true;
            }
            start = end;
        }
        self.write_epoch = end_epoch;
        false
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
            epochs: Vec::new(),
        };
        let mut result = self.run_watched(
            v,
            request,
            || owner.cancelled(),
            progress,
            |path, only_path| v.search_document(path, only_path),
            Some(&mut watch),
        );
        if watch.needs_correction(self, owner) && !owner.cancelled() {
            // Keep the first preview visible. Reuse the exact request, including
            // selection and viewport. Further edits go through the normal poll.
            result = self.run_watched(
                v,
                request,
                || owner.cancelled(),
                |_| {},
                |path, only_path| v.search_document(path, only_path),
                Some(&mut watch),
            );
        }
        watch.epochs = Vec::new();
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
