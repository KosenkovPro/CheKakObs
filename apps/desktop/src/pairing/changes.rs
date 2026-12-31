use super::*;
use notify::event::{AccessKind, AccessMode, CreateKind, ModifyKind, RemoveKind};
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::sync::atomic::{AtomicU8, Ordering};
use vault::pair::WatchScope;

const UNKNOWN: u8 = 4;
const LOCAL: u8 = 1;
const PEER: u8 = 2;

// Retain only the changed sides. Paths from OS events never reach the UI,
// logs or MCP, and a burst of writes cannot grow the notification queue.
fn changed(scope: &WatchScope, event: &Event) -> u8 {
    if event.need_rescan() {
        return UNKNOWN;
    }
    let directory = match event.kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => false,
        EventKind::Access(_) => return 0,
        EventKind::Create(CreateKind::Folder) | EventKind::Remove(RemoveKind::Folder) => true,
        EventKind::Create(CreateKind::Any)
        | EventKind::Remove(RemoveKind::Any)
        | EventKind::Modify(ModifyKind::Name(_))
        | EventKind::Any => true,
        _ => false,
    };
    if event.paths.is_empty() {
        return UNKNOWN;
    }
    let mut bits = 0;
    for path in &event.paths {
        let Some((side, relative)) = scope
            .roots()
            .iter()
            .enumerate()
            .find_map(|(i, root)| path.strip_prefix(root).ok().map(|p| (i, p)))
        else {
            bits |= UNKNOWN;
            continue;
        };
        if scope.includes(relative, false) || (directory && scope.includes(relative, true)) {
            bits |= if side == 0 { LOCAL } else { PEER };
        }
    }
    bits
}

pub(super) struct Pending {
    watcher: RecommendedWatcher,
    scope: Arc<WatchScope>,
    bits: Arc<AtomicU8>,
    wake: async_channel::Receiver<()>,
}

impl Pending {
    pub(super) fn start(
        v: &vault::Vault,
        peer: &std::path::Path,
        attachments: bool,
    ) -> Option<Self> {
        let scope = Arc::new(v.pair_watch_scope(peer, attachments).ok()?);
        let bits = Arc::new(AtomicU8::new(0));
        let (send, wake) = async_channel::bounded(1);
        let state = bits.clone();
        let filter = scope.clone();
        let mut watcher = RecommendedWatcher::new(
            move |result: notify::Result<Event>| {
                let mask = result.map_or(UNKNOWN, |e| changed(&filter, &e));
                if mask != 0 && state.fetch_or(mask, Ordering::AcqRel) & mask != mask {
                    let _ = send.try_send(());
                }
            },
            Config::default().with_follow_symlinks(false),
        )
        .ok()?;
        for root in scope.roots() {
            watcher.watch(root, RecursiveMode::Recursive).ok()?;
        }
        Some(Self {
            watcher,
            scope,
            bits,
            wake,
        })
    }

    pub(super) fn attach(self, plan: &Pair, cx: &mut Context<Desk>) -> Monitor {
        let Self {
            watcher,
            scope,
            bits,
            wake,
        } = self;
        if !scope.matches_plan(plan) {
            bits.fetch_or(UNKNOWN, Ordering::Release);
        }
        // Keep OS setup and teardown off the window thread.
        let (lifetime, stop) = async_channel::bounded::<()>(1);
        cx.background_executor()
            .spawn(async move {
                let _ = stop.recv().await;
                drop(watcher);
            })
            .detach();
        let current = Arc::downgrade(&bits);
        cx.spawn(async move |desk, cx| {
            while wake.recv().await.is_ok() {
                let live = desk.update(cx, |d, cx| {
                    let active = d
                        .pairing
                        .as_ref()
                        .or_else(|| d.background_pair())
                        .and_then(|p| p.monitor.as_ref())
                        .is_some_and(|m| current.ptr_eq(&Arc::downgrade(&m.bits)));
                    if active {
                        cx.notify();
                    }
                    active
                });
                if !matches!(live, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        Monitor {
            bits,
            _lifetime: lifetime,
        }
    }
}

pub(super) struct Monitor {
    bits: Arc<AtomicU8>,
    _lifetime: async_channel::Sender<()>,
}

impl Panel {
    pub(crate) fn changes(&self) -> u8 {
        // The apply worker owns the plan now. Its own writes must not invalidate
        // a Stop request. Keep the bits for a cancellation before the first write.
        if self.writing {
            return 0;
        }
        self.monitor
            .as_ref()
            .map_or(0, |m| m.bits.load(Ordering::Acquire))
    }

    pub(super) fn change_label(&self) -> &'static str {
        match self.changes() {
            LOCAL => "Изменения в местной папке",
            PEER => "Изменения во второй папке",
            3 => "Изменения в обеих папках",
            0 if self.monitor.is_none() => {
                "Уведомления недоступны. Перед записью обе папки будут проверены заново."
            }
            0 => "Наблюдение за обеими папками включено",
            _ => "Уведомления о файлах неполны",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{Flag, RenameMode};

    #[test]
    fn pair_events_track_both_roots_and_report_lost_events() {
        let temp = tempfile::tempdir().unwrap();
        let left = temp.path().join("left");
        let right = temp.path().join("right");
        std::fs::create_dir(&left).unwrap();
        std::fs::create_dir(&right).unwrap();
        let v = vault::Vault::open(&left).unwrap();
        let scope = v.pair_watch_scope(&right, false).unwrap();
        let [a, b] = scope.roots();
        let edit = |path| Event::new(EventKind::Modify(ModifyKind::Any)).add_path(path);
        assert_eq!(changed(&scope, &edit(a.join("note.MD"))), LOCAL);
        assert_eq!(changed(&scope, &edit(b.join("idea.md"))), PEER);
        assert_eq!(changed(&scope, &edit(b.join("scan.pdf"))), 0);
        assert_eq!(changed(&scope, &edit(a.join(".hidden/note.md"))), 0);
        let read = Event::new(EventKind::Access(AccessKind::Read)).add_path(a.join("note.md"));
        assert_eq!(changed(&scope, &read), 0);
        let moved = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
            .add_path(a.join("Old"))
            .add_path(b.join("New"));
        assert_eq!(changed(&scope, &moved), LOCAL | PEER);
        let overflow = Event::new(EventKind::Other).set_flag(Flag::Rescan);
        assert_eq!(changed(&scope, &overflow), UNKNOWN);
        let attachments = v.pair_watch_scope(&right, true).unwrap();
        assert_eq!(changed(&attachments, &edit(b.join("scan.pdf"))), PEER);
    }
}
