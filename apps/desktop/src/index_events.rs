//! OS events are invalidation hints only. The existing vault rescan owns
//! discovery, path validation and all reads, including after a missed event.
use super::*;
use notify::event::{AccessKind, AccessMode, ModifyKind};
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::BTreeSet;
use std::path::{Component, Path};
use std::sync::Mutex;

#[derive(Default)]
struct Batch {
    names: BTreeSet<String>,
    bytes: usize,
    reset: bool,
}

impl Batch {
    fn push(&mut self, root: &Path, event: notify::Result<Event>) {
        if self.reset {
            return;
        }
        let Ok(event) = event else {
            self.reset = true;
            return;
        };
        if event.need_rescan() || event.paths.is_empty() {
            self.reset = true;
            return;
        }
        let structural = match event.kind {
            EventKind::Access(AccessKind::Close(AccessMode::Write)) => false,
            EventKind::Access(_) => return,
            EventKind::Modify(ModifyKind::Name(_)) => true,
            EventKind::Modify(_) => false,
            _ => true,
        };
        for path in event.paths {
            let Ok(relative) = path.strip_prefix(root) else {
                self.reset = true;
                return;
            };
            if relative.as_os_str().is_empty() {
                self.reset = true;
                return;
            }
            if relative.components().any(|c| !matches!(c, Component::Normal(name) if !name.as_encoded_bytes().starts_with(b"."))) {
                continue;
            }
            let Some(name) = relative.to_str() else {
                continue;
            };
            if !structural
                && !relative.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("canvas")
                })
            {
                continue;
            }
            let name = name.replace('\\', "/");
            if self.names.contains(&name) {
                continue;
            }
            self.bytes += name.len();
            if self.names.len() >= 4096 || self.bytes > 1 << 20 {
                self.reset = true;
                return;
            }
            self.names.insert(name);
        }
    }
}

pub(super) struct Monitor {
    changes: Arc<Mutex<Batch>>,
    // Dropping the owner on vault switch closes this channel. Teardown can
    // wait for Windows callbacks and must stay off the GPUI thread.
    lifetime: async_channel::Sender<()>,
    subscribed: Arc<std::sync::atomic::AtomicBool>,
    batches: u64,
    resets: u64,
}

impl Monitor {
    pub(super) fn start(v: &Vault, cx: &mut Context<Desk>) -> Self {
        let changes = Arc::new(Mutex::new(Batch::default()));
        let pending = changes.clone();
        let root = v.index_watch_root().to_owned();
        let (lifetime, stop) = async_channel::bounded(1);
        let subscribed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ready = subscribed.clone();
        cx.background_executor()
            .spawn(async move {
                let base = root.clone();
                let Ok(mut watcher) = RecommendedWatcher::new(
                    move |event: notify::Result<Event>| {
                        pending.lock().unwrap().push(&base, event);
                    },
                    Config::default().with_follow_symlinks(false),
                ) else {
                    return;
                };
                if !stop.is_closed() && watcher.watch(&root, RecursiveMode::Recursive).is_ok() {
                    ready.store(true, std::sync::atomic::Ordering::Release);
                    let _ = stop.recv().await;
                }
            })
            .detach();
        Self {
            changes,
            lifetime,
            subscribed,
            batches: 0,
            resets: 0,
        }
    }
}

impl Monitor {
    pub(super) fn state(&self) -> serde_json::Value {
        let mode = if self.lifetime.is_closed() {
            "polling"
        } else if self.subscribed.load(std::sync::atomic::Ordering::Acquire) {
            "subscribed"
        } else {
            "starting"
        };
        serde_json::json!({"mode":mode,"batches":self.batches,"resets":self.resets})
    }
}

impl Desk {
    pub(super) fn flush_index_events(&mut self, cx: &mut Context<Self>) {
        if self.move_progress.is_some() {
            return;
        }
        let Some(monitor) = &mut self.index_events else {
            return;
        };
        let mut batch = {
            let Ok(mut guard) = monitor.changes.try_lock() else {
                return;
            };
            std::mem::take(&mut *guard)
        };
        if !batch.reset {
            if batch.names.is_empty() {
                return;
            }
            batch.reset = batch.names.iter().any(|path| self.v.indexed_folder(path));
        }
        if batch.reset {
            monitor.resets = monitor.resets.saturating_add(1);
            self.search_index.invalidate_all();
            self.scan_tags(cx);
            self.discard_graph_sources(None, cx);
        } else {
            // New names enter via rescan. Do not query or open any event path.
            batch
                .names
                .retain(|p| self.v.contains_note(p) || self.v.is_board(p));
            if batch.names.is_empty() {
                return;
            }
            monitor.batches = monitor.batches.saturating_add(1);
            self.search_index.invalidate_paths(&batch.names);
            if let Some(tags) = &mut self.tags {
                tags.invalidate_paths(&batch.names);
            }
        }
        if batch.reset || self.graph_sources_affected(&batch.names, cx) {
            if !batch.reset {
                self.forget_graph_rewrites(&batch.names, cx);
            }
            self.refresh_visible_graphs(cx);
            self.refresh_detached_graphs_after_save(cx);
        }
        if Arc::weak_count(&self.quick_alias_epoch) != 0 {
            self.quick_alias_epoch = Arc::default();
        }
        let changed = if batch.reset {
            SourceChanges::All
        } else {
            self.invalidate_live_sources(batch.names.iter().map(String::as_str));
            SourceChanges::Paths(Arc::new(batch.names))
        };
        self.update_source_views(changed, cx);
        // The panel poll below compares write epochs, including scans which
        // were in flight while an external writer replaced the old contents.
        cx.notify();
    }
}
