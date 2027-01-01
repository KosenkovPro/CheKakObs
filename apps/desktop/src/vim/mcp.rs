//! Accept one parsed modal command, never replay a string of native key events.
use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use vault::proposal::Proposal;

impl State {
    pub(crate) fn hash_state(&self, hash: &mut Sha256, field: &EditorState) {
        let session = field.search_session();
        hash.update(field.search_activation_revision().to_le_bytes());
        hash.update(Sha256::digest(session.query.as_bytes()));
        hash.update([
            session.case_insensitive as u8,
            session.is_whole_word() as u8,
            session.matcher.body_only() as u8,
        ]);
        if let Some(scope) = session.matcher.selection_scope() {
            hash.update([1]);
            hash.update(scope.len().to_le_bytes());
            for range in scope {
                hash.update(range.start.to_le_bytes());
                hash.update(range.end.to_le_bytes());
            }
        } else {
            hash.update([0]);
        }
        if let Some(search) = &self.word_search {
            hash.update([1, search.backward as u8]);
            hash.update(search.activation.to_le_bytes());
            hash.update(Sha256::digest(search.query.as_bytes()));
        } else {
            hash.update([0]);
        }
        hash.update(self.label().as_bytes());
        if let Some(line) = &self.ex {
            line.hash_state(hash);
        }
        self.hash_repeat(hash);
        self.macros.hash(hash);
        if let Some((a, b, lines)) = self.marks.area(field) {
            hash.update([1, lines as u8, (a > b) as u8]);
        } else {
            hash.update([0]);
        }
        for (name, at) in self.marks.visible(field) {
            hash.update([name as u8]);
            hash.update(at.to_le_bytes());
        }
        hash.update([0]);
        hash.update(field.display_map().version().to_le_bytes());
        hash.update(field.row_spacing_revision().to_le_bytes());
        hash.update(field.display_map().candidate_revision().to_le_bytes());
        hash.update(field.display_map().fold_reset().to_le_bytes());
        hash.update(self.half_page.unwrap_or_default().to_le_bytes());
        if let Some((top, height, line)) = field.display_viewport_f64() {
            hash.update([1]);
            for value in [top, height, line, field.content_height_f64()] {
                hash.update(value.to_le_bytes());
            }
        } else {
            hash.update([0]);
        }
        if let Some(column) = self.column {
            hash.update([1, column.tab_size, column.display.is_some() as u8]);
            hash.update(column.pos.to_le_bytes());
            hash.update(column.cell.to_le_bytes());
            hash.update(column.display.unwrap_or_default().to_le_bytes());
        } else {
            hash.update([0]);
        }
        if let Some((movement, text)) = &self.last_find {
            hash.update([*movement as u8, text.len() as u8]);
            hash.update(text.as_bytes());
        } else {
            hash.update([0]);
        }
        if let Some((a, b, lines)) = self.visual {
            hash.update(a.to_le_bytes());
            hash.update(b.to_le_bytes());
            hash.update([lines as u8]);
        }
        hash.update([self.registers.values.len() as u8]);
        for (name, (text, lines)) in self.registers.values.iter() {
            hash.update([*name as u8, *lines as u8]);
            hash.update(Sha256::digest(text.as_bytes()));
        }
    }

    pub(crate) fn details(&self, field: &EditorState, tab_size: u8) -> Value {
        let map = field.display_map();
        let head = self
            .visual
            .map_or(field.cursor().max(field.visible_start()), |(_, h, _)| h);
        let goal = self.column.filter(|c| {
            c.pos == head && c.tab_size == tab_size && c.display.is_none_or(|v| v == map.version())
        });
        json!({
            "mode":if self.ex.is_some(){"command"}else if self.insert {"insert"} else if let Some((_,_,lines))=self.visual {if lines {"visualLine"} else {"visual"}}else{"normal"},
            "pending":self.pending_label(),
            "previousVisual":self.marks.area(field).map(|(a,b,lines)|json!({
                "anchor":field.text().byte_to_char_idx(a),
                "head":field.text().byte_to_char_idx(b),
                "linewise":lines
            })),
            "marks":self.marks.visible(field).map(|(name,at)|json!({
                "name":name,"offset":field.text().byte_to_char_idx(at)
            })).collect::<Vec<_>>(),
            "awaitingRegister":self.registers.awaiting,
            "selectedRegister":self.registers.selected,
            "registers":self.registers.values.iter().map(|(name,(_,lines))|json!({
                "name":name,"kind":if *lines{"line"}else{"character"}
            })).collect::<Vec<_>>(),
            "awaitingCharacter":self.awaiting_literal(),
            "hasRecordedEdit":self.last_edit.is_some(),
            "macros":self.macros.details(),
            "recordingInsert":self.recording.is_some(),
            "hasCharacterSearch":self.last_find.is_some(),
            "searchSource":if self.word_search.as_ref().is_some_and(|s|s.activation==field.search_activation_revision()) {Some("word")} else if !field.search_session().query.is_empty() {Some("editor")} else {None},
            "registerKind":self.registers.read().map(|(_,lines)|if *lines{"line"}else{"character"}),
            "preferredColumn":goal.and_then(|c|(c.cell!=usize::MAX).then_some(c.cell)),
            "columnUnit":"cell","tabSize":tab_size,
            "halfPageRows":self.half_page,
            "foldCandidateCount":field.fold_candidates().len(),
            "foldedCount":map.folded_ranges().len(),
            "columnScope":goal.map(|c|if c.display.is_some() {"display"} else {"source"}),
            "followLineEnd":goal.is_some_and(|c|c.cell==usize::MAX),
        })
    }

    fn planned(
        &self,
        field: &EditorState,
        workspace: &vault::Workspace,
        live: &live::Index,
        command: &str,
    ) -> Result<(Self, Action), &'static str> {
        let mut next = self.clone();
        let source = Source(field, workspace, live);
        if command == "Esc" {
            if next.stale(field) {
                next.reset();
            }
            let action = next.apply(&source, '\x1b', None);
            return Ok((next, action));
        }
        if self.ex.is_some()
            || self.stale(field)
            || self.waiting()
            || field.selection_summary().0 != 1
        {
            return Err("Finish the pending Vim command and use one selection, or use Esc");
        }
        if self.insert || command.len() > 140 || command.contains(char::is_control) {
            return Err("Use Esc to leave INSERT, then supply one Vim command");
        }
        if let Some(text) = command.strip_prefix(':') {
            let action = next
                .ex_command(&source, text)
                .map_err(|error| ex::message(error, vault::UiLanguage::En))?;
            return Ok((next, action));
        }
        let mut keys = command;
        while !keys.is_empty() {
            let action = if next.awaiting_literal() {
                let value = keys;
                keys = "";
                next.apply(&source, '\0', Some(value))
            } else if keys == "<CR>" && next.pending.ends_with('z') {
                keys = "";
                next.apply(&source, '\r', None)
            } else if matches!(keys, "<C-a>" | "<C-x>") {
                let key = if keys == "<C-a>" { '\x01' } else { '\x18' };
                keys = "";
                next.apply(&source, key, None)
            } else if matches!(keys, "<C-d>" | "<C-u>" | "<PageDown>" | "<PageUp>")
                && next.pending.bytes().all(|b| b.is_ascii_digit())
            {
                let key = match keys {
                    "<C-d>" => '\x04',
                    "<C-u>" => '\x15',
                    "<PageDown>" => '\x06',
                    _ => '\x02',
                };
                keys = "";
                next.apply(&source, key, None)
            } else {
                let key = keys.as_bytes()[0];
                if !key.is_ascii_graphic() {
                    return Err("Use an ASCII command followed by one literal character");
                }
                keys = &keys[1..];
                next.apply(&source, key as char, None)
            };
            match action {
                Action::History(_) => return Err("Use desktop_undo or desktop_redo"),
                Action::None if next.waiting() && !keys.is_empty() => continue,
                Action::None => return Err("Incomplete or unsupported Vim command"),
                _ if !keys.is_empty() => return Err("Supply only one Vim command"),
                _ => return Ok((next, action)),
            }
        }
        Err("Missing Vim command")
    }
}

impl Desk {
    pub(crate) fn mcp_vim(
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
        self.mcp_buffer(tab, &tab.e, "desktop_vim", args, None, w, cx)?;
        let command = args["command"].as_str().ok_or("Missing Vim command")?;
        let token = args["token"].as_str().ok_or("Missing token")?;
        let editor = tab.e.clone();
        let field = editor.read(cx);
        let (mut next, action) = tab
            .vim
            .planned(field, &self.workspace, &tab.live, command)?;
        let action = if let Action::Macro(name, count) = action {
            next.play(&editor, &self.workspace, &tab.live, (name, count), w, cx)
                .ok_or("Vim macro unavailable, unsupported or over budget")?
        } else {
            action
        };
        let field = editor.read(cx);
        let edit = matches!(action, Action::Replace(..));
        match action {
            Action::Replace(range, text, at) => {
                let src = field.value();
                let change = Proposal {
                    format: Proposal::FORMAT.into(),
                    path: tab.n.path.clone(),
                    revision: token.into(),
                    offset: field.text().byte_to_char_idx(range.start),
                    before: src
                        .get(range.clone())
                        .ok_or("Invalid Vim range")?
                        .to_owned(),
                    after: text,
                };
                if change.edit_range(&tab.n.path, token, &src).ok() != Some(range.clone()) {
                    return Err(
                        "Vim edit refused. Check YAML, control characters and the 4096 character limit",
                    );
                }
                let confirm = crate::mcp_session::digest_hex(
                    &json!(["vim-1", command, change, at, next.label()]).to_string(),
                );
                if args.get("confirm").is_none() {
                    return Ok(
                        json!({"applied":false,"confirm":confirm,"offset":change.offset,
                        "before":change.before,"after":change.after,"nextMode":next.label()}),
                    );
                }
                if args["confirm"] != confirm {
                    return Err("Vim preview changed. Refresh desktop_editor");
                }
                if !editor.update(cx, |field, cx| {
                    field.focus(w, cx);
                    field.replace_exact_selection_edit(
                        range,
                        change.after,
                        vec![(at..at, false)],
                        w,
                        cx,
                    )
                }) {
                    return Err("Editor refused the Vim edit");
                }
            }
            Action::Fold(request) => {
                if args.get("confirm").is_some() {
                    return Err("Omit confirm for fold commands");
                }
                if !self.apply_vim_fold(&editor, request, w, cx) {
                    return Err("No matching block or editor is restoring folds");
                }
                next.after_fold(editor.read(cx));
            }
            Action::Viewport(range, reversed, y) => {
                if args.get("confirm").is_some() {
                    return Err("Omit confirm for navigation");
                }
                editor.update(cx, |field, cx| {
                    field.focus(w, cx);
                    field.set_selections(vec![(range, reversed)], cx);
                    field.set_scroll_y_f64(y, cx);
                });
            }
            Action::Select(range, reversed) => {
                if args.get("confirm").is_some() {
                    return Err("Omit confirm for navigation and yanks");
                }
                editor.update(cx, |field, cx| {
                    field.focus(w, cx);
                    field.set_selections(vec![(range, reversed)], cx);
                });
            }
            _ => return Err("Unsupported command"),
        }
        next.remember(editor.read(cx));
        let mode = next.label();
        let tab = self
            .tabs
            .iter_mut()
            .find(|t| t.e == editor)
            .ok_or("Editor closed")?;
        tab.vim = next;
        w.refresh();
        cx.notify();
        Ok(json!({"applied":true,"edited":edit,"vimState":mode,
            "foldedCount":editor.read(cx).display_map().folded_ranges().len()}))
    }
}
