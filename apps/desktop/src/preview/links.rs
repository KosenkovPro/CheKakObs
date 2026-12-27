use super::*;
use crate::mcp_session::record_page;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::ops::Range;

pub(super) fn visible_note_rows(
    lines: &[vault::ReadingLine],
) -> impl Iterator<Item = (usize, &vault::ReadingLine)> {
    // Match both readers: a folded heading also hides nested callouts.
    let mut hidden = vec![false; lines.len()];
    let mut until = 0;
    lines.iter().enumerate().filter(move |(row, line)| {
        let row = *row;
        hidden[row] = row < until
            || line.parent_callout.is_some_and(|p| {
                hidden[p]
                    || lines[p]
                        .callout
                        .as_ref()
                        .is_some_and(|c| c.fold == Some(true))
            });
        if hidden[row] {
            return false;
        }
        if line.layout.folded
            && let Some(end) = line.layout.fold_end
        {
            until = end
        }
        true
    })
}

pub(super) type Reader<'a> = (&'a [vault::ReadingLine], &'a Arc<vault::ReadingSources>);

impl Desk {
    pub(crate) fn reader_link_preview(
        &mut self,
        editor: Entity<EditorState>,
        window: Option<AnyWindowHandle>,
        page: std::sync::Weak<vault::ReadingSources>,
        from: &str,
        target: &str,
        e: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let text = editor.read(cx).text().clone();
        self.request_hover(
            PreviewTarget::Link(from.into(), target.into()),
            e,
            Some(Source {
                card: None,
                editor,
                text,
                window,
                reader: Some(page),
            }),
            None,
            cx,
        )
    }

    pub(crate) fn mcp_note_links(
        &mut self,
        popout: Option<(EntityId, Option<Reader<'_>>)>,
        name: &str,
        a: &Value,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(Value, Option<NoteAction>), &'static str> {
        let (t, reader, window) = if let Some((id, reader)) = popout {
            let h = w.window_handle();
            let t = self
                .window_tab(h)
                .filter(|t| t.e.entity_id() == id)
                .ok_or("Window changed")?;
            (t, reader, Some(h))
        } else {
            let t = self
                .tabs
                .get(self.active)
                .filter(|_| !self.special_view() && self.graph.is_none())
                .ok_or("Focus a Markdown note")?;
            let reader = if self.preview() {
                if !self.embeds.media_ready(t, cx) {
                    return Err("Wait for reader refresh");
                }
                Some((self.page.as_slice(), &self.embeds.sources))
            } else {
                None
            };
            (t, reader, None)
        };
        let editor = t.e.read(cx);
        if t.opening || t.conflict.is_some() || editor.is_composing() {
            return Err("Finish editing first");
        }
        if matches!(name, "desktop_note_cards" | "desktop_card_control") {
            if reader.is_some() || !self.workspace.live {
                return Err("Use Live Preview");
            }
            let (reply, action) = self.note_cards(t, window, name, a, cx)?;
            if let Some(NoteAction::CardPreview(target, anchor)) = action {
                let pos = self.agent_preview_position(w, cx)?;
                let source = Source {
                    editor: t.e.clone(),
                    text: t.e.read(cx).text().clone(),
                    window,
                    reader: None,
                    card: Some(anchor),
                };
                self.begin_hover(target, pos, Some(source), None, false, cx);
                cx.notify();
                return Ok((reply, None));
            }
            return Ok((reply, action));
        }
        if matches!(name, "desktop_note_markers" | "desktop_marker_control") {
            return self.note_markers(t, reader, name, a, cx);
        }
        let read = name == "desktop_note_links";
        let mode = if reader.is_some() {
            "reading"
        } else if self.workspace.live {
            "live"
        } else {
            "source"
        };
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let wanted = if read {
            None
        } else {
            Some(a["index"].as_u64().ok_or("Missing link index")? as usize)
        };
        let mut selected = None;
        let mut records = Vec::new();
        let mut total = 0usize;
        let mut hash = Sha256::new();
        hash.update(format!(
            "{:?}/{mode}/{:?}/{:?}/",
            t.e.entity_id(),
            window.map(|h| h.window_id()),
            reader.map(|(_, s)| Arc::as_ptr(s))
        ));
        hash.update(t.n.path.as_bytes());
        hash.update([0]);
        hash.update(editor.value().as_bytes());
        let mut emit = |row: usize, range: Range<usize>, from: &str, target: &str| {
            let index = total;
            total += 1;
            for n in [row, range.start, range.end, from.len(), target.len()] {
                hash.update(n.to_le_bytes())
            }
            hash.update(from.as_bytes());
            hash.update(target.as_bytes());
            if wanted == Some(index) {
                selected = Some((from.to_owned(), target.to_owned()))
            }
            if read && (offset..offset + limit).contains(&index) {
                let label = if let Some((lines, _)) = reader {
                    lines[row]
                        .text
                        .get(range.clone())
                        .unwrap_or_default()
                        .to_owned()
                } else {
                    editor.text().slice(range.clone()).to_string()
                };
                records.push(
                    json!({"index":index,"row":row,"start":range.start,"end":range.end,
                    "label":label,"from":from,"target":target,"kind":if vault::launch::is_uri(target){"uri"}else if vault::web::address(target).is_ok(){"web"}else{"vault"}}),
                );
            }
        };
        if let Some((lines, _)) = reader {
            for (row, line) in visible_note_rows(lines) {
                for (range, span) in &line.spans {
                    if let vault::Inline::Link { from, target } = span {
                        emit(row, range.clone(), from, target)
                    }
                }
            }
        } else {
            t.each_inline_span(cx, |row, range, style| {
                if let vault::LiveStyle::Link(target) = style {
                    emit(row, range, &t.n.path, target)
                }
            })?;
        }
        let token: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if (!read || a.get("token").is_some() || offset > 0 || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err("Links changed. Refresh desktop_note_links");
        }
        if read {
            let (items, next) = record_page(a, offset, total, records.into_iter())?;
            return Ok((
                json!({"path":t.n.path,"mode":mode,"token":token,"previewEnabled":self.workspace.page_preview,
                "items":items,"total":total,"nextOffset":next}),
                None,
            ));
        }
        let (from, target) = selected.ok_or("Unknown link index")?;
        if let Some((_, sources)) = reader
            && !self.current_link_origin(&t.n.path, &from, sources, cx)
        {
            return Err("Embedded note changed");
        }
        if name == "desktop_follow_link" {
            if a["target"] != target {
                return Err("Use the exact target from desktop_note_links");
            }
            if self.mcp_dialog_open()
                || self.jump_busy(cx)
                || cx.has_active_drag()
                || self.zoom.is_some()
                || self.picker.is_some()
            {
                return Err("Finish the current interaction first");
            }
            let cmd = match a["destination"].as_str().unwrap_or("current") {
                "current" => Cmd::Link(from, target),
                "tab" => Cmd::LinkBeside(from, target),
                "window" => Cmd::WindowLink(from, target),
                _ => return Err("Unknown destination"),
            };
            self.dismiss_hover(cx);
            return Ok((json!({"dispatched":true}), Some(NoteAction::Command(cmd))));
        }
        if !self.workspace.page_preview {
            return Err("Enable page preview first");
        }
        let pos = self.agent_preview_position(w, cx)?;
        let source = Source {
            card: None,
            editor: t.e.clone(),
            text: editor.text().clone(),
            window,
            reader: reader.map(|(_, s)| Arc::downgrade(s)),
        };
        self.begin_hover(
            PreviewTarget::Link(from, target),
            pos,
            Some(source),
            None,
            false,
            cx,
        );
        cx.notify();
        Ok((json!({"pending":true}), None))
    }
}
