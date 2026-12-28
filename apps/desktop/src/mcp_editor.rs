//! MCP operates on the same GPUI editor as keyboard input, including unsaved text.
use super::*;
mod folds;
mod history;
mod split;
use split::BufferView;
mod spelling;
use self::spelling::spelling_request;
mod table;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use vault::proposal::Proposal;

pub(crate) fn jump_changed(view: &vault::View, editor: &Entity<EditorState>, cx: &App) -> bool {
    editor.read(cx).selections().into_iter()
        .map(|(range, reversed)| (range.start, range.end, reversed))
        .ne(view.selections.iter().copied())
}

fn editor_fragment(src: &str, args: &Value, position: impl Fn(usize) -> usize) -> Reply {
    use vault::FragmentResolution::*;
    let Some(fragment) = args.get("fragment") else {
        return if args.get("fragmentOffset").is_some() {
            Err("Supply fragment with fragmentOffset")
        } else { Ok(Value::Null) };
    };
    let link = fragment.as_str().filter(|s| s.starts_with('#') && !s.chars().any(char::is_control))
        .ok_or("Use a local #heading or #^block fragment")?;
    let offset = args["fragmentOffset"].as_u64().unwrap_or(0) as usize;
    let marker = |row: usize| json!({"line":row+1,"start":position(row)});
    let result = vault::resolve_fragment(src, link);
    if offset != 0 && !matches!(result, DuplicateBlock(_)) {
        return Err("Only duplicate block markers support pagination");
    }
    Ok(match result {
        Found {rows, marker: id} => json!({
            "status":"found", "kind":if id.is_some() {"block"} else {"heading"},
            "line":rows.start+1,"start":position(rows.start),"end":position(rows.end),
            "marker":id.map(marker)
        }),
        DuplicateBlock(rows) => {
            if offset > rows.len() {return Err("Invalid fragmentOffset");}
            let items = rows.iter().skip(offset).take(64).copied().map(marker).collect::<Vec<_>>();
            let next = offset + items.len();
            json!({"status":"duplicateBlock","markers":items,"total":rows.len(),
                "nextFragmentOffset":(next<rows.len()).then_some(next)})
        }
        OrphanBlock(row) => json!({"status":"orphanBlock","marker":marker(row)}),
        Missing => json!({"status":"missing"}),
        Invalid => json!({"status":"invalid"}),
    })
}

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
        self.history_blocks_dialogs() || self.mcp_other_dialog_except_history()
    }

    pub(crate) fn mcp_other_dialog_except_history(&self) -> bool {
        self.mcp_modal_busy() || self.mcp_background_busy()
    }

    fn mcp_modal_busy(&self) -> bool {
        self.review.is_some()
            || self.trash.is_some()
            || self.drafts.is_some()
            || self.deleting.is_some()
    }

    pub(crate) fn mcp_dialog_except_picker(&self) -> bool {
        self.rename.is_some()
            || self.history_blocks_dialogs()
            || self.mcp_modal_busy()
            || self.mark_edit.is_some()
            || self.manager.is_some()
            || self.clip.is_some()
            || self.mcp_background_except_picker()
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
        self.picker.is_some() || self.mcp_background_except_picker()
    }

    fn mcp_background_except_picker(&self) -> bool {
        self.move_progress.is_some()
            || self.recovery_in_progress()
            || self.proposal.is_some()
            || self.pairing.is_some()
            || self.publish.is_some()
            || self.slides.is_some()
            || self.preferences_pending
            || self.preferences_window.is_some()
    }

    fn inspect_slash(&self, tab: &Tab, w: &Window, cx: &App) -> Result<slash::Target, &'static str> {
        if !self.workspace.slash {
            return Err("Slash commands are disabled");
        }
        if self.mcp_dialog_open() || cx.has_active_drag() || tab.opening
            || self.pending_save.as_ref().is_some_and(|p| p.contains(tab.e.entity_id()))
            || self.wiki_popup_open(w)
        {
            return Err("Finish the current operation before opening slash commands");
        }
        let target = slash::Target::capture(tab, w, cx)
            .ok_or("Focus one editable caret at the start or after whitespace outside YAML, comments and code")?;
        if !target.valid(self, tab, cx) {
            return Err("The note changed. Refresh the editor before opening slash commands");
        }
        Ok(target)
    }

    pub(super) fn mcp_slash_target(&self, tab: &Tab, args: &Value, w: &mut Window, cx: &mut App)
        -> Result<slash::Target, &'static str>
    {
        self.mcp_buffer(tab, &tab.e, "desktop_open_slash", args, None, w, cx)?;
        self.inspect_slash(tab, w, cx)
    }

    pub(super) fn mcp_editor(
        &mut self,
        name: &str,
        args: &Value,
        hit: Option<&tab_search::Hit>,
        editor_index: &mut go_to::EditorIndexSession,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let owner = cx.weak_entity();
        let line_jump = name == "desktop_go_to_line" && args["remember"] == true;
        let heading_jump = name == "desktop_editor_command"
            && hotkeys::COMMANDS.iter().find(|c| args["id"] == c.id)
                .is_some_and(|c| editor_menu::heading_jump(&c.action()));
        // Editable heading commands already record their own history in formatting.rs.
        let split_note = hit.and_then(|h| h.visible_split_note(self));
        let split = split_note.or_else(|| hit?.visible_split_link(self));
        if args.get("activate").is_some() {
            if args["activate"] != true { return Err("Omit activate or use true"); }
            let active_link = match hit {
                Some(h) => matches!(h.selected_link(self), Some((None, _, _))),
                None => self.graph.is_none() && self.selected_link(false).is_some(),
            };
            let target = split.or_else(|| active_link.then_some(PaneTarget::Active))
                .ok_or("Refresh the visible split or linked view")?;
            return self.activate_split_edit(target, name, args, w, cx);
        }
        if let Some(target) = split {
            if !matches!(name, "desktop_editor" | "desktop_editor_code" | "desktop_editor_headings"
                | "desktop_select" | "desktop_select_many" | "desktop_select_primary" | "desktop_go_to_line"
                | "desktop_folds" | "desktop_fold_control" | "desktop_table" | "desktop_spelling")
                && !(name == "desktop_table_control" && matches!(args["operation"].as_str(),
                    Some("select" | "nextCell" | "previousCell" | "shiftTab" | "copy" | "export")))
                && !(name == "desktop_spelling_control" && args["operation"] == "learn")
            {
                return Err("Focus the group with desktop_focus_view first");
            }
            let (tab, editor, link) = if split_note.is_some() {
                let (tab, pane) = self.split_note(target, cx)?;
                if pane.state.reading { return Err("Switch to edit mode first"); }
                (tab, pane.mirror.clone(), None)
            } else {
                let link = self.pane_link(target).ok_or("Linked tab closed")?;
                let (_, editor) = self.linked_input(link, cx).map_err(|_| "Wait for linked view to synchronize")?;
                (self.link_source(link.source).ok_or("Source unavailable")?, editor, Some(link))
            };
            let origin = if line_jump {
                Some(self.editor_visit(target, cx).ok_or("Wait for pane history to synchronize")?)
            } else { None };
            let mut reply = self.mcp_buffer_for(tab, &editor, name, args, Some(editor_index), None, BufferView::Split(target), w, cx)?;
            if line_jump {
                return Ok(self.finish_editor_jump(target, reply, origin, &editor, cx));
            }
            if matches!(name, "desktop_editor" | "desktop_table") {
                reply["linked"] = json!(link.is_some());
                reply["requiresFocus"] = json!(true);
                self.activation_options(&mut reply, tab, &editor, name, args, link.is_some(), cx);
                if name == "desktop_table" {
                    reply["canEditHere"] = json!(false);
                } else {
                    reply["menu"] = json!([]);
                    if let Some(link) = link {
                        reply["inlinePreview"] = json!(link.inline_preview(cx));
                        reply["liveCallout"] = json!(link.live_callout(cx));
                    } else if let Some(pane) = target.pane(self) {
                        let state = editor.read(cx);
                        reply["inlinePreview"] = json!(pane.live.inline_preview(state));
                        reply["liveCallout"] = json!(pane.live.1.panels.at_cursor(state));
                    }
                }
            }
            return Ok(reply);
        }
        let linked = hit.and_then(|h| h.selected_link(self));
        let remember = line_jump || heading_jump;
        if let Some((Some(handle), index, id)) = linked {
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
                    if remember {
                        let editor = link.editor().ok_or("Linked editor unavailable")?;
                        return popout::editor_jump(self, &editor, other, cx, |w, cx| {
                            self.mcp_link_buffer(owner.clone(),link, name, args, editor_index, w, cx)
                        });
                    }
                    self.mcp_link_buffer(owner.clone(),link, name, args, editor_index, other, cx)
                })
                .map_err(|_| "Linked window closed")?;
        }
        if linked.is_some()
            || (hit.is_none() && self.graph.is_none() && self.selected_link(false).is_some())
        {
            let link = self.selected_link(false).ok_or("Linked tab closed")?;
            if !remember {
                return self.mcp_link_buffer(owner.clone(),link, name, args, editor_index, w, cx);
            }
            let editor = link.editor().ok_or("Linked editor unavailable")?;
            let origin = self.visit(cx);
            let reply = self.mcp_link_buffer(owner.clone(),link, name, args, editor_index, w, cx)?;
            return Ok(self.finish_editor_jump(PaneTarget::Active, reply, origin, &editor, cx));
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
                    if matches!(name, "desktop_undo" | "desktop_redo") {
                        self.mcp_buffer(tab, &tab.e, name, args, None, other, cx)?;
                        let undo = name == "desktop_undo";
                        let request = args.clone();
                        other.defer(cx, move |w, cx| {
                            let _ = owner.update(cx, |desk, cx| {
                                if popout::selected_editor(desk, w, cx, id) {
                                    let _ = desk.mcp_history(id, undo, &request, BufferView::Current, w, cx);
                                }
                            });
                        });
                        return Ok(json!({"dispatched":true,"deferred":true}));
                    }
                    if name == "desktop_editor_command" {
                        self.mcp_buffer(tab, &tab.e, name, args, Some(editor_index), other, cx)?;
                        let request = args.clone();
                        // The main Desk is borrowed during the window update.
                        // Recheck the target and token after that borrow ends.
                        other.defer(cx, move |w, cx| {
                            let _ = owner.update(cx, |desk, cx| {
                                if popout::selected_editor(desk, w, cx, id) {
                                    let _ = desk.mcp_editor_command(id, &request, BufferView::Current, w, cx);
                                }
                            });
                        });
                        return Ok(json!({"dispatched":true,"deferred":true,"id":args["id"]}));
                    }
                    if line_jump {
                        return popout::editor_jump(self, &tab.e, other, cx, |w, cx| {
                            self.mcp_buffer(tab, &tab.e, name, args, Some(editor_index), w, cx)
                        });
                    }
                    self.mcp_buffer(tab, &tab.e, name, args, Some(editor_index), other, cx)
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
        if matches!(name, "desktop_undo" | "desktop_redo") {
            if tab.popout.is_some() { return Err("Supply the detached editor view"); }
            return self.mcp_history(tab.e.entity_id(), name == "desktop_undo", args, BufferView::Current, w, cx);
        }
        if name == "desktop_open_slash" {
            if tab.popout.is_some() { return Err("Supply the detached editor view"); }
            let target = self.mcp_slash_target(tab, args, w, cx)?;
            self.dismiss_hover(cx);
            self.start_picker(picker::Mode::Slash(target), w, cx);
            return Ok(json!({"opened":true,"slash":true}));
        }
        if name == "desktop_editor_command" {
            if tab.popout.is_some() {
                return Err("Supply the detached editor view");
            }
            return self.mcp_editor_command(tab.e.entity_id(), args, BufferView::Current, w, cx);
        }
        if line_jump {
            if tab.popout.is_some() {
                return Err("Supply the detached editor view");
            }
            let origin = self.visit(cx);
            let editor = tab.e.clone();
            let reply = self.mcp_buffer(tab, &editor, name, args, Some(editor_index), w, cx)?;
            return Ok(self.finish_editor_jump(PaneTarget::Active, reply, origin, &editor, cx));
        }
        self.mcp_buffer(tab, &tab.e, name, args, Some(editor_index), w, cx)
    }

    fn finish_editor_jump(
        &mut self,
        target: PaneTarget,
        mut reply: Value,
        origin: Option<vault::Visit>,
        editor: &Entity<EditorState>,
        cx: &mut Context<Self>,
    ) -> Value {
        reply["historyRecorded"] = json!(false);
        if let Some(old) = origin {
            let moved = match &old {
                vault::Visit::At(view) | vault::Visit::Linked { view, .. } =>
                    jump_changed(view, editor, cx),
                vault::Visit::Path(_) => false,
            };
            if moved {
                if let Some(pane) = target.pane_mut(self) {
                    pane.state.back.push(old);
                    pane.state.ahead.clear();
                } else if target == PaneTarget::Active {
                    self.back.push(old);
                    self.ahead.clear();
                } else {
                    return reply;
                }
                cx.notify();
            }
            reply["historyRecorded"] = json!(moved);
        }
        reply
    }

    fn mcp_editor_command(
        &mut self,
        id: EntityId,
        args: &Value,
        view: BufferView,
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
        self.mcp_buffer_for(tab, &tab.e, "desktop_editor_command", args, None, None, view, w, cx)?;
        let result = if let Some(size) = image_size(args)? {
            self.format_note(id, &Cmd::ResizeImage(size), w, cx)
        } else if matches!(command.action(), Cmd::PasteLines) {
            let value = args["text"].as_str().ok_or("Supply text for paste")?;
            self.paste_note_lines(id, value, w, cx)
        } else if matches!(command.action(), Cmd::PasteHtml) {
            let html = args["text"].as_str().ok_or("Supply HTML for paste")?;
            let paste = vault::web::html_to_markdown(html)
                .map_err(|_| "Supply supported HTML up to 1 MiB with visible text")?;
            self.apply_html_paste(id, paste, w, cx)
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
        owner: WeakEntity<Desk>,
        link: &popout::linked::Linked,
        name: &str,
        args: &Value,
        editor_index: &mut go_to::EditorIndexSession,
        w: &mut Window,
        cx: &mut App,
    ) -> Reply {
        if !matches!(
            name,
            "desktop_editor"
                | "desktop_editor_command"
                | "desktop_select"
                | "desktop_select_many"
                | "desktop_select_primary"
                | "desktop_go_to_line"
                | "desktop_editor_headings" | "desktop_editor_code"
                | "desktop_spelling" | "desktop_spelling_control"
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
        let view = BufferView::Split(PaneTarget::Active);
        let mut reply = self.mcp_buffer_for(tab, &editor, name, args, Some(editor_index), Some(owner), view, w, cx)?;
        if matches!(name, "desktop_editor" | "desktop_table") {
            self.activation_options(&mut reply, tab, &editor, name, args, true, cx);
        }
        if name == "desktop_editor" {
            reply["inlinePreview"] = json!(link.inline_preview(cx));
            reply["liveCallout"] = json!(link.live_callout(cx));
        }
        Ok(reply)
    }

    fn mcp_buffer(
        &self,
        tab: &Tab,
        editor: &Entity<EditorState>,
        name: &str,
        args: &Value,
        editor_index: Option<&mut go_to::EditorIndexSession>,
        w: &mut Window,
        cx: &mut App,
    ) -> Reply {
        self.mcp_buffer_for(tab,editor,name,args,editor_index,None,BufferView::Current,w,cx)
    }

    fn mcp_buffer_for(
        &self,
        tab: &Tab,
        editor: &Entity<EditorState>,
        name: &str,
        args: &Value,
        editor_index: Option<&mut go_to::EditorIndexSession>,
        owner: Option<WeakEntity<Desk>>,
        view: BufferView,
        w: &mut Window,
        cx: &mut App,
    ) -> Reply {
        let background = match view {
            BufferView::Split(PaneTarget::Active) => None,
            BufferView::Split(pane) | BufferView::Before(pane) => Some(pane),
            _ => None,
        };
        let linked = editor != &tab.e;
        let state = editor.read(cx);
        if state.is_composing() {
            return Err("Finish IME composition first");
        }
        let src = state.value();
        let rope = state.text();
        let total = rope.len_chars();
        let mut selections = state.selections();
        let picker = if linked { None } else { table_size::Picker::current(tab,w,cx) };
        let mut hash = Sha256::new();
        let size = picker.as_ref().map(|view| {
            let p = view.read(cx);
            let valid = p.matches(self,tab,cx);
            hash.update(format!("table-size/{:?}/{}/{}/{valid}",view.entity_id(),p.rows,p.columns));
            (p.rows,p.columns,valid)
        });
        if size.is_some() && !matches!(name, "desktop_editor" | "desktop_insert_table") {
            return Err("Confirm or cancel the open table size picker with desktop_insert_table");
        }
        let identity = match view {
            BufferView::After { editor, .. } => editor,
            _ => editor.entity_id(),
        };
        hash.update(format!("{:?}/{:?}", w.window_handle().window_id(), identity));
        let split_token = !matches!(view, BufferView::Current);
        if split_token {
            let active_origin = matches!(view, BufferView::Split(PaneTarget::Active)
                | BufferView::Before(PaneTarget::Active) | BufferView::After { active_origin: true, .. });
            hash.update([u8::from(active_origin)]);
            let group = if self.has_window(w.window_handle()) {
                &self.window_rows.get(&w.window_handle().window_id()).ok_or("Window closed")?.group
            } else { match background {
                Some(PaneTarget::Active) => &self.main_links[0].group,
                Some(PaneTarget::Secondary) => &self.main_links[1].group,
                Some(target) => &target.pane(self).ok_or("Group closed")?.branch_links.group,
                None => &self.main_links[0].group,
            }};
            hash.update(format!("split/{:?}/{:p}/", tab.e.entity_id(), Arc::as_ptr(group)));
        } else if !linked && tab.popout.is_none() {
            hash.update(format!("{:p}", Arc::as_ptr(&self.main_links[0].group)));
        }
        // An identical draft can have different undo steps after branching.
        // Split views expose the canonical writer's history, never mirror updates.
        let history = !linked || split_token;
        let (revision, undo_steps, redo_steps) = if history {
            tab.e.read(cx).editor_history()
        } else { (0, 0, 0) };
        hash.update(revision.to_le_bytes());
        hash.update(undo_steps.to_le_bytes());
        hash.update(redo_steps.to_le_bytes());
        let [paired_undo, paired_redo] = [true, false].map(|undo| {
            if !history { return None; }
            let (key, pair) = self.paired_step(tab, undo, cx)?;
            hash.update(format!("paired/{undo}/{:p}/", key.as_ptr()));
            hash.update(pair.target().as_bytes());
            hash.update([0]);
            Some(pair.target())
        });
        let can_split_fence = if split_token {
            matches!(selections.as_slice(), [(r, _)] if r.is_empty()
                && tab.e.read(cx).can_split_markdown_fence_at(r.start))
        } else {
            !linked && state.can_split_markdown_fence()
        };
        hash.update([self.workspace.convert_html() as u8]);
        hash.update([self.workspace.pair_markdown() as u8, self.workspace.auto_surround as u8, can_split_fence as u8]);
        hash.update(tab.picture_paste.sequence.to_le_bytes());
        hash.update(self.workspace.attachment_folder.as_bytes());
        hash.update([0]);
        hash.update(format!("{:?}", self.workspace.links));
        hash.update(tab.n.path.as_bytes());
        hash.update([0]);
        hash.update(tab.n.rev.as_bytes());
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
        if matches!(name, "desktop_spelling" | "desktop_spelling_control") {
            return spelling_request(self,tab,editor,&token,name,args,view,w,cx);
        }
        if matches!(name, "desktop_folds" | "desktop_fold_control") {
            let properties = if !self.workspace.live
                || self.workspace.live_property_display() != vault::PropertyDisplay::Visible {
                None
            } else if let Some(pane) = background.and_then(|p| p.pane(self)).filter(|p| p.mirror == *editor) {
                self.live_views().find(|v| v.e == editor && v.property_form_rows(cx).is_some())
                    .map(|v| folds::Form::Pane(v, &pane.live.1))
            } else if linked {
                self.mirror_for(editor).and_then(|link| link.property_form(cx)).map(folds::Form::Mirror)
            } else {
                tab.surface().property_form_rows(cx).map(|_| folds::Form::Writer(tab))
            };
            let restoring = self.restoring_editor_folds(editor);
            return folds::request(
                editor, properties, background.is_none(), restoring, self.deferred_editor_folds(editor,cx), self.yaml_fold_end(editor, cx), self.editor_indent_folds(editor, cx), self.editor_sections(editor, cx), self.workspace.live, self.workspace.folding(), &token, name, args,
                self.mcp_dialog_open(), w, cx,
            );
        }
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let selection_offset = args["selectionOffset"].as_u64().unwrap_or(0) as usize;
        if (!matches!(name, "desktop_editor" | "desktop_table")
            || offset != 0
            || selection_offset != 0
            || args.get("token").is_some()
            || args.get("itemOffset").is_some())
            && args["token"] != token
        {
            return Err("Buffer, selection or tab changed. Restart desktop_editor at offset zero.");
        }
        if matches!(name, "desktop_undo" | "desktop_redo") {
            let undo = name == "desktop_undo";
            if !history || !self.split_edit_available(tab, cx) || cx.has_active_drag()
                || self.v.changed(&tab.n.path, &tab.n.rev) {
                return Err("Editor busy or changed. Refresh desktop_editor");
            }
            if (if undo { undo_steps } else { redo_steps }) == 0 {
                return Err("No committed step in this editor. Refresh desktop_editor");
            }
            self.paired_history_destination(tab, undo, cx)
                .map_err(|_| "Paired link history unavailable. Check both notes and refresh desktop_editor.")?;
            return Ok(Value::Null);
        }
        if matches!(view, BufferView::Before(_)) {
            if name == "desktop_type_marker" && args["key"] == "Enter" && !can_split_fence {
                return Err("Place one caret inside an auto-closed Markdown fence");
            }
            if name == "desktop_open_slash" && (!self.workspace.slash || self.wiki_popup_open(w)
                || !matches!(selections.as_slice(), [(r, _)] if r.is_empty() && vault::slash_position(&src, r.start))) {
                return Err("Enable slash commands and place one caret at a valid position");
            }
            // Never mutate the inactive editor during the first validation.
            return Ok(Value::Null);
        }
        if name == "desktop_open_slash" {
            // Validate the same buffer, selections, window and revision as desktop_editor.
            // The caller captures the caret before releasing the window.
            return Ok(Value::Null);
        }
        if matches!(name, "desktop_editor_headings" | "desktop_editor_code") {
            editor_index.ok_or("Missing editor index session")?.prepare(editor, rope, token);
            return Ok(Value::Null);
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
            let paste = matches!(args["id"].as_str(), Some("paste-html" | "paste-plain" | "paste-link" | "paste-lines"));
            if (paste && args["text"].as_str().is_none_or(str::is_empty))
                || (!paste && args.get("text").is_some())
            {
                return Err("Supply nonempty text only for paste-html, paste-plain, paste-lines or paste-link");
            }
            if linked {
                if busy || tab.picture_paste.pending()
                    || !editor_menu::linked_groups(self.appearance.language)
                        .any(|(_, ids)| ids.iter().any(|id| args["id"] == *id))
                    || self.v.changed(&tab.n.path, &tab.n.rev)
                {
                    return Err("Linked command unavailable. Refresh desktop_editor");
                }
                let command = hotkeys::COMMANDS.iter().find(|c| args["id"] == c.id)
                    .ok_or("Unknown command")?;
                let link=self.mirror_for(editor).ok_or("Linked editor unavailable")?;
                self.linked_editor_action(link, &command.action(), w, cx)
                    .map_err(|_| "Check selection, footnote, occurrences, heading direction or code block contents")?;
                return Ok(json!({"dispatched":true,"id":args["id"]}));
            }
            if !editable
                || tab.opening
                || cx.has_active_drag()
                || !editor_menu::groups(self.appearance.language, state, tab.live.in_cell(state), editor_menu::callouts(state).is_some(),
                    [paired_undo.is_some(), paired_redo.is_some()])
                    .any(|(_, ids)| ids.iter().any(|id| args["id"] == *id))
            {
                return Err("Editor busy or command unavailable. Refresh desktop_editor");
            }
            return Ok(Value::Null);
        }
        if name == "desktop_table" {
            let selection = (selections.len() == 1).then(|| &selections[0]);
            let include_styles = match args.get("includeStyles") {
                None => false,
                Some(Value::Bool(value)) => *value,
                _ => return Err("Expected boolean includeStyles"),
            };
            let mut page = table::page(&src, &tab.n.path, &token, editable, selection, args)?;
            page["linked"] = json!(linked);
            page["canEditHere"] = json!(linked && !busy && !self.jump_busy(cx) && !cx.has_active_drag()
                && self.workspace.live && tab.e.read(cx).is_editable() && !tab.picture_paste.pending()
                && self.mirror_for(editor).is_some_and(|link| link.inline_preview(cx)==Some(true)));
            if include_styles {
                page["styles"] = table::styles(self.appearance.light, &self.appearance.theme_colors);
            }
            return Ok(page);
        }
        if name == "desktop_table_control" {
            if busy || cx.has_active_drag() {
                return Err("Finish current operation first");
            }
            let transfer = owner.filter(|_| linked && self.workspace.live && tab.e.read(cx).is_editable()
                && !tab.picture_paste.pending() && self.mirror_for(editor).is_some_and(|link| link.inline_preview(cx)==Some(true)));
            let writable = (editable || transfer.is_some())
                && !tab.opening
                && !matches!(
                    args["operation"].as_str(),
                    Some("select" | "copy" | "export" | "nextCell" | "previousCell" | "shiftTab")
                )
                && !self.v.changed(&tab.n.path, &tab.n.rev);
            return table::control(editor, &src, args, writable, linked, background.is_none(), transfer.map(|owner|(self,owner)), w, cx);
        }
        if name == "desktop_editor" {
            let fragment = editor_fragment(&src, args, |line| {
                let lf = ropey::LineType::LF;
                if line > rope.byte_to_line_idx(rope.len(), lf) {
                    total
                } else {
                    rope.byte_to_char_idx(rope.line_to_byte_idx(line, lf))
                }
            })?;
            let end = (offset + args["limit"].as_u64().unwrap_or(12000) as usize).min(total);
            let slash = (args["inspectSlash"] == true).then(|| {
                let reason = if split_token {
                    if !self.workspace.slash || self.wiki_popup_open(w) ||
                        !self.split_edit_available(tab, cx) || cx.has_active_drag()
                        || !matches!(selections.as_slice(), [(r, _)] if r.is_empty() && vault::slash_position(&src, r.start)) {
                        Some("Enable slash commands and place one caret at a valid position")
                    } else { None }
                } else if linked {
                    Some("Switch to the source editor first")
                } else if size.is_some() {
                    Some("Close the table size picker first")
                } else if tab.popout.is_some() && !tab.in_window(w.window_handle()) {
                    Some("Supply the detached editor view")
                } else {
                    self.inspect_slash(tab, w, cx).err()
                };
                json!({"enabled":self.workspace.slash,"available":reason.is_none(),"reason":reason})
            });
            let cursor = status::cursor_snapshot(state);
            let callouts = if editable && offset == 0 { editor_menu::callouts(state) } else { None };
            let menu = if editable && offset == 0 {
                editor_menu::groups(self.appearance.language, state, tab.live.in_cell(state), callouts.is_some(),
                    [paired_undo.is_some(), paired_redo.is_some()])
                    .map(|(title, ids)| json!({"title":title,"ids":ids}))
                    .collect::<Vec<_>>()
            } else if linked && !busy && !tab.picture_paste.pending() && offset == 0 {
                editor_menu::linked_groups(self.appearance.language)
                    .map(|(title, ids)| json!({"title":title,"ids":ids})).collect()
            } else {
                Vec::new()
            };
            let page = &src[rope.char_to_byte_idx(offset)..rope.char_to_byte_idx(end)];
            if selection_offset > selections.len() {
                return Err("Selection offset exceeds selection count");
            }
            let ranges = selections
                .iter()
                .skip(selection_offset)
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
            let next_selection = selection_offset + ranges.len();
            return Ok(
                json!({"path":tab.n.path,"token":token,"text":page,"fragment":fragment,
                 "inlinePreview":if linked {None} else {tab.live.inline_preview(state)},
                 "liveCallout":if linked {None} else {tab.live.1.panels.at_cursor(state)},
                 "spellcheck":self.workspace.spellcheck,
                 "spellcheckLanguages":self.workspace.spelling_languages.key(),
                 "spellingReady":self.workspace.spellcheck && state.checked_spelling().is_some(),
                 "foldHeading":self.workspace.folding().headings,
                 "foldIndent":self.workspace.folding().indents,
                 "smartLists":self.workspace.smart_lists_enabled(),
                 "autoConvertHtml":self.workspace.convert_html(),
                 "canSplitFence":(editable || split_token) && can_split_fence,
                 "autoPairMarkdown":self.workspace.pair_markdown(),"autoSurround":self.workspace.auto_surround,
                 "undoSteps":undo_steps,"redoSteps":redo_steps,
                 "pairedUndoDestination":paired_undo,"pairedRedoDestination":paired_redo,
                 "selectionOffset":selection_offset,"nextSelectionOffset":(next_selection<selections.len()).then_some(next_selection),"characters":total,
                 "lines":rope.byte_to_line_idx(rope.len(),ropey::LineType::LF)+1,
                 "cursor":cursor,"slash":slash,"callouts":callouts,
                 "offset":offset,"nextOffset":(end<total).then_some(end),"editable":editable,"linked":linked,
                 "saving":saving,"save":self.save_snapshot(tab,cx),"dirty":src.as_ref()!=tab.n.text,"conflict":tab.conflict.is_some(),
                 "tablePicker":size.map(|(rows,columns,valid)|json!({"rows":rows,"columns":columns,"valid":valid})),
                 "picturePaste":tab.picture_paste.snapshot(),"menu":menu,"selections":ranges,"selectionCount":selections.len()}),
            );
        }
        if name == "desktop_insert_table" && args.get("cancel").is_some() {
            if args["cancel"] != true || ["tsv","rows","columns"].iter().any(|k|args.get(*k).is_some()) {
                return Err("Use cancel=true without dimensions or tsv");
            }
            picker.ok_or("No table size picker in this editor")?.update(cx,|p,cx|p.close(w,cx));
            return Ok(json!({"state":"cancelled"}));
        }
        if busy {
            return Err("Close the current dialog first");
        }
        if name == "desktop_select_primary" {
            if cx.has_active_drag() || tab.opening || tab.picture_paste.pending() {
                return Err("Wait for the current editor operation to finish");
            }
            let index = args["index"].as_u64()
                .filter(|&i| i < selections.len() as u64)
                .ok_or("Selection index outside current set")? as usize;
            status::activate_position(editor, index, background.is_none(), w, cx)?;
            return Ok(json!({"state":"selected","cursor":status::cursor_snapshot(editor.read(cx))}));
        }
        if name == "desktop_go_to_line" {
            if cx.has_active_drag() {
                return Err("Finish dragging first");
            }
            let input = args["position"].as_str().ok_or("Expected position")?;
            let target = go_to::Target::new(editor, cx);
            let at = match target.prepare(editor, input, 0, cx) {
                Ok(at) => at,
                Err(message) => return Ok(json!({"state":"refused","message":message})),
            };
            at.apply_in_view(editor, background.is_none(), w, cx);
            return Ok(json!({"state":"selected","line":at.line,"columnUtf16":at.column}));
        }
        if matches!(name, "desktop_select" | "desktop_select_many") {
            if cx.has_active_drag() || tab.opening || tab.picture_paste.pending() {
                return Err("Wait for the current editor operation to finish");
            }
            let position = |value: &Value| {
                value.as_u64()
                    .filter(|n| *n <= total as u64)
                    .map(|n| rope.char_to_byte_idx(n as usize))
                    .ok_or("Selection outside buffer")
            };
            let many = name == "desktop_select_many";
            let (anchors, heads) = if many {
                let anchors = args["anchors"].as_array().ok_or("Expected anchors")?;
                let heads = args["heads"].as_array().ok_or("Expected heads")?;
                if !(1..=4096).contains(&anchors.len()) || anchors.len() != heads.len() {
                    return Err("Expected 1 to 4096 anchor/head pairs");
                }
                (anchors.as_slice(), heads.as_slice())
            } else {
                (std::slice::from_ref(&args["anchor"]), std::slice::from_ref(&args["head"]))
            };
            if many || args["add"] != true {
                selections.clear();
            }
            let first_new = selections.len();
            for (anchor, head) in anchors.iter().zip(heads) {
                let (anchor, head) = (position(anchor)?, position(head)?);
                selections.push((anchor.min(head)..anchor.max(head), head < anchor));
            }
            if many {
                let mut ordered: Vec<_> = selections.iter().map(|(range, _)| range).collect();
                ordered.sort_by_key(|range| range.start);
                if ordered.windows(2).any(|pair| pair[0].end >= pair[1].start) {
                    return Err("Selections must not overlap or touch");
                }
            }
            editor.update(cx, |field, cx| {
                groups::reveal_selections(field, selections[first_new..].iter().map(|(r, _)| r), cx);
                if background.is_none() { field.focus(w, cx); }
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
                    if tab.opening || cx.has_active_drag() || size.is_some_and(|(_,_,valid)| !valid) {
                        return Err("Wait for the editor or cancel the stale table size picker");
                    }
                    let dimensions = if args.get("rows").is_some() || args.get("columns").is_some() {
                        let dimension = |key: &str| args[key].as_u64()
                            .filter(|n| (1..=64).contains(n))
                            .map(|n| n as usize)
                            .ok_or("Supply both rows and columns in 1..64");
                        Some((dimension("rows")?,dimension("columns")?))
                    } else {
                        size.map(|(rows,columns,_)|(rows,columns))
                    };
                    let edit = if let Some((rows,columns)) = dimensions {
                        if args.get("tsv").is_some() {
                            return Err("Choose dimensions or TSV. Cancel any open table picker before importing TSV");
                        }
                        vault::edit_table(&src,&selections,vault::TableAction::InsertSized(rows,columns))
                    } else {
                        let tsv = args.get("tsv").map(|v|v.as_str().ok_or("Expected TSV text")).transpose()?;
                        vault::table_from_tsv(&src, range.clone(), tsv)
                    };
                    let edit = match edit {
                        Ok(edit) => edit,
                        Err(message) => return Ok(json!({"state":"refused","message":message})),
                    };
                    let result = live_table::apply_edit(editor, &src, edit, w, cx);
                    if result.is_ok() && let Some(view) = picker {
                        view.update(cx, |p,cx| p.close(w,cx));
                    }
                    w.refresh();
                    return Ok(match result {
                        Ok(changed) => json!({"state":if changed{"edited"}else{"unchanged"}}),
                        Err(message) => json!({"state":"refused","message":message}),
                    });
                }
                "desktop_drop_text" => {
                    let at = args["offset"].as_u64().and_then(|n|usize::try_from(n).ok())
                        .filter(|&n|n<=total).map(|n|rope.char_to_byte_idx(n)).ok_or("Specify a character offset")?;
                    if tab.opening || tab.picture_paste.pending() || cx.has_active_drag()
                        || !state.can_replace_exact_range(&(at..at)) {
                        return Err("Wait for a writable note");
                    }
                    let field = |key:&str| args.get(key).map(|v| v.as_str()
                        .filter(|s|!s.is_empty() && s.len()<=chekakobs_drop::LIMIT && !s.contains('\0'))
                        .map(str::to_owned).ok_or("Expected nonempty text up to 1 MiB")).transpose();
                    let data = chekakobs_drop::Payload {html:field("html")?,plain:field("text")?};
                    if data.html.is_none() && data.plain.is_none() {return Err("Supply text or html");}
                    let edit=crate::drop_text::prepare(&src,at,data,self.workspace.convert_html())
                        .map_err(|_|"Drop refused. Check text, YAML, code and table boundaries.")?;
                    if !edit.body_only(&src) || !editor.update(cx, |e,cx| {
                        e.focus(w,cx);
                        e.replace_exact_selection_edit(edit.range,edit.text,edit.selections,w,cx)
                    }) {return Err("Editor refused the drop");}
                }
                "desktop_type_marker" => {
                    use gpui::EntityInputHandler;
                    let key = args["key"].as_str()
                        .filter(|s| matches!(*s, "*" | "_" | "`" | "~" | "=" | "Enter"))
                        .ok_or("Expected one Markdown marker")?;
                    if tab.opening || cx.has_active_drag() || tab.picture_paste.pending()
                        || selections.is_empty() || selections.len() > 4096
                        || selections.iter().any(|(r, _)| !state.can_replace_exact_range(r))
                    {
                        return Err("Wait for a writable Markdown editor with 1 to 4096 selections");
                    }
                    let start = selections.iter().map(|(r, _)| r.start).min().unwrap();
                    vault::check_body_position(&src, start).map_err(|_| "Cannot edit YAML")?;
                    let caret = selections.len() == 1 && selections[0].0.is_empty();
                    let policy = formatting::surround_policy(&self.workspace);
                    if !caret && (policy.is_none() || selections.iter().any(|(r, _)| r.is_empty())) {
                        return Err("Use one caret or enable surrounding and select text at every position");
                    }
                    let dispatched = editor.update(cx, |field, cx| {
                        field.focus(w, cx);
                        if !field.focus_handle(cx).is_focused(w) || field.selections() != selections {
                            return false;
                        }
                        if key == "Enter" {
                            field.split_markdown_fence(w, cx)
                        } else if caret {
                            field.replace_text_in_range(None, key, w, cx);
                            true
                        } else {
                            field.surround_typed_selections(key.chars().next().unwrap(), policy.unwrap(), w, cx)
                        }
                    });
                    if !dispatched {
                        return Err("Editor refused marker. Check Markdown pairing and selections");
                    }
                }
                "desktop_edit_selections" => {
                    if tab.opening || cx.has_active_drag() || tab.picture_paste.pending() {
                        return Err("Wait for the current editor operation to finish");
                    }
                    let fragments = |key: &str| {
                        args[key].as_array()
                            .filter(|items| items.len() == selections.len() && items.len() <= 4096)
                            .and_then(|items| items.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
                            .ok_or("Supply one string per selection in desktop_editor order")
                    };
                    let edit = vault::proposal::replace_selections(
                        &src, &selections, &fragments("before")?, &fragments("after")?,
                    ).map_err(|_| "Check exact selection texts, LF and replacement size. YAML changes are forbidden.")?;
                    let count = selections.len();
                    if !editor.update(cx, |field, cx| {
                        if field.selections() != selections || field.value().as_ref() != src.as_ref() {
                            return false;
                        }
                        field.focus(w, cx);
                        field.replace_exact_selection_edit(edit.range, edit.text, edit.selections, w, cx)
                    }) {
                        return Err("The editor refused the selection edit");
                    }
                    w.refresh();
                    return Ok(json!({"dispatched":true,"positions":count}));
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
                _ => return Err("Unknown editor action"),
            }
        }
        w.refresh();
        Ok(json!({"dispatched":true}))
    }
}
