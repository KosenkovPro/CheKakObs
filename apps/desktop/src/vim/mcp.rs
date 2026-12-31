//! Accept one parsed modal command, never replay a string of native key events.
use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use vault::proposal::Proposal;

impl State {
    pub(crate) fn hash_state(&self, hash: &mut Sha256) {
        hash.update(self.label().as_bytes());
        if let Some((a, b, lines)) = self.visual {
            hash.update(a.to_le_bytes());
            hash.update(b.to_le_bytes());
            hash.update([lines as u8]);
        }
        if let Some((text, lines)) = &self.register {
            hash.update([1, *lines as u8]);
            hash.update(Sha256::digest(text.as_bytes()));
        } else {
            hash.update([0]);
        }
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
            let action = next.command(&source, '\x1b');
            return Ok((next, action));
        }
        if self.stale(field) || !self.pending.is_empty() || field.selection_summary().0 != 1 {
            return Err("Finish the pending Vim command and use one selection, or use Esc");
        }
        if self.insert || command.len() > 12 || !command.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("Use Esc to leave INSERT, then supply one Vim command");
        }
        let mut keys = command.chars().peekable();
        while let Some(key) = keys.next() {
            let action = next.command(&source, key);
            match action {
                Action::History(_) => return Err("Use desktop_undo or desktop_redo"),
                Action::None if !next.pending.is_empty() && keys.peek().is_some() => continue,
                Action::None => return Err("Incomplete or unsupported Vim command"),
                _ if keys.peek().is_some() => return Err("Supply only one Vim command"),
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
        Ok(json!({"applied":true,"edited":edit,"vimState":mode}))
    }
}
