use super::*;
use gpui_component::menu::PopupMenu;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct NodeAction {
    operation: &'static str,
    editor: Option<&'static str>,
    label: &'static str,
}

impl NodeAction {
    pub(super) fn describe(self) -> serde_json::Value {
        let mut item = serde_json::json!({"operation":self.operation, "label":self.label});
        if let Some(editor) = self.editor {
            item["editor"] = serde_json::json!(editor);
        }
        item
    }
}

impl Graph {
    pub(super) fn accepts_node_action(&self, cx: &App) -> bool {
        !self.loading
            && self.error.is_none()
            && !self.playing()
            && self.pending.is_none()
            && !self.busy(cx)
    }
}

impl Desk {
    pub(super) fn graph_node_actions(
        &self,
        g: &Graph,
        i: usize,
        files: &navigation::Files,
    ) -> Vec<NodeAction> {
        let lang = self.appearance.language;
        let mut actions = Vec::new();
        let Some(node) = g
            .index
            .as_ref()
            .and_then(|index| index.nodes.get(g.layout.nodes.get(i)?.id))
        else {
            return actions;
        };
        let mut add = |operation, editor, label| {
            actions.push(NodeAction {
                operation,
                editor,
                label,
            })
        };
        match node.kind {
            Kind::Note => {
                add("open", None, lang.text("Открыть заметку", "Open note"));
                for (label, destination) in navigation::Destination::choices(lang) {
                    add("open", destination.placement(), label);
                }
            }
            Kind::Tag if self.workspace.search_enabled => {
                add("open", None, lang.text("Искать по тегу", "Search for tag"));
                add(
                    "toggleTag",
                    None,
                    lang.text("Переключить тег в поиске", "Toggle tag in search"),
                );
            }
            Kind::Missing => add(
                "prepareNote",
                None,
                lang.text("Создать заметку…", "Create note…"),
            ),
            Kind::Canvas | Kind::Attachment
                if files.supports(&node.path, navigation::Destination::New) =>
            {
                let title = if node.kind == Kind::Canvas {
                    lang.text("Открыть холст", "Open canvas")
                } else if self.v.is_base(&node.path) {
                    lang.text("Открыть базу", "Open base")
                } else {
                    lang.text("Открыть вложение", "Open attachment")
                };
                add("open", None, title);
                for (label, destination) in navigation::Destination::choices(lang) {
                    if files.supports(&node.path, destination) {
                        add("open", destination.placement(), label);
                    }
                }
            }
            _ => {}
        }
        if matches!(node.kind, Kind::Note | Kind::Canvas | Kind::Attachment) {
            if files.explorer {
                add(
                    "revealFile",
                    None,
                    lang.text("Показать в проводнике", "Reveal in file explorer"),
                );
            }
            if self.v.document_kind_at(&node.path).is_some() {
                if files.bookmarks {
                    add(
                        "bookmarkFile",
                        None,
                        lang.text("Добавить или изменить закладку…", "Add or edit bookmark…"),
                    );
                }
                if files.file_menu {
                    add(
                        "fileMenu",
                        None,
                        lang.text("Действия с файлом…", "File actions…"),
                    );
                }
                add(
                    "copyUri",
                    None,
                    lang.text("Копировать URI CheKakObs", "Copy CheKakObs URI"),
                );
                add(
                    "copyObsidianUri",
                    None,
                    lang.text("Копировать URI Obsidian", "Copy Obsidian URI"),
                );
            }
            add(
                "copyWiki",
                None,
                lang.text("Копировать вики-ссылку", "Copy wikilink"),
            );
            add(
                "copyMarkdown",
                None,
                lang.text("Копировать ссылку Markdown", "Copy Markdown link"),
            );
            add(
                "copyLink",
                None,
                lang.text("Копировать ссылку", "Copy link"),
            );
            add(
                "copyPath",
                None,
                lang.text("Копировать путь в хранилище", "Copy vault path"),
            );
        }
        add(
            "focus",
            None,
            lang.text("Выделить соседей", "Highlight neighbors"),
        );
        if g.applied
            .as_ref()
            .is_some_and(|p| p.connections.has_links(i))
        {
            add(
                "focusConnections",
                None,
                lang.text("Показать связи", "Show connections"),
            );
        }
        add("centerNode", None, lang.text("По центру", "Center node"));
        if g.options.local.as_ref() != Some(&node.path) {
            let label = if g.options.pins.contains_key(&node.path) {
                lang.text("Открепить узел", "Unpin node")
            } else {
                lang.text("Закрепить узел", "Pin node")
            };
            add("pin", None, label);
        }
        actions
    }

    pub(super) fn graph_node_command(
        &mut self,
        i: usize,
        op: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let g = self
            .graph
            .as_mut()
            .filter(|g| g.accepts_node_action(cx))
            .ok_or("Wait for a stable graph")?;
        let node = g
            .index
            .as_ref()
            .and_then(|index| index.nodes.get(g.layout.nodes.get(i)?.id))
            .ok_or("Node no longer available")?;
        match op {
            "focusConnections" => {
                if !g
                    .applied
                    .as_ref()
                    .is_some_and(|p| p.connections.has_links(i))
                {
                    return Err("No connections for this node");
                }
                g.focused = Some(i);
                g.link_offset = Some(0);
                g.hover = None;
            }
            "copyLink" | "copyWiki" | "copyMarkdown" | "copyUri" | "copyObsidianUri"
            | "copyPath"
                if matches!(node.kind, Kind::Note | Kind::Canvas | Kind::Attachment) =>
            {
                let text = match op {
                    "copyPath" => node.path.clone(),
                    "copyUri" | "copyObsidianUri" => self
                        .v
                        .document_uri(&node.path, op == "copyObsidianUri")
                        .ok_or("Document URI unavailable")?,
                    _ => self
                        .v
                        .clipboard_file_links(
                            &[&node.path],
                            op == "copyMarkdown"
                                || (op == "copyLink" && self.workspace.links.markdown),
                        )
                        .map_err(|_| "Cannot create an unambiguous link. Copy the path instead.")?,
                };
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            _ => return Err("Unavailable graph action"),
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn graph_file_action(
        &mut self,
        op: &str,
        path: String,
        job: std::sync::Weak<AtomicBool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.jump_busy(cx)
            || self.mcp_dialog_open()
            || job
                .upgrade()
                .is_none_or(|flag| flag.load(Ordering::Relaxed))
        {
            return Err("Graph source unavailable");
        }
        match op {
            "revealFile" if self.workspace.files_enabled => {
                if !self.try_reveal_tree_path(path, w, cx) {
                    return Err("File explorer unavailable");
                }
            }
            "fileMenu" if self.v.document_kind_at(&path).is_some() => {
                if !self.source_file_menu(&path, None, Some(job), w, cx) {
                    return Err("File menu unavailable");
                }
            }
            "bookmarkFile"
                if self.workspace.bookmarks_enabled && self.v.document_kind_at(&path).is_some() =>
            {
                let item = vault::MarkItem::File(path);
                self.v
                    .check_mark_files(std::slice::from_ref(&item))
                    .map_err(|_| "Bookmark source unavailable")?;
                self.place_marks(vec![item], w, cx);
                if self.mark_edit.is_none() {
                    return Err("Bookmark form unavailable");
                }
            }
            _ => return Err("Unavailable graph file action"),
        }
        w.activate_window();
        cx.notify();
        Ok(())
    }

    fn request_graph_file(
        &mut self,
        op: &str,
        path: String,
        job: std::sync::Weak<AtomicBool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.graph_file_action(op, path, job, w, cx).is_err() {
            self.status = self
                .appearance
                .language
                .text(
                    "Файл или граф изменился. Откройте меню узла заново",
                    "File or graph unavailable. Reopen the node menu",
                )
                .into();
            cx.notify();
        }
    }

    pub(super) fn graph_context_menu(
        desk: &WeakEntity<Desk>,
        id: EntityId,
        mut menu: PopupMenu,
        w: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let pointer = w.mouse_position();
        let Ok(Some((i, path, job, actions))) = desk.update(cx, |d, cx| {
            if d.mcp_dialog_open() || cx.has_active_drag() {
                return None;
            }
            let g = d.graph_by_id(id)?;
            if !g.accepts_node_action(cx) || !g.bounds.get().contains(&pointer) {
                return None;
            }
            let i = g.hit(pointer)?;
            let job = Arc::downgrade(&g.cancel);
            let path = g.index.as_ref()?.nodes[g.layout.nodes[i].id].path.clone();
            if !d.activate_graph_canvas(id, w, cx) {
                return None;
            }
            let g = d.graph.as_ref()?;
            if !job.ptr_eq(&Arc::downgrade(&g.cancel)) {
                return None;
            }
            Some((
                i,
                path,
                job,
                d.graph_node_actions(g, i, &navigation::Files::for_graph(d, cx)?),
            ))
        }) else {
            return menu;
        };
        menu = menu.label(path.clone());
        for action in actions {
            let desk = desk.clone();
            let job = job.clone();
            let path = path.clone();
            menu = menu.item(PopupMenuItem::new(action.label).on_click(move |_, w, cx| {
                let _ = desk.update(cx, |d, cx| {
                    let Some(g) = d.graph.as_ref() else { return };
                    if !d.graph_active(id)
                        || !job.ptr_eq(&Arc::downgrade(&g.cancel))
                        || !g.accepts_node_action(cx)
                        || d.mcp_dialog_open()
                        || cx.has_active_drag()
                        || g.index
                            .as_ref()
                            .and_then(|index| index.nodes.get(g.layout.nodes.get(i)?.id))
                            .is_none_or(|node| node.path != path)
                        || !navigation::Files::for_graph(d, cx).is_some_and(|files| {
                            d.graph_node_actions(g, i, &files).contains(&action)
                        })
                    {
                        return;
                    }
                    match action.operation {
                        "revealFile" | "bookmarkFile" | "fileMenu" => {
                            if let Some(host) = &d.graph_host {
                                let key = host.key.clone();
                                let job = job.clone();
                                let path = path.clone();
                                host.route(
                                    move |parent, w, cx| {
                                        let Some(link) = parent.graph_windows.get(&key) else {
                                            return;
                                        };
                                        let valid =
                                            link.view.read(cx).graph.as_ref().is_some_and(|g| {
                                                job.ptr_eq(&Arc::downgrade(&g.cancel))
                                                    && g.accepts_node_action(cx)
                                            });
                                        if valid {
                                            parent.request_graph_file(
                                                action.operation,
                                                path,
                                                job,
                                                w,
                                                cx,
                                            );
                                        }
                                    },
                                    cx,
                                );
                            } else {
                                d.request_graph_file(
                                    action.operation,
                                    path.clone(),
                                    job.clone(),
                                    w,
                                    cx,
                                );
                            }
                        }
                        "open" if action.editor.is_some() => {
                            if let Some(destination) = action
                                .editor
                                .and_then(navigation::Destination::from_placement)
                            {
                                d.click_graph_document(path.clone(), Some(destination), w, cx);
                            }
                        }
                        "open" | "toggleTag" | "prepareNote" => {
                            d.activate_graph_node(i, action.operation == "toggleTag", w, cx);
                        }
                        "focus" => {
                            let g = d.graph.as_mut().unwrap();
                            g.focused = Some(i);
                            g.link_offset = None;
                            g.hover = None;
                        }
                        "centerNode" => {
                            d.graph.as_mut().unwrap().center_node(i, true);
                        }
                        "pin" => match d.graph.as_mut().unwrap().set_position(i, None) {
                            Ok(()) => d.build_graph(false, cx),
                            Err(message) => d.status = message,
                        },
                        op => {
                            if d.graph_node_command(i, op, cx).is_err() {
                                d.status = d
                                    .appearance
                                    .language
                                    .text(
                                        "Не удалось выполнить действие узла",
                                        "Node action unavailable",
                                    )
                                    .into();
                            }
                        }
                    }
                    cx.notify();
                });
            }));
        }
        menu
    }
}
