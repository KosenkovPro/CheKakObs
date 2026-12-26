//! MCP operates on the same GPUI editor as keyboard input, including unsaved text.
use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use vault::proposal::Proposal;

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
        self.picker.is_some()
            || self.move_progress.is_some()
            || self.recovery_in_progress()
            || self.proposal.is_some()
            || self.clip.is_some()
            || self.pairing.is_some()
            || self.publish.is_some()
            || self.slides.is_some()
            || self.preferences_window.is_some()
    }

    pub(super) fn mcp_editor(
        &self,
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
            return handle
                .update(cx, |_, other, cx| {
                    if !popout::selected_editor(self, other, cx, id) {
                        return Err("Focus the requested note and close popout dialogs first");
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
        self.mcp_buffer(tab, &tab.e, name, args, w, cx)
    }

    fn mcp_link_buffer(
        &self,
        link: &popout::linked::Linked,
        name: &str,
        args: &Value,
        w: &mut Window,
        cx: &mut App,
    ) -> Reply {
        if !matches!(name, "desktop_editor" | "desktop_select") {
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
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        if (name != "desktop_editor" || offset != 0 || args.get("token").is_some())
            && args["token"] != token
        {
            return Err("Buffer, selection or tab changed. Restart desktop_editor at offset zero.");
        }
        if offset > total {
            return Err("Offset exceeds buffer length");
        }
        let busy = self.mcp_dialog_open();
        let saving = self
            .pending_save
            .as_ref()
            .is_some_and(|p| p.contains(editor.entity_id()));
        let editable = !linked && !busy && !saving && state.is_editable() && tab.conflict.is_none();
        if name == "desktop_editor" {
            let end = (offset + args["limit"].as_u64().unwrap_or(12000) as usize).min(total);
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
                 "offset":offset,"nextOffset":(end<total).then_some(end),"editable":editable,"linked":linked,
                 "saving":saving,"dirty":src.as_ref()!=tab.n.text,"conflict":tab.conflict.is_some(),
                 "selections":ranges,"selectionCount":selections.len()}),
            );
        }
        if busy {
            return Err("Close the current dialog first");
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
            editor.update(cx, |field, cx| {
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
