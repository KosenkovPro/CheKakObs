//! OS events are invalidation hints only. The existing vault rescan owns
//! discovery, path validation and all reads, including after a missed event.
use super::*;
use notify::event::{AccessKind, AccessMode, ModifyKind};
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::BTreeSet;
use std::path::{Component, Path};
use std::sync::{
    Mutex,
    atomic::{AtomicU8, Ordering},
};

const STARTING: u8 = 0;
const SUBSCRIBED: u8 = 1;
const POLLING: u8 = 2;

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
            #[cfg(windows)]
            let name = name.replace('\\', "/");
            #[cfg(not(windows))]
            let name = name.to_owned();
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
    _lifetime: async_channel::Sender<()>,
    mode: Arc<AtomicU8>,
    batches: u64,
    resets: u64,
    queued: bool,
    manual: bool,
    started: Option<std::time::Instant>,
    completed: u64,
    elapsed_ms: Option<u64>,
    failed: bool,
    last_mode: u8,
    rebuild: Option<Arc<vault::PanelQuery>>,
    report: Option<vault::SearchBuild>,
    outcome: &'static str,
}

impl Monitor {
    pub(super) fn start(v: &Vault, cx: &mut Context<Desk>) -> Self {
        let changes = Arc::new(Mutex::new(Batch::default()));
        let pending = changes.clone();
        let root = v.index_watch_root().to_owned();
        let (lifetime, stop) = async_channel::bounded(1);
        let mode = Arc::new(AtomicU8::new(STARTING));
        let state = mode.clone();
        let restart = lifetime.downgrade();
        let (wake, events) = async_channel::bounded(1);
        let active = Arc::downgrade(&changes);
        // Keep only one dirty signal per burst. The same scanner also services
        // launches, so no additional concurrent vault readers are needed.
        cx.spawn(async move |desk, cx| {
            while events.recv().await.is_ok() {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(300))
                    .await;
                let _ = events.try_recv();
                let live = desk.update(cx, |d, _| {
                    if d.index_events
                        .as_ref()
                        .is_some_and(|m| active.ptr_eq(&Arc::downgrade(&m.changes)))
                    {
                        d.explorer.request_scan();
                        true
                    } else {
                        false
                    }
                });
                if !matches!(live, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        let bg = cx.background_executor().clone();
        cx.background_executor()
            .spawn(async move {
                let mut retry = 2;
                while !stop.is_closed() {
                    let base = root.clone();
                    let queue = pending.clone();
                    let signal = wake.clone();
                    let retry_signal = restart.clone();
                    let subscribe = || {
                        if root.canonicalize().ok().as_ref() != Some(&root) {
                            return None;
                        }
                        let mut watcher = RecommendedWatcher::new(
                            move |event: notify::Result<Event>| {
                                let failed = event.is_err();
                                let mut batch = queue.lock().unwrap();
                                let idle = !batch.reset && batch.names.is_empty();
                                batch.push(&base, event);
                                if idle && (batch.reset || !batch.names.is_empty()) {
                                    let _ = signal.try_send(());
                                }
                                if failed && let Some(tx) = retry_signal.upgrade() {
                                    let _ = tx.try_send(());
                                }
                            },
                            Config::default().with_follow_symlinks(false),
                        )
                        .ok()?;
                        watcher.watch(&root, RecursiveMode::Recursive).ok()?;
                        Some(watcher)
                    };
                    if let Some(watcher) = subscribe() {
                        if state.swap(SUBSCRIBED, Ordering::AcqRel) == POLLING {
                            // A write may have preserved mtime and size during the gap.
                            pending.lock().unwrap().reset = true;
                            let _ = wake.try_send(());
                        }
                        let started = std::time::Instant::now();
                        let _ = stop.recv().await;
                        drop(watcher);
                        if started.elapsed().as_secs() >= 60 {
                            retry = 2
                        }
                    }
                    state.store(POLLING, Ordering::Release);
                    if stop.is_closed() {
                        break;
                    }
                    let _ = stop.try_recv();
                    launch::wait_for_scan(bg.timer(std::time::Duration::from_secs(retry)), &stop)
                        .await;
                    retry = (retry * 2).min(60);
                }
            })
            .detach();
        Self {
            changes,
            _lifetime: lifetime,
            mode,
            batches: 0,
            resets: 0,
            queued: false,
            manual: false,
            started: None,
            completed: 0,
            elapsed_ms: None,
            failed: false,
            last_mode: STARTING,
            rebuild: None,
            report: None,
            outcome: "idle",
        }
    }
}

impl Monitor {
    pub(super) fn state(&self) -> serde_json::Value {
        let mode = match self.mode.load(Ordering::Acquire) {
            SUBSCRIBED => "subscribed",
            POLLING => "polling",
            _ => "starting",
        };
        serde_json::json!({"mode":mode,"batches":self.batches,"resets":self.resets,
            "queued":self.queued,"scanning":self.started.is_some(),"manual":self.manual,
            "scans":self.completed,"lastDurationMs":self.elapsed_ms,"failed":self.failed})
    }
}

impl Desk {
    pub(super) fn can_rebuild_search(&self, stop: bool) -> bool {
        let Some(m) = &self.index_events else {
            return false;
        };
        if stop {
            return m.rebuild.as_ref().is_some_and(|t| !t.cancelled());
        }
        m.rebuild.is_none()
            && self.workspace.search_enabled
            && self.opening_vault.is_none()
            && self.move_progress.is_none()
    }

    pub(super) fn cancel_search_rebuild(&mut self) {
        if let Some(m) = self.index_events.as_mut()
            && let Some(token) = m.rebuild.as_ref()
        {
            token.cancel();
            m.rebuild = None;
            m.outcome = "cancelled";
        }
    }

    pub(super) fn search_rebuild(&mut self, stop: bool, cx: &mut Context<Self>) {
        if !self.can_rebuild_search(stop) {
            return;
        }
        if stop {
            if let Some(m) = self.index_events.as_mut()
                && let Some(token) = m.rebuild.as_ref()
            {
                token.cancel();
                m.outcome = "cancelling";
            }
            cx.notify();
            return;
        }
        let Some(m) = self.index_events.as_mut() else {
            return;
        };
        let token = Arc::new(vault::PanelQuery::default());
        let job = Arc::downgrade(&token);
        let active = job.clone();
        m.rebuild = Some(token);
        m.report = None;
        m.outcome = "running";
        let index = self.search_index.clone();
        let v = self.v.clone();
        let exclusions = self.workspace.search.excluded.clone();
        let (tx, rx) = async_channel::bounded(1);
        let task = cx.background_executor().spawn(async move {
            index.rebuild(
                &v,
                &exclusions,
                || active.upgrade().is_none_or(|t| t.cancelled()),
                |report| {
                    let _ = tx.try_send(report);
                },
            )
        });
        cx.spawn(async move |desk, cx| {
            while let Ok(progress) = rx.recv().await {
                if desk
                    .update(cx, |d, cx| {
                        if let Some(m) = d.index_events.as_mut()
                            && m.rebuild
                                .as_ref()
                                .is_some_and(|token| job.ptr_eq(&Arc::downgrade(token)))
                        {
                            m.report = Some(progress);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = task.await;
            let _ = desk.update(cx, |d, cx| {
                let Some(m) = d.index_events.as_mut() else {
                    return;
                };
                if !m
                    .rebuild
                    .as_ref()
                    .is_some_and(|token| job.ptr_eq(&Arc::downgrade(token)))
                {
                    return;
                }
                m.rebuild = None;
                let lang = d.appearance.language;
                match result {
                    Ok(Some(report)) => {
                        m.report = Some(report);
                        m.outcome = "complete";
                        d.status = format!(
                            "{} {} · {} {} · {} {}",
                            lang.text("В индексе", "Indexed"),
                            report.indexed,
                            lang.text("Исключено", "Excluded"),
                            report.excluded,
                            lang.text("Без индекса", "Unindexed"),
                            report.unreadable + report.changed + report.over_limit
                        );
                        if !d.term.is_empty() {
                            d.refresh(cx);
                        }
                    }
                    Ok(None) => {
                        m.outcome = "cancelled";
                        d.status = lang
                            .text("Перестроение индекса отменено", "Search rebuild cancelled")
                            .into();
                    }
                    Err(e) => {
                        m.outcome = "failed";
                        d.status = e;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn can_refresh_index(&self) -> bool {
        self.index_events
            .as_ref()
            .is_some_and(|m| !m.queued && !m.manual)
            && self.move_progress.is_none()
            && self.opening_vault.is_none()
            && self.review.is_none()
    }

    pub(super) fn request_index_update(&mut self, cx: &mut Context<Self>) {
        if !self.can_refresh_index() {
            return;
        }
        if let Some(m) = &mut self.index_events {
            m.queued = true;
            self.explorer.request_scan();
            cx.notify();
        }
    }

    pub(super) fn index_snapshot(&self) -> Option<serde_json::Value> {
        let monitor = self.index_events.as_ref()?;
        let mut state = monitor.state();
        state["searchStats"] = serde_json::json!(self.search_index.try_stats(&self.v));
        state["searchBuild"] = serde_json::json!({"state":monitor.outcome,"progress":monitor.report,"canStart":self.can_rebuild_search(false),"canCancel":self.can_rebuild_search(true)});
        state["notes"] = serde_json::json!(self.v.indexed_note_count());
        state["canRefresh"] = serde_json::json!(self.can_refresh_index());
        Some(state)
    }

    pub(super) fn begin_index_scan(&mut self, cx: &mut Context<Self>) {
        let Some(m) = &mut self.index_events else {
            return;
        };
        if self.move_progress.is_some() {
            return;
        }
        m.started = Some(std::time::Instant::now());
        m.manual = std::mem::take(&mut m.queued);
        if m.manual {
            cx.notify()
        }
    }

    pub(super) fn finish_index_scan(
        &mut self,
        current: bool,
        success: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(m) = &mut self.index_events else {
            return;
        };
        let Some(started) = m.started.take() else {
            return;
        };
        let manual = std::mem::take(&mut m.manual);
        if !current {
            // A tab or vault snapshot changed while the worker was reading.
            // A replacement Monitor never inherits a request from another vault.
            m.queued |= manual;
            if manual {
                self.explorer.request_scan();
                cx.notify()
            }
            return;
        }
        m.completed = m.completed.saturating_add(1);
        m.elapsed_ms = Some(started.elapsed().as_millis() as u64);
        let mode = m.mode.load(Ordering::Acquire);
        let failed = !success;
        let changed = m.last_mode != mode || m.failed != failed;
        m.last_mode = mode;
        m.failed = failed;
        if changed || manual {
            cx.notify()
        }
    }

    pub(super) fn index_indicator(&self, desk: WeakEntity<Desk>, w: &Window) -> Option<AnyElement> {
        let m = self.index_events.as_ref()?;
        if !self.appearance.status || (w.viewport_size().width < px(600.) && !m.failed) {
            return None;
        }
        let lang = self.appearance.language;
        let mode = m.mode.load(Ordering::Acquire);
        let label = if m.manual || m.queued {
            lang.text("Обновление индекса…", "Refreshing index…")
        } else if m.failed {
            lang.text("Не удалось обновить индекс", "Index refresh failed")
        } else if mode == POLLING {
            lang.text("Индекс · периодическая проверка", "Index · periodic checks")
        } else if mode == STARTING {
            lang.text("Подключение наблюдателя…", "Starting file monitor…")
        } else {
            lang.text(
                "Индекс · отслеживание изменений",
                "Index · watching for changes",
            )
        };
        let mut text = format!(
            "{label} · {} {}",
            lang.text("Заметок", "Notes"),
            self.v.indexed_note_count()
        );
        if let Some(report) = m.report
            && matches!(m.outcome, "running" | "complete")
        {
            text.push_str(&format!(
                " · {} {}/{} · {} {}",
                lang.text("Поиск", "Search"),
                report.visited,
                report.total,
                lang.text("В индексе", "Indexed"),
                report.indexed
            ));
        }
        if let Some(ms) = m.elapsed_ms {
            text.push_str(&format!(
                " · {} {ms} {}",
                lang.text("Обход", "Scan"),
                lang.text("мс", "ms")
            ));
        }
        let enabled = self.can_refresh_index();
        if enabled {
            text.push_str(lang.text(" · Обновить индекс", " · Refresh index"))
        }
        let session = Arc::downgrade(&self.vault_session);
        Some(
            div()
                .id("status-index")
                .role(Role::Button)
                .aria_label(text.clone())
                .flex()
                .items_center()
                .gap_1()
                .px_1()
                .rounded_sm()
                .flex_none()
                .text_sm()
                .when(enabled, |b| {
                    b.cursor_pointer().hover(|b| b.bg(self.chrome_hover()))
                })
                .when(m.failed || m.queued || m.manual, |b| {
                    b.text_color(self.accent())
                })
                .child(self.glyph(Icon::Refresh, 14.))
                .when(m.rebuild.is_some(), |b| {
                    let r = m.report.unwrap_or_default();
                    b.child(format!("{}/{}", r.visited, r.total))
                })
                .when(m.failed, |b| b.child("!"))
                .when(!m.failed && (m.queued || m.manual), |b| b.child("…"))
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(text.clone()).build(w, cx)
                })
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    if enabled {
                        let _ = desk.update(cx, |d, cx| {
                            if session.ptr_eq(&Arc::downgrade(&d.vault_session))
                                && !d.mcp_dialog_open()
                            {
                                d.request_index_update(cx)
                            }
                        });
                    }
                })
                .into_any_element(),
        )
    }

    pub(super) fn flush_index_events(&mut self, cx: &mut Context<Self>) {
        if self.move_progress.is_some() {
            return;
        }
        let Some(monitor) = &mut self.index_events else {
            return;
        };
        let mut batch = match monitor.changes.try_lock() {
            Ok(mut guard) => std::mem::take(&mut *guard),
            Err(_) if monitor.manual => Batch::default(),
            Err(_) => return,
        };
        batch.reset |= monitor.manual;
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
