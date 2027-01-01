use super::*;
use crate::reopen::{Closed, Place};

impl Desk {
    pub(crate) fn middle_close(
        &self,
        row: &tabs::WindowRow,
        key: Pick,
        cx: &Context<Self>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        self.tab_close_handler(row, key, cx)
    }

    pub(crate) fn tab_close_handler<E: 'static>(
        &self,
        row: &tabs::WindowRow,
        key: Pick,
        cx: &Context<Self>,
    ) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        let group = Arc::downgrade(&row.group);
        let editor = match &key {
            Pick::Note(path) => self
                .tabs
                .iter()
                .find(|t| t.n.path == *path)
                .map(|t| t.e.entity_id()),
            _ => None,
        };
        let slot = match key {
            Pick::Blank(i) => Some(SlotIdentity::at(row, i)),
            _ => None,
        };
        cx.listener(move |s, _, w, cx| {
            cx.stop_propagation();
            let Some(group) = group.upgrade() else { return };
            if let Pick::Note(path) = &key
                && !s
                    .tabs
                    .iter()
                    .any(|t| t.n.path == *path && Some(t.e.entity_id()) == editor)
            {
                return;
            }
            let current = s.pane_role(false);
            let role = if Arc::ptr_eq(&group, &s.main_links[0].group) {
                current
            } else if Arc::ptr_eq(&group, &s.main_links[1].group) {
                current ^ 1
            } else if let Some(i) = s
                .grid
                .branches
                .iter()
                .position(|(_, p)| Arc::ptr_eq(&p.branch_links.group, &group))
            {
                i + 2
            } else {
                return;
            };
            let row = if role < 2 {
                &s.main_links[role ^ current]
            } else {
                &s.grid.branches[role - 2].1.branch_links
            };
            if let Pick::Blank(i) = &key
                && slot.as_ref() != Some(&SlotIdentity::at(row, *i))
            {
                return;
            }
            let before = s.status.clone();
            if s.close_main_view(role, key.clone(), w, cx).is_err() && s.status == before {
                let lang = s.appearance.language;
                s.status = if s.graph.as_ref().is_some_and(|g| g.busy(cx)) {
                    lang.text(
                        "Завершите действие в графе перед закрытием вкладки",
                        "Finish editing the graph before closing this tab",
                    )
                } else {
                    lang.text(
                        "Не удалось закрыть вкладку. Проверьте незавершённые операции и конфликты",
                        "Could not close the tab. Check pending operations and conflicts",
                    )
                }
                .into();
                cx.notify();
            }
        })
    }

    pub(crate) fn close_main_view(
        &mut self,
        role: usize,
        key: Pick,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        tab_search::Views::guard_tabs(self, cx)?;
        if self.graph.as_ref().is_some_and(|g| g.busy(cx))
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
            || !self.guard_file_edit(cx)
        {
            return Err("Finish the current operation before closing tabs");
        }
        let current = self.pane_role(false);
        if role >= self.grid.branches.len() + 2
            || (role != current && self.split.is_none())
            || !self.visual_keys(role).contains(&key)
        {
            return Err("Tab changed");
        }
        match &key {
            Pick::Note(path) => {
                let t = self
                    .tabs
                    .iter()
                    .find(|t| t.n.path == *path)
                    .ok_or("Note closed")?;
                if t.popout.is_some() || t.opening || t.conflict.is_some() {
                    return Err(
                        "Resolve the note conflict, wait for loading or dock the editor first",
                    );
                }
            }
            Pick::File(path)
                if self.file_parked_in(
                    path,
                    if role >= 2 {
                        &self.grid.branches[role - 2].1.branch_links
                    } else {
                        &self.main_links[usize::from(role != current)]
                    },
                ) =>
            {
                return Err("Dock the file first");
            }
            Pick::File(_) | Pick::Blank(_) => {}
            _ => return Err("Select a note, start tab or file"),
        }
        if !self.sync(w, cx) {
            return Err("Save pending edits first");
        }
        self.sync_mirror(w, cx);
        if role == current {
            self.close_current_view(key, w, cx)?;
        } else {
            // Park the secondary pane without switching the focused editor.
            if role >= 2 {
                self.stage_secondary(role - 2, w, cx)
                    .ok_or("Group changed")?;
            }
            let mut state = self.capture_split(cx).ok_or("Group changed")?;
            let row = self.visual_keys(current ^ 1);
            let from = row.iter().position(|v| v == &key).ok_or("Tab changed")?;
            match &key {
                Pick::Note(path) => {
                    let i = state
                        .other
                        .iter()
                        .position(|v| v.path == *path)
                        .ok_or("Note closed")?;
                    self.remember_note(state.other[i].clone(), i, true);
                    if !state.current.contains(path) && !self.grid.contains(path) {
                        self.remove_editor_by_path(path, cx);
                    }
                }
                Pick::Blank(i) => {
                    self.remember_link_or_empty(true, *i, cx);
                }
                Pick::File(path) => {
                    let view = state
                        .shared_view(path)
                        .cloned()
                        .or_else(|| FileView::get(self, path))
                        .ok_or("File closed")?;
                    self.record_file_close(path, view, true);
                    if !self.shared_file(path)
                        && !self.file_slots.iter().any(|(p, _)| p == path)
                        && self.grid.file(path).is_none()
                    {
                        self.remove_file_storage(path);
                    }
                    state.shared.retain(|v| v.path() != path);
                }
                _ => unreachable!(),
            }
            Slots::remove_other(&mut state, &key, row, from);
            self.split = None;
            self.restore_split(state, w, cx);
        }
        cx.notify();
        Ok(())
    }

    fn remove_editor_by_path(&mut self, path: &str, cx: &App) {
        if let Some(i) = self.tabs.iter().position(|t| t.n.path == path) {
            let tab = self.tabs.remove(i);
            self.retain_linked_source(tab, cx);
            self.active =
                (self.active - usize::from(i < self.active)).min(self.tabs.len().saturating_sub(1));
        }
    }

    fn record_file_close(&mut self, path: &str, view: FileView, other: bool) {
        let place = Place::file_in(self, path, other);
        self.main_links[other as usize].file_pins.remove(path);
        self.remember_closed(Closed::File(Box::new(view), place));
    }

    fn remove_file_storage(&mut self, path: &str) {
        self.file_openings.remove(path);
        self.boards.retain(|v| v.path != path);
        self.bases.retain(|v| v.path != path);
        self.pdf.tabs.retain(|v| v.path != path);
        self.pdf.prune_history();
    }

    fn close_current_view(
        &mut self,
        key: Pick,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        match key {
            Pick::Note(path) => {
                let index = self
                    .strip_tabs(false)
                    .iter()
                    .position(|t| t.n.path == path)
                    .ok_or("Note closed")?;
                let tab = self
                    .tabs
                    .iter()
                    .find(|t| t.n.path == path)
                    .ok_or("Note closed")?;
                // A graph retains an editor index as its fallback. Closing that
                // editor must not run the foreground neighbor-selection path.
                if self.graph.is_none()
                    && !self.special_view()
                    && self.tabs.get(self.active).is_some_and(|t| t.n.path == path)
                {
                    self.close_group_tab(w, cx);
                    return Ok(());
                }
                self.remember_note(tab.capture_main(cx), index, false);
                self.forget_note_rank(index);
                self.empty_slots.close_note(index);
                let mut keep = self.grid.contains(&path);
                if let Some(p) = &mut self.split {
                    p.state.current.retain(|v| *v != path);
                    keep |= p.state.other.iter().any(|v| v.path == path);
                }
                if !keep {
                    self.remove_editor_by_path(&path, cx);
                }
                if let Some(p) = &self.split
                    && let Some(next) = p
                        .state
                        .current
                        .get(index)
                        .or_else(|| p.state.current.last())
                    && self
                        .tabs
                        .get(self.active)
                        .is_none_or(|t| !p.state.current.contains(&t.n.path))
                    && let Some(i) = self.tabs.iter().position(|t| t.n.path == *next)
                {
                    self.active = i;
                }
                self.empty_slots.retain_notes(self.group_tabs().len());
            }
            Pick::Blank(i) => {
                if self.graph.is_none() && self.empty_index() == Some(i) {
                    self.close_empty(i, w, cx);
                } else {
                    self.remember_link_or_empty(false, i, cx);
                    self.forget_blank_rank(i);
                    self.empty_slots.remove(i);
                    self.empty_tabs.remove(i);
                }
            }
            Pick::File(path) => {
                if self.graph.is_none() && self.active_file_path().as_ref() == Some(&path) {
                    let epoch = self.closed_epoch;
                    self.action(Cmd::Close, w, cx);
                    if self.closed_epoch == epoch {
                        return Err("File could not be closed");
                    }
                } else {
                    let view = FileView::get(self, &path).ok_or("File closed")?;
                    self.record_file_close(&path, view, false);
                    self.file_slots.retain(|(p, _)| p != &path);
                    let shared = self
                        .split
                        .as_mut()
                        .and_then(|p| {
                            let i = p.state.shared.iter().position(|v| v.path() == path)?;
                            Some(p.state.shared.remove(i))
                        })
                        .or_else(|| self.grid.file(&path).cloned());
                    if let Some(view) = shared {
                        view.put(&mut self.boards, &mut self.bases, &mut self.pdf.tabs);
                    } else {
                        self.remove_file_storage(&path);
                    }
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }
}
