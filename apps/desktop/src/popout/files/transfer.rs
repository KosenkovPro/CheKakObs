use super::*;
use actions::Drag;
use gpui_component::menu::PopupMenu;
use tree_selection::{NoteOrder, TreeAim};

impl Desk {
    pub(crate) fn transfer_explorer(
        &mut self,
        drag: &Drag,
        from: AnyWindowHandle,
        target: AnyWindowHandle,
        screen: Point<Pixels>,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.has_window(from) || from == target {
            return;
        }
        let Ok(Some((paths, rows))) = drag.view.read_with(cx, |p, _| {
            if !drag.matches_snapshot(p) || !p.files.fresh(self) {
                return None;
            }
            let selected = &p.files.selection.files;
            let paths = if selected.contains(&drag.path) {
                selected.clone()
            } else {
                BTreeSet::from([drag.path.clone()])
            };
            Some((paths, p.files.rows.clone()?))
        }) else {
            return;
        };
        if self.receive_tree_drop(
            &rows,
            &paths,
            &drag.path,
            target,
            TreeAim::Pointer(screen),
            main,
            cx,
        ) {
            drag.clear_selection(cx);
        }
        cx.notify();
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn receive_tree_drop(
        &mut self,
        rows: &[String],
        paths: &BTreeSet<String>,
        path: &str,
        target: AnyWindowHandle,
        aim: TreeAim,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.workspace.files_enabled
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || !paths.contains(path)
            || paths.iter().any(|p| p.ends_with('/'))
        {
            return false;
        }
        let to_main = main.window_handle() == target;
        if matches!(aim, TreeAim::Editor)
            || (matches!(aim, TreeAim::Pointer(_))
                && (self.has_window(target) || (to_main && self.board.is_none())))
        {
            return self.send_explorer_notes(
                paths,
                path,
                target,
                NoteOrder::Transfer(rows),
                main,
                cx,
            );
        }
        if !self.workspace.canvas {
            return false;
        }
        let Some(files) = tree_selection::canvas_paths(rows, paths, path) else {
            return false;
        };
        self.receive_canvas_files(files, target, aim, main, cx)
    }

    pub(crate) fn receive_canvas_files(
        &mut self,
        files: Vec<String>,
        target: AnyWindowHandle,
        aim: TreeAim,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.workspace.canvas || self.jump_busy(cx) || self.mcp_dialog_open() {
            return false;
        }
        if target == main.window_handle() {
            return self.preview_explorer_cards(files, aim, main, cx);
        }
        let Some((canvas, link)) = self
            .files_out
            .iter()
            .find(|(_, link)| link.window == target)
        else {
            return false;
        };
        if !self.v.is_board(canvas) {
            return false;
        }
        target
            .update(cx, |_, other, cx| {
                link.view.update(cx, |child, cx| {
                    if child.board.as_ref().is_none_or(|v| v.path != *canvas) {
                        return false;
                    }
                    child.preview_explorer_cards(files, aim, other, cx)
                })
            })
            .unwrap_or(false)
    }

    // Local opening must never pull a writer out of a different window.
    pub(crate) fn can_open_tree_selection(
        &self,
        paths: &BTreeSet<String>,
        target: AnyWindowHandle,
        main: AnyWindowHandle,
    ) -> bool {
        !paths.is_empty()
            && paths.iter().all(|p| self.v.contains_note(p))
            && self
                .tabs
                .iter()
                .chain(self.linked_sources.values())
                .all(|t| {
                    !paths.contains(&t.n.path)
                        || (!t.opening
                            && t.conflict.is_none()
                            && t.popout.unwrap_or(main) == target)
                })
    }

    pub(crate) fn send_explorer_notes(
        &mut self,
        paths: &BTreeSet<String>,
        path: &str,
        target: AnyWindowHandle,
        order: NoteOrder<'_>,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.workspace.files_enabled
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || paths.iter().any(|p| self.check_open_file(p).is_err())
            || self.window_slides.contains_key(&target.window_id())
            || !self.guard_file_edit(cx)
        {
            return false;
        }
        if target != main.window_handle() {
            if !self.has_window(target)
                || !target
                    .update(cx, |_, other, cx| {
                        if other.has_active_dialog(cx)
                            || self
                                .window_tab(target)
                                .is_some_and(|t| t.e.read(cx).is_composing())
                            || self
                                .window_mentions
                                .get(&target.window_id())
                                .is_some_and(|r| {
                                    r.visible && (r.report_composing(cx) || r.index.composing(cx))
                                })
                        {
                            return false;
                        }
                        let Ok(view) = Root::read(other, cx).view().clone().downcast::<Popout>()
                        else {
                            return false;
                        };
                        let p = view.read(cx);
                        p.palette.is_none()
                            && p.field_sheet.is_none()
                            && p.link_choice.is_none()
                            && p.picture.is_none()
                            && p.blank.quick.is_none()
                            && !p.search.input.read(cx).is_composing()
                            && !p.blank.input.read(cx).is_composing()
                    })
                    .unwrap_or(false)
            {
                return false;
            }
        } else if main.has_active_dialog(cx) {
            return false;
        }
        self.deliver_tree_notes(paths, path, target, order, main, cx)
    }
}

impl Drag {
    fn clear_selection(&self, cx: &mut Context<Desk>) {
        let _ = self.view.update(cx, |p, cx| {
            if self.matches_snapshot(p) {
                p.files.selection = Default::default();
                p.files.selection_version += 1;
                cx.notify();
            }
        });
    }
}

impl Desk {
    pub(crate) fn explorer_delivery(
        &self,
        a: &Value,
        views: &mut tab_search::Views,
        main: AnyWindowHandle,
        from: AnyWindowHandle,
        rows: &[String],
        selected: &BTreeSet<String>,
    ) -> Result<(AnyWindowHandle, String, BTreeSet<String>), &'static str> {
        if !a.as_object().is_some_and(|obj| {
            obj.keys().all(|k| {
                matches!(
                    k.as_str(),
                    "token" | "operation" | "view" | "path" | "targetView" | "selection"
                )
            })
        }) {
            return Err("Unexpected send parameter");
        }
        let local = a["operation"] == "openSelection";
        let target = if local {
            if a.get("targetView").is_some() || a.get("selection").is_some() {
                return Err("openSelection takes only the selected path, token and optional view");
            }
            from
        } else if a["targetView"] == "main" {
            main
        } else {
            views
                .resolve(self, &json!({"view":a["targetView"]}))?
                .editor_window()
                .ok_or("Choose another editor window or main")?
        };
        if !local && target == from {
            return Err("Choose another window");
        }
        let path = a["path"]
            .as_str()
            .ok_or("Specify a visible Markdown note")?;
        if !rows.iter().any(|r| r == path) {
            return Err("Note hidden or absent");
        }
        let paths = if local || a["selection"] == true {
            if !selected.contains(path)
                || rows.iter().filter(|r| selected.contains(*r)).count() != selected.len()
            {
                return Err("Choose a visible selected note");
            }
            selected.clone()
        } else {
            BTreeSet::from([path.to_owned()])
        };
        if paths.iter().any(|p| !self.v.contains_note(p)) {
            return Err("Only Markdown notes can be sent to editors");
        }
        if local && !self.can_open_tree_selection(&paths, target, main) {
            return Err("A selected note is in another window, loading or in conflict");
        }
        Ok((target, path.to_owned(), paths))
    }
}
// Leave the source window update before entering the main window. The
// destination may itself be the source, which GPUI cannot update recursively.
pub(crate) struct TreeDelivery {
    from: AnyWindowHandle,
    drag: Drag,
    action: DeliveryAction,
}

enum DeliveryAction {
    History,
    TreeCopy(BTreeSet<String>),
    TrashFiles(BTreeSet<String>),
    Attachment(bool),
    Open {
        target: AnyWindowHandle,
        paths: BTreeSet<String>,
        rows: Rc<Vec<String>>,
    },
    Note {
        cmd: Cmd,
        editor: Option<(EntityId, Option<AnyWindowHandle>)>,
    },
}

impl TreeDelivery {
    pub(crate) fn finish(
        self,
        d: &mut Desk,
        main: &mut Window,
        cx: &mut Context<Desk>,
        wait: Option<&mut Option<crate::tree_menu::CopyReply>>,
    ) -> chekakobs_mcp::Reply {
        if !d.has_window(self.from)
            || !self
                .drag
                .view
                .read_with(cx, |p, _| self.drag.matches_snapshot(p) && p.files.fresh(d))
                .unwrap_or(false)
        {
            return Err("Explorer changed. Refresh desktop_tree");
        }
        let result = match self.action {
            // The archive owns focus. Keep the source explorer selection intact.
            DeliveryAction::History => return d.tree_history(&self.drag.path, main, cx),
            DeliveryAction::Open {
                target,
                paths,
                rows,
            } => d.apply_tree_delivery(
                &paths,
                &self.drag.path,
                target,
                if target == self.from {
                    NoteOrder::Local(&rows)
                } else {
                    NoteOrder::Transfer(&rows)
                },
                main,
                cx,
            )?,
            DeliveryAction::TrashFiles(paths) => {
                let result = d.request_batch_trash(paths, cx)?;
                main.activate_window();
                result
            }
            DeliveryAction::TreeCopy(paths) => {
                let result = d.request_tree_copy(paths, cx)?;
                main.activate_window();
                result
            }
            DeliveryAction::Attachment(duplicate) => {
                let result = d.request_attachment(&self.drag.path, duplicate, cx)?;
                main.activate_window();
                result
            }
            DeliveryAction::Note { cmd, editor } => {
                if d.tree_editor(&self.drag.path) != editor {
                    return Err("Source tab changed. Refresh desktop_tree");
                }
                if !d.workspace.files_enabled || d.jump_busy(cx) || d.mcp_dialog_open() {
                    return Err("Finish current operation in the main window");
                }
                let result = d.tree_note_action_with_reply(&self.drag.path, cmd, main, cx, wait)?;
                main.activate_window();
                cx.notify();
                result
            }
        };
        self.drag.clear_selection(cx);
        Ok(result)
    }
}

impl Desk {
    pub(crate) fn apply_tree_delivery(
        &mut self,
        paths: &BTreeSet<String>,
        path: &str,
        target: AnyWindowHandle,
        order: NoteOrder<'_>,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if !self.send_explorer_notes(paths, path, target, order, main, cx) {
            return Err("Cannot transfer notes. Check destination, conflicts and pending edits");
        }
        let in_main = target == main.window_handle();
        let count = self
            .tabs
            .iter()
            .filter(|t| {
                t.popout.unwrap_or(main.window_handle()) == target && paths.contains(&t.n.path)
            })
            .count();
        if count != paths.len() {
            return Err("Not all requested tabs reached the destination. Refresh desktop_views");
        }
        let selected = if in_main {
            self.visible_note()
                .filter(|_| self.selected_link(false).is_none())
        } else {
            self.selected_window_note(target)
                .and_then(|(t, link)| link.is_none().then_some(t))
        }
        .is_some_and(|t| t.n.path == path);
        Ok(json!({"state":"delivered","dispatched":true,"count":count,"selected":selected}))
    }
}

impl Popout {
    pub(super) fn prepare_tree_delivery(
        &mut self,
        a: &Value,
        views: &mut tab_search::Views,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<TreeDelivery, &'static str> {
        self.check_file_input(w, cx)?;
        let parent = self.desk.upgrade().ok_or("Workspace closed")?;
        let d = parent.read(cx);
        let rows = self
            .files
            .rows
            .as_ref()
            .filter(|_| self.files.visible && self.files.fresh(d))
            .ok_or("Refresh the explorer")?;
        let owner = self.owner;
        let from = w.window_handle();
        let (target, path, paths) =
            d.explorer_delivery(a, views, owner, from, rows, &self.files.selection.files)?;
        let drag = Drag::new(self, &path, rows, cx);
        Ok(TreeDelivery {
            from,
            drag,
            action: DeliveryAction::Open {
                target,
                paths,
                rows: rows.clone(),
            },
        })
    }

    pub(super) fn prepare_entry_action(
        &self,
        path: &str,
        op: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<TreeDelivery, &'static str> {
        self.check_file_input(w, cx)?;
        let parent = self.desk.upgrade().ok_or("Workspace closed")?;
        let d = parent.read(cx);
        let f = &self.files;
        let rows = f
            .rows
            .as_ref()
            .filter(|_| f.visible && f.fresh(d))
            .ok_or("Refresh the explorer")?;
        if (!matches!(
            op,
            "requestTreeCopy" | "requestNoteTrash" | "requestTreeTrash"
        ) && f.selection.files.len() > 1
            && f.selection.files.contains(path))
            || !rows.iter().any(|r| r == path)
        {
            return Err("Choose one visible file");
        }
        let action = if op == "openHistory" {
            if !d.tree_history_available(path) {
                return Err("File history unavailable");
            }
            DeliveryAction::History
        } else if op == "requestFolderTrash" {
            if !d.can_request_folder_trash(path, &f.selection.files) {
                return Err("Choose a closed folder");
            }
            DeliveryAction::TrashFiles([path.to_owned()].into())
        } else if matches!(op, "requestNoteTrash" | "requestTreeTrash") {
            if !f.selection.files.contains(path)
                || (op == "requestNoteTrash" && !d.can_trash_notes(&f.selection.files))
                || !d.can_trash_files(&f.selection.files)
                || rows
                    .iter()
                    .filter(|p| f.selection.files.contains(*p))
                    .count()
                    != f.selection.files.len()
            {
                return Err("Select visible closed files");
            }
            DeliveryAction::TrashFiles(f.selection.files.clone())
        } else if op == "requestTreeCopy" {
            if path.ends_with('/') {
                DeliveryAction::TreeCopy([path.to_owned()].into())
            } else if f.selection.files.len() > 1
                && f.selection.files.contains(path)
                && f.selection.files.iter().all(|p| rows.contains(p))
            {
                DeliveryAction::TreeCopy(f.selection.files.clone())
            } else {
                return Err("Select visible files or a folder");
            }
        } else if let Some(duplicate) = crate::tree_menu::attachment_command(op) {
            if !d.can_review_attachment(path, duplicate) {
                return Err("Attachment unavailable");
            }
            DeliveryAction::Attachment(duplicate)
        } else {
            let cmd = crate::tree_menu::note_command(op).ok_or("Unknown file action")?;
            if !d.tree_note_target(path)
                || (matches!(cmd, Cmd::Compose(false)) && !d.workspace.composer)
                || (matches!(cmd, Cmd::Publish) && !d.workspace.publish)
            {
                return Err("Choose an available action on one visible note");
            }
            DeliveryAction::Note {
                cmd,
                editor: d.tree_editor(path),
            }
        };
        Ok(TreeDelivery {
            from: w.window_handle(),
            drag: Drag::new(self, path, rows, cx),
            action,
        })
    }

    pub(super) fn send_window_tree(
        &mut self,
        a: &Value,
        views: &mut tab_search::Views,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let request = self.prepare_tree_delivery(a, views, w, cx)?;
        self.defer_delivery(request, cx);
        Ok(())
    }

    pub(super) fn defer_delivery(&self, request: TreeDelivery, cx: &mut Context<Self>) {
        let note_action = matches!(
            request.action,
            DeliveryAction::Note { .. }
                | DeliveryAction::History
                | DeliveryAction::Attachment(_)
                | DeliveryAction::TreeCopy(_)
                | DeliveryAction::TrashFiles(_)
        );
        let owner = self.owner;
        let parent = self.desk.clone();
        let view = cx.weak_entity();
        cx.defer(move |cx| {
            let result = owner
                .update(cx, |_, main, cx| {
                    parent
                        .update(cx, |d, cx| request.finish(d, main, cx, None))
                        .unwrap_or(Err("Workspace closed"))
                })
                .unwrap_or(Err("Main window closed"));
            if result.is_err() {
                let _ =
                    view.update(cx, |p, cx| {
                        p.files.message =
                            p.desk
                                .read_with(cx, |d, _| {
                                    d.appearance.language.text(
                        if note_action { "Не удалось выполнить действие. Проверьте главное окно" }
                        else { "Не удалось открыть группу. Проверьте вкладки и конфликты" },
                        if note_action { "Action failed. Check the main window" }
                        else { "Could not open the group. Check tabs and conflicts" },
                    )
                                })
                                .ok();
                        cx.notify();
                    });
            }
        });
    }
}

// Window menus also work on compositors that do not expose global pointer
// coordinates. Bind the choice to the actual window and canvas revision.
pub(crate) fn transfer_menu(
    menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    path: &str,
    drag: Option<&Drag>,
    w: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(parent) = desk.upgrade() else {
        return menu;
    };
    let d = parent.read(cx);
    let from = w.window_handle();
    let (main, selected, rows) = if let Some(drag) = drag {
        let Some(view) = drag.view.upgrade() else {
            return menu;
        };
        let p = view.read(cx);
        if !drag.matches_snapshot(p) || !p.files.fresh(d) {
            return menu;
        }
        (p.owner, &p.files.selection.files, None)
    } else {
        (from, &d.selection.files, Some(Rc::downgrade(&d.paths)))
    };
    let paths = if selected.contains(path) {
        selected.clone()
    } else {
        BTreeSet::from([path.to_owned()])
    };
    if paths.iter().any(|p| p.ends_with('/')) {
        return menu;
    }
    let mut choices = Vec::new();
    if paths.iter().all(|p| d.v.contains_note(p)) {
        if main != from {
            choices.push((
                d.appearance
                    .language
                    .text("Главное окно", "Main window")
                    .to_owned(),
                main,
                TreeAim::Editor,
            ));
        }
        for (i, &target) in d.popouts.iter().enumerate() {
            if target == from || d.window_slides.contains_key(&target.window_id()) {
                continue;
            }
            let title = current(d, target).unwrap_or_else(|| {
                d.appearance
                    .language
                    .text("Новая вкладка", "New tab")
                    .into()
            });
            choices.push((
                format!(
                    "{} {} · {}",
                    d.appearance.language.text("Окно", "Window"),
                    i + 1,
                    title
                ),
                target,
                TreeAim::Editor,
            ));
        }
    }
    if d.workspace.canvas {
        let mut add = |target, window: &Desk| {
            if let Some(v) = window.board.as_ref()
                && !paths.contains(&v.path)
                && v.accepts_file_cards()
            {
                choices.push((
                    format!(
                        "{} · {}",
                        d.appearance.language.text("Холст", "Canvas"),
                        v.path
                    ),
                    target,
                    TreeAim::Canvas {
                        path: v.path.clone(),
                        revision: v.data.file_revision().to_owned(),
                    },
                ));
            }
        };
        add(main, d);
        for link in d.files_out.values() {
            add(link.window, link.view.read(cx));
        }
    }
    if paths.len() <= 256 && paths.iter().all(|p| d.v.document_kind_at(p).is_some()) {
        let lang = d.appearance.language;
        for (index, target) in std::iter::once(main)
            .chain(d.popouts.iter().copied())
            .enumerate()
        {
            let Some(cursor) = drop_text::links::CursorTarget::capture(d, main, target, cx) else {
                continue;
            };
            let window = if index == 0 {
                lang.text("Главное окно", "Main window").to_owned()
            } else {
                format!("{} {index}", lang.text("Окно", "Window"))
            };
            for (embed, action) in [
                (false, lang.text("Вставить ссылки", "Insert links")),
                (true, lang.text("Встроить", "Embed")),
            ] {
                choices.push((
                    format!("{action} · {window} · {}", cursor.path()),
                    target,
                    TreeAim::Insert {
                        cursor: cursor.clone(),
                        embed,
                    },
                ));
            }
        }
    }
    let local = paths.len() > 1 && d.can_open_tree_selection(&paths, from, main);
    if choices.is_empty() && !local {
        return menu;
    }
    let title = if paths.len() > 1 {
        format!(
            "{} · {}",
            d.appearance
                .language
                .text("Отправить выбранные", "Send selection"),
            paths.len()
        )
    } else {
        d.appearance
            .language
            .text("Отправить в окно", "Send to window")
            .to_owned()
    };
    let request = Rc::new(MenuTransfer {
        main,
        from,
        desk: desk.clone(),
        source: Arc::downgrade(&d.v),
        drag: drag.cloned(),
        rows,
        paths,
        path: path.into(),
    });
    let menu = if local {
        let request = request.clone();
        let label = d
            .appearance
            .language
            .text("Открыть выбранные во вкладках", "Open selection in tabs");
        menu.item(
            PopupMenuItem::new(format!("{label} · {}", request.paths.len())).on_click(
                move |_, _, cx| {
                    let request = request.clone();
                    cx.defer(move |cx| request.dispatch(from, TreeAim::Editor, cx));
                },
            ),
        )
    } else {
        menu
    };
    if choices.is_empty() {
        return menu;
    }
    menu.submenu(title, w, cx, move |mut sub, _, _| {
        sub = sub.max_h(px(420.)).scrollable(true);
        for (label, target, aim) in choices.iter().cloned() {
            let request = request.clone();
            sub = sub.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                let request = request.clone();
                let aim = aim.clone();
                cx.defer(move |cx| request.dispatch(target, aim, cx));
            }));
        }
        sub
    })
}

struct MenuTransfer {
    main: AnyWindowHandle,
    from: AnyWindowHandle,
    desk: WeakEntity<Desk>,
    source: std::sync::Weak<Vault>,
    drag: Option<Drag>,
    rows: Option<std::rc::Weak<Vec<String>>>,
    paths: BTreeSet<String>,
    path: String,
}
impl MenuTransfer {
    fn valid(&self, d: &Desk, w: &Window, cx: &App) -> bool {
        if !self.source.ptr_eq(&Arc::downgrade(&d.v)) {
            return false;
        }
        if let Some(drag) = &self.drag {
            return d.has_window(self.from)
                && drag.view.upgrade().is_some_and(|view| {
                    let p = view.read(cx);
                    drag.matches_snapshot(p) && p.files.fresh(d)
                });
        }
        self.rows
            .as_ref()
            .is_some_and(|r| r.ptr_eq(&Rc::downgrade(&d.paths)))
            && d.tree_rows_current()
            && d.left
            && !d.bookmarks
            && !d.main_search_visible(w, cx)
            && d.term.is_empty()
            && if d.selection.files.contains(&self.path) {
                d.selection.files == self.paths
            } else {
                self.paths.len() == 1
            }
    }
    fn dispatch(&self, target: AnyWindowHandle, aim: TreeAim, cx: &mut App) {
        if let TreeAim::Insert { cursor, embed } = aim {
            // Release the main window borrow before opening the destination,
            // which can also be the main window.
            let paths = self.main.update(cx, |_, w, cx| {
                let owner = self.desk.upgrade()?;
                let d = owner.read(cx);
                if !self.valid(d, w, cx) {
                    return None;
                }
                let rows = match &self.drag {
                    Some(drag) => drag.view.upgrade()?.read(cx).files.rows.clone()?,
                    None => d.paths.clone(),
                };
                Some(
                    tree_selection::ordered_paths(&rows, &self.paths)?
                        .into_iter()
                        .cloned()
                        .collect::<Vec<_>>(),
                )
            });
            if let Ok(Some(paths)) = paths {
                let _ = target.update(cx, |_, w, cx| {
                    let _ = self.desk.update(cx, |d, cx| {
                        cursor.insert(d, self.main, &paths, embed, w, cx)
                    });
                });
            }
            return;
        }
        let _ = self.main.update(cx, |_, w, cx| {
            let _ = self.desk.update(cx, |d, cx| {
                if !self.valid(d, w, cx) {
                    return;
                }
                let local = target == self.from && matches!(aim, TreeAim::Editor);
                let rows = if let Some(drag) = &self.drag {
                    drag.view
                        .upgrade()
                        .and_then(|v| v.read(cx).files.rows.clone())
                } else {
                    Some(d.paths.clone())
                };
                let Some(rows) = rows else { return };
                let opened = if local {
                    d.send_explorer_notes(
                        &self.paths,
                        &self.path,
                        target,
                        NoteOrder::Local(&rows),
                        w,
                        cx,
                    )
                } else {
                    d.receive_tree_drop(&rows, &self.paths, &self.path, target, aim, w, cx)
                };
                if opened {
                    if let Some(drag) = &self.drag {
                        drag.clear_selection(cx)
                    } else {
                        d.selection = Default::default();
                    }
                } else {
                    d.status = d
                        .appearance
                        .language
                        .text(
                            "Не удалось открыть файлы. Проверьте выделение и окно назначения",
                            "Could not open files. Check the selection and destination window",
                        )
                        .into();
                }
                cx.notify();
            });
        });
    }
}
