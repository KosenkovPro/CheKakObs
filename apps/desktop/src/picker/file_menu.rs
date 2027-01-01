use super::*;

pub(crate) struct FileMenu {
    pub(crate) path: String,
    snapshot: QuickContext,
    origin: Option<AnyWindowHandle>,
    recent: bool,
    graph: Option<std::sync::Weak<std::sync::atomic::AtomicBool>>,
    pub(super) previous: Option<vault::QuickTab>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuAction {
    Rename,
    Move,
    Tree,
    Bookmark,
    Tab,
    Split(bool),
    Window,
    History,
    External,
    Export,
    Publish,
    Attachment(bool),
    Trash,
    Merge,
    Duplicate,
    File(QuickFileAction),
}

impl MenuAction {
    pub(crate) fn operation(self) -> &'static str {
        match self {
            Self::Rename => "rename",
            Self::Move => "move",
            Self::Tree => "revealTree",
            Self::Bookmark => "bookmark",
            Self::Tab => "openDuplicate",
            Self::Split(false) => "openRight",
            Self::Split(true) => "openDown",
            Self::Window => "openWindow",
            Self::History => "openHistory",
            Self::External => "openExternal",
            Self::Export => "exportNote",
            Self::Publish => "publishNote",
            Self::Attachment(true) => "requestAttachmentCopy",
            Self::Attachment(false) => "requestAttachmentTrash",
            Self::Trash => "requestTrash",
            Self::Merge => "mergeNote",
            Self::Duplicate => "duplicateNote",
            Self::File(action) => action.operation(),
        }
    }
}

impl FileMenu {
    pub(crate) fn current(&self, d: &Desk) -> bool {
        if !d.workspace.quick_switcher || !self.snapshot.current(d) {
            return false;
        }
        if let Some(job) = &self.graph {
            return job
                .upgrade()
                .is_some_and(|flag| !flag.load(std::sync::atomic::Ordering::Relaxed));
        }
        if let Some(h) = self.origin {
            return d.has_window(h);
        }
        if self.recent {
            return d.start_documents().any(|path| path == &self.path);
        }
        self.previous.is_some() || d.active_tree_path() == Some(self.path.as_str())
    }

    pub(super) fn rows(&self, d: &Desk, query: &str) -> Vec<(String, Cmd)> {
        let l = d.appearance.language;
        let mut actions = Vec::new();
        let path = self.path.as_str();
        if d.can_move_tree()
            && !d.v.is_other_file(path)
            && (d.v.contains_note(path) || d.v.movable_entry(path))
        {
            actions.push((
                MenuAction::Rename,
                l.text("Переименовать файл", "Rename file"),
            ));
            actions.push((
                MenuAction::Move,
                l.text("Переместить файл в папку…", "Move file to folder…"),
            ));
        }
        if d.workspace.bookmarks_enabled && d.v.document_kind_at(&self.path).is_some() {
            actions.push((
                MenuAction::Bookmark,
                if d.workspace.bookmarks.contains(path) {
                    l.text("Изменить закладку…", "Edit bookmark…")
                } else {
                    l.text("Добавить в закладки…", "Bookmark file…")
                },
            ));
        }
        if d.workspace.files_enabled {
            actions.push((
                MenuAction::Tree,
                l.text("Показать в дереве файлов", "Reveal in file explorer"),
            ));
        }
        if d.can_open_document_tab(path) {
            actions.push((
                MenuAction::Tab,
                if d.can_new_document_tab(path) {
                    l.text("Открыть в новой вкладке", "Open in new tab")
                } else {
                    l.text("Открыть во вкладке", "Open in tab")
                },
            ));
        }
        if d.can_split_document(path) {
            actions.push((
                MenuAction::Split(false),
                l.text("Открыть справа", "Open to the right"),
            ));
            actions.push((
                MenuAction::Split(true),
                l.text("Открыть снизу", "Open below"),
            ));
        }
        if d.tree_window_available(path) {
            actions.push((
                MenuAction::Window,
                l.text("Открыть в новом окне", "Open in new window"),
            ));
        }
        if d.supports_file_history(path) {
            actions.push((
                MenuAction::History,
                l.text("Открыть историю версий…", "Open version history…"),
            ));
        }
        if d.tree_note_target(path) {
            actions.push((
                MenuAction::Export,
                l.text("Экспорт в PDF или HTML…", "Export to PDF or HTML…"),
            ));
            if d.workspace.publish {
                actions.push((
                    MenuAction::Publish,
                    l.text("Подготовить публикацию…", "Prepare publication…"),
                ));
            }
            if d.workspace.composer {
                actions.push((
                    MenuAction::Merge,
                    l.text("Объединить с другой заметкой…", "Merge with another note…"),
                ));
            }
            if d.tree_note_write_available(path) {
                actions.push((
                    MenuAction::Duplicate,
                    l.text("Создать дубликат", "Duplicate note"),
                ));
            }
        }
        if d.tree_external_supported(path) {
            actions.push((MenuAction::External, tree_menu::external_label(l)));
        }
        actions.extend(
            QuickFileAction::choices(d, &self.path)
                .into_iter()
                .map(|(op, _, label)| (MenuAction::File(op), label)),
        );
        for (title, _, duplicate) in tree_menu::attachment_items(l) {
            if d.can_review_attachment(path, duplicate) {
                actions.push((MenuAction::Attachment(duplicate), title));
            }
        }
        if d.tree_note_target(path)
            && d.tree_note_write_available(path)
            && (d.workspace.files_enabled || d.tree_editor(path).is_some())
        {
            actions.push((
                MenuAction::Trash,
                l.text("Переместить в корзину…", "Move to trash…"),
            ));
        }
        let query = query.trim().to_lowercase().replace('ё', "е");
        let mut rows = actions
            .into_iter()
            .filter_map(|(op, label)| Some((hotkeys::match_score(label, &query)?, label, op)))
            .collect::<Vec<_>>();
        rows.sort_by_key(|r| r.0);
        rows.into_iter()
            .map(|(_, label, op)| (label.to_owned(), Cmd::FileMenuItem(op)))
            .collect()
    }
}

impl Desk {
    pub(crate) fn show_file_menu(
        &mut self,
        path: String,
        from_quick: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.quick_switcher
            || self.rename.is_some()
            || self.deleting.is_some()
            || self.v.explorer_target(&path).is_err()
        {
            return;
        }
        let previous = if from_quick {
            let Some(p) = &self.picker else { return };
            if !matches!(p.mode, Mode::Quick)
                || p.pending
                || p.input.read(cx).is_composing()
                || p.input.read(cx).value().as_ref() != p.query
                || !p.context.as_ref().is_some_and(|c| c.current(self))
            {
                return;
            }
            let Some(i) = p
                .rows
                .iter()
                .position(|(_, cmd)| matches!(cmd, Cmd::Open(file) if file == &path))
            else {
                return;
            };
            Some(vault::QuickTab {
                query: p.query.clone(),
                offset: p.offset,
                selected: i.saturating_sub(usize::from(p.offset > 0)),
                path: Some(path.clone()),
            })
        } else {
            if self.active_tree_path() != Some(path.as_str()) {
                return;
            }
            None
        };
        let snapshot =
            QuickContext::capture(self, previous.as_ref().map_or("", |s| s.query.as_str()));
        self.start_picker(
            Mode::FileMenu(Box::new(FileMenu {
                path,
                snapshot,
                origin: None,
                recent: false,
                graph: None,
                previous,
            })),
            w,
            cx,
        );
    }

    pub(crate) fn window_file_menu(
        &mut self,
        path: &str,
        origin: Option<AnyWindowHandle>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.source_file_menu(path, origin, None, w, cx)
    }

    pub(crate) fn source_file_menu(
        &mut self,
        path: &str,
        origin: Option<AnyWindowHandle>,
        graph: Option<std::sync::Weak<std::sync::atomic::AtomicBool>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.picker.is_some()
            || !self.workspace.quick_switcher
            || origin.is_some_and(|h| !self.has_window(h))
            || (graph.is_none()
                && origin.is_none()
                && !self.start_documents().any(|item| item == path))
            || self.rename.is_some()
            || self.deleting.is_some()
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.recovery_in_progress()
            || self.mark_edit.is_some()
            || self.v.explorer_target(path).is_err()
        {
            return false;
        }
        self.start_picker(
            Mode::FileMenu(Box::new(FileMenu {
                path: path.into(),
                snapshot: QuickContext::capture(self, ""),
                origin,
                recent: origin.is_none() && graph.is_none(),
                graph,
                previous: None,
            })),
            w,
            cx,
        );
        if let Some(p) = self
            .picker
            .as_mut()
            .filter(|p| matches!(p.mode, Mode::FileMenu(_)))
        {
            p.tab_origin = origin;
            w.activate_window();
            return true;
        }
        false
    }

    pub(crate) fn run_file_menu(
        &mut self,
        op: MenuAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let l = self.appearance.language;
        let result = self.dispatch_file_action(op, w, cx);
        if let Err(reason) = &result {
            let message = if let MenuAction::File(action) = op {
                action.failure(l, reason)
            } else {
                l.text("Проверьте доступность файла и завершите текущую операцию. Откройте меню заново.", "Check the file, finish any pending operation and reopen the menu.").to_owned()
            };
            if let Some(p) = self
                .picker
                .as_mut()
                .filter(|p| matches!(p.mode, Mode::FileMenu(_)))
            {
                p.error = message;
            } else {
                self.status = message;
            }
            cx.notify();
        }
        result
    }

    fn dispatch_file_action(
        &mut self,
        op: MenuAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let p = self.picker.as_ref().ok_or("File menu closed")?;
        let Mode::FileMenu(menu) = &p.mode else {
            return Err("File menu changed");
        };
        let path = menu.path.clone();
        if p.pending
            || p.input.read(cx).is_composing()
            || p.input.read(cx).value().as_ref() != p.query
            || !menu.current(self)
            || self.mcp_dialog_except_picker()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || !menu
                .rows(self, &p.query)
                .iter()
                .any(|(_, cmd)| matches!(cmd,Cmd::FileMenuItem(item) if *item == op))
            || self.v.explorer_target(&path).is_err()
        {
            return Err("File or menu changed. Reopen the menu.");
        }
        if let MenuAction::File(action) = op {
            let reply = action.run(&self.v, &path, cx)?;
            self.dismiss_picker(w, cx);
            return Ok(reply);
        }
        self.dismiss_picker(w, cx);
        let opened = match op {
            MenuAction::Tab => self.open_document_tab(&path, w, cx),
            MenuAction::Split(down) => self.split_document(&path, down, w, cx),
            MenuAction::Window if self.v.contains_note(&path) => {
                self.quick_note_window(&path, w, cx)
            }
            MenuAction::Window => self.open_quick_file(&path, true, w, cx),
            MenuAction::History => return self.tree_history(&path, w, cx),
            MenuAction::External => return self.tree_external(&path, cx),
            MenuAction::Attachment(duplicate) => {
                return self.request_attachment(&path, duplicate, cx);
            }
            MenuAction::Export
            | MenuAction::Publish
            | MenuAction::Trash
            | MenuAction::Duplicate
            | MenuAction::Merge => {
                let cmd = tree_menu::note_command(op.operation()).ok_or("Unknown note action")?;
                return self.tree_note_action(&path, cmd, w, cx);
            }
            MenuAction::Bookmark => {
                self.place_marks(vec![vault::MarkItem::File(path.clone())], w, cx);
                if self.mark_edit.is_none() {
                    return Err("Bookmark dialog unavailable");
                }
                Ok(())
            }
            MenuAction::Tree => {
                self.reveal_tree_path(path.clone(), w, cx);
                Ok(())
            }
            MenuAction::Rename | MenuAction::Move => {
                self.review_window_entry(path.clone(), None, None, w, cx);
                if self.rename.is_none() {
                    return Err("Cannot review this file");
                }
                if op == MenuAction::Move {
                    self.browse_destination(w, cx);
                }
                Ok(())
            }
            MenuAction::File(_) => unreachable!(),
        };
        opened.map_err(|_| "Cannot open the selected file. Check edits and the destination.")?;
        Ok(serde_json::json!({"dispatched":true,"path":path}))
    }
}
