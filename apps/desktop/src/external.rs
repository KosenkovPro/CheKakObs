use super::*;
use std::collections::HashSet;

// Inactive tabs can outnumber visible editors by orders of magnitude.
// Bound each scan and advance even when a single large file takes the budget.
#[derive(Default)]
pub(super) struct Sweep {
    cursor: usize,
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
                || t.draft.is_some()
                || self.sweep.pending.contains(&id)
                || self.pending_save.as_ref().is_some_and(|p| p.contains(id))
                || self.review.as_ref().is_some_and(|r| r.id == id)
                || self
                    .split
                    .as_ref()
                    .is_some_and(|p| p.state.selected == t.n.path)
                || self
                    .grid
                    .branches
                    .iter()
                    .any(|(_, p)| p.state.selected == t.n.path)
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
        for (id, tab) in &mut self.linked_sources {
            if !self.sweep.pending.remove(id) {
                continue;
            }
            let old = tab.conflict.take();
            let result = self.v.read_if_changed(&tab.n.path, &tab.n.rev);
            match result {
                Ok(Some(note)) => {
                    if let Err(message) = tab.install_external(note, w, cx) {
                        tab.conflict = Some(message);
                    }
                    cx.notify();
                }
                Ok(None) => {}
                Err(message) => tab.conflict = Some(message),
            }
            if old != tab.conflict {
                cx.notify();
            }
        }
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
    pub(super) fn install_external(
        &mut self,
        next: Note,
        w: &mut Window,
        cx: &mut App,
    ) -> vault::Result<()> {
        if self.opening || self.e.read(cx).is_composing() {
            return Err("Дождитесь открытия окна или завершения ввода".into());
        }
        if self.e.read(cx).value().as_ref() != self.n.text {
            return Err(format!(
                "В редакторе есть несохранённые изменения · {}",
                self.n.path
            ));
        }
        if next.text != self.n.text {
            let replace = |window: &mut Window, app: &mut App| {
                self.e.update(app, |editor, cx| {
                    reload::replace(editor, &self.n.text, &next.text, window, cx)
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
        self.local_saves = Default::default();
        self.n = next;
        self.conflict = None;
        Ok(())
    }
}
