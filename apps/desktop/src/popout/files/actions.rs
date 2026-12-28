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
        let response = self.explorer_request(op, a, w, cx);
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
            Err(_) if op == "rename" => Some(l.text(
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
        let group =
            op == "rename" && selected.len() > 1 && path.is_some_and(|p| selected.contains(p));
        let paths = match (selection, path) {
            (false, Some("/")) if op == "create" => Vec::new(),
            (true, None) if matches!(op, "bookmark" | "copy") && !selected.is_empty() => rows
                .iter()
                .filter(|p| selected.contains(*p))
                .cloned()
                .collect::<Vec<_>>(),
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
        let destination = a
            .get("destination")
            .map(|v| v.as_str().ok_or("Specify destination folder"))
            .transpose()?;
        let mut target = None;
        let mut create = None;
        match op {
            "copy" => {
                let format = crate::tree_menu::TreeCopy::parse(a["format"].as_str(), d.workspace.links.markdown)?;
                let entries: Vec<_> = paths
                    .iter()
                    .map(|p| {
                        if !selection && format == crate::tree_menu::TreeCopy::Path {
                            p.trim_end_matches('/')
                        } else {
                            p.as_str()
                        }
                    })
                    .collect();
                return parent.update(cx, |d, cx| {
                    if d.copy_tree_entries(&entries, format, cx) {
                        Ok(json!({"state":"copied","count":entries.len()}))
                    } else {
                        Err("Could not copy selection in this format")
                    }
                });
            }
            "bookmark" if d.workspace.bookmarks_enabled => {}
            "window" if d.tree_window_available(&source) => {}
            "openRight" | "openDown" if d.v.contains_note(&source) => {}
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
            "rename"
                if !d.special_view()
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
        let bookmark = op == "bookmark";
        let window = op == "window";
        let split = matches!(op, "openRight" | "openDown").then_some(op == "openDown");
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, main, cx| {
                let valid = view
                    .read_with(cx, |p, _| {
                        p.files.visible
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
                        if !d.v.contains_note(&source) {
                            return;
                        }
                        if let Err(message) = d.note_in_split(&source, down, main, cx) {
                            d.status = message;
                        }
                    } else if bookmark {
                        if !d.workspace.bookmarks_enabled {
                            return;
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
                        d.place_marks(items, main, cx);
                    } else if let Some(cmd) = create {
                        d.create_in_folder(
                            if source == "/" { "" } else { &source },
                            &cmd,
                            main,
                            cx,
                        );
                    } else {
                        if d.special_view() {
                            return;
                        }
                        d.review_window_entry(
                            source,
                            group.then(|| paths.into_iter().collect()),
                            target,
                            main,
                            cx,
                        );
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
        let d = parent.read(cx);
        let l = d.appearance.language;
        let note = d.v.contains_note(&self.path);
        let all_notes = note && (self.count == 1 || view.read(cx).files.selection.files.iter().all(|p| d.v.contains_note(p)));
        let quick = self.path.ends_with('/') && d.quick_tree_query(&self.path).is_some();
        let markdown = d.workspace.links.markdown;
        menu = transfer_menu(menu, &desk, &self.path, Some(self), w, cx);
        let item = |title: &'static str, op: &'static str, args: Value| {
            let drag = self.clone();
            PopupMenuItem::new(title).on_click(move |_, w, cx| {
                let _ = drag.view.update(cx, |p, cx| {
                    if !drag.matches(p, cx) {
                        return;
                    }
                    if op == "openDuplicate" {
                        let _ = p.file_action("open", Some(&drag.path), true, w, cx);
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
        if self.path.ends_with('/') {
            if quick {
                menu = menu.item(item(
                    l.text("Быстрый переход в папке…", "Quick switch in folder…"),
                    "quickFolder",
                    single.clone(),
                ));
            }
            menu = menu.item(item(
                l.text("Искать в папке", "Search in folder"),
                "searchFolder",
                single.clone(),
            ));
            for (title, kind) in [
                (l.text("Новая заметка", "New note"), "note"),
                (l.text("Новая папка", "New folder"), "folder"),
                (l.text("Новый холст", "New canvas"), "canvas"),
                (l.text("Новая база", "New base"), "base"),
            ] {
                menu = menu.item(item(title, "create", json!({"kind":kind,"path":self.path})));
            }
        } else {
            if note {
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
            menu = menu.item(item(
                l.text("Открыть в отдельном окне", "Open in new window"),
                "window",
                single.clone(),
            ));
            menu = menu.item(item(
                l.text("Открыть в новой вкладке", "Open in new tab"),
                "openDuplicate",
                single.clone(),
            ));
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
            ))
            .item(item(
                if self.count > 1 {
                    l.text("Переместить выбранные…", "Move selected items…")
                } else {
                    l.text("Переименовать или переместить…", "Rename or move…")
                },
                "rename",
                single,
            ))
            .item(item(
                if self.count > 1 {
                    l.text("Добавить выбранные в закладки…", "Bookmark selection…")
                } else {
                    l.text("Добавить в закладки…", "Bookmark…")
                },
                "bookmark",
                batch.clone(),
            ));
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
        menu = menu.item(item(l.text("Копировать полный путь", "Copy absolute path"), "copy", batch.clone()));
        if all_notes {
            for (format, title) in [
                ("uri", l.text("Скопировать URI CheKakObs", "Copy CheKakObs URI")),
                ("obsidianUri", l.text("Скопировать URI Obsidian", "Copy Obsidian URI")),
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
        menu
    }
}
