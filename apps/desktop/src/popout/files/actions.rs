use super::*;

#[derive(Clone)]
pub(crate) struct Drag {
    pub(super) view: WeakEntity<Popout>,
    rows: std::rc::Weak<Vec<String>>,
    version: u64,
    pub(super) path: String,
    count: usize,
}
impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .bg(rgb(0x413b56))
            .text_color(rgb(0xffffff))
            .px_3()
            .py_1()
            .child(if self.count > 1 {
                format!("Объектов · {}", self.count)
            } else {
                self.path.clone()
            })
    }
}
impl Drag {
    pub(super) fn new(
        p: &Popout,
        path: &str,
        rows: &Rc<Vec<String>>,
        cx: &Context<Popout>,
    ) -> Self {
        let selected = &p.files.selection.files;
        Self {
            view: cx.weak_entity(),
            rows: Rc::downgrade(rows),
            version: p.files.selection_version,
            path: path.into(),
            count: if selected.contains(path) {
                selected.len()
            } else {
                1
            },
        }
    }
    fn matches(&self, p: &Popout, cx: &Context<Popout>) -> bool {
        self.view.entity_id() == cx.entity_id() && self.matches_snapshot(p)
    }
    pub(crate) fn note_paths(
        &self,
        desk: &Desk,
        w: &Window,
        cx: &Context<Desk>,
    ) -> Option<Vec<String>> {
        let view = Root::read(w, cx).view().clone().downcast::<Popout>().ok()?;
        let p = view.read(cx);
        if view.entity_id() != self.view.entity_id()
            || p.desk.entity_id() != cx.entity_id()
            || self.count > 256
            || !self.matches_snapshot(p)
            || !p.files.fresh(desk)
        {
            return None;
        }
        let rows = self.rows.upgrade()?;
        if self.count == 1 {
            return rows.contains(&self.path).then(|| vec![self.path.clone()]);
        }
        let paths = &p.files.selection.files;
        if !paths.contains(&self.path) || paths.len() != self.count {
            return None;
        }
        Some(
            tree_selection::ordered_paths(&rows, paths)?
                .into_iter()
                .cloned()
                .collect(),
        )
    }

    pub(super) fn matches_snapshot(&self, p: &Popout) -> bool {
        p.files.visible
            && self.version == p.files.selection_version
            && p.files
                .rows
                .as_ref()
                .is_some_and(|r| self.rows.ptr_eq(&Rc::downgrade(r)))
    }
    pub(super) fn drop_at(&self, folder: String, w: &mut Window, cx: &mut Context<Popout>) {
        if self.view.entity_id() != cx.entity_id() {
            return;
        }
        let drag = self.clone();
        let h = w.window_handle();
        cx.defer(move |cx| {
            let _ = h.update(cx, |_, w, cx| {
                let _ = drag.view.update(cx, |p, cx| {
                    if drag.matches(p, cx) {
                        p.explorer_click(
                            "rename",
                            &json!({"path":drag.path,"destination":folder}),
                            w,
                            cx,
                        );
                    }
                });
            });
        });
    }
}
impl Popout {
    pub(super) fn explorer_click(
        &mut self,
        op: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let l = self
            .desk
            .upgrade()
            .map(|d| d.read(cx).appearance.language)
            .unwrap_or_default();
        let response = if matches!(
            op,
            "requestTreeCopy"
                | "requestNoteTrash"
                | "requestTreeTrash"
                | "requestFolderTrash"
                | "openHistory"
        ) || crate::tree_menu::note_command(op).is_some()
            || crate::tree_menu::attachment_command(op).is_some()
        {
            self.prepare_entry_action(a["path"].as_str().unwrap_or_default(), op, w, cx)
                .map(|request| {
                    self.defer_delivery(request, cx);
                    Value::Null
                })
        } else {
            self.explorer_request(op, a, w, cx)
        };
        self.files.message = match response {
            Ok(_) if op == "copy" => {
                Some(l.text("Скопировано в буфер обмена", "Copied to clipboard"))
            }
            Ok(_) => None,
            Err("Already in destination") => {
                Some(l.text("Объект уже в этой папке", "Already in this folder"))
            }
            Err("Cannot move a folder into itself") => Some(l.text(
                "Нельзя переместить папку в неё саму",
                "Cannot move a folder into itself",
            )),
            Err(_) if op == "copy" => Some(l.text(
                "Проверьте выделение. Ссылки можно копировать только для заметок",
                "Check your selection. Only note links can be copied.",
            )),
            Err(_) if op == "openExternal" => Some(l.text(
                "Проверьте файл и завершите редактирование перед открытием во внешней программе",
                "Check the file and finish editing before opening it externally",
            )),
            Err(_) if op == "revealSystem" => Some(l.text(
                "Файл или папка недоступны. Обновите дерево файлов",
                "File or folder unavailable. Refresh the explorer",
            )),
            Err(_) if matches!(op, "rename" | "moveToFolder") => Some(l.text(
                "Проверьте выделение и завершите действие в главном окне",
                "Check your selection and finish the operation in the main window.",
            )),
            Err(_) => Some(l.text(
                "Действие недоступно. Проверьте выбранные файлы и включённые модули",
                "Action unavailable. Check selected files and enabled plugins.",
            )),
        };
        cx.notify();
    }

    pub(super) fn explorer_request(
        &mut self,
        op: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        self.check_file_input(w, cx)?;
        let parent = self.desk.upgrade().ok_or("Workspace closed")?;
        let d = parent.read(cx);
        let h = w.window_handle();
        let f = &self.files;
        if !f.visible || !f.fresh(d) || !d.has_window(h) {
            return Err("Refresh window explorer");
        }
        let rows = f.rows.as_ref().ok_or("Explorer pending")?;
        let selection = a["selection"] == true;
        let path = a["path"].as_str();
        let selected = &f.selection.files;
        let group = matches!(op, "rename" | "moveToFolder")
            && selected.len() > 1
            && path.is_some_and(|p| selected.contains(p));
        let paths = match (selection, path) {
            (false, Some("/")) if op == "create" => Vec::new(),
            (true, None)
                if matches!(op, "bookmark" | "copy" | "previewCopy") && !selected.is_empty() =>
            {
                rows.iter()
                    .filter(|p| selected.contains(*p))
                    .cloned()
                    .collect::<Vec<_>>()
            }
            (false, Some(p)) if rows.iter().any(|r| r == p) => {
                if group {
                    selected.iter().cloned().collect()
                } else {
                    vec![p.to_owned()]
                }
            }
            _ => return Err("Specify a visible path or selection=true for a nonempty selection"),
        };
        if (group || selection)
            && (paths.len() != selected.len()
                || paths
                    .iter()
                    .any(|p| !tree_selection::selectable(&d.v, p, &f.folds)))
        {
            return Err("Selection changed");
        }
        let source = path.unwrap_or_default().to_owned();
        if !matches!(op, "copy" | "previewCopy" | "revealSystem")
            && paths.iter().any(|p| d.v.is_other_file(p))
        {
            return Err("Only reveal and path copying are available for this file type");
        }
        let destination = a
            .get("destination")
            .map(|v| v.as_str().ok_or("Specify destination folder"))
            .transpose()?;
        let mut target = None;
        let mut create = None;
        match op {
            "openExternal" => {
                if selected.len() > 1 && selected.contains(&source) {
                    return Err("Choose a single file");
                }
                return parent.update(cx, |d, cx| d.tree_external(&source, cx));
            }
            "revealSystem" => {
                let vault = d.v.clone();
                return crate::tree_menu::reveal_system(&vault, &source, cx);
            }
            "copy" | "previewCopy" => {
                let entries: Vec<_> = paths.iter().map(String::as_str).collect();
                return parent.update(cx, |d, cx| {
                    d.mcp_tree_copy(&entries, op == "previewCopy", a, cx)
                });
            }
            "bookmark" if d.workspace.bookmarks_enabled => {}
            "window" if d.tree_window_available(&source) => {}
            "openRight" | "openDown" if d.can_split_document(&source) => {}
            "quickFolder" => {
                let query = d
                    .quick_tree_query(&source)
                    .ok_or("Quick switcher unavailable for this folder")?;
                if d.window_tab(h).is_some_and(|t| t.e.read(cx).is_composing())
                    || !self.show_scoped_quick(query, w, cx)
                {
                    return Err("Finish window input first");
                }
                return Ok(json!({"state":"dispatched"}));
            }
            "searchFolder" if d.workspace.search_enabled => {
                let mut query = d.v.folder_query(&source).ok_or("Choose a visible folder")?;
                if !query.ends_with(' ') {
                    query.push(' ');
                }
                self.search_in_tree_folder(query, d.case_sensitive, w, cx);
                return Ok(json!({"state":"dispatched"}));
            }
            "create" if source.ends_with('/') => {
                create = Some(match a["kind"].as_str() {
                    Some("note") => Cmd::New,
                    Some("folder") => Cmd::NewFolder,
                    Some("canvas") => Cmd::NewCanvas,
                    Some("base") => Cmd::NewBase,
                    _ => return Err("Specify kind"),
                });
                if !d.enabled(create.as_ref().unwrap()) {
                    return Err("Creation unavailable");
                }
            }
            "rename" | "moveToFolder"
                if d.can_move_tree()
                    && (!group || f.selection.can_move_group(d, rows, &f.folds))
                    && paths
                        .iter()
                        .all(|p| d.v.contains_note(p) || d.v.movable_entry(p)) =>
            {
                if let Some(folder) = destination {
                    let folder = if folder == "/" {
                        ""
                    } else if folder.ends_with('/') && rows.iter().any(|p| p == folder) {
                        folder
                    } else {
                        return Err("Choose a visible destination folder or /");
                    };
                    target = Some(tree_selection::drop_destination(
                        &source,
                        group,
                        paths.iter().map(String::as_str),
                        folder,
                    )?);
                }
            }
            _ => return Err("Action unavailable for this selection or workspace"),
        }
        let view = cx.weak_entity();
        let owner = self.owner;
        let index = f.source.clone();
        let snapshot = Rc::downgrade(rows);
        let version = f.selection_version;
        if op == "bookmark" {
            if !d.workspace.bookmarks_enabled || d.mcp_dialog_open() || d.jump_busy(cx) {
                return Err("Finish current operation first");
            }
            let items = paths
                .into_iter()
                .map(|p| {
                    if p.ends_with('/') {
                        vault::MarkItem::Target(vault::Bookmark::Folder(p))
                    } else {
                        vault::MarkItem::File(p)
                    }
                })
                .collect();
            parent.update(cx, |d, cx| d.place_marks(items, w, cx));
            return Ok(serde_json::json!({"state":"dispatched"}));
        }
        let browse = op == "moveToFolder";
        let window = op == "window";
        let split = matches!(op, "openRight" | "openDown").then_some(op == "openDown");
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, main, cx| {
                let valid = view
                    .read_with(cx, |p, cx| {
                        p.files.visible
                            && p.files.fresh(parent.read(cx))
                            && p.files.selection_version == version
                            && p.files
                                .rows
                                .as_ref()
                                .is_some_and(|r| snapshot.ptr_eq(&Rc::downgrade(r)))
                    })
                    .unwrap_or(false);
                if !valid {
                    return;
                }
                parent.update(cx, |d, cx| {
                    if !index.ptr_eq(&Arc::downgrade(&d.v))
                        || !d.workspace.files_enabled
                        || !d.has_window(h)
                        || d.jump_busy(cx)
                        || d.mcp_dialog_open()
                    {
                        return;
                    }
                    if window {
                        if d.tree_window_available(&source) {
                            d.open_tree_window(source, main, cx);
                        }
                        cx.notify();
                        return;
                    } else if let Some(down) = split {
                        if !d.can_split_document(&source) {
                            return;
                        }
                        if let Err(message) = d.split_document(&source, down, main, cx) {
                            d.status = message;
                        }
                    } else if let Some(cmd) = create {
                        d.create_in_folder(
                            if source == "/" { "" } else { &source },
                            &cmd,
                            main,
                            cx,
                        );
                    } else {
                        if !d.can_move_tree() {
                            return;
                        }
                        let selected = group.then(|| paths.into_iter().collect());
                        if browse {
                            d.review_folder_picker(source, selected, main, cx);
                        } else {
                            d.review_window_entry(source, selected, target, main, cx);
                        }
                    }
                    main.activate_window();
                    cx.notify();
                });
            });
        });
        Ok(json!({"state":"dispatched"}))
    }
}

impl Drag {
    pub(super) fn menu(
        &self,
        mut menu: gpui_component::menu::PopupMenu,
        w: &mut Window,
        cx: &mut Context<gpui_component::menu::PopupMenu>,
    ) -> gpui_component::menu::PopupMenu {
        let Some(view) = self.view.upgrade() else {
            return menu;
        };
        let desk = view.read(cx).desk.clone();
        let Some(parent) = desk.upgrade() else {
            return menu;
        };
        menu = transfer_menu(menu, &desk, &self.path, Some(self), w, cx);
        let d = parent.read(cx);
        let l = d.appearance.language;
        let can_split = d.can_split_document(&self.path);
        let all_documents = d.v.document_uri(&self.path, false).is_some()
            && (self.count == 1
                || view
                    .read(cx)
                    .files
                    .selection
                    .files
                    .iter()
                    .all(|p| d.v.document_uri(p, false).is_some()));
        let quick = self.path.ends_with('/') && d.quick_tree_query(&self.path).is_some();
        let markdown = d.workspace.links.markdown;
        let note_actions = self.count == 1 && d.tree_note_target(&self.path);
        let composer = d.workspace.composer;
        let publish = d.workspace.publish;
        let trash_label = l.text("Переместить в корзину…", "Move to trash…");
        let editor = d.tree_editor(&self.path);
        let paths_only = d.v.is_other_file(&self.path)
            || (self.count > 1
                && view
                    .read(cx)
                    .files
                    .selection
                    .files
                    .iter()
                    .any(|p| d.v.is_other_file(p)));
        let item = |title: &'static str, op: &'static str, args: Value| {
            let drag = self.clone();
            PopupMenuItem::new(title).on_click(move |_, w, cx| {
                let _ = drag.view.update(cx, |p, cx| {
                    if !drag.matches(p, cx) {
                        return;
                    }
                    if (crate::tree_menu::note_command(op).is_some() || op == "openExternal")
                        && p.desk.read_with(cx, |d, _| d.tree_editor(&drag.path)).ok()
                            != Some(editor)
                    {
                        p.files.message = Some(l.text(
                            "Вкладка изменилась. Откройте меню заново",
                            "Tab changed. Reopen the menu",
                        ));
                        cx.notify();
                        return;
                    }
                    if matches!(
                        op,
                        "open" | "openDuplicate" | "collapseBranch" | "expandBranch"
                    ) {
                        let kind = if op == "openDuplicate" { "open" } else { op };
                        if p.file_action(kind, Some(&drag.path), op == "openDuplicate", w, cx)
                            .is_err()
                        {
                            p.files.message = Some(l.text(
                                "Список изменился. Откройте меню заново",
                                "List changed. Reopen the menu",
                            ));
                            cx.notify();
                        }
                    } else if tree_selection::FolderAction::parse(op).is_some() {
                        if p.file_action(op, Some(&drag.path), false, w, cx).is_err() {
                            p.files.message = Some(l.text(
                                "В этой папке нет подходящих файлов",
                                "No matching files in this folder",
                            ));
                            cx.notify();
                        }
                    } else if matches!(op, "toggle" | "selectAll" | "clear") {
                        let _ = p.file_action(
                            op,
                            (op == "toggle").then_some(drag.path.as_str()),
                            false,
                            w,
                            cx,
                        );
                    } else {
                        p.explorer_click(op, &args, w, cx);
                    }
                });
            })
        };
        let single = json!({"path":self.path});
        let mut batch = if self.count > 1 {
            json!({"selection":true})
        } else {
            single.clone()
        };
        if paths_only {
            if self.count == 1 {
                menu = menu.item(item(
                    crate::tree_menu::system_label(l),
                    "revealSystem",
                    single.clone(),
                ));
            }
            batch["format"] = json!("path");
            menu = menu.item(item(
                l.text("Копировать путь", "Copy path"),
                "copy",
                batch.clone(),
            ));
            batch["format"] = json!("absolute");
            menu = menu.item(item(
                l.text("Копировать полный путь", "Copy absolute path"),
                "copy",
                batch,
            ));
            if self.count > 1 {
                menu = menu.item(item(
                    l.text("Снять выделение", "Clear selection"),
                    "clear",
                    Value::Null,
                ));
            }
            return menu;
        }
        if self.path.ends_with('/') || self.count > 1 {
            let title = if self.path.ends_with('/') {
                l.text("Дублировать папку…", "Duplicate folder…")
            } else {
                l.text("Дублировать в новую папку…", "Duplicate into new folder…")
            };
            menu = menu.item(item(title, "requestTreeCopy", single.clone()));
            if self.count > 1 && d.can_trash_files(&view.read(cx).files.selection.files) {
                menu = menu.item(item(
                    l.text(
                        "Удалить выбранные файлы с резервной копией…",
                        "Archive and remove selected files…",
                    ),
                    "requestTreeTrash",
                    single.clone(),
                ));
            }
        }
        if self.path.ends_with('/') {
            if d.can_request_folder_trash(&self.path, &view.read(cx).files.selection.files) {
                menu = menu.item(item(
                    crate::tree_menu::folder_trash_label(l),
                    "requestFolderTrash",
                    single.clone(),
                ));
            }
            for action in tree_selection::FolderAction::ALL {
                menu = menu.item(item(action.title(l), action.op, single.clone()));
            }
            if quick {
                menu = menu.item(item(
                    l.text("Быстрый переход в папке…", "Quick switch in folder…"),
                    "quickFolder",
                    single.clone(),
                ));
            }
            if d.workspace.search_enabled && d.v.folder_query(&self.path).is_some() {
                menu = menu.item(item(
                    l.text("Искать в папке…", "Search in folder…"),
                    "searchFolder",
                    single.clone(),
                ));
            }
            for (title, kind, cmd) in crate::tree_menu::creation_items(l) {
                if d.enabled(&cmd) {
                    menu = menu.item(item(title, "create", json!({"kind":kind,"path":self.path})));
                }
            }
            for (title, op) in [
                (
                    l.text("Свернуть ветку", "Collapse branch"),
                    "collapseBranch",
                ),
                (l.text("Развернуть ветку", "Expand branch"), "expandBranch"),
            ] {
                menu = menu.item(item(title, op, single.clone()));
            }
        } else if self.count == 1 {
            if d.v.contains_note(&self.path) {
                menu = menu.item(item(l.text("Открыть", "Open"), "open", single.clone()));
            }
            if d.can_open_document_tab(&self.path) {
                menu = menu.item(item(
                    if d.v.contains_note(&self.path) {
                        l.text("Открыть в новой вкладке", "Open in new tab")
                    } else {
                        l.text(
                            "Открыть во вкладке главного окна",
                            "Open in main window tab",
                        )
                    },
                    "openDuplicate",
                    single.clone(),
                ));
            }
            if can_split {
                menu = menu
                    .item(item(
                        l.text(
                            "Открыть справа в главном окне",
                            "Open to the right in main window",
                        ),
                        "openRight",
                        single.clone(),
                    ))
                    .item(item(
                        l.text("Открыть снизу в главном окне", "Open below in main window"),
                        "openDown",
                        single.clone(),
                    ));
            }
            if d.tree_window_available(&self.path) {
                menu = menu.item(item(
                    crate::tree_menu::window_label(l),
                    "window",
                    single.clone(),
                ));
            }
        }
        menu = menu
            .item(item(
                l.text("Изменить выделение", "Toggle selection"),
                "toggle",
                Value::Null,
            ))
            .item(item(
                l.text("Выбрать все файлы", "Select all files"),
                "selectAll",
                Value::Null,
            ))
            .item(item(
                l.text("Снять выделение", "Clear selection"),
                "clear",
                Value::Null,
            ));
        let can_move = |p: &str| d.v.contains_note(p) || d.v.movable_entry(p);
        if d.can_move_tree()
            && can_move(&self.path)
            && (self.count == 1
                || view
                    .read(cx)
                    .files
                    .selection
                    .files
                    .iter()
                    .all(|p| can_move(p)))
        {
            let folder = self.path.ends_with('/');
            if self.count == 1 {
                menu = menu.item(item(
                    if folder {
                        l.text("Переименовать папку…", "Rename folder…")
                    } else {
                        l.text("Переименовать файл…", "Rename file…")
                    },
                    "rename",
                    single.clone(),
                ));
            }
            menu = menu.item(item(
                if self.count > 1 {
                    l.text("Переместить выбранные…", "Move selected items…")
                } else if folder {
                    l.text("Переместить папку в…", "Move folder to…")
                } else {
                    l.text("Переместить файл в папку…", "Move file to folder…")
                },
                "moveToFolder",
                single.clone(),
            ));
        }
        if d.workspace.bookmarks_enabled {
            menu = menu.item(item(
                if self.count > 1 {
                    l.text("Добавить выбранные в закладки…", "Bookmark selection…")
                } else {
                    l.text("Добавить в закладки…", "Bookmark…")
                },
                "bookmark",
                batch.clone(),
            ));
        }
        if self.count == 1 {
            if d.tree_external_supported(&self.path) {
                menu = menu.item(item(
                    crate::tree_menu::external_label(l),
                    "openExternal",
                    single.clone(),
                ));
            }
            menu = menu.item(item(
                crate::tree_menu::system_label(l),
                "revealSystem",
                single.clone(),
            ));
        }
        batch["format"] = json!("path");
        menu = menu.item(item(
            if self.count > 1 {
                l.text("Скопировать пути", "Copy paths")
            } else {
                l.text("Скопировать путь", "Copy path")
            },
            "copy",
            batch.clone(),
        ));
        batch["format"] = json!("absolute");
        menu = menu.item(item(
            l.text("Копировать полный путь", "Copy absolute path"),
            "copy",
            batch.clone(),
        ));
        if all_documents {
            for (format, title) in [
                (
                    "uri",
                    l.text("Скопировать URI CheKakObs", "Copy CheKakObs URI"),
                ),
                (
                    "obsidianUri",
                    l.text("Скопировать URI Obsidian", "Copy Obsidian URI"),
                ),
            ] {
                batch["format"] = json!(format);
                menu = menu.item(item(title, "copy", batch.clone()));
            }
        }
        if !self.path.ends_with('/') {
            batch["format"] = json!("link");
            menu = menu.item(item(
                if self.count > 1 {
                    l.text("Скопировать ссылки", "Copy links")
                } else {
                    l.text("Скопировать ссылку", "Copy link")
                },
                "copy",
                batch.clone(),
            ));
            for as_markdown in [markdown, !markdown] {
                batch["format"] = json!(if as_markdown { "markdown" } else { "wiki" });
                let title = if as_markdown {
                    l.text("Копировать как Markdown", "Copy as Markdown")
                } else {
                    l.text("Копировать как вики-ссылку", "Copy as Wikilink")
                };
                menu = menu.item(item(title, "copy", batch.clone()));
            }
        }
        if self.count == 1 {
            if d.tree_history_available(&self.path) {
                menu = menu.item(item(
                    l.text("Открыть историю версий…", "Open version history…"),
                    "openHistory",
                    single.clone(),
                ));
            }
            for (title, op, duplicate) in crate::tree_menu::attachment_items(l) {
                if d.can_review_attachment(&self.path, duplicate) {
                    menu = menu.item(item(title, op, single.clone()));
                }
            }
        }
        if note_actions {
            let writable = d.tree_note_write_available(&self.path);
            if writable {
                menu = menu.item(item(
                    l.text("Создать дубликат", "Duplicate"),
                    "duplicateNote",
                    single.clone(),
                ));
            }
            menu = menu.item(item(
                l.text("Экспорт в PDF или HTML…", "Export to PDF or HTML…"),
                "exportNote",
                single.clone(),
            ));
            if publish {
                menu = menu.item(item(
                    l.text("Подготовить публикацию…", "Prepare publication…"),
                    "publishNote",
                    single.clone(),
                ));
            }
            if composer {
                menu = menu.item(item(
                    l.text("Объединить с другой заметкой…", "Merge with another note…"),
                    "mergeNote",
                    single.clone(),
                ));
            }
            if writable {
                menu = menu.item(item(trash_label, "requestTrash", single.clone()));
            }
        }
        menu
    }
}
