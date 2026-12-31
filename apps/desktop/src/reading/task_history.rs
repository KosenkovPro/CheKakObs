use super::*;
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Default)]
pub(crate) struct TaskTrail {
    owner: Option<EntityId>,
    pub(crate) live_sources: Option<Arc<vault::ReadingSources>>,
    undo: VecDeque<vault::Task>,
    redo: VecDeque<vault::Task>,
}

impl TaskTrail {
    pub(crate) fn invalidate_note(&mut self, id: EntityId, path: &str) {
        if self.owner == Some(id) {
            *self = Self::default();
        } else {
            self.undo.retain(|t| t.path != path);
            self.redo.retain(|t| t.path != path);
        }
    }

    pub(crate) fn next(&self, owner: EntityId, redo: bool) -> Option<&vault::Task> {
        if self.owner != Some(owner) {
            return None;
        }
        if redo {
            self.redo.back()
        } else {
            self.undo.back()
        }
    }

    // Only advance after a successful checked write. A saved task is the
    // inverse operation for the exact revision produced by that write.
    pub(crate) fn record(
        &mut self,
        owner: EntityId,
        replay: Option<bool>,
        inverse: vault::Task,
        live: Option<&vault::ReadingSources>,
    ) {
        if self.owner != Some(owner) {
            *self = Self::default();
            self.owner = Some(owner);
        }
        self.live_sources = live.map(|s| Arc::new(s.after_task(&inverse)));
        match replay {
            None => {
                self.redo.clear();
                self.undo.push_back(inverse);
                if self.undo.len() > 100 {
                    self.undo.pop_front();
                }
            }
            Some(false) => {
                self.undo.pop_back();
                self.redo.push_back(inverse);
            }
            Some(true) => {
                self.redo.pop_back();
                self.undo.push_back(inverse);
            }
        }
    }

    pub(crate) fn retain_visible(&mut self, rows: &[vault::ReadingLine]) {
        self.retain_tasks(rows.iter().filter_map(|row| row.task.as_ref()));
    }

    pub(crate) fn refresh_live(&mut self, page: &vault::LiveNotes) {
        if self.live_sources.is_none() {
            return;
        }
        self.retain_tasks(
            page.cards
                .iter()
                .flat_map(|card| &card.rows)
                .filter_map(|row| row.task.as_ref()),
        );
        self.live_sources = Some(Arc::new(page.sources.clone()));
    }

    fn retain_tasks<'a>(&mut self, visible: impl Iterator<Item = &'a vault::Task> + Clone) {
        let mut stale = HashSet::new();
        for stack in [&self.undo, &self.redo] {
            // Earlier revisions only become current after replaying newer steps for this file.
            let mut required = HashMap::new();
            for task in stack.iter().rev() {
                required.entry(task.path.as_str()).or_insert(task);
            }
            if required.is_empty() {
                continue;
            }
            for shown in visible.clone() {
                if required
                    .get(shown.path.as_str())
                    .is_some_and(|t| t.same_snapshot(shown))
                {
                    required.remove(shown.path.as_str());
                    if required.is_empty() {
                        break;
                    }
                }
            }
            stale.extend(required.into_keys().map(str::to_owned));
        }
        self.undo.retain(|t| !stale.contains(&t.path));
        self.redo.retain(|t| !stale.contains(&t.path));
    }
}

impl Desk {
    pub(crate) fn change_task_from_card(
        &mut self,
        task: vault::Task,
        page: &vault::LiveNotes,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self
            .tabs
            .get(self.active)
            .and_then(|t| t.settled_live_notes(cx))
            .is_some_and(|current| std::ptr::eq(current.as_ref(), page))
        {
            self.task_trail.refresh_live(page);
        }
        self.run_task(task, None, &page.sources, w, cx)
    }

    pub(crate) fn change_task(
        &mut self,
        task: vault::Task,
        replay: Option<bool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.preview() {
            if self.live_task_origin.is_none() {
                self.task_trail.retain_visible(&self.page);
            }
            if !self.page.iter().any(|r| {
                r.task
                    .as_ref()
                    .is_some_and(|shown| shown.same_snapshot(&task))
            }) {
                self.status = "Задача изменилась. Обновите просмотр".into();
                cx.notify();
                return false;
            }
            let sources = self.embeds.sources.clone();
            return self.run_task(task, replay, &sources, w, cx);
        } else if let Some(redo) = replay
            && self.live_task_key(redo, w, cx)
        {
            if let Some(page) = self.tabs[self.active].settled_live_notes(cx) {
                self.task_trail.refresh_live(&page);
            }
            if let Some(sources) = self.task_trail.live_sources.clone() {
                return self.run_task(task, replay, &sources, w, cx);
            }
        }
        false
    }

    fn run_task(
        &mut self,
        task: vault::Task,
        replay: Option<bool>,
        sources: &vault::ReadingSources,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(t) = self.tabs.get(self.active) else {
            return false;
        };
        let id = t.e.entity_id();
        let path = t.n.path.clone();
        let reading = self.preview();
        if let Some(redo) = replay
            && (reading != self.live_task_origin.is_none()
                || !self
                    .task_trail
                    .next(id, redo)
                    .is_some_and(|t| t.same_snapshot(&task)))
        {
            self.status = "История задач изменилась. Действие отменено".into();
            cx.notify();
            return false;
        }
        let revision = if reading {
            self.embeds.root_revision.clone()
        } else {
            match self.v.buffer_revision(&t.n, &t.e.read(cx).value()) {
                Ok(rev) => rev,
                Err(message) => {
                    self.status = message;
                    cx.notify();
                    return false;
                }
            }
        };
        let next = self.apply_reader_task(task, (&path, &revision, sources), w, None, cx);
        cx.notify();
        let Some(next) = next else { return false };
        let was_reading = self.live_task_origin.is_none();
        if replay.is_none() && reading != was_reading {
            self.task_trail = Default::default();
        }
        self.live_task_origin = self
            .tabs
            .get(self.active)
            .filter(|_| !reading)
            .map(|t| (id, t.e.read(cx).text().clone()));
        self.task_trail
            .record(id, replay, next, (!reading).then_some(sources));
        true
    }

    pub(crate) fn apply_reader_task(
        &mut self,
        task: vault::Task,
        root: (&str, &str, &vault::ReadingSources),
        w: &mut Window,
        caller: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Option<vault::Task> {
        self.apply_source_task(task, Some(root), w, caller, cx)
    }

    pub(crate) fn apply_canvas_note_task(
        &mut self,
        task: vault::Task,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<vault::Task> {
        self.apply_source_task(task, None, w, None, cx)
    }

    fn apply_source_task(
        &mut self,
        task: vault::Task,
        root: Option<(&str, &str, &vault::ReadingSources)>,
        w: &mut Window,
        caller: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Option<vault::Task> {
        let path = root.map_or(task.path.as_str(), |(path, _, _)| path);
        if self.review.is_some() || self.move_progress.is_some() {
            return None;
        }
        if !self.finish_periodic(cx) {
            return None;
        }
        if self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .any(|t| {
                (t.n.path == task.path || path == t.n.path)
                    && (t.opening
                        || t.conflict.is_some()
                        || t.e.read(cx).is_composing()
                        || self.v.changed(&t.n.path, &t.n.rev))
            })
        {
            self.status =
                "Проверьте исходные заметки и завершите ввод перед изменением задачи".into();
            return None;
        }
        if let Some((path, revision, sources)) = root {
            let root_matches = self
                .tabs
                .iter()
                .find(|t| t.n.path == path)
                .is_some_and(|t| {
                    self.v
                        .buffer_revision(&t.n, &t.e.read(cx).value())
                        .is_ok_and(|rev| rev == revision)
                });
            if !root_matches
                || (task.path != path
                    && (!sources.contains(&task.path)
                        || !sources.matches_inputs(&self.v, &self.reading_buffers(path, cx))))
            {
                self.status = "Исходная страница изменилась. Обновите просмотр".into();
                return None;
            }
        } else if self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .any(|t| {
                t.n.path == task.path
                    && (t.n.rev != task.file_revision()
                        || t.e.read(cx).value().as_ref() != t.n.text.as_str())
            })
        {
            self.status = "Сначала сохраните изменения в заметке".into();
            return None;
        }

        // If a task belongs to the calling child, that window is already
        // borrowed by its event handler and cannot be re-entered via update.
        let target = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .find(|t| t.n.path == task.path);
        let write = |window: &mut Window, app: &mut App| {
            let buffer = target.map(|t| (t.n.rev.as_str(), t.e.read(app).value()));
            let (inverse, note) = self.v.toggle_task_note(
                &task,
                buffer.as_ref().map(|(rev, text)| (*rev, text.as_ref())),
            )?;
            if let (Some(t), Some((_, before))) = (target, buffer) {
                t.e.update(app, |e, cx| {
                    reload::replace(e, &before, &note.text, window, cx)
                });
            }
            Ok((inverse, note))
        };
        let result = if let Some(t) = target {
            if let Some(child) = caller.filter(|c| t.popout == Some(c.window_handle())) {
                write(child, cx)
            } else {
                self.in_note_window(t, w, cx, write)
            }
        } else {
            write(w, cx)
        };
        let previous = std::mem::take(&mut self.page);
        let inverse = match result {
            Ok((inverse, note)) => {
                self.status = format!("Задача обновлена · {}", task.path);
                if let Some(tags) = &mut self.tags {
                    tags.update_note(&note);
                }
                if let Some(t) = self
                    .tabs
                    .iter_mut()
                    .chain(self.linked_sources.values_mut())
                    .find(|t| t.n.path == task.path)
                {
                    t.outline.clear_restore();
                    t.counts = None;
                    t.n = note;
                    if let Some(message) = t.retire_after_edit(&self.v) {
                        self.status.push_str(&format!(" · {message}"));
                    }
                }
                self.after_notes_changed([task.path.clone()].into(), cx);
                Some(inverse)
            }
            Err(error) => {
                self.status = error;
                self.reload_page(cx);
                self.invalidate_live_source(&task.path);
                None
            }
        };
        retain_folds(&previous, &mut self.page);
        self.poll_live_notes(false, cx);
        self.poll_window_readers(cx);
        cx.notify();
        inverse
    }
}
