use super::*;
use std::collections::HashSet;
mod background;

// Inactive tabs can outnumber visible editors by orders of magnitude.
// Bound each scan and advance even when a single large file takes the budget.
#[derive(Default)]
pub(super) struct Sweep {
    cursor: usize,
    background: background::Queue,
    pub pending: HashSet<EntityId>,
}
pub(super) struct Probe {
    id: EntityId,
    path: String,
    revision: String,
    retry: bool,
}
impl Desk {
    pub(super) fn invalidate_dates(&mut self, cx: &mut Context<Self>) {
        let old = self.tree_cache.take();
        if !self.term.is_empty() || !self.workspace.files_enabled {
            return;
        }
        let keep = old.filter(|cache| {
            cache.matches(&self.v, &self.collapsed)
                && std::rc::Rc::ptr_eq(&cache.paths, &self.paths)
        });
        self.refresh(cx);
        // No path or fold changed. Keep the existing rows and selection
        // reachable while the worker is sorting the new timestamps.
        if let Some(cache) = keep {
            self.paths = cache.paths
        }
    }

    pub(super) fn idle_probes(&mut self, cx: &App) -> Vec<Probe> {
        let mut probes = Vec::new();
        let mut bytes = 0usize;
        self.sweep.pending.retain(|id| {
            self.linked_sources.contains_key(id) || self.tabs.iter().any(|t| t.e.entity_id() == *id)
        });
        let parked: Vec<_> = self.linked_sources.values().collect();
        let count = self.tabs.len() + parked.len();
        for _ in 0..count {
            let i = self.sweep.cursor % count;
            self.sweep.cursor = i + 1;
            let linked = i >= self.tabs.len();
            let t = if linked {
                parked[i - self.tabs.len()]
            } else {
                &self.tabs[i]
            };
            let id = t.e.entity_id();
            if (!linked && i == self.active)
                || t.popout.is_some()
                || t.opening
                || (!linked && t.conflict.is_some())
                || (t.draft.is_some() && (!linked || !t.can_retry_linked(cx)))
                || self.sweep.pending.contains(&id)
                || self.pending_save.as_ref().is_some_and(|p| p.contains(id))
                || self.review.as_ref().is_some_and(|r| r.id == id)
                // Only writable tabs participate in sync_notes. A linked
                // source left in a split still needs its own disk probe.
                || (!linked && (self.split.as_ref().is_some_and(|p| p.state.selected == t.n.path)
                    || self.grid.branches.iter().any(|(_, p)| p.state.selected == t.n.path)))
                || t.e.read(cx).is_composing()
            {
                continue;
            }
            bytes = bytes.saturating_add(t.n.text.len());
            probes.push(Probe {
                id,
                path: t.n.path.clone(),
                revision: t.n.rev.clone(),
                retry: linked && t.conflict.is_some(),
            });
            if probes.len() >= 12 || bytes >= 8 * 1024 * 1024 {
                break;
            }
        }
        probes
    }
    pub(super) fn refresh_linked_sources(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.move_progress.is_some() || self.sweep.pending.is_empty() {
            return;
        }
        let mut updated = Vec::new();
        let mut completed = Vec::new();
        for (id, tab) in &mut self.linked_sources {
            if !self.sweep.pending.contains(id)
                || tab.opening
                || (tab.draft.is_some() && !tab.can_retry_linked(cx))
                || tab.e.read(cx).is_composing()
                || self.review.as_ref().is_some_and(|review| review.id == *id)
                || self
                    .pending_save
                    .as_ref()
                    .is_some_and(|job| job.contains(*id))
            {
                continue;
            }
            // Closing a group can release many small mirrors at once.
            // Reuse the bounded worker queue for their final disk probes.
            if tab.clean_refresh_ready(cx) {
                self.sweep.enqueue(*id);
                continue;
            }
            self.sweep.pending.remove(id);
            completed.push(*id);
            let old = tab.conflict.clone();
            let result = self.v.read_if_changed(&tab.n.path, &tab.n.rev);
            match result {
                Ok(Some(note)) => {
                    if let Err(message) = tab.install_observed(&self.v, note, w, cx) {
                        tab.protect_external_conflict(&self.v, message, cx);
                    } else {
                        if let Some(tags) = &mut self.tags {
                            tags.update_note(&tab.n);
                        }
                        updated.push(tab.n.path.clone());
                    }
                    cx.notify();
                }
                Ok(None) => {
                    tab.conflict = None;
                    if let Some(message) = tab.retire_after_edit(&self.v) {
                        self.status = message;
                    }
                }
                Err(message) => tab.protect_external_conflict(&self.v, message, cx),
            }
            if old != tab.conflict {
                cx.notify();
            }
        }
        for id in completed {
            self.release_checked_source(id);
        }
        if !updated.is_empty() {
            self.after_notes_changed(updated.into_iter().collect(), cx);
            self.poll_live_notes(false, cx);
            self.poll_window_readers(cx);
        }
    }

    // A linked preview can be the last surviving copy of a deleted or
    // replaced note. Verify even quiet sources before discarding the session.
    pub(crate) fn pin_parked_notes(
        &mut self,
        cx: &mut Context<Self>,
    ) -> vault::Result<Vec<vault::ParkedNoteGuard>> {
        let lang = self.appearance.language;
        let mut guards = Vec::with_capacity(self.linked_sources.len());
        for tab in self.linked_sources.values_mut() {
            if tab.opening || tab.e.read(cx).is_composing() || tab.committed_dirty(cx) {
                return Err(format!(
                    "{} · {}",
                    tab.n.path,
                    lang.text(
                        "Завершите ввод перед закрытием",
                        "Finish editing before closing",
                    )
                ));
            }
            match self.v.pin_parked_note(&tab.n, &mut tab.draft) {
                Ok(guard) => {
                    // A later failure can keep this session alive. Keep a
                    // newly protected base visible to retry and comparison.
                    if tab.draft.is_some() && tab.conflict.is_none() {
                        tab.conflict = Some(
                            lang.text(
                                "Источник изменился. Исходная версия сохранена в черновиках",
                                "Source changed. Original version preserved in drafts",
                            )
                            .into(),
                        );
                        cx.notify();
                    }
                    guards.push(guard);
                }
                Err(message) => {
                    let error = format!(
                        "{} · {} · {message}",
                        tab.n.path,
                        lang.text(
                            "Не удалось защитить исходную версию",
                            "Could not preserve the original version",
                        )
                    );
                    tab.conflict = Some(error.clone());
                    cx.notify();
                    return Err(error);
                }
            }
        }
        self.verify_parked_notes(&guards, cx)?;
        Ok(guards)
    }

    pub(crate) fn verify_parked_notes(
        &mut self,
        guards: &[vault::ParkedNoteGuard],
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        for guard in guards {
            if let Err(reason) = guard.verify() {
                let message = format!("{} · {reason}", self.appearance.language.text(
                    "Связанная заметка или черновик изменились. Сеанс оставлен открытым. Повторите действие для сохранения исходной версии",
                    "A linked note or draft changed. The session remains open. Retry to preserve the original version",
                ));
                self.status.clone_from(&message);
                cx.notify();
                return Err(message);
            }
        }
        Ok(())
    }

    pub(super) fn schedule_external(&mut self, changed: Vec<Probe>) {
        for check in changed {
            if self
                .tabs
                .iter()
                .chain(self.linked_sources.values())
                .any(|t| {
                    t.e.entity_id() == check.id
                        && t.n.path == check.path
                        && t.n.rev == check.revision
                })
            {
                self.sweep.pending.insert(check.id);
            }
        }
    }
}

pub(super) fn detect(v: &Vault, mut probes: Vec<Probe>) -> Vec<Probe> {
    // Return only identities. Re-read under the normal synchronization path
    // after checking IME, local changes, review and pending writes again.
    probes.retain(|p| {
        if p.retry {
            v.contains_note(&p.path) && v.read_if_changed(&p.path, &p.revision).is_ok()
        } else {
            v.changed(&p.path, &p.revision)
        }
    });
    probes
}

impl Tab {
    // A parked clean tab can own a recovery copy after a temporary read
    // failure. Allow it to observe the file returning without losing edits.
    fn can_retry_linked(&self, cx: &App) -> bool {
        self.conflict.is_some() && self.e.read(cx).committed_text() == self.n.text.as_str()
    }

    pub(super) fn protect_external_conflict(&mut self, v: &Vault, mut error: String, cx: &App) {
        let text = self.e.read(cx).committed_text();
        if let Err(e) = v.preserve_buffer(&self.n, &text.to_string(), &mut self.draft) {
            error.push_str(&format!(" · Не удалось подтвердить черновик · {e}"));
        }
        self.conflict = Some(error);
    }

    pub(super) fn install_observed(
        &mut self,
        vault: &Vault,
        next: Note,
        w: &mut Window,
        cx: &mut App,
    ) -> vault::Result<()> {
        if self.n.path != next.path {
            return Err("Путь открытой заметки изменился".into());
        }
        if self.opening
            || self.e.read(cx).is_composing()
            || self.e.read(cx).committed_text() != self.n.text.as_str()
        {
            return Err(format!(
                "Завершите ввод перед обновлением · {}",
                self.n.path
            ));
        }
        // install_external verifies the existing draft before detaching it.
        // For a clean editor without a draft, archive its previous disk bytes.
        let previous = self.draft.is_none().then_some(&self.n);
        let _guard = vault.prepare_external_refresh(previous, &next)?;
        self.install_external(vault, next, w, cx)
    }

    pub(super) fn install_external(
        &mut self,
        vault: &Vault,
        next: Note,
        w: &mut Window,
        cx: &mut App,
    ) -> vault::Result<()> {
        self.install_mapped(vault, next, None, w, cx)
    }

    fn install_mapped(
        &mut self,
        vault: &Vault,
        next: Note,
        mapping: Option<reload::Mapping>,
        w: &mut Window,
        cx: &mut App,
    ) -> vault::Result<()> {
        if self.opening || self.e.read(cx).is_composing() {
            return Err("Дождитесь открытия окна или завершения ввода".into());
        }
        if self.e.read(cx).text() != self.n.text.as_str() {
            return Err(format!(
                "В редакторе есть несохранённые изменения · {}",
                self.n.path
            ));
        }
        let preserve = next.path == self.n.path
            && next.rev != self.n.rev
            && (self.conflict.is_some() || self.draft.is_some());
        let _draft_pin = if preserve {
            Some(vault.preserve_buffer_pinned(&self.n, &self.n.text, &mut self.draft)?)
        } else {
            None
        };
        if next.text != self.n.text {
            let replace = |window: &mut Window, app: &mut App| {
                self.e.update(app, |editor, cx| {
                    reload::replace_with_map(editor, mapping, &self.n.text, &next.text, window, cx)
                })
            };
            if let Some(handle) = self.popout
                && handle.window_id() != w.window_handle().window_id()
            {
                handle
                    .update(cx, |_, other, cx| replace(other, cx))
                    .map_err(|_| "Окно редактора недоступно".to_owned())?;
            } else {
                replace(w, cx);
            }
        }
        // A BOM-only or line-ending change advances the revision and format
        // without resetting selection, scroll or undo in the editor.
        if preserve {
            // The old record belongs to recovery, never to the new revision.
            self.draft = None;
        }
        self.local_saves = Default::default();
        self.n = next;
        self.conflict = None;
        Ok(())
    }
}
