use super::*;
use gpui_component::input::Rope;
use ropey::extra::esoterica::ropes_are_instances;
use std::collections::VecDeque;
use std::sync::Weak;

#[derive(Default)]
pub(super) struct Queue {
    waiting: VecDeque<EntityId>,
    queued: HashSet<EntityId>,
    running: Option<(EntityId, Weak<()>)>,
}

impl Sweep {
    pub(crate) fn enqueue(&mut self, id: EntityId) {
        let q = &mut self.background;
        if q.running
            .as_ref()
            .is_some_and(|(active, job)| *active == id && job.strong_count() > 0)
        {
            return;
        }
        if q.queued.insert(id) {
            q.waiting.push_back(id);
        }
    }
}

impl Tab {
    pub(crate) fn background_refresh_ready(&self, cx: &App) -> bool {
        self.n.text.len() >= autosave::LARGE && self.clean_refresh_ready(cx)
    }

    pub(super) fn clean_refresh_ready(&self, cx: &App) -> bool {
        !self.opening
            && self.conflict.is_none()
            && self.draft.is_none()
            && !self.e.read(cx).is_composing()
            && !self.committed_dirty(cx)
    }
}

struct Request {
    id: EntityId,
    path: String,
    revision: String,
    text: Rope,
    vault: Arc<Vault>,
    token: Arc<()>,
}

impl Request {
    fn owns_queue(&self, desk: &Desk) -> bool {
        desk.sweep
            .background
            .running
            .as_ref()
            .is_some_and(|(id, weak)| *id == self.id && weak.ptr_eq(&Arc::downgrade(&self.token)))
    }

    fn current<'a>(&self, desk: &'a Desk, cx: &App) -> Option<&'a Tab> {
        if !self.owns_queue(desk) || !Arc::ptr_eq(&self.vault, &desk.v) {
            return None;
        }
        desk.refresh_candidate(self.id, cx).filter(|tab| {
            tab.n.path == self.path
                && tab.n.rev == self.revision
                && ropes_are_instances(tab.e.read(cx).committed_text(), &self.text)
        })
    }
}

impl Desk {
    fn refresh_candidate(&self, id: EntityId, cx: &App) -> Option<&Tab> {
        if self.move_progress.is_some()
            || self.review.as_ref().is_some_and(|r| r.id == id)
            || self.pending_save.as_ref().is_some_and(|p| p.contains(id))
            || outline::dragging_draft(cx) == Some(id)
        {
            return None;
        }
        if let Some(tab) = self.linked_sources.get(&id) {
            return (self.sweep.pending.contains(&id) && tab.clean_refresh_ready(cx))
                .then_some(tab);
        }
        self.link_source(id)
            .filter(|t| t.background_refresh_ready(cx))
    }

    // Only keep IDs in the queue. Capture a shared rope when work starts,
    // and materialize its text on the worker only after a disk change.
    pub(crate) fn pump_external(&mut self, owner: AnyWindowHandle, cx: &mut Context<Self>) {
        if self.move_progress.is_some()
            || self
                .sweep
                .background
                .running
                .as_ref()
                .is_some_and(|(_, job)| job.strong_count() > 0)
        {
            return;
        }
        let request = loop {
            let Some(id) = self.sweep.background.waiting.pop_front() else {
                return;
            };
            self.sweep.background.queued.remove(&id);
            let Some(tab) = self.refresh_candidate(id, cx) else {
                continue;
            };
            break Request {
                id,
                path: tab.n.path.clone(),
                revision: tab.n.rev.clone(),
                text: tab.e.read(cx).committed_text().clone(),
                vault: self.v.clone(),
                token: Arc::new(()),
            };
        };
        self.sweep.background.running = Some((request.id, Arc::downgrade(&request.token)));
        let vault = request.vault.clone();
        let path = request.path.clone();
        let revision = request.revision.clone();
        let read = cx.background_executor().spawn(async move {
            // Stream the digest without allocating a file-sized buffer
            // for the common case of an unchanged large note.
            if vault.changed(&path, &revision) {
                vault.read_if_changed(&path, &revision)
            } else {
                Ok(None)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = match read.await {
                Ok(Some(next)) => {
                    let before = this
                        .update(cx, |desk, cx| {
                            let before = request.current(desk, cx)?.n.external_base();
                            desk.sweep.pending.insert(request.id);
                            Some(before)
                        })
                        .ok()
                        .flatten();
                    if let Some(before) = before {
                        let vault = request.vault.clone();
                        let source = request.text.clone();
                        Some(
                            cx.background_executor()
                                .spawn(async move {
                                    let text = source.to_string();
                                    let mapping = (text != next.text)
                                        .then(|| reload::Mapping::prepare(&text, &next.text));
                                    before
                                        .prepare(&vault, text, &next)
                                        .map(|guard| (next, guard, mapping))
                                })
                                .await,
                        )
                    } else {
                        None
                    }
                }
                Ok(None) => {
                    let _ = this.update(cx, |desk, cx| {
                        if request.current(desk, cx).is_some() {
                            desk.sweep.pending.remove(&request.id);
                            desk.release_checked_source(request.id);
                        }
                    });
                    None
                }
                Err(error) => Some(Err(error)),
            };
            if let Some(result) = result {
                let _ = owner.update(cx, |_, w, cx| {
                    let _ = this.update(cx, |desk, cx| {
                        desk.finish_external(&request, result, w, cx);
                    });
                });
            }
            let _ = this.update(cx, |desk, cx| {
                if request.owns_queue(desk) {
                    desk.sweep.background.running = None;
                    desk.pump_external(owner, cx);
                }
            });
        })
        .detach();
    }

    fn finish_external(
        &mut self,
        request: &Request,
        result: vault::Result<(Note, vault::ExternalRefresh, Option<reload::Mapping>)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Never install into a replaced vault, a reopened tab, an IME input
        // or a buffer changed while the worker was protecting the old bytes.
        if request.current(self, cx).is_none() {
            return;
        }
        let id = request.id;
        self.sweep.pending.remove(&id);
        let Some(tab) = self
            .tabs
            .iter_mut()
            .find(|t| t.e.entity_id() == id)
            .or_else(|| self.linked_sources.get_mut(&id))
        else {
            return;
        };
        let applied = result
            .and_then(|(next, _guard, mapping)| tab.install_mapped(&self.v, next, mapping, w, cx));
        match applied {
            Ok(()) => {
                if let Some(tags) = &mut self.tags {
                    tags.update_note(&tab.n);
                }
                self.release_checked_source(id);
                self.after_notes_changed([request.path.clone()].into(), cx);
                self.poll_live_notes(false, cx);
                self.poll_window_readers(cx);
            }
            Err(error) => {
                tab.protect_external_conflict(&self.v, error, cx);
                self.status = tab.conflict.clone().unwrap_or_default();
            }
        }
        cx.notify();
    }
}
