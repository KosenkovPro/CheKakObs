use std::time::{Duration, Instant};

pub(super) const TICK: Duration = Duration::from_millis(225);
const LARGE: usize = 512 * 1024;
const NORMAL: u8 = 4;
const LIMIT: u8 = 7;

// Only the periodic full sync can wait. All other ticks still persist
// recovery drafts. Explicit commands and window close bypass the schedule.
#[derive(Default)]
pub(super) struct Schedule {
    ticks: u8,
    last_large_edit: Option<Instant>,
}

impl Schedule {
    pub(super) fn edited(&mut self, bytes: usize, now: Instant) {
        if bytes >= LARGE {
            self.last_large_edit = Some(now);
        }
    }

    pub(super) fn full_sync_due(&mut self, now: Instant) -> bool {
        self.ticks += 1;
        if self.ticks < NORMAL {
            return false;
        }
        if self.ticks < LIMIT
            && self
                .last_large_edit
                .is_some_and(|at| now.saturating_duration_since(at) < TICK)
        {
            return false;
        }
        self.ticks = 0;
        self.last_large_edit = None;
        true
    }
}

use super::{Arc, Desk, Draft, Note, Vault};
use gpui::{Context, EntityId, Window};
use std::thread;

// A draft belongs exclusively to its editor. Move it with the snapshot so
// neither an explicit flush nor the next timer can update it concurrently.
struct Write {
    id: EntityId,
    note: Note,
    draft: Option<Draft>,
    outline: bool,
}
struct Saved {
    rev: String,
    links: Vec<String>,
    headings: Option<Vec<vault::Heading>>,
}
struct Outcome {
    write: Write,
    result: vault::Result<Option<Saved>>,
}

impl Write {
    fn run(mut self, v: &Vault, full: bool) -> Outcome {
        let n = &self.note;
        let result = n
            .encoded(&n.text)
            .and_then(|raw| v.checkpoint(&n.path, &raw, &mut self.draft))
            .and_then(|()| {
                if !full {
                    return Ok(None);
                }
                let links = vault::links(&n.text);
                let headings = self.outline.then(|| vault::outline(&n.text));
                let rev = v.save(&n.path, &n.rev, &n.text)?;
                Ok(Some(Saved {
                    rev,
                    links,
                    headings,
                }))
            });
        Outcome {
            write: self,
            result,
        }
    }
}
pub(super) struct Pending {
    task: thread::JoinHandle<Vec<Outcome>>,
    ids: Vec<EntityId>,
    token: Arc<()>,
    status: String,
}

impl Desk {
    // Explicit operations need the committed revision before checking for
    // conflicts or preparing another write. The worker never waits for GPUI.
    pub(super) fn finish_periodic(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.pending_save.take() else {
            return true;
        };
        let Ok(results) = p.task.join() else {
            self.status = "Ошибка потока автосохранения. Проверьте историю.".into();
            cx.notify();
            return false;
        };
        let mut changed = false;
        let mut error = None;
        let mut saved = None;
        let active = self.tabs.get(self.active).map(|a| a.e.entity_id());
        for Outcome {
            write:
                Write {
                    id,
                    mut note,
                    draft,
                    ..
                },
            result,
        } in results
        {
            let Some(t) = self.tabs.iter_mut().find(|t| {
                t.e.entity_id() == id
                    && t.n.path == note.path
                    && t.n.rev == note.rev
                    && t.draft.is_none()
            }) else {
                // Never clear a detached draft or install an old revision.
                error = Some(format!(
                    "Вкладка изменилась во время записи · {}",
                    note.path
                ));
                continue;
            };
            t.draft = draft;
            match result {
                Err(e) => {
                    t.conflict = Some(e.clone());
                    error = Some(e);
                }
                Ok(None) => {}
                Ok(Some(Saved {
                    rev,
                    links,
                    headings,
                })) => {
                    note.rev = rev;
                    note.links = links;
                    t.n = note;
                    if let Some(headings) = headings {
                        t.outline.install(&t.n, headings);
                    }
                    t.conflict = None;
                    // Keep a later edit (including undo back to the old base)
                    // in the editor. Only the comparison base advances.
                    let editor = t.e.read(cx);
                    if !editor.is_composing() && editor.value().as_ref() == t.n.text {
                        if let Some(d) = t.draft.take() {
                            let _ = d.clear();
                        }
                        if active == Some(id) {
                            saved = Some(format!("{} · сохранено", t.n.path));
                        }
                    }
                    if let Some(tags) = &mut self.tags {
                        tags.update_note(&t.n);
                    }
                    changed = true;
                }
            }
        }
        if changed {
            self.after_notes_changed(cx);
        }
        if let Some(e) = error {
            self.status = e;
            cx.notify();
            return false;
        }
        if self.status == p.status
            && let Some(message) = saved
        {
            self.status = message;
        }
        cx.notify();
        true
    }

    fn retry_inline(
        &mut self,
        writes: Vec<Write>,
        full: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        for j in writes {
            if let Some(t) = self.tabs.iter_mut().find(|t| t.e.entity_id() == j.id) {
                t.draft = j.draft;
            }
        }
        if full {
            self.sync(w, cx)
        } else {
            self.checkpoint(cx)
        }
    }
    pub(super) fn periodic(&mut self, full: bool, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(p) = &self.pending_save {
            if !p.task.is_finished() {
                let ids = p.ids.clone();
                self.checkpoint_except(&ids, cx);
                return false;
            }
            self.finish_periodic(cx);
        }
        let mut writes = Vec::new();
        let outline = self.workspace.outline && self.outline_panel.is_some() && self.right;
        for (index, t) in self.tabs.iter_mut().enumerate() {
            let editor = t.e.read(cx);
            if t.conflict.is_some()
                || editor.is_composing()
                || self
                    .review
                    .as_ref()
                    .is_some_and(|r| r.id == t.e.entity_id())
                || editor.text().len().max(t.n.text.len()) < LARGE
            {
                continue;
            }
            let value = editor.value();
            if value.as_ref() == t.n.text {
                continue;
            }
            let mut note = t.n.clone();
            note.text.clear();
            note.text.push_str(&value);
            writes.push(Write {
                id: t.e.entity_id(),
                note,
                draft: t.draft.take(),
                outline: outline && index == self.active,
            });
        }
        let ids: Vec<_> = writes.iter().map(|j| j.id).collect();
        let ok = if full {
            self.sync_except(&ids, w, cx)
        } else {
            self.checkpoint_except(&ids, cx)
        };
        if writes.is_empty() {
            return ok;
        }
        let token = Arc::new(());
        let v = self.v.clone();
        let (done, signal) = async_channel::bounded::<()>(1);
        // Hand off draft ownership only after thread creation succeeds.
        let (send, recv) = std::sync::mpsc::channel::<Vec<Write>>();
        let task = thread::Builder::new()
            .name("note-autosave".into())
            .spawn(move || {
                let _completion = done;
                recv.into_iter()
                    .flatten()
                    .map(|j| j.run(&v, full))
                    .collect()
            });
        let task = match task {
            Ok(task) => {
                // The worker owns its receiver until this channel closes.
                if let Err(failed) = send.send(writes) {
                    return self.retry_inline(failed.0, full, w, cx);
                }
                drop(send);
                task
            }
            Err(_) => return self.retry_inline(writes, full, w, cx),
        };
        self.pending_save = Some(Pending {
            task,
            ids,
            token: token.clone(),
            status: self.status.clone(),
        });
        cx.spawn(async move |desk, cx| {
            let _ = signal.recv().await;
            let _ = desk.update(cx, |s, cx| {
                if s.pending_save
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(&p.token, &token))
                {
                    s.finish_periodic(cx);
                }
            });
        })
        .detach();
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn small_notes_keep_the_four_tick_schedule() {
        let mut clock = Schedule::default();
        let now = Instant::now();
        for n in 1..=12 {
            let at = now + TICK * n;
            clock.edited(LARGE - 1, at);
            assert_eq!(clock.full_sync_due(at), n % 4 == 0);
        }
    }
    #[test]
    fn first_quiet_tick_saves_and_restarts_the_period() {
        let mut clock = Schedule::default();
        let now = Instant::now();
        for n in 1..=9 {
            let at = now + TICK * n;
            if n == 4 {
                clock.edited(LARGE, at);
            }
            assert_eq!(clock.full_sync_due(at), n == 5 || n == 9);
        }
    }
    #[test]
    fn continuous_input_cannot_starve_full_sync() {
        let mut clock = Schedule::default();
        let now = Instant::now();
        for n in 1..=21 {
            let at = now + TICK * n;
            clock.edited(LARGE, at);
            assert_eq!(clock.full_sync_due(at), n % 7 == 0);
        }
    }
}
