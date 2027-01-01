use super::*;
mod attachment;
mod batch;
mod tree_copy;
pub(super) use attachment::AttachmentRequest;

#[derive(Clone)]
enum Source {
    Note(EntityId, ropey::Rope),
    Attachment(AttachmentRequest),
    Tree(tree_copy::Request),
    Batch(batch::Request),
}

#[derive(Clone)]
pub(super) struct TrashRequest {
    pub(super) path: String,
    pub(super) revision: String,
    pub(super) stamp: Arc<()>,
    pub(super) window: Option<AnyWindowHandle>,
    source: Source,
}

impl TrashRequest {
    fn capture(t: &Tab, cx: &App) -> Self {
        Self {
            path: t.n.path.clone(),
            revision: t.n.rev.clone(),
            source: Source::Note(t.e.entity_id(), t.e.read(cx).committed_text().clone()),
            window: t.popout,
            stamp: Arc::new(()),
        }
    }

    fn matches(&self, t: &Tab, cx: &App) -> bool {
        let Source::Note(editor, text) = &self.source else {
            return false;
        };
        t.e.entity_id() == *editor
            && t.n.path == self.path
            && t.n.rev == self.revision
            && !t.opening
            && t.conflict.is_none()
            && !t.picture_paste.pending()
            && !t.e.read(cx).is_composing()
            && ropey::extra::esoterica::ropes_are_instances(t.e.read(cx).committed_text(), text)
    }

    pub(super) fn current(&self, d: &Desk, cx: &App) -> bool {
        if let Some(batch) = self.batch() {
            return batch.ready(d)
                && !d.mcp_background_busy()
                && !d.jump_busy(cx)
                && !cx.has_active_drag();
        }
        if let Some(tree) = self.tree_copy() {
            return tree.plan.as_ref().is_some_and(Result::is_ok)
                && d.workspace.files_enabled
                && !d.mcp_background_busy()
                && !d.jump_busy(cx)
                && !cx.has_active_drag();
        }
        if let Some(media) = self.attachment() {
            return media.ready()
                && d.can_review_attachment(&self.path, media.duplicate)
                && !d.mcp_background_busy()
                && !d.jump_busy(cx)
                && !cx.has_active_drag();
        }
        if let Some(window) = self.window {
            d.has_window(window)
                && d.tabs
                    .iter()
                    .any(|t| t.popout == Some(window) && self.matches(t, cx))
        } else {
            !d.special_view() && d.graph.is_none() && self.active(d, cx)
        }
    }

    fn active(&self, d: &Desk, cx: &App) -> bool {
        d.tabs
            .get(d.active)
            .is_some_and(|t| t.popout.is_none() && self.matches(t, cx))
    }
}

impl Desk {
    pub(super) fn request_note_trash(
        &mut self,
        editor: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.jump_busy(cx) || !self.sync(w, cx) {
            return;
        }
        let Some(t) = self.tabs.iter().find(|t| t.e.entity_id() == editor) else {
            return;
        };
        let request = TrashRequest::capture(t, cx);
        if request.current(self, cx)
            && matches!(&request.source, Source::Note(_, text) if text == t.n.text.as_str())
        {
            self.deleting = Some(request);
            cx.notify();
        }
    }

    pub(super) fn confirm_note_trash(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self
            .deleting
            .as_ref()
            .and_then(TrashRequest::batch)
            .is_some()
        {
            return self.confirm_batch_trash(cx);
        }
        if self
            .deleting
            .as_ref()
            .and_then(TrashRequest::tree_copy)
            .is_some()
        {
            return self.confirm_tree_copy(cx);
        }
        if self
            .deleting
            .as_ref()
            .and_then(TrashRequest::attachment)
            .is_some()
        {
            return self.confirm_attachment(cx);
        }
        let Some(request) = self.deleting.take() else {
            return false;
        };
        cx.notify();
        let stale = self.appearance.language.text(
            "Удаление отменено. Проверьте вкладку и изменения заметки",
            "Deletion cancelled. Check the tab and note changes",
        );
        if self.jump_busy(cx)
            || !request.current(self, cx)
            || self.v.changed(&request.path, &request.revision)
        {
            self.status = stale.into();
            return false;
        }
        if !self.guard_window_fields(cx) || !self.sync(w, cx) {
            return false;
        }
        if !request.current(self, cx) {
            self.status = stale.into();
            return false;
        }
        let Source::Note(editor, _) = request.source else {
            return false;
        };
        let Some(index) = self.tabs.iter().position(|t| t.e.entity_id() == editor) else {
            return false;
        };
        let window = request.window;
        let path = request.path;
        match Arc::make_mut(&mut self.v).trash(&path, &request.revision) {
            Ok(()) => {
                self.back.retain(|p| p.path() != path);
                self.ahead.retain(|p| p.path() != path);
                self.close_trashed_editor(index, editor, window, &path, w, cx);
                self.offset = 0;
                self.refresh(cx);
                self.status = format!(
                    "{} · {path}",
                    self.appearance.language.text("В корзине", "Moved to trash")
                );
                if self.v.contains_note(&path) {
                    self.status.push_str(self.appearance.language.text(
                        " · Путь по-прежнему в индексе. Проверьте новую версию",
                        " · Path still indexed. Check for a replacement",
                    ));
                }
                true
            }
            Err(e) => {
                self.status = e;
                false
            }
        }
    }

    pub(super) fn detach_window_slot(
        &mut self,
        window: Option<AnyWindowHandle>,
        editor: EntityId,
    ) -> Option<usize> {
        let visual = window.and_then(|h| {
            if self.window_tab(h)?.e.entity_id() != editor
                || self
                    .window_blanks
                    .get(&h.window_id())
                    .is_some_and(|b| b.contains(&true))
            {
                return None;
            }
            let tabs = self.window_tabs(h);
            let rank = tabs.iter().position(|t| t.e.entity_id() == editor)?;
            Some(
                self.window_rows
                    .get(&h.window_id())
                    .map_or(rank, |row| row.slots.visual(rank, tabs.len(), 0)),
            )
        });
        if let Some(h) = window {
            self.leaving_window(h, editor);
        }
        visual
    }

    fn close_trashed_editor(
        &mut self,
        index: usize,
        editor: EntityId,
        window: Option<AnyWindowHandle>,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The vault write has succeeded. Until this point neither the main
        // layout nor the source window has been rearranged.
        let visual = self.detach_window_slot(window, editor);
        // Linked tabs occupy blank slots. Retire only the link so that the
        // slot remains usable without retaining a writer for a deleted file.
        for row in self
            .main_links
            .iter_mut()
            .chain(self.window_rows.values_mut())
            .chain(
                self.grid
                    .branches
                    .iter_mut()
                    .map(|(_, p)| &mut p.branch_links),
            )
        {
            row.links.retain(|_, link| link.source != editor);
        }
        let current = self.active == index;
        let rank = self
            .group_tabs()
            .iter()
            .position(|t| t.e.entity_id() == editor);
        let main_visual = rank
            .filter(|_| current && self.graph.is_none() && !self.special_view())
            .map(|i| reopen::Place::capture(self, false, i, false).visual);
        if let Some(rank) = rank {
            self.forget_note_rank(rank);
            self.empty_slots.close_note(rank);
        }
        self.remove_trashed_panes(path, w, cx);
        self.tabs.remove(index);
        self.active = self
            .active
            .saturating_sub(usize::from(index < self.active))
            .min(self.tabs.len().saturating_sub(1));
        let remaining = self.group_tabs().len();
        self.empty_slots.retain_notes(remaining);
        if let Some(h) = window {
            self.finish_trashed_window_tab(h, visual, editor, cx);
        }
        if current {
            self.history = None;
            self.live_task_origin = None;
            self.task_trail = Default::default();
            if let Some(at) = main_visual
                && self.select_neighbor(at, w, cx)
            {
                self.reload_inactive_readers(cx);
                return;
            }
            if remaining > 0 {
                let next = self.group_tabs()[rank.unwrap_or(0).min(remaining - 1)]
                    .e
                    .entity_id();
                if let Some(i) = self.tabs.iter().position(|t| t.e.entity_id() == next) {
                    self.active = i;
                }
            } else if self.graph.is_none() && !self.special_view() {
                if self.empty_tabs.is_empty() {
                    self.empty_slots.insert(0);
                    self.empty_tabs.push(true);
                } else {
                    self.empty_tabs[0] = true;
                }
            }
        }
        self.reload_page(cx);
        if current && self.graph.is_none() && !self.special_view() {
            self.focus_document(w, cx);
        }
    }
}
