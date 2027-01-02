//! The watcher lives only while an enabled package view requests file events.
//! Its callback never blocks and the UI receives only normalized changes.
use super::*;
use notify::event::{ModifyKind, RenameMode};
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::sync::atomic::{AtomicBool, Ordering};
use vault::extensions::watch::{Change, Scope};

pub(super) struct Monitor {
    _stop: async_channel::Sender<()>,
    pub state: &'static str,
}

fn subscribe(
    scope: &Scope,
    send: async_channel::Sender<Event>,
    overflow: Arc<AtomicBool>,
) -> notify::Result<RecommendedWatcher> {
    let mut watcher = RecommendedWatcher::new(
        move |e: notify::Result<Event>| {
            let item = match e {
                Ok(event) if !event.need_rescan() && matches!(event.kind, EventKind::Access(_)) => {
                    return;
                }
                Ok(event) => event,
                Err(_) => Event::new(EventKind::Other),
            };
            // Some backends report a group of affected paths in one event.
            // Keep rename pairs intact. Each independent path consumes one
            // queue slot, with the same overflow signal as individual events.
            if item.paths.len() > 1
                && !item.need_rescan()
                && matches!(
                    item.kind,
                    EventKind::Create(_)
                        | EventKind::Remove(_)
                        | EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Metadata(_))
                )
            {
                for path in item.paths {
                    if send.try_send(Event::new(item.kind).add_path(path)).is_err() {
                        overflow.store(true, Ordering::Release);
                        break;
                    }
                }
            } else if send.try_send(item).is_err() {
                overflow.store(true, Ordering::Release);
            }
        },
        Config::default().with_follow_symlinks(false),
    )?;
    watcher.watch(scope.root(), RecursiveMode::Recursive)?;
    Ok(watcher)
}

fn batch(scope: &mut Scope, events: Vec<Event>) -> (Vec<Change>, bool) {
    let mut output = Vec::new();
    let mut writes = std::collections::BTreeSet::new();
    let mut partial = false;
    let mut iter = events.into_iter().peekable();
    while let Some(event) = iter.next() {
        if event.need_rescan()
            || event.paths.is_empty()
            || event.paths.iter().any(|p| p == scope.root())
        {
            partial = true;
            continue;
        }
        let path = &event.paths[0];
        let change = match event.kind {
            EventKind::Create(_) => scope.write(path, true),
            EventKind::Remove(_) => scope.remove(path),
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) if event.paths.len() == 2 => {
                scope.rename(path, &event.paths[1])
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                // Windows delivers consecutive OLD_NAME / NEW_NAME records.
                if let Some(to) = iter.next_if(|next| {
                    matches!(
                        next.kind,
                        EventKind::Modify(ModifyKind::Name(RenameMode::To))
                    ) && next.paths.len() == 1
                        && !next.need_rescan()
                        && next.attrs.tracker() == event.attrs.tracker()
                }) {
                    scope.rename(path, &to.paths[0])
                } else {
                    scope.remove(path)
                }
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::To)) => scope.write(path, true),
            EventKind::Modify(ModifyKind::Name(_)) => {
                partial = true;
                None
            }
            EventKind::Modify(_) => scope.write(path, false),
            _ => {
                partial = true;
                None
            }
        };
        if let Some(change) = change {
            if let Some(old) = &change.previous {
                writes.remove(old);
            }
            if change.event == Signal::VaultDelete {
                writes.remove(&change.path);
            } else if !writes.insert(change.path.clone()) && change.event == Signal::VaultModify {
                continue;
            }
            output.push(change);
        }
    }
    (output, partial)
}

impl Monitor {
    pub(super) fn start(
        vault: &Vault,
        widgets: &[Widget],
        instance: Arc<u64>,
        cx: &mut Context<Desk>,
    ) -> Option<Self> {
        if !widgets.iter().any(|w| match w {
            Widget::Activity { events } => events.iter().any(|e| e.watches_vault()),
            Widget::Counter { event, .. } => event.watches_vault(),
            _ => false,
        }) {
            return None;
        }
        let scope = vault.extension_watch();
        let (stop, closed) = async_channel::bounded(1);
        let (send, recv) = async_channel::bounded(512);
        let overflow = Arc::new(AtomicBool::new(false));
        let dropped = overflow.clone();
        let setup = cx.background_executor().spawn(async move {
            let watcher = subscribe(&scope, send, dropped).ok();
            (scope, watcher)
        });
        cx.spawn(async move |desk, cx| {
            let (initial, watcher) = setup.await;
            let mut scope = initial;
            let ready = watcher.is_some();
            cx.background_executor()
                .spawn(async move {
                    let _ = closed.recv().await;
                    drop(watcher);
                })
                .detach();
            let live = desk.update(cx, |d, cx| {
                d.deliver_activity(
                    &instance,
                    if ready { "active" } else { "failed" },
                    Vec::new(),
                    cx,
                )
            });
            if !matches!(live, Ok(true)) || !ready {
                return;
            }
            while let Ok(first) = recv.recv().await {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(120))
                    .await;
                let mut events = vec![first];
                while events.len() < 512 {
                    let Ok(next) = recv.try_recv() else {
                        break;
                    };
                    events.push(next);
                }
                let lost = overflow.swap(false, Ordering::AcqRel);
                let (next, (changes, partial)) = cx
                    .background_executor()
                    .spawn(async move {
                        let res = batch(&mut scope, events);
                        (scope, res)
                    })
                    .await;
                scope = next;
                if !matches!(
                    desk.update(cx, |d, cx| d.deliver_activity(
                        &instance,
                        if partial || lost {
                            "incomplete"
                        } else {
                            "active"
                        },
                        changes,
                        cx
                    )),
                    Ok(true)
                ) {
                    return;
                }
            }
        })
        .detach();
        Some(Self {
            _stop: stop,
            state: "starting",
        })
    }
}

impl Desk {
    fn deliver_activity(
        &mut self,
        instance: &Arc<u64>,
        state: &'static str,
        changes: Vec<Change>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.same_package_view(instance) {
            return false;
        }
        let mut view = self.package_view.take().unwrap();
        let Some((_, _, widgets)) = view.resolve(self) else {
            return false;
        };
        let Some(monitor) = view.monitor.as_mut() else {
            self.package_view = Some(view);
            return false;
        };
        let old = monitor.state;
        if old != "incomplete" {
            monitor.state = state;
        }
        let refresh = old != monitor.state;
        let seq = view.activity.sequence;
        for change in changes {
            view.activity.record(
                widgets,
                change.event,
                Some(&change.path),
                change.previous.as_deref(),
                None,
            );
        }
        if refresh || seq != view.activity.sequence {
            cx.notify();
        }
        self.package_view = Some(view);
        true
    }
}
