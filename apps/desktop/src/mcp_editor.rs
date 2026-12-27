//! MCP operates on the same GPUI editor as keyboard input, including unsaved text.
use super::*;
mod folds;
mod table;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use vault::proposal::Proposal;

fn image_size(args: &Value) -> Result<Option<vault::ImageSize>, &'static str> {
    if args.get("width").is_none() && args.get("height").is_none() {
        return Ok(None);
    }
    if args["id"] != "image-size" {
        return Err("Supply width and optional height only for image-size");
    }
    let pixels = |n: &Value| {
        n.as_u64()
            .filter(|v| (1..=16384).contains(v))
            .map(|v| v as u32)
            .ok_or("Expected integer pixels from 1 to 16384")
    };
    Ok(Some(vault::ImageSize::Set(
        pixels(&args["width"])?,
        args.get("height").map(pixels).transpose()?,
    )))
}

impl Desk {
    pub(super) fn mcp_dialog_open(&self) -> bool {
        self.rename.is_some() || self.mcp_other_dialog_open()
    }

    pub(crate) fn mcp_other_dialog_open(&self) -> bool {
        self.review.is_some()
            || self.history.is_some()
            || self.trash.is_some()
            || self.drafts.is_some()
            || self.deleting.is_some()
            || self.mcp_background_busy()
    }

    pub(crate) fn mcp_background_busy(&self) -> bool {
        self.mark_edit.is_some() || self.mcp_background_except_marks()
    }

    pub(crate) fn mcp_background_except_marks(&self) -> bool {
        self.manager.is_some() || self.mcp_background_except_forms()
    }

    pub(crate) fn mcp_background_except_forms(&self) -> bool {
        self.clip.is_some() || self.mcp_background_except_clip()
    }

    pub(crate) fn mcp_background_except_clip(&self) -> bool {
        self.picker.is_some()
            || self.move_progress.is_some()
            || self.recovery_in_progress()
            || self.proposal.is_some()
            || self.pairing.is_some()
            || self.publish.is_some()
            || self.slides.is_some()
            || self.preferences_window.is_some()
    }

    pub(super) fn mcp_editor(
        &mut self,
        name: &str,
        args: &Value,
        hit: Option<&tab_search::Hit>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if let Some((window, index, id)) = hit.and_then(|h| h.selected_link(self)) {
            if let Some(handle) = window {
                let link = self
                    .window_rows
                    .get(&handle.window_id())
                    .and_then(|row| row.links.get(&index))
                    .filter(|l| l.source == id)
                    .ok_or("Linked tab closed")?;
                return handle
                    .update(cx, |_, other, cx| {
                        if !popout::selected_link_editor(self, other, cx, index) {
                            return Err("Focus the linked tab and close dialogs first");
                        }
                        self.mcp_link_buffer(link, name, args, other, cx)
                    })
                    .map_err(|_| "Linked window closed")?;
            }
            return self.mcp_link_buffer(
                self.selected_link(false).ok_or("Linked tab closed")?,
                name,
                args,
                w,
                cx,
            );
        }
        if hit.is_none()
            && self.graph.is_none()
            && let Some(link) = self.selected_link(false)
        {
            return self.mcp_link_buffer(link, name, args, w, cx);
        }
        if let Some((handle, id)) = hit.and_then(|h| h.popout_editor()) {
            let tab = self
                .tabs
                .iter()
                .find(|t| t.e.entity_id() == id && t.in_window(handle) && !t.opening)
                .ok_or("Window editor unavailable")?;
            let owner = cx.weak_entity();
            return handle
                .update(cx, |_, other, cx| {
                    if !popout::selected_editor(self, other, cx, id) {
                        return Err("Focus the requested note and close popout dialogs first");
                    }
                    if name == "desktop_editor_command" {
                        self.mcp_buffer(tab, &tab.e, name, args, other, cx)?;
                        let request = args.clone();
                        // The main Desk is borrowed during the window update.
                        // Recheck the target and token after that borrow ends.
                        other.defer(cx, move |w, cx| {
                            let _ = owner.update(cx, |desk, cx| {
                                if popout::selected_editor(desk, w, cx, id) {
                                    let _ = desk.mcp_editor_command(id, &request, w, cx);
                                }
                            });
                        });
                        return Ok(json!({"dispatched":true,"deferred":true,"id":args["id"]}));
                    }
                    self.mcp_buffer(tab, &tab.e, name, args, other, cx)
                })
                .map_err(|_| "Editor window closed")?;
        }
        let tab = self.tabs.get(self.active).ok_or("No active note")?;
        if self.special_view()
            || self.graph.is_some()
            || self.preview()
            || tab.opening
            || hit.is_some_and(|h| !h.main_editor(tab.e.entity_id()))
        {
            return Err("Focus the requested Markdown editor first");
        }
        if name == "desktop_editor_command" {
            if tab.popout.is_some() {
                return Err("Supply the detached editor view");
            }
            return self.mcp_editor_command(tab.e.entity_id(), args, w, cx);
        }
        self.mcp_buffer(tab, &tab.e, name, args, w, cx)
    }

    fn mcp_editor_command(
        &mut self,
        id: EntityId,
        args: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let tab = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == id)
            .ok_or("Editor closed")?;
        let command = hotkeys::COMMANDS
            .iter()
            .find(|c| args["id"] == c.id)
            .ok_or("Unknown command")?;
        self.mcp_buffer(tab, &tab.e, "desktop_editor_command", args, w, cx)?;
        let result = if let Some(size) = image_size(args)? {
            self.format_note(id, &Cmd::ResizeImage(size), w, cx)
        } else if let Cmd::PasteText(as_link) = command.action() {
            let value = args["text"].as_str().ok_or("Supply text for paste")?;
            self.paste_note_text(id, value, as_link, w, cx)
        } else {
            self.format_note(id, &command.action(), w, cx)
        };
        result.map_err(|message| {
            self.status = message;
            cx.notify();
            "Command unavailable at this position. Refresh desktop_editor"
        })?;
        Ok(json!({"dispatched":true,"id":command.id}))
    }

    fn mcp_link_buffer(
        &self,
        link: &popout::linked::Linked,
        name: &str,
        args: &Value,
        w: &mut Window,
        cx: &mut App,
    ) -> Reply {
        if !matches!(
            name,
            "desktop_editor"
                | "desktop_select"
                | "desktop_go_to_line"
                | "desktop_folds"
                | "desktop_fold_control"
                | "desktop_table"
                | "desktop_table_control"
        ) {
            return Err(
                "Use desktop_execute id read to edit here, then refresh desktop_views and desktop_editor",
            );
        }
        let (_, editor) = self
            .linked_input(link, cx)
            .map_err(|_| "Wait for linked view to synchronize")?;
        let tab = self.link_source(link.source).ok_or("Source unavailable")?;
        self.mcp_buffer(tab, &editor, name, args, w, cx)
    }

    fn mcp_buffer(
        &self,
        tab: &Tab,
        editor: &Entity<EditorState>,
        name: &str,
        args: &Value,
        w: &mut Window,
        cx: &mut App,
    ) -> Reply {
        let linked = editor != &tab.e;
        let state = editor.read(cx);
        if state.is_composing() {
            return Err("Finish IME composition first");
        }
        let src = state.value();
        let rope = state.text();
        let total = rope.len_chars();
        let mut selections = state.selections();
        let mut hash = Sha256::new();
        hash.update(format!(
            "{:?}/{:?}",
            w.window_handle().window_id(),
            editor.entity_id()
        ));
        if !linked && tab.popout.is_none() {
            hash.update(format!("{:p}", Arc::as_ptr(&self.main_links[0].group)));
        }
        hash.update(tab.picture_paste.sequence.to_le_bytes());
        hash.update(self.workspace.attachment_folder.as_bytes());
        hash.update([0]);
        hash.update(format!("{:?}", self.workspace.links));
        hash.update(tab.n.path.as_bytes());
        hash.update([0]);
        hash.update(src.as_bytes());
        hash.update([0]);
        for (range, reversed) in &selections {
            hash.update(range.start.to_le_bytes());
            hash.update(range.end.to_le_bytes());
            hash.update([*reversed as u8]);
        }
        let token = hash
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        if matches!(name, "desktop_folds" | "desktop_fold_control") {
            return folds::request(editor, &token, name, args, self.mcp_dialog_open(), w, cx);
        }
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        if (!matches!(name, "desktop_editor" | "desktop_table")
            || offset != 0
            || args.get("token").is_some()
            || args.get("itemOffset").is_some())
            && args["token"] != token
        {
            return Err("Buffer, selection or tab changed. Restart desktop_editor at offset zero.");
        }
        if !matches!(name, "desktop_table" | "desktop_table_control") && offset > total {
            return Err("Offset exceeds buffer length");
        }
        let busy = self.mcp_dialog_open();
        let saving = self
            .pending_save
            .as_ref()
            .is_some_and(|p| p.contains(editor.entity_id()));
        let editable = !linked && !busy && !saving && state.is_editable() && tab.conflict.is_none();
        if name == "desktop_editor_command" {
            image_size(args)?;
            if args["id"] == "paste-image" && (tab.picture_paste.pending() || selections.len() != 1)
            {
                return Err(
                    "Wait for the previous picture paste and select a single insertion point",
                );
            }
            let paste = matches!(args["id"].as_str(), Some("paste-plain" | "paste-link"));
            if (paste && args["text"].as_str().is_none_or(str::is_empty))
                || (!paste && args.get("text").is_some())
            {
                return Err("Supply nonempty text only for paste-plain or paste-link");
            }
            if !editable
                || tab.opening
                || cx.has_active_drag()
                || !editor_menu::groups(state, tab.live.in_cell(state))
                    .any(|(_, ids)| ids.iter().any(|id| args["id"] == *id))
            {
                return Err("Editor busy or command unavailable. Refresh desktop_editor");
            }
            return Ok(Value::Null);
        }
        if name == "desktop_table" {
            return table::page(&src, &tab.n.path, &token, editable, args);
        }
        if name == "desktop_table_control" {
            if busy || cx.has_active_drag() {
                return Err("Finish current operation first");
            }
            let writable = editable
                && !tab.opening
                && !matches!(
                    args["operation"].as_str(),
                    Some("select" | "copy" | "export")
                )
                && !self.v.changed(&tab.n.path, &tab.n.rev);
            return table::control(editor, &src, args, writable, w, cx);
        }
        if name == "desktop_editor" {
            let end = (offset + args["limit"].as_u64().unwrap_or(12000) as usize).min(total);
            let (line, column) = status::cursor_position(state);
            let menu = if editable && offset == 0 {
                editor_menu::groups(state, tab.live.in_cell(state))
                    .map(|(title, ids)| json!({"title":title,"ids":ids}))
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            let page = &src[rope.char_to_byte_idx(offset)..rope.char_to_byte_idx(end)];
            let ranges = selections
                .iter()
                .take(256)
                .map(|(range, backwards)| {
                    let start = rope.byte_to_char_idx(range.start);
                    let end = rope.byte_to_char_idx(range.end);
                    let (anchor, head) = if *backwards {
                        (end, start)
                    } else {
                        (start, end)
                    };
                    json!({"anchor":anchor,"head":head})
                })
                .collect::<Vec<_>>();
            return Ok(
                json!({"path":tab.n.path,"token":token,"text":page,"characters":total,
                 "lines":rope.byte_to_line_idx(rope.len(),ropey::LineType::LF)+1,
                 "cursor":{"line":line,"columnUtf16":column},
                 "offset":offset,"nextOffset":(end<total).then_some(end),"editable":editable,"linked":linked,
                 "saving":saving,"dirty":src.as_ref()!=tab.n.text,"conflict":tab.conflict.is_some(),
                 "picturePaste":tab.picture_paste.snapshot(),"menu":menu,"selections":ranges,"selectionCount":selections.len()}),
            );
        }
        if busy {
            return Err("Close the current dialog first");
        }
        if name == "desktop_go_to_line" {
            if cx.has_active_drag() {
                return Err("Finish dragging first");
            }
            let input = args["position"].as_str().ok_or("Expected position")?;
            let target = go_to::Target::new(editor, cx);
            let at = match target.prepare(editor, input, cx) {
                Ok(at) => at,
                Err(message) => return Ok(json!({"state":"refused","message":message})),
            };
            at.apply(editor, w, cx);
            return Ok(json!({"state":"selected","line":at.line,"columnUtf16":at.column}));
        }
        if name == "desktop_select" {
            let position = |key: &str| {
                args[key]
                    .as_u64()
                    .map(|n| n as usize)
                    .filter(|n| *n <= total)
                    .map(|n| rope.char_to_byte_idx(n))
                    .ok_or("Selection outside buffer")
            };
            let anchor = position("anchor")?;
            let head = position("head")?;
            let selection = (anchor.min(head)..anchor.max(head), head < anchor);
            if args["add"] != true {
                selections.clear();
            }
            selections.push(selection);
            let endpoints =
                [anchor, head].map(|byte| rope.byte_to_line_idx(byte, ropey::LineType::LF));
            editor.update(cx, |field, cx| {
                for row in endpoints {
                    field.unfold_at(gpui_component::input::Position::new(row as u32, 0), cx);
                }
                field.focus(w, cx);
                field.set_selections(selections, cx);
            });
        } else {
            if !editable || self.v.changed(&tab.n.path, &tab.n.rev) {
                return Err(
                    "Editor locked, saving or changed on disk. Resolve changes and re-read.",
                );
            }
            match name {
                "desktop_insert_table" => {
                    let [(range, _)] = selections.as_slice() else {
                        return Err("Select one range or empty line");
                    };
                    let edit =
                        match vault::table_from_tsv(&src, range.clone(), args["tsv"].as_str()) {
                            Ok(edit) => edit,
                            Err(message) => {
                                return Ok(json!({"state":"refused","message":message}));
                            }
                        };
                    let result = live_table::apply_edit(editor, &src, edit, w, cx);
                    w.refresh();
                    return Ok(match result {
                        Ok(changed) => json!({"state":if changed{"edited"}else{"unchanged"}}),
                        Err(message) => json!({"state":"refused","message":message}),
                    });
                }
                "desktop_edit" => {
                    let edit = Proposal {
                        format: Proposal::FORMAT.into(),
                        path: tab.n.path.clone(),
                        revision: token.clone(),
                        offset,
                        before: args["before"].as_str().ok_or("Missing before")?.into(),
                        after: args["after"].as_str().ok_or("Missing after")?.into(),
                    };
                    let range = edit.edit_range(&tab.n.path, &token, &src).map_err(
                        |_| "Check exact fragment, LF and offset. YAML edits are forbidden.",
                    )?;
                    if !editor.update(cx, |field, cx| {
                        field.focus(w, cx);
                        field.replace_exact_edit(range, edit.after, w, cx)
                    }) {
                        return Err("The editor refused this range");
                    }
                }
                "desktop_undo" | "desktop_redo" => {
                    use gpui_component::input::{Redo, Undo};
                    editor.update(cx, |field, cx| field.focus(w, cx));
                    if !editor.read(cx).focus_handle(cx).is_focused(w) {
                        return Err("Editor focus unavailable");
                    }
                    if name == "desktop_undo" {
                        w.dispatch_action(Box::new(Undo), cx)
                    } else {
                        w.dispatch_action(Box::new(Redo), cx)
                    }
                }
                _ => return Err("Unknown editor action"),
            }
        }
        w.refresh();
        Ok(json!({"dispatched":true}))
    }
}
