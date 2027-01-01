//! The client navigates the same ordered rows as the virtualized explorer.
//! A weak reference prevents address reuse from accepting an old row list.
use super::*;
use std::rc::{Rc, Weak};

#[derive(Default)]
pub(super) struct TreeSession {
    rows: Weak<Vec<String>>,
    generation: u64,
    pub(super) copy: Option<crate::tree_menu::CopyReply>,
}

const STALE: &str = "Explorer changed. Refresh desktop_tree from offset zero.";

impl Session {
    // Resolve only the requested displayed row. Never accept a raw filesystem path.
    pub(super) async fn finish_tree_metadata(
        result: Reply,
        req: &Request,
        guard: &VaultReader,
        desk: &WeakEntity<Desk>,
        cx: &mut gpui::AsyncWindowContext,
    ) -> Reply {
        if req.name != "desktop_tree" || req.args.get("metadataIndex").is_none() {
            return result;
        }
        let mut page = result?;
        if page["pending"] == true || page["visible"] != true {
            return Ok(page);
        }
        let index = req.args["metadataIndex"]
            .as_u64()
            .ok_or("Specify a displayed row index")?;
        let path = page["items"]
            .as_array()
            .and_then(|items| items.iter().find(|row| row["index"] == index))
            .and_then(|row| row["path"].as_str())
            .ok_or("Choose metadataIndex from this page of desktop_tree")?
            .to_owned();
        let vault = desk
            .read_with(cx, |d, _| guard.matches_vault(&d.v).then(|| d.v.clone()))
            .ok()
            .flatten()
            .ok_or(STALE)?;
        let source = Arc::downgrade(&vault);
        let meta = cx
            .background_executor()
            .spawn(async move { vault.explorer_metadata(&path).ok() })
            .await;
        if req.expired.load(Ordering::Acquire)
            || Instant::now() >= req.deadline
            || !desk
                .read_with(cx, |d, _| {
                    guard.matches_vault(&d.v)
                        && source.ptr_eq(&Arc::downgrade(&d.v))
                        && d.workspace.files_enabled
                })
                .unwrap_or(false)
        {
            return Err(STALE);
        }
        page["metadataIndex"] = json!(index);
        page["entryMetadata"] = json!(meta);
        Ok(page)
    }
}

impl Client {
    pub(super) fn expand_search_files(
        &mut self,
        a: &mut Value,
        guard: &VaultReader,
        desk: &WeakEntity<Desk>,
        cx: &mut gpui::AsyncWindowContext,
    ) -> Result<(), &'static str> {
        if a["operation"] != "createFiles"
            || ["files", "treeView", "treeAnchor", "treeToken"]
                .iter()
                .any(|k| a.get(*k).is_some())
        {
            return Err(
                "Use canvasFilesToken with optional searchView as the only createFiles source",
            );
        }
        let path = a["path"].as_str().ok_or("Specify the destination Canvas")?;
        let revision = a["revision"]
            .as_str()
            .ok_or("Specify the destination revision")?;
        let token = a["canvasFilesToken"]
            .as_str()
            .ok_or("Supply canvasFilesToken from desktop_search paths")?;
        // Resolve search in its owner before dispatch to a detached Canvas.
        if a.get("searchView").is_none() {
            let files = desk
                .read_with(cx, |d, cx| {
                    if !guard.matches_vault(&d.v) || d.mcp_dialog_open() {
                        return Err("Workspace changed or busy");
                    }
                    d.resolve_canvas_search(path, revision, token, cx)
                })
                .map_err(|_| "Workspace closed")??;
            let args = a.as_object_mut().ok_or("Expected Canvas arguments")?;
            args.remove("canvasFilesToken");
            args.insert("files".into(), json!(files));
            return Ok(());
        }
        let read = json!({"view":a["searchView"]});
        let source = desk
            .read_with(cx, |d, _| {
                if !guard.matches_vault(&d.v) {
                    return Err("Workspace changed");
                }
                self.views
                    .resolve(d, &read)?
                    .editor_window()
                    .ok_or("Choose a separate editor for searchView")
            })
            .map_err(|_| "Workspace closed")??;
        let files = source
            .update(cx, |_, w, cx| {
                let entity = Root::read(w, cx)
                    .view()
                    .clone()
                    .downcast::<popout::Popout>()
                    .map_err(|_| "Unexpected search window")?;
                desk.read_with(cx, |d, cx| {
                    if !d.has_window(source) || d.window_slides.contains_key(&source.window_id()) {
                        return Err("Search window changed");
                    }
                    entity
                        .read(cx)
                        .window_search_files(d, path, revision, token, cx)
                })
                .map_err(|_| "Workspace closed")?
            })
            .map_err(|_| "Search window closed")??;
        let args = a.as_object_mut().ok_or("Expected Canvas arguments")?;
        args.remove("searchView");
        args.remove("canvasFilesToken");
        args.insert("files".into(), json!(files));
        Ok(())
    }

    // Capture the source before entering the destination window. Source and
    // Canvas can be in different windows or both in the main window.
    pub(super) fn expand_canvas_selection(
        &mut self,
        a: &mut Value,
        guard: &VaultReader,
        desk: &WeakEntity<Desk>,
        main: AnyWindowHandle,
        cx: &mut gpui::AsyncWindowContext,
    ) -> Result<(), &'static str> {
        if a["operation"] != "createFiles" || a.get("files").is_some() {
            return Err("Explorer selection requires createFiles without files");
        }
        let anchor = a["treeAnchor"]
            .as_str()
            .ok_or("Specify a selected treeAnchor")?;
        let path = a["path"].as_str().ok_or("Specify the destination Canvas")?;
        let token = a["treeToken"]
            .as_str()
            .ok_or("Specify a fresh desktop_tree token")?;
        let mut read = json!({"token":token, "limit":1});
        let source = desk
            .read_with(cx, |d, _| {
                if !guard.matches_vault(&d.v) {
                    return Err("Workspace changed");
                }
                if let Some(view) = a.get("treeView") {
                    read["view"] = view.clone();
                    let h = self
                        .views
                        .resolve(d, &read)?
                        .editor_window()
                        .ok_or("Choose a separate editor window for treeView")?;
                    Ok(Some(h))
                } else {
                    Ok(None)
                }
            })
            .map_err(|_| "Workspace closed")??;
        let files = if let Some(h) = source {
            h.update(cx, |_, w, cx| {
                let entity = Root::read(w, cx)
                    .view()
                    .clone()
                    .downcast::<popout::Popout>()
                    .map_err(|_| "Unexpected explorer window")?;
                entity.update(cx, |p, cx| {
                    p.window_tree(&mut None, "desktop_tree", &read, &mut self.views, w, cx)?;
                    p.selected_canvas_files(anchor, path, w, cx)
                })
            })
            .map_err(|_| "Explorer window closed")??
        } else {
            main.update(cx, |_, w, cx| {
                desk.update(cx, |d, cx| {
                    let state =
                        self.tree
                            .handle(d, "desktop_tree", &read, &mut self.views, w, cx)?;
                    if state["visible"] != true
                        || state["pending"] != false
                        || d.jump_busy(cx)
                        || d.mcp_dialog_open()
                        || cx.has_active_drag()
                    {
                        return Err("Show the explorer and finish pending interactions first");
                    }
                    tree_selection::selected_canvas_files(
                        &d.paths,
                        &d.selection.files,
                        anchor,
                        path,
                    )
                })
                .map_err(|_| "Workspace closed")?
            })
            .map_err(|_| "Main window closed")??
        };
        let args = a.as_object_mut().ok_or("Expected Canvas arguments")?;
        for key in ["treeToken", "treeView", "treeAnchor"] {
            args.remove(key);
        }
        args.insert(
            "files".into(),
            Value::Array(files.into_iter().map(Value::String).collect()),
        );
        Ok(())
    }
}

impl TreeSession {
    pub(super) async fn finish_copy(&mut self, result: Reply) -> Reply {
        let Some(copy) = self.copy.take() else {
            return result;
        };
        let mut reply = result?;
        let path = copy
            .await
            .map_err(|_| "Workspace closed or vault changed")?
            .map_err(|_| "Duplicate failed. Inspect desktop_state")?;
        reply["createdPath"] = json!(path);
        reply["state"] = json!("saved");
        Ok(reply)
    }

    pub(super) fn handle(
        &mut self,
        d: &mut Desk,
        name: &str,
        a: &Value,
        views: &mut tab_search::Views,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        if !d.workspace.files_enabled {
            return Err("Enable the file explorer first");
        }
        let visible = d.left && !d.bookmarks && !d.main_search_visible(w, cx) && d.term.is_empty();
        let order = d.explorer_order();
        let ready = visible && d.tree_rows_current();
        let can_move_group = ready && d.selection.can_move_group(d, &d.paths, &d.collapsed);
        let can_open_selection = ready
            && d.can_open_tree_selection(&d.selection.files, w.window_handle(), w.window_handle());
        let layout = crate::tree_style::Style::new(d);
        let page_rows = tree_selection::page_step(&d.tree_scroll, layout.row_height);
        let focused = visible && d.tree_focus.is_focused(w);
        let scroll = d.tree_scroll.0.borrow().base_handle.clone();
        let viewport =
            tree_selection::viewport_range(&d.tree_scroll, layout.row_height, d.paths.len());
        let style = layout.describe();
        let rows = Rc::downgrade(&d.paths);
        if !self.rows.ptr_eq(&rows) {
            self.rows = rows;
            self.generation += 1;
        }
        let active = d.active_tree_path();
        // A Ctrl+A selection can cover a whole vault. Hash borrowed paths in
        // order without creating a JSON value and string for the entire set.
        use sha2::{Digest, Sha256};
        let mut signature = Sha256::new();
        signature.update(
            json!([
                self.generation,
                d.query_id,
                visible,
                ready,
                order,
                active,
                d.tree_cursor,
                d.selection.anchor,
                d.explorer_follows(),
                d.explorer_overrides(),
                d.workspace.tree_order,
                d.workspace.follow_active_file,
                d.workspace.show_other_files,
                d.workspace.links.markdown,
                d.workspace.composer,
                d.tree_editor_signature(),
                d.document_pane_signature(),
                d.workspace.search_enabled,
                d.workspace.bookmarks_enabled,
                d.tree_creation_kinds(),
                d.enabled(&Cmd::Quick),
                d.selection.revealed_folder,
                can_open_selection,
                d.can_move_tree(),
                can_move_group,
                focused,
                style,
                viewport,
                f32::from(scroll.offset().y),
                f32::from(scroll.max_offset().y),
                page_rows
            ])
            .to_string(),
        );
        for path in &d.selection.files {
            signature.update([0]);
            signature.update(path.as_bytes());
        }
        let token = signature
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (name != "desktop_tree"
            || offset != 0
            || a.get("token").is_some()
            || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err(STALE);
        }
        if name == "desktop_tree" {
            if !ready {
                return Ok(
                    json!({"visible":visible,"pending":visible,"token":token,"order":order,"active":active,"showOtherFiles":d.workspace.show_other_files}),
                );
            }
            let total = d.paths.len();
            if offset > total {
                return Err("Offset exceeds row count");
            }
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let records =
                d.paths
                    .iter()
                    .enumerate()
                    .skip(offset)
                    .take(limit)
                    .map(|(index, path)| {
                        d.tree_record(
                            index,
                            path,
                            d.collapsed.contains(path),
                            &d.selection.files,
                            can_move_group,
                        )
                    });
            let (items, next) = record_page(a, offset, total, records)?;
            return Ok(
                json!({"visible":true,"pending":false,"token":token,"order":order,"active":active,
                "cursor":d.tree_cursor,"anchor":d.selection.anchor,"revealedFolder":d.selection.revealed_folder,
                "createKinds":d.tree_creation_kinds(),"followActive":d.explorer_follows(),"vaultOrder":d.workspace.tree_order.unwrap_or_default(),"vaultFollowActive":d.workspace.follow_active_file,"layoutOrder":d.sidebar.saved.file_order,"layoutFollowActive":d.sidebar.saved.follow_file,"showOtherFiles":d.workspace.show_other_files,"markdownLinks":d.workspace.links.markdown,
                "canOpenSelection":can_open_selection,"pageStep":page_rows,"focused":focused,"style":style,
                "canTrashFiles":d.can_trash_files(&d.selection.files),"canTrashNotes":d.can_trash_notes(&d.selection.files),"selectedCount":d.selection.files.len(),"total":total,"items":items,"nextOffset":next,
                "viewportRange":viewport,"scrollY":-f32::from(scroll.offset().y),"maxScrollY":f32::from(scroll.max_offset().y)}),
            );
        }
        if d.jump_busy(cx) || d.mcp_dialog_open() || cx.has_active_drag() {
            return Err("Finish input or close dialogs first");
        }
        let op = if name == "desktop_tree_copy_preview" {
            "previewCopy"
        } else {
            a["operation"].as_str().ok_or("Missing operation")?
        };
        let fields: &[&str] = match op {
            "navigate" => &["direction", "mode", "prefix"],
            "focusPanel" | "returnFocus" | "inheritExplorer" => &[],
            "send" => &["path", "selection", "targetView"],
            "sort" => &["order"],
            "followActive" | "showOtherFiles" => &["enabled"],
            "copy" => &["path", "selection", "format", "copyToken"],
            "previewCopy" => &["path", "selection", "format", "copyToken", "offset"],
            "bookmark" => &["path", "selection"],
            "scroll" => &["pixels"],
            "create" => &["path", "kind"],
            "rename" => &["path", "destination"],
            "show" | "revealActive" | "selectAll" | "clear" | "collapseAll" | "expandAll" => &[],
            _ => &["path"],
        };
        if !a.as_object().is_some_and(|obj| {
            obj.keys().all(|k| {
                matches!(k.as_str(), "token" | "operation") || fields.contains(&k.as_str())
            })
        }) {
            return Err("Unexpected argument for this operation");
        }
        if !ready && op != "show" {
            return Err("Show the explorer and wait for its rows");
        }
        match op {
            "send" | "openSelection" => {
                let main = w.window_handle();
                let (target, path, paths) =
                    d.explorer_delivery(a, views, main, main, &d.paths, &d.selection.files)?;
                let rows = d.paths.clone();
                let order = if op == "openSelection" {
                    tree_selection::NoteOrder::Local(&rows)
                } else {
                    tree_selection::NoteOrder::Transfer(&rows)
                };
                let result = d.apply_tree_delivery(&paths, &path, target, order, w, cx)?;
                d.selection = Default::default();
                cx.notify();
                return Ok(result);
            }
            "show" => d.action(Cmd::FilesPane, w, cx),
            "focusPanel" => d.tree_focus.focus(w, cx),
            "returnFocus" => {
                if !focused {
                    return Err("Focus the explorer first");
                }
                d.focus_document(w, cx);
            }
            "navigate" => {
                let nav = tree_selection::Navigation::command(a)?;
                d.tree_focus.focus(w, cx);
                d.navigate_tree(nav, false, w, cx);
            }
            "showOtherFiles" => {
                let enabled = a["enabled"].as_bool().ok_or("Specify enabled")?;
                if !d.set_other_files(enabled, cx) {
                    return Err("Could not save explorer preference");
                }
            }
            "inheritExplorer" => d.inherit_explorer(cx),
            "followActive" => {
                let enabled = a["enabled"].as_bool().ok_or("Specify enabled")?;
                if !d.set_follow_file(enabled, cx) {
                    return Err("Could not save explorer preference");
                }
            }
            "requestFolderTrash" => {
                let path = a["path"].as_str().ok_or("Specify a visible folder")?;
                if !d.can_request_folder_trash(path, &d.selection.files)
                    || !d.paths.iter().any(|p| p == path)
                {
                    return Err("Choose a visible closed folder");
                }
                return d.request_batch_trash([path.to_owned()].into(), cx);
            }
            "requestNoteTrash" | "requestTreeTrash" => {
                let path = a["path"].as_str().ok_or("Specify a selected file")?;
                if op == "requestNoteTrash" && !d.can_trash_notes(&d.selection.files) {
                    return Err("Select only closed notes");
                }
                if !d.selection.files.contains(path)
                    || d.paths
                        .iter()
                        .filter(|p| d.selection.files.contains(*p))
                        .count()
                        != d.selection.files.len()
                {
                    return Err("Select visible files first");
                }
                return d.request_batch_trash(d.selection.files.clone(), cx);
            }
            "requestTreeCopy" => {
                let path = a["path"]
                    .as_str()
                    .ok_or("Specify a visible folder or selected row")?;
                if !d.paths.iter().any(|r| r == path) {
                    return Err("Choose a visible row");
                }
                let paths = if path.ends_with('/') {
                    [path.to_string()].into()
                } else if d.selection.files.contains(path)
                    && d.selection.files.iter().all(|p| d.paths.contains(p))
                {
                    d.selection.files.clone()
                } else {
                    return Err("Select files or choose a folder");
                };
                return d.request_tree_copy(paths, cx);
            }
            "copy" | "previewCopy" | "bookmark" => {
                let rows = d.paths.clone();
                let selection = a["selection"] == true;
                let files: Vec<&str> = match (selection, a["path"].as_str()) {
                    (true, None) => {
                        let files: Vec<_> = rows
                            .iter()
                            .filter(|p| d.selection.files.contains(*p))
                            .map(String::as_str)
                            .collect();
                        if files.is_empty() || files.len() != d.selection.files.len() {
                            return Err("Select visible rows first");
                        }
                        files
                    }
                    (false, Some(path)) if rows.iter().any(|p| p == path) => vec![path],
                    _ => return Err("Specify a visible path or selection=true"),
                };
                if op != "bookmark" {
                    return d.mcp_tree_copy(&files, op == "previewCopy", a, cx);
                }
                if files.iter().any(|p| d.v.is_other_file(p)) {
                    return Err("Cannot bookmark unrecognized file types");
                }
                if !d.workspace.bookmarks_enabled {
                    return Err("Enable bookmarks first");
                }
                if selection {
                    d.mark_selection(w, cx);
                } else if files[0].ends_with('/') {
                    d.place_marks(
                        vec![vault::MarkItem::Target(vault::Bookmark::Folder(
                            files[0].to_owned(),
                        ))],
                        w,
                        cx,
                    );
                } else {
                    d.place_marks(vec![vault::MarkItem::File(files[0].to_owned())], w, cx);
                }
                cx.notify();
                return Ok(if d.mark_edit.is_some() {
                    json!({"state":"editing"})
                } else {
                    json!({"state":"unavailable","message":d.status})
                });
            }
            "sort" => {
                let order = serde_json::from_value::<vault::TreeOrder>(a["order"].clone())
                    .map_err(|_| "Specify order")?;
                if !d.set_tree_order(order, cx) {
                    return Err("Could not save explorer order");
                }
            }
            "scroll" => {
                let y = a["pixels"].as_u64().ok_or("Specify pixels")?;
                scroll.set_offset(point(px(0.), -px(y as f32).min(scroll.max_offset().y)));
            }
            "collapseAll" | "expandAll" => d.fold_tree(op == "collapseAll", cx),
            "clear" => d.selection = Default::default(),
            "selectAll" => {
                if !d.enabled(&Cmd::SelectTreeFiles) {
                    return Err("Selection unavailable");
                }
                d.tree_command(Cmd::SelectTreeFiles, w, cx);
            }
            "reveal" | "revealActive" => {
                let path = if op == "reveal" {
                    a["path"].as_str()
                } else {
                    active
                }
                .ok_or("Specify an indexed path")?;
                if !tree_selection::selectable(&d.v, path, &Default::default())
                    || (d.v.is_other_file(path) && !d.workspace.show_other_files)
                {
                    return Err("Path is not indexed");
                }
                d.reveal_tree_path(path.to_owned(), w, cx);
            }
            _ => {
                let path = a["path"].as_str().ok_or("Specify an exact visible path")?;
                let index = d.paths.iter().position(|p| p == path);
                if op == "create" && path.ends_with('/') {
                    if path != "/" && index.is_none() {
                        return Err("Row hidden or absent");
                    }
                    let cmd = match a["kind"].as_str() {
                        Some("note") => Cmd::New,
                        Some("folder") => Cmd::NewFolder,
                        Some("canvas") => Cmd::NewCanvas,
                        Some("base") => Cmd::NewBase,
                        _ => return Err("Specify kind"),
                    };
                    d.create_in_folder(if path == "/" { "" } else { path }, &cmd, w, cx);
                    if d.picker.is_none() {
                        return Err("Creation unavailable");
                    }
                    cx.notify();
                    return Ok(json!({"dispatched":true}));
                }
                let index = index.ok_or("Row hidden or absent")?;
                let folder = path.ends_with('/');
                if let Some(action) = tree_selection::FolderAction::parse(op) {
                    d.select_folder_files(path, action, w, cx)?;
                    return Ok(json!({"dispatched":true,"selectedCount":d.selection.files.len()}));
                }
                match op {
                    "preview" => {
                        let origin = crate::preview::SearchSource::Explorer(
                            Rc::downgrade(&d.paths),
                            Arc::downgrade(&d.v),
                            None,
                        );
                        return d.agent_search_preview(path.to_owned(), None, origin, w, cx);
                    }
                    "open" if d.v.is_other_file(path) => {
                        return crate::tree_menu::reveal_system(&d.v, path, cx);
                    }
                    "openExternal" => {
                        if d.selection.files.len() > 1 && d.selection.files.contains(path) {
                            return Err("Choose a single file");
                        }
                        return d.tree_external(path, cx);
                    }
                    "revealSystem" => return crate::tree_menu::reveal_system(&d.v, path, cx),
                    "collapse" | "expand" if folder => {
                        if d.collapsed.contains(path) != (op == "collapse") {
                            d.action(Cmd::Collapse(path.into()), w, cx);
                        }
                    }
                    "collapseBranch" | "expandBranch" if folder => {
                        d.fold_branch(path, op == "collapseBranch", cx)
                    }
                    "quickFolder" if folder => {
                        if !d.quick_tree_folder(path, w, cx) {
                            return Err("Quick switcher unavailable for this folder");
                        }
                    }
                    "searchFolder" if folder => {
                        if !d.search_tree_folder(path, w, cx) {
                            return Err("Folder search unavailable");
                        }
                    }
                    "rename" | "moveToFolder" => {
                        if !d.can_move_tree()
                            || !(d.v.contains_note(path) || d.v.movable_entry(path))
                        {
                            return Err("Rename unavailable for this entry or view");
                        }
                        let group = if d.selection.files.len() > 1 {
                            if !can_move_group || !d.selection.files.contains(path) {
                                return Err(
                                    "Select a movable group including this row, or clear selection first",
                                );
                            }
                            Some(d.selection.files.clone())
                        } else {
                            None
                        };
                        let destination = if let Some(value) = a.get("destination") {
                            let folder = value.as_str().ok_or("Specify destination folder")?;
                            if folder != "/"
                                && !(folder.ends_with('/') && d.paths.iter().any(|p| p == folder))
                            {
                                return Err("Choose a visible destination folder or /");
                            }
                            let sources = group
                                .iter()
                                .flatten()
                                .map(String::as_str)
                                .chain(std::iter::once(path));
                            Some(tree_selection::drop_destination(
                                path,
                                group.is_some(),
                                sources,
                                folder,
                            )?)
                        } else {
                            None
                        };
                        if op == "moveToFolder" {
                            if !d.review_folder_picker(path.into(), group, w, cx) {
                                return Err("Cannot open destination picker");
                            }
                        } else {
                            d.review_window_entry(path.into(), group, destination, w, cx);
                        }
                        if d.rename.is_none() {
                            return Err("Could not start rename");
                        }
                    }
                    "requestAttachmentCopy" | "requestAttachmentTrash" => {
                        if d.selection.files.len() > 1 && d.selection.files.contains(path) {
                            return Err("Choose a single attachment");
                        }
                        return d.request_attachment(path, op == "requestAttachmentCopy", cx);
                    }
                    "openHistory" => {
                        if d.selection.files.len() > 1 && d.selection.files.contains(path) {
                            return Err("Choose a single file");
                        }
                        return d.tree_history(path, w, cx);
                    }
                    "duplicateNote" | "requestTrash" | "mergeNote" | "exportNote"
                    | "publishNote" => {
                        let cmd =
                            crate::tree_menu::note_command(op).ok_or("Unknown note action")?;
                        if d.selection.files.len() > 1 && d.selection.files.contains(path) {
                            return Err("Choose a single note");
                        }
                        return d.tree_note_action_with_reply(
                            path,
                            cmd,
                            w,
                            cx,
                            Some(&mut self.copy),
                        );
                    }
                    "openRight" | "openDown" if d.can_split_document(path) => {
                        d.split_document(path, op == "openDown", w, cx).map_err(
                            |_| "Cannot open a group. Finish edits or wait for the document.",
                        )?;
                        d.selection = Default::default();
                    }
                    "openDuplicate" if d.can_open_document_tab(path) => {
                        d.open_document_tab(path, w, cx)
                            .map_err(|_| "Cannot open a new tab. Finish pending edits or wait for the source.")?;
                        d.selection = Default::default();
                    }
                    "focus" | "moveCursor" | "select" | "toggle" | "range" | "addRange" => {
                        if matches!(op, "range" | "addRange") && d.selection.anchor.is_none() {
                            return Err("Set a range anchor with focus or select first");
                        }
                        if matches!(op, "focus" | "select") {
                            d.selection = Default::default();
                            d.selection.set_anchor_if_missing(path.to_owned());
                        }
                        if op == "moveCursor" {
                            d.selection.set_anchor_if_missing(
                                d.tree_cursor.clone().unwrap_or_else(|| path.to_owned()),
                            );
                        } else if op != "focus" {
                            d.click_tree_file(
                                path,
                                Modifiers {
                                    control: op != "range",
                                    shift: matches!(op, "range" | "addRange"),
                                    ..Default::default()
                                },
                                cx,
                            );
                        }
                        d.tree_cursor = Some(path.to_owned());
                        d.tree_focus.focus(w, cx);
                        d.tree_scroll.scroll_to_item(index, ScrollStrategy::Nearest);
                    }
                    "open" if !folder => {
                        d.tree_cursor = Some(path.to_owned());
                        d.click_tree_file(path, Modifiers::default(), cx);
                        d.action(Cmd::Open(path.into()), w, cx);
                    }
                    "window" if !folder && d.tree_window_available(path) => {
                        d.selection = Default::default();
                        d.open_tree_window(path.into(), w, cx);
                    }
                    _ => return Err("Operation unavailable for this row"),
                }
            }
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}

impl Desk {
    pub(crate) fn document_pane_signature(&self) -> Value {
        let detached = self
            .files_out
            .keys()
            .chain(self.file_openings.keys())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|path| {
                (
                    path,
                    self.file_openings.contains_key(path),
                    self.file_group_signature(path),
                )
            })
            .collect::<Vec<_>>();
        json!([
            self.workspace.canvas,
            self.workspace.bases,
            detached,
            format!("{:p}", std::sync::Arc::as_ptr(&self.v))
        ])
    }

    pub(crate) fn tree_creation_kinds(&self) -> Vec<&'static str> {
        crate::tree_menu::creation_items(self.appearance.language)
            .into_iter()
            .filter_map(|(_, kind, cmd)| self.enabled(&cmd).then_some(kind))
            .collect()
    }

    pub(crate) fn tree_editor_signature(&self) -> Value {
        Value::Array(
            self.tabs
                .iter()
                .chain(self.linked_sources.values())
                .map(|t| {
                    json!([
                        t.n.path,
                        format!("{:?}", t.e.entity_id()),
                        t.popout.map(|h| format!("{:?}", h.window_id())),
                        t.opening,
                        t.conflict.is_some()
                    ])
                })
                .collect(),
        )
    }

    pub(crate) fn tree_record(
        &self,
        index: usize,
        path: &str,
        collapsed: bool,
        selection: &std::collections::BTreeSet<String>,
        can_move_group: bool,
    ) -> Value {
        let selected = selection.contains(path);
        let single = !(selected && selection.len() > 1) && self.tree_note_target(path);
        let writable = single && self.tree_note_write_available(path);
        let folder = path.ends_with('/');
        let kind = if folder {
            "folder"
        } else if self.v.contains_note(path) {
            "note"
        } else if self.v.is_board(path) {
            "canvas"
        } else if self.v.is_base(path) {
            "base"
        } else if self.v.is_other_file(path) {
            "other"
        } else {
            "attachment"
        };
        let entry = crate::tree_style::Entry::new(path, kind == "note");
        json!({
            "index":index, "path":path, "kind":kind, "selected":selected,"revealOnly":kind=="other",
            "trashReturnsToMain":false,"detachedSource":self.detached_tree_editor(path).is_some(),
            "noteActions":{"duplicateNote":writable,"requestTrash":writable,"mergeNote":single && self.workspace.composer,
                "exportNote":single,"publishNote":single && self.workspace.publish},
            "openHistory":(!selected || selection.len() == 1) && self.tree_history_available(path),
            "requestFolderTrash":folder && self.can_request_folder_trash(path, selection),
            "requestTreeCopy":folder || (selected && selection.len()>1 && kind!="other"),
            "attachmentActions":{
                "requestAttachmentCopy":!(selected && selection.len() > 1) && self.can_review_attachment(path, true),
                "requestAttachmentTrash":!(selected && selection.len() > 1) && self.can_review_attachment(path, false)
            },
            "canRename":if selection.len() > 1 {selected && can_move_group} else {self.can_move_tree() && (self.v.contains_note(path) || self.v.movable_entry(path))},
            "canPreview":self.workspace.page_preview && self.previewable_file(path),
            "canSplit":self.can_split_document(path),
            "canOpenDuplicate":self.can_open_document_tab(path),"tabBehavior":self.document_tab_behavior(path),
            "canOpenWindow":self.tree_window_available(path),
            "canOpenExternal":!(selected && selection.len() > 1) && self.tree_external_supported(path),
            "searchFolder":folder && self.workspace.search_enabled && self.v.folder_query(path).is_some(),
            "label":entry.label,"extensionBadge":entry.extension,
            "canCopyAbsolute":self.v.tree_absolute_path(path).is_some(),
            "canCopyUri":self.v.document_uri(path, false).is_some(),
            "documentKind":self.v.document_kind_at(path),
            "depth":entry.depth,
            "collapsed":folder.then_some(collapsed),
            "quickFolder":folder && self.quick_tree_query(path).is_some()
        })
    }
}
