//! The client navigates the same ordered rows as the virtualized explorer.
//! A weak reference prevents address reuse from accepting an old row list.
use super::*;
use std::rc::{Rc, Weak};

#[derive(Default)]
pub(super) struct TreeSession {
    rows: Weak<Vec<String>>,
    generation: u64,
}

const STALE: &str = "Explorer changed. Refresh desktop_tree from offset zero.";

impl TreeSession {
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
        let order = d.workspace.tree_order.unwrap_or_default();
        let ready = visible
            && d.tree_cache.as_ref().is_some_and(|cache| {
                cache.order == order
                    && cache.matches(&d.v, &d.collapsed)
                    && Rc::ptr_eq(&cache.paths, &d.paths)
            });
        let can_open_selection = ready
            && d.can_open_tree_selection(&d.selection.files, w.window_handle(), w.window_handle());
        let layout = crate::tree_style::Style::new(d);
        let page_rows = tree_selection::page_step(&d.tree_scroll, layout.row_height);
        let focused = visible && d.tree_focus.is_focused(w);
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
                d.workspace.follow_active_file,
                d.workspace.links.markdown,
                d.enabled(&Cmd::Quick),
                d.selection.revealed_folder,
                can_open_selection,
                focused,
                style,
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
        let scroll = d.tree_scroll.0.borrow().base_handle.clone();
        if name == "desktop_tree" {
            if !ready {
                return Ok(
                    json!({"visible":visible,"pending":visible,"token":token,"order":order,"active":active}),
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
                        let mut row = d.tree_record(index, path, d.collapsed.contains(path));
                        row["selected"] = json!(d.selection.files.contains(path));
                        row
                    });
            let (items, next) = record_page(a, offset, total, records)?;
            return Ok(
                json!({"visible":true,"pending":false,"token":token,"order":order,"active":active,
                "cursor":d.tree_cursor,"anchor":d.selection.anchor,"revealedFolder":d.selection.revealed_folder,
                "followActive":d.workspace.follow_active_file,"markdownLinks":d.workspace.links.markdown,
                "canOpenSelection":can_open_selection,"pageStep":page_rows,"focused":focused,"style":style,
                "selectedCount":d.selection.files.len(),"total":total,"items":items,"nextOffset":next,
                "scrollY":-f32::from(scroll.offset().y),"maxScrollY":f32::from(scroll.max_offset().y)}),
            );
        }
        if d.jump_busy(cx) || d.mcp_dialog_open() || cx.has_active_drag() {
            return Err("Finish input or close dialogs first");
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        let fields: &[&str] = match op {
            "send" => &["path", "selection", "targetView"],
            "sort" => &["order"],
            "followActive" => &["enabled"],
            "copy" => &["path", "selection", "format"],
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
                let local_rows = (op == "openSelection").then(|| d.paths.clone());
                if !d.send_explorer_notes(&paths, &path, target, local_rows.as_deref().map(Vec::as_slice), w, cx) {
                    return Err(
                        "Cannot transfer notes. Check destination, conflicts and pending edits",
                    );
                }
                d.selection = Default::default();
                cx.notify();
            }
            "show" => d.action(Cmd::FilesPane, w, cx),
            "followActive" => {
                let enabled = a["enabled"].as_bool().ok_or("Specify enabled")?;
                if !d.set_follow_file(enabled, cx) {
                    return Err("Could not save explorer preference");
                }
            }
            "copy" | "bookmark" => {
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
                if op == "copy" {
                    let format = crate::tree_menu::TreeCopy::parse(a["format"].as_str(), d.workspace.links.markdown)?;
                    let single;
                    let entries = if !selection && format == crate::tree_menu::TreeCopy::Path {
                        single = [files[0].trim_end_matches('/')];
                        &single[..]
                    } else {
                        files.as_slice()
                    };
                    return Ok(if d.copy_tree_entries(entries, format, cx) {
                        json!({"state":"copied","count":files.len()})
                    } else {
                        json!({"state":"error","error":d.status})
                    });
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
                if !tree_selection::selectable(&d.v, path, &Default::default()) {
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
                match op {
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
                    "rename" => {
                        if d.special_view() || !(d.v.contains_note(path) || d.v.movable_entry(path))
                        {
                            return Err("Rename unavailable for this entry or view");
                        }
                        if d.selection.files.len() > 1
                            && (!d.selection.files.contains(path)
                                || !d.enabled(&Cmd::MoveTreeFiles)
                                || d.selection.files.iter().any(|p| {
                                    !tree_selection::selectable(&d.v, p, &d.collapsed)
                                }))
                        {
                            return Err(
                                "Select a movable group including this row, or clear selection first",
                            );
                        }
                        let group =
                            (d.selection.files.len() > 1).then(|| d.selection.files.clone());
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
                        d.review_window_entry(path.into(), group, destination, w, cx);
                        if d.rename.is_none() {
                            return Err("Could not start rename");
                        }
                    }
                    "openRight" | "openDown" if d.v.contains_note(path) => {
                        d.note_in_split(path, op == "openDown", w, cx)
                            .map_err(|_| "Cannot open a group. Finish edits or wait for the note.")?;
                        d.selection = Default::default();
                    }
                    "openDuplicate" if d.v.contains_note(path) => {
                        d.new_note_tab(path.to_owned(), w, cx)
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
                            d.selection.set_anchor_if_missing(d.tree_cursor.clone().unwrap_or_else(|| path.to_owned()));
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
    pub(crate) fn tree_record(&self, index: usize, path: &str, collapsed: bool) -> Value {
        let folder = path.ends_with('/');
        let kind = if folder {
            "folder"
        } else if self.v.contains_note(path) {
            "note"
        } else if self.v.is_board(path) {
            "canvas"
        } else if self.v.is_base(path) {
            "base"
        } else {
            "attachment"
        };
        let entry = crate::tree_style::Entry::new(path, kind == "note");
        json!({
            "index":index, "path":path, "kind":kind,
            "label":entry.label,"extensionBadge":entry.extension,
            "canCopyAbsolute":self.v.tree_absolute_path(path).is_some(),
            "canCopyUri":kind == "note" && self.v.name().is_some(),
            "depth":entry.depth,
            "collapsed":folder.then_some(collapsed),
            "quickFolder":folder && self.quick_tree_query(path).is_some()
        })
    }
}
