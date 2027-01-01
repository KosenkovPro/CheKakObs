use super::*;
use gpui_component::menu::PopupMenu;

pub(crate) type CopyReply = tokio::sync::oneshot::Receiver<vault::Result<String>>;

pub(crate) fn window_label(lang: vault::UiLanguage) -> &'static str {
    if cfg!(target_os = "macos") {
        lang.text("Открыть в новом окне · ⇧⌘↵", "Open in new window · ⇧⌘↵")
    } else {
        lang.text(
            "Открыть в новом окне · Ctrl+Shift+Enter",
            "Open in new window · Ctrl+Shift+Enter",
        )
    }
}

pub(crate) fn folder_trash_label(lang: vault::UiLanguage) -> &'static str {
    if cfg!(target_os = "macos") {
        lang.text(
            "Переместить папку в корзину… · ⌘⌫",
            "Move folder to trash… · ⌘⌫",
        )
    } else {
        lang.text(
            "Переместить папку в корзину… · Delete",
            "Move folder to trash… · Delete",
        )
    }
}

pub(crate) fn external_label(lang: vault::UiLanguage) -> &'static str {
    lang.text("Открыть во внешней программе", "Open in default app")
}

pub(crate) fn system_label(lang: vault::UiLanguage) -> &'static str {
    if cfg!(target_os = "macos") {
        lang.text("Показать в Finder · ⌥↵", "Show in Finder · ⌥↵")
    } else if cfg!(windows) {
        lang.text(
            "Показать в Проводнике · Alt+Enter",
            "Show in File Explorer · Alt+Enter",
        )
    } else {
        lang.text(
            "Показать в файловом менеджере · Alt+Enter",
            "Show in file manager · Alt+Enter",
        )
    }
}

pub(crate) fn reveal_system(vault: &Vault, path: &str, cx: &mut App) -> chekakobs_mcp::Reply {
    let target = vault
        .explorer_target(path)
        .map_err(|_| "File or folder unavailable. Refresh desktop_tree")?;
    cx.reveal_path(&target);
    Ok(serde_json::json!({"dispatched":true,"path":path}))
}

pub(crate) fn creation_items(lang: vault::UiLanguage) -> [(&'static str, &'static str, Cmd); 4] {
    [
        (lang.text("Новая заметка…", "New note…"), "note", Cmd::New),
        (
            lang.text("Новая папка…", "New folder…"),
            "folder",
            Cmd::NewFolder,
        ),
        (
            lang.text("Новый холст…", "New canvas…"),
            "canvas",
            Cmd::NewCanvas,
        ),
        (lang.text("Новая база…", "New base…"), "base", Cmd::NewBase),
    ]
}

pub(super) fn folder_items(
    mut menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    folder: &str,
    cx: &App,
) -> PopupMenu {
    let Some(owner) = desk.upgrade() else {
        return menu;
    };
    let s = owner.read(cx);
    let lang = s.appearance.language;
    let source = Arc::downgrade(&s.v);
    for (title, _, cmd) in creation_items(lang) {
        if !s.enabled(&cmd) {
            continue;
        }
        let desk = desk.clone();
        let folder = folder.to_owned();
        let source = source.clone();
        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
            let _ = desk.update(cx, |s, cx| {
                if source.ptr_eq(&Arc::downgrade(&s.v)) {
                    s.create_in_folder(&folder, &cmd, w, cx)
                }
            });
        }));
    }
    {
        let path = folder.to_owned();
        let desk = desk.clone();
        let source = source.clone();
        menu = menu.item(
            PopupMenuItem::new(lang.text("Дублировать папку…", "Duplicate folder…")).on_click(
                move |_, _, cx| {
                    let _ = desk.update(cx, |s, cx| {
                        if source.ptr_eq(&Arc::downgrade(&s.v))
                            && s.term.is_empty()
                            && tree_selection::selectable(&s.v, &path, &s.collapsed)
                            && s.request_tree_copy([path.clone()].into(), cx).is_err()
                        {
                            s.status = lang
                                .text("Завершите текущую операцию", "Finish the current operation")
                                .into();
                            cx.notify();
                        }
                    });
                },
            ),
        );
    }
    if s.can_request_folder_trash(folder, &s.selection.files) {
        let path = folder.to_owned();
        let desk = desk.clone();
        let source = source.clone();
        menu = menu.item(
            PopupMenuItem::new(folder_trash_label(lang)).on_click(move |_, _, cx| {
                let _ = desk.update(cx, |s, cx| {
                    if source.ptr_eq(&Arc::downgrade(&s.v))
                        && s.term.is_empty()
                        && tree_selection::selectable(&s.v, &path, &s.collapsed)
                        && s.tree_rows_current()
                        && s.can_request_folder_trash(&path, &s.selection.files)
                        && s.request_batch_trash([path.clone()].into(), cx).is_err()
                    {
                        s.status = lang
                            .text(
                                "Закройте файлы папки и завершите операции",
                                "Close files in the folder and finish pending operations",
                            )
                            .into();
                        cx.notify();
                    }
                });
            }),
        );
    }
    for action in tree_selection::FolderAction::ALL {
        let title = action.title(lang);
        let desk = desk.clone();
        let folder = folder.to_owned();
        let source = source.clone();
        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
            let _ = desk.update(cx, |s, cx| {
                if source.ptr_eq(&Arc::downgrade(&s.v))
                    && s.select_folder_files(&folder, action, w, cx).is_err()
                {
                    s.status = lang
                        .text(
                            "В этой папке нет подходящих файлов",
                            "No matching files in this folder",
                        )
                        .into();
                    cx.notify();
                }
            });
        }));
    }
    if s.quick_tree_query(folder).is_some() {
        let desk = desk.clone();
        let folder = folder.to_owned();
        let source = source.clone();
        menu = menu.item(
            PopupMenuItem::new(lang.text("Быстрый переход в папке…", "Quick switch in folder…"))
                .on_click(move |_, w, cx| {
                    let _ = desk.update(cx, |s, cx| {
                        if source.ptr_eq(&Arc::downgrade(&s.v)) {
                            s.quick_tree_folder(&folder, w, cx);
                        }
                    });
                }),
        );
    }
    if s.workspace.search_enabled && s.v.folder_query(folder).is_some() {
        let desk = desk.clone();
        let folder = folder.to_owned();
        let source = source.clone();
        menu = menu.item(
            PopupMenuItem::new(lang.text("Искать в папке…", "Search in folder…")).on_click(
                move |_, w, cx| {
                    let _ = desk.update(cx, |s, cx| {
                        if !source.ptr_eq(&Arc::downgrade(&s.v))
                            || !s.workspace.search_enabled
                            || s.q.read(cx).is_composing()
                        {
                            return;
                        }
                        s.search_tree_folder(&folder, w, cx);
                    });
                },
            ),
        );
    }
    for (title, fold) in [
        (lang.text("Свернуть ветку", "Collapse branch"), true),
        (lang.text("Развернуть ветку", "Expand branch"), false),
    ] {
        let desk = desk.clone();
        let folder = folder.to_owned();
        let source = source.clone();
        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, _, cx| {
            let _ = desk.update(cx, |s, cx| {
                if source.ptr_eq(&Arc::downgrade(&s.v)) {
                    s.fold_branch(&folder, fold, cx);
                }
            });
        }));
    }
    {
        let path = folder.to_owned();
        let desk = desk.clone();
        let source = source.clone();
        menu = menu.item(
            PopupMenuItem::new(system_label(lang)).on_click(move |_, _, cx| {
                let _ = desk.update(cx, |s, cx| {
                    if source.ptr_eq(&Arc::downgrade(&s.v))
                        && s.term.is_empty()
                        && tree_selection::selectable(&s.v, &path, &s.collapsed)
                    {
                        s.reveal_tree_entry_in_system(&path, cx);
                    }
                });
            }),
        );
    }
    for (title, format) in [
        (
            lang.text("Копировать путь в хранилище", "Copy vault-relative path"),
            TreeCopy::Path,
        ),
        (
            lang.text("Копировать полный путь", "Copy absolute path"),
            TreeCopy::Absolute,
        ),
    ] {
        let path = folder.to_owned();
        let desk = desk.clone();
        let source = source.clone();
        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, _, cx| {
            let _ = desk.update(cx, |s, cx| {
                if source.ptr_eq(&Arc::downgrade(&s.v))
                    && tree_selection::selectable(&s.v, &path, &s.collapsed)
                {
                    let entry = if format == TreeCopy::Path {
                        path.trim_end_matches('/')
                    } else {
                        &path
                    };
                    s.copy_tree_entries(&[entry], format, cx);
                }
            });
        }));
    }
    menu
}

impl Desk {
    pub(super) fn reveal_tree_entry_in_system(&mut self, path: &str, cx: &mut Context<Self>) {
        if reveal_system(&self.v, path, cx).is_err() {
            self.status = self
                .appearance
                .language
                .text(
                    "Файл или папка недоступны. Обновите дерево файлов",
                    "File or folder unavailable. Refresh the explorer",
                )
                .into();
            cx.notify();
        }
    }

    pub(crate) fn tree_external_supported(&self, path: &str) -> bool {
        self.workspace.files_enabled
            && self.v.document_kind_at(path).is_some()
            && !self.v.is_other_file(path)
            && !self.file_openings.contains_key(path)
            && self.move_progress.is_none()
            && self.review.is_none()
    }

    // Check every writer at dispatch. Never save, focus or create a tab just
    // to hand a file to its association. Unknown types stay reveal-only.
    pub(crate) fn tree_external(&self, path: &str, cx: &mut App) -> chekakobs_mcp::Reply {
        if !self.tree_external_supported(path) || self.deleting.is_some() || self.rename.is_some() {
            return Err("File unavailable or operation pending");
        }
        let busy = "Finish editing and refresh changed files before opening externally";
        if self.v.contains_note(path) {
            self.ensure_external_note_ready(path, cx)
                .map_err(|_| busy)?;
        } else if self.v.is_board(path) || self.v.is_base(path) {
            let ready = |owner: &Desk| {
                if self.v.is_board(path) {
                    owner.board.as_ref().is_some_and(|view| {
                        let rev = view.data.file_revision();
                        view.path == path
                            && view.graph_source_current(rev)
                            && self.v.board_revision_matches(path, rev)
                    })
                } else {
                    owner.base.as_ref().is_some_and(|view| {
                        view.path == path
                            && view
                                .external_open_revision()
                                .is_some_and(|rev| !self.v.base_changed(path, rev))
                    })
                }
            };
            if ((self.board.as_ref().is_some_and(|v| v.path == path)
                || self.base.as_ref().is_some_and(|v| v.path == path))
                && !ready(self))
                || self
                    .files_out
                    .links(path)
                    .iter()
                    .any(|link| !ready(link.view.read(cx)))
            {
                return Err(busy);
            }
        }
        let target = self
            .v
            .explorer_target(path)
            .map_err(|_| "Refresh the file explorer")?;
        cx.open_with_system(&target);
        Ok(serde_json::json!({"dispatched":true,"path":path}))
    }

    pub(crate) fn tree_note_target(&self, path: &str) -> bool {
        self.v.contains_note(path)
            && !self
                .tabs
                .iter()
                .any(|t| t.n.path == path && (t.opening || t.conflict.is_some()))
    }

    pub(crate) fn tree_note_write_available(&self, path: &str) -> bool {
        self.tree_editor(path).is_some() || !self.linked_sources.values().any(|t| t.n.path == path)
    }

    pub(crate) fn tree_editor(&self, path: &str) -> Option<(EntityId, Option<AnyWindowHandle>)> {
        self.tabs
            .iter()
            .find(|t| t.n.path == path)
            .map(|t| (t.e.entity_id(), t.popout))
    }

    pub(crate) fn detached_tree_editor(&self, path: &str) -> Option<(EntityId, AnyWindowHandle)> {
        self.tree_editor(path)
            .and_then(|(id, window)| Some((id, window?)))
    }

    fn duplicate_tree_editor(
        &mut self,
        id: EntityId,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, &'static str> {
        if !self.sync_one_note(id, w, cx) {
            return Err("Finish saving the source note");
        }
        let source = self
            .tabs
            .iter()
            .find(|t| {
                t.e.entity_id() == id
                    && t.n.path == path
                    && !t.opening
                    && t.conflict.is_none()
                    && !t.e.read(cx).is_composing()
                    && t.e.read(cx).committed_text() == t.n.text.as_str()
            })
            .ok_or("Source editor changed")?;
        let copy = Arc::make_mut(&mut self.v)
            .duplicate(path, &source.n.rev)
            .map_err(|message| {
                self.status = message;
                cx.notify();
                "Duplicate failed. Inspect desktop_state"
            })?;
        self.refresh(cx);
        if let Err(message) = self.new_note_tab(copy.clone(), w, cx) {
            self.status = format!("{copy} · {message}");
        }
        Ok(copy)
    }

    pub(crate) fn tree_note_action(
        &mut self,
        path: &str,
        cmd: Cmd,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        self.tree_note_action_with_reply(path, cmd, w, cx, None)
    }

    pub(crate) fn tree_note_action_with_reply(
        &mut self,
        path: &str,
        cmd: Cmd,
        w: &mut Window,
        cx: &mut Context<Self>,
        wait: Option<&mut Option<CopyReply>>,
    ) -> chekakobs_mcp::Reply {
        if matches!(cmd, Cmd::ExportNote | Cmd::Publish) {
            return self.prepare_tree_edition(path, matches!(cmd, Cmd::Publish), w, cx);
        }
        if !self.tree_note_target(path)
            || !matches!(cmd, Cmd::Duplicate | Cmd::Delete | Cmd::Compose(false))
            || (matches!(cmd, Cmd::Compose(false)) && !self.workspace.composer)
        {
            return Err("Choose a single available note and enable the requested command");
        }
        let duplicate = matches!(cmd, Cmd::Duplicate);
        let trash = matches!(cmd, Cmd::Delete);
        if (duplicate || trash) && self.tree_editor(path).is_none() {
            if !self.tree_note_write_available(path) {
                return Err("Finish editing the linked note first");
            }
            if trash {
                return self.request_batch_trash([path.to_owned()].into(), cx);
            }
            if self.mcp_dialog_open() || self.jump_busy(cx) || cx.has_active_drag() {
                return Err("Finish the current operation before duplicating a note");
            }
            let source = path.to_owned();
            let job = self
                .start_attachment_write(true, move |v| v.duplicate_closed_note(&source), cx)
                .map_err(|_| "Cannot duplicate the note during another file operation")?;
            if let Some(wait) = wait {
                // A disconnected MCP caller must not cancel the write or its UI cleanup.
                let (send, receive) = tokio::sync::oneshot::channel();
                *wait = Some(receive);
                cx.spawn(async move |_, _| {
                    if let Some(result) = job.await {
                        let _ = send.send(result.map(|(created, _)| created));
                    }
                })
                .detach();
            } else {
                job.detach();
            }
            return Ok(serde_json::json!({"state":"pending","dispatched":true,"source":path}));
        }
        let detached = self.detached_tree_editor(path);
        let mut created = None;
        if let Some((id, window)) = detached {
            if !self.has_window(window)
                || self.jump_busy(cx)
                || self.mcp_dialog_open()
                || !self.guard_window_fields(cx)
                || self.detached_tree_editor(path) != detached
            {
                return Err("Finish editing in the source window and refresh desktop_tree");
            }
            if duplicate {
                created = Some(self.duplicate_tree_editor(id, path, w, cx)?);
            } else if trash {
                self.request_note_trash(id, w, cx);
            } else {
                self.compose_editor(id, false, w, cx);
            }
        }
        self.selection = Default::default();
        if detached.is_none() {
            self.action(Cmd::Open(path.to_owned()), w, cx);
            if self.active_tree_path() != Some(path)
                || !self.tabs.get(self.active).is_some_and(|t| {
                    t.n.path == path && !t.opening && t.popout.is_none() && t.conflict.is_none()
                })
                || !self.enabled(&cmd)
            {
                return Err("Note action unavailable after navigation. Refresh desktop_state");
            }
            self.dispatch_tracking_creation(cmd, None, w, cx, &mut created);
        }
        if duplicate {
            let created = created.ok_or("Duplicate failed. Inspect desktop_state")?;
            cx.notify();
            return Ok(serde_json::json!({"dispatched":true,"source":path,"createdPath":created}));
        }
        if trash {
            if !self.deleting.as_ref().is_some_and(|v| v.path == path) {
                return Err("Trash confirmation did not open. Inspect desktop_state");
            }
        } else if !self.picker.as_ref().is_some_and(
            |p| matches!(&p.mode, crate::picker::Mode::Compose(req) if req.from == path),
        ) {
            return Err("Merge picker did not open. Inspect desktop_state");
        }
        Ok(
            serde_json::json!({"dispatched":true,"returnedToMain":false,"detachedSource":detached.is_some()}),
        )
    }

    pub(super) fn tree_window_available(&self, path: &str) -> bool {
        self.v.contains_note(path)
            || (self.workspace.canvas && self.v.is_board(path))
            || (self.workspace.bases && self.v.is_base(path))
            || self.v.local_media(path).is_some()
    }

    pub(super) fn search_tree_folder(
        &mut self,
        folder: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.workspace.search_enabled || self.q.read(cx).is_composing() {
            return false;
        }
        let Some(query) = self.v.folder_query(folder) else {
            return false;
        };
        let end = query.len();
        self.parked_query = None;
        self.search_open = true;
        self.search_panel = Default::default();
        self.offset = 0;
        self.q.update(cx, |q, cx| {
            q.set_value(query, w, cx);
            q.focus(w, cx);
            q.set_selected_range(end..end, cx);
        });
        cx.notify();
        true
    }

    pub(super) fn create_in_folder(
        &mut self,
        folder: &str,
        cmd: &Cmd,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled(cmd)
            || self.move_progress.is_some()
            || self.rename.is_some()
            || self.picker.is_some()
            || (!folder.is_empty() && !self.v.all_folder_paths().contains(folder))
        {
            return;
        }
        let mode = match cmd {
            Cmd::New => picker::Mode::NewNote,
            Cmd::NewFolder => picker::Mode::NewFolder,
            Cmd::NewCanvas => picker::Mode::NewCanvas,
            Cmd::NewBase => picker::Mode::Base {
                folder: String::new(),
                target: None,
            },
            _ => return,
        };
        self.start_picker_in(mode, Some(folder.to_owned()), w, cx);
    }

    pub(crate) fn select_folder_files(
        &mut self,
        folder: &str,
        action: tree_selection::FolderAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        // A collapsed vault may currently show only folder rows.
        if !self.left
            || self.bookmarks
            || self.search_open
            || !self.workspace.files_enabled
            || !self.term.is_empty()
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
        {
            return Err("Explorer unavailable");
        }
        let selection = tree_selection::Selection::in_folder(
            &self.v,
            folder,
            &mut self.collapsed,
            &self.paths,
            action,
            self.workspace.show_other_files,
        )?;
        let cursor = selection.anchor.clone();
        self.keep_manual_tree_position();
        self.tree_cursor = cursor.clone();
        self.status = format!(
            "{} · {}",
            self.appearance.language.text("Выбрано", "Selected"),
            selection.files.len()
        );
        self.selection = selection;
        self.tree_focus.focus(w, cx);
        self.refresh_at(
            self.v.clone(),
            cursor.or_else(|| Some(folder.to_owned())),
            cx,
        );
        cx.notify();
        Ok(())
    }

    pub(super) fn fold_branch(&mut self, folder: &str, fold: bool, cx: &mut Context<Self>) {
        if !self.v.all_folder_paths().contains(folder) || !self.term.is_empty() {
            return;
        }
        let entries = self
            .v
            .all_folder_paths()
            .range(folder.to_owned()..)
            .take_while(|p| p.starts_with(folder));
        for path in entries {
            if fold {
                self.collapsed.insert(path.clone());
            } else {
                self.collapsed.remove(path);
            }
        }
        self.keep_manual_tree_position();
        self.tree_cursor = Some(folder.to_owned());
        self.selection.revealed_folder = Some(folder.to_owned());
        self.refresh_at(self.v.clone(), Some(folder.to_owned()), cx);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TreeCopy {
    Path,
    Absolute,
    Link(bool),
    Uri(bool),
}

impl TreeCopy {
    pub(crate) fn parse(format: Option<&str>, markdown: bool) -> Result<Self, &'static str> {
        match format {
            Some("path") => Ok(Self::Path),
            Some("absolute") => Ok(Self::Absolute),
            Some("link") => Ok(Self::Link(markdown)),
            Some("wiki") => Ok(Self::Link(false)),
            Some("markdown") => Ok(Self::Link(true)),
            Some("uri") => Ok(Self::Uri(false)),
            Some("obsidianUri") => Ok(Self::Uri(true)),
            _ => Err("Specify clipboard format"),
        }
    }
}

#[derive(Clone, Copy)]
enum FileAction {
    Open,
    External,
    RevealSystem,
    NewTab,
    SplitDocument(bool),
    Window,
    Paths,
    CopyAs(TreeCopy),
    DuplicateGroup,
    TrashGroup,
    Attachment(bool),
    Duplicate,
    Delete,
    Merge,
    ExportNote,
    PublishNote,
    Versions,
    Clear,
    Rename,
    Move,
    Bookmark,
}

pub(crate) fn attachment_command(op: &str) -> Option<bool> {
    match op {
        "requestAttachmentCopy" => Some(true),
        "requestAttachmentTrash" => Some(false),
        _ => None,
    }
}

pub(crate) fn attachment_items(lang: vault::UiLanguage) -> [(&'static str, &'static str, bool); 2] {
    [
        (
            lang.text("Создать дубликат…", "Duplicate…"),
            "requestAttachmentCopy",
            true,
        ),
        (
            lang.text("Удалить в архив восстановления…", "Archive and remove…"),
            "requestAttachmentTrash",
            false,
        ),
    ]
}

pub(crate) fn note_command(op: &str) -> Option<Cmd> {
    match op {
        "duplicateNote" => Some(Cmd::Duplicate),
        "requestTrash" => Some(Cmd::Delete),
        "mergeNote" => Some(Cmd::Compose(false)),
        "exportNote" => Some(Cmd::ExportNote),
        "publishNote" => Some(Cmd::Publish),
        _ => None,
    }
}

pub(super) fn file_items(
    mut menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    path: &str,
    cx: &App,
) -> PopupMenu {
    use FileAction::*;
    let Some(owner) = desk.upgrade() else {
        return menu;
    };
    let s = owner.read(cx);
    let lang = s.appearance.language;
    let note = s.v.contains_note(path);
    let editor = s.tree_editor(path);
    let group = s.selection.files.contains(path) && s.selection.files.len() > 1;
    let selected = std::rc::Rc::new(group.then(|| s.selection.files.clone()));
    let source = Arc::downgrade(&s.v);
    let item = |title: &str, action: FileAction| {
        let desk = desk.clone();
        let path = path.to_owned();
        let source = source.clone();
        let selected = selected.clone();
        PopupMenuItem::new(title.to_owned()).on_click(move |_, w, cx| {
            let _ = desk.update(cx, |s, cx| {
                if !source.ptr_eq(&Arc::downgrade(&s.v))
                    || (matches!(
                        action,
                        Duplicate | Delete | Merge | ExportNote | PublishNote | External
                    ) && editor != s.tree_editor(&path))
                    || s.move_progress.is_some()
                    || s.review.is_some()
                    || !s.term.is_empty()
                    || (s.v.is_other_file(&path) && !s.workspace.show_other_files)
                    || !tree_selection::selectable(&s.v, &path, &s.collapsed)
                    || selected
                        .as_ref()
                        .as_ref()
                        .is_some_and(|files| *files != s.selection.files)
                    || (!group && s.selection.files.contains(&path) && s.selection.files.len() > 1)
                {
                    s.status = lang
                        .text(
                            "Список изменился. Откройте меню заново",
                            "List changed. Reopen the menu",
                        )
                        .into();
                    cx.notify();
                    return;
                }
                if matches!(action, Open | Window) {
                    s.selection = Default::default();
                }
                match action {
                    Open => s.action(Cmd::Open(path.clone()), w, cx),
                    RevealSystem => s.reveal_tree_entry_in_system(&path, cx),
                    External => {
                        if s.tree_external(&path, cx).is_err() {
                            s.status = lang.text(
                                "Проверьте файл и завершите редактирование перед открытием во внешней программе",
                                "Check the file and finish editing before opening it externally",
                            ).into();
                        } else {
                            s.status = lang.text("Запрос передан системе", "Request sent to the system").into();
                        }
                        cx.notify();
                    }
                    NewTab | SplitDocument(_) => {
                        let result = if let SplitDocument(down) = action {
                            s.split_document(&path, down, w, cx)
                        } else {
                            s.open_document_tab(&path, w, cx)
                        };
                        if let Err(message) = result {
                            s.status = message;
                        } else {
                            s.selection = Default::default();
                        }
                        cx.notify();
                    }
                    Window => s.open_tree_window(path.clone(), w, cx),
                    CopyAs(format) => {
                        let paths = s.paths.clone();
                        let files = if group {
                            let files: Vec<_> = paths
                                .iter()
                                .filter(|p| s.selection.files.contains(*p))
                                .map(String::as_str)
                                .collect();
                            if files.len() != s.selection.files.len() {
                                return;
                            }
                            files
                        } else {
                            vec![path.as_str()]
                        };
                        s.copy_tree_entries(&files, format, cx);
                    }
                    Paths if group => s.action(Cmd::CopyTreePaths, w, cx),
                    Paths => s.copy_tree_files(&[&path], false, cx),
                    Clear => s.action(Cmd::ClearSelection, w, cx),
                    Rename => s.action(Cmd::RenameEntry(path.clone()), w, cx),
                    Move => {
                        if !s.mcp_dialog_open() && !s.jump_busy(cx)
                            && (!group || s.enabled(&Cmd::MoveTreeFiles)) {
                            s.review_folder_picker(path.clone(), selected.as_ref().clone(), w, cx);
                        }
                    }
                    Bookmark => s.action(
                        if group {
                            Cmd::MarkSelection
                        } else {
                            Cmd::MarkFile(path.clone())
                        },
                        w,
                        cx,
                    ),
                    TrashGroup => s.review_selected_trash(cx),
                    DuplicateGroup => {
                        if s.request_tree_copy(s.selection.files.clone(), cx).is_err() {
                            s.status = lang.text("Проверьте выделение", "Check selection").into();
                            cx.notify();
                        }
                    }
                    Attachment(duplicate) => {
                        if s.request_attachment(&path, duplicate, cx).is_err() {
                            s.status = lang
                                .text(
                                    "Проверьте вложение и завершите текущую операцию",
                                    "Check the attachment and finish the current operation",
                                )
                                .into();
                            cx.notify();
                        }
                    }
                    Versions => {
                        if s.tree_history(&path, w, cx).is_err() {
                            s.status = lang
                                .text(
                                    "Завершите текущее действие и откройте историю повторно",
                                    "Finish the current operation and reopen version history",
                                )
                                .into();
                            cx.notify();
                        }
                    }
                    ExportNote | PublishNote => {
                        if s.prepare_tree_edition(&path, matches!(action, PublishNote), w, cx)
                            .is_err()
                        {
                            s.status = lang
                                .text(
                                    "Завершите правку и проверьте доступность заметки",
                                    "Finish editing and check the note is available",
                                )
                                .into();
                            cx.notify();
                        }
                    }
                    Duplicate | Delete | Merge => {
                        let cmd = match action {
                            Duplicate => Cmd::Duplicate,
                            Delete => Cmd::Delete,
                            _ => Cmd::Compose(false),
                        };
                        if let Err(message) = s.tree_note_action(&path, cmd, w, cx) {
                            s.status = message.into();
                            cx.notify();
                        }
                    }
                }
            });
        })
    };
    let links = |menu: PopupMenu| {
        let preferred = s.workspace.links.markdown;
        let label = |markdown| {
            if markdown {
                lang.text("Копировать как Markdown", "Copy as Markdown")
            } else {
                lang.text("Копировать как вики-ссылку", "Copy as Wikilink")
            }
        };
        menu.item(item(label(preferred), CopyAs(TreeCopy::Link(preferred))))
            .item(item(label(!preferred), CopyAs(TreeCopy::Link(!preferred))))
    };
    let locations = |mut menu: PopupMenu| {
        menu = menu.item(item(
            lang.text("Копировать полный путь", "Copy absolute path"),
            CopyAs(TreeCopy::Absolute),
        ));
        if s.v.document_uri(path, false).is_some()
            && (!group
                || s.selection
                    .files
                    .iter()
                    .all(|p| s.v.document_uri(p, false).is_some()))
        {
            menu = menu
                .item(item(
                    lang.text("Скопировать URI CheKakObs", "Copy CheKakObs URI"),
                    CopyAs(TreeCopy::Uri(false)),
                ))
                .item(item(
                    lang.text("Скопировать URI Obsidian", "Copy Obsidian URI"),
                    CopyAs(TreeCopy::Uri(true)),
                ));
        }
        menu
    };
    if group {
        menu = locations(menu.item(item(
            lang.text("Копировать выбранные пути", "Copy selected paths"),
            Paths,
        )));
        if s.selection.files.iter().any(|p| s.v.is_other_file(p)) {
            return menu.item(item(lang.text("Снять выделение", "Clear selection"), Clear));
        }
        menu = menu.item(item(
            lang.text("Дублировать в новую папку…", "Duplicate into new folder…"),
            DuplicateGroup,
        ));
        if s.can_trash_files(&s.selection.files) {
            menu = menu.item(item(
                lang.text(
                    "Удалить выбранные файлы с резервной копией…",
                    "Archive and remove selected files…",
                ),
                TrashGroup,
            ));
        }
        if s.enabled(&Cmd::CopyTreeLinks) {
            menu = links(menu)
        }
        if s.enabled(&Cmd::MarkSelection) {
            menu = menu.item(item(
                &format!(
                    "{} · {}",
                    lang.text("Добавить в закладки", "Bookmark selection"),
                    s.selection.files.len()
                ),
                Bookmark,
            ))
        }
        if s.enabled(&Cmd::MoveTreeFiles) {
            menu = menu.item(item(
                lang.text("Переместить выбранные…", "Move selected items…"),
                Move,
            ))
        }
        return menu.item(item(lang.text("Снять выделение", "Clear selection"), Clear));
    }
    if s.v.is_other_file(path) {
        return menu
            .item(item(system_label(lang), RevealSystem))
            .item(item(
                lang.text("Копировать путь в хранилище", "Copy vault-relative path"),
                Paths,
            ))
            .item(item(
                lang.text("Копировать полный путь", "Copy absolute path"),
                CopyAs(TreeCopy::Absolute),
            ));
    }
    menu = menu.item(item(lang.text("Открыть", "Open"), Open));
    if s.can_open_document_tab(path) {
        menu = menu.item(item(
            if s.can_new_document_tab(path) {
                lang.text("Открыть в новой вкладке", "Open in new tab")
            } else {
                lang.text("Открыть во вкладке", "Open in tab")
            },
            NewTab,
        ));
    }
    if s.can_split_document(path) {
        menu = menu
            .item(item(
                lang.text("Открыть справа", "Open to the right"),
                SplitDocument(false),
            ))
            .item(item(
                lang.text("Открыть снизу", "Open below"),
                SplitDocument(true),
            ));
    }
    if s.tree_window_available(path) {
        menu = menu.item(item(window_label(lang), Window));
    }
    if s.v.visible_file(path, &s.collapsed) {
        menu = links(menu)
    }
    if s.tree_external_supported(path) {
        menu = menu.item(item(external_label(lang), External));
    }
    menu = menu.item(item(system_label(lang), RevealSystem));
    menu = locations(menu.item(item(
        lang.text("Копировать путь в хранилище", "Copy vault-relative path"),
        Paths,
    )));
    if s.workspace.bookmarks_enabled {
        menu = menu.item(item(
            if s.workspace.bookmarks.contains(path) {
                lang.text("Изменить закладку…", "Edit bookmark…")
            } else {
                lang.text("Добавить в закладки…", "Add bookmark…")
            },
            Bookmark,
        ))
    }
    if s.can_move_tree() && (note || s.v.movable_entry(path)) {
        menu = menu
            .item(item(
                lang.text("Переименовать файл…", "Rename file…"),
                Rename,
            ))
            .item(item(
                lang.text("Переместить файл в папку…", "Move file to folder…"),
                Move,
            ));
    }
    if s.tree_history_available(path) {
        menu = menu.item(item(
            lang.text("Открыть историю версий…", "Open version history…"),
            Versions,
        ));
    }
    for (title, _, duplicate) in attachment_items(lang) {
        if s.can_review_attachment(path, duplicate) {
            menu = menu.item(item(title, Attachment(duplicate)));
        }
    }
    if s.tree_note_target(path) {
        let writable = s.tree_note_write_available(path);
        if writable {
            menu = menu.item(item(lang.text("Создать дубликат", "Duplicate"), Duplicate));
        }
        menu = menu.item(item(
            lang.text("Экспорт в PDF или HTML…", "Export to PDF or HTML…"),
            ExportNote,
        ));
        if s.workspace.publish {
            menu = menu.item(item(
                lang.text("Подготовить публикацию…", "Prepare publication…"),
                PublishNote,
            ));
        }
        if s.workspace.composer {
            menu = menu.item(item(
                lang.text("Объединить с другой заметкой…", "Merge with another note…"),
                Merge,
            ))
        }
        if writable {
            menu = menu.item(item(
                lang.text("Переместить в корзину…", "Move to trash…"),
                Delete,
            ));
        }
    }
    menu
}

impl Desk {
    pub(super) fn copy_tree_files(&mut self, files: &[&str], links: bool, cx: &mut Context<Self>) {
        self.copy_tree_format(files, links.then_some(self.workspace.links.markdown), cx);
    }
    pub(super) fn copy_tree_format(
        &mut self,
        files: &[&str],
        markdown: Option<bool>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.copy_tree_entries(files, markdown.map_or(TreeCopy::Path, TreeCopy::Link), cx)
    }

    pub(crate) fn copy_tree_entries(
        &mut self,
        files: &[&str],
        format: TreeCopy,
        cx: &mut Context<Self>,
    ) -> bool {
        if files.is_empty() {
            return false;
        }
        let result = self.tree_copy_text(files, format);
        self.finish_tree_copy(result, format, files.len(), cx)
    }

    pub(crate) fn tree_copy_text(&self, files: &[&str], format: TreeCopy) -> vault::Result<String> {
        let l = self.appearance.language;
        if !matches!(format, TreeCopy::Path | TreeCopy::Absolute)
            && files.iter().any(|p| self.v.is_other_file(p))
        {
            return Err(l
                .text(
                    "Для этих файлов можно скопировать только пути",
                    "Only path copying is available for these files",
                )
                .into());
        }
        match format {
            TreeCopy::Link(markdown) => self.v.clipboard_file_links(files, markdown),
            TreeCopy::Path if files.iter().any(|p| p.contains(['\n', '\r'])) => Err(l
                .text("Имя содержит перевод строки", "Name contains a line break")
                .into()),
            TreeCopy::Path => Ok(files.join("\n")),
            TreeCopy::Absolute | TreeCopy::Uri(_) => {
                let target = match format {
                    TreeCopy::Absolute => vault::SearchCopy::Absolute,
                    TreeCopy::Uri(true) => vault::SearchCopy::ObsidianUris,
                    _ => vault::SearchCopy::Uris,
                };
                self.v
                    .clipboard_locations(files.iter().copied(), target)
                    .ok_or_else(|| {
                        if format == TreeCopy::Absolute {
                            l.text(
                                "Не удалось получить полный путь",
                                "Absolute path unavailable",
                            )
                        } else {
                            l.text(
                                "Для URI выберите заметку, Canvas, Bases, PDF или медиафайл",
                                "Select a note, Canvas, Bases, PDF or media file for URIs",
                            )
                        }
                        .to_owned()
                    })
            }
        }
    }

    pub(crate) fn finish_tree_copy(
        &mut self,
        result: vault::Result<String>,
        format: TreeCopy,
        count: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let l = self.appearance.language;
        let copied = result.is_ok();
        match result {
            Ok(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.status = format!(
                    "{} · {}",
                    match format {
                        TreeCopy::Link(_) => l.text("Скопировано ссылок", "Links copied"),
                        TreeCopy::Uri(_) => l.text("Скопировано URI", "URIs copied"),
                        _ => l.text("Скопировано путей", "Paths copied"),
                    },
                    count
                );
            }
            Err(e) => self.status = e,
        }
        cx.notify();
        copied
    }
    pub(super) fn tree_command(&mut self, cmd: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled(&cmd) {
            return;
        }
        if matches!(cmd, Cmd::SelectTreeFiles) {
            self.selection
                .all_files(&self.paths, &self.v, &self.collapsed);
            self.status = format!("Выбрано файлов · {}", self.selection.files.len());
            self.tree_focus.focus(w, cx);
            cx.notify();
            return;
        }
        let paths = self.paths.clone();
        let files: Vec<_> = paths
            .iter()
            .filter(|p| self.selection.files.contains(*p))
            .map(String::as_str)
            .collect();
        if files.len() != self.selection.files.len() || files.is_empty() {
            self.status = "Дождитесь обновления проводника".into();
            cx.notify();
            return;
        }
        if matches!(cmd, Cmd::MoveTreeFiles) {
            self.action(Cmd::RenameEntry(files[0].to_owned()), w, cx)
        } else {
            self.copy_tree_files(&files, matches!(cmd, Cmd::CopyTreeLinks), cx)
        }
    }
}
