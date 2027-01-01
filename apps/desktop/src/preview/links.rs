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

pub(crate) struct LinkRequest(LinkEffect);

enum LinkEffect {
    List(Value),
    Follow(Cmd),
    Preview(PreviewTarget, Point<Pixels>, Source),
}

impl LinkRequest {
    pub(crate) fn apply(
        self,
        desk: &mut Desk,
        cx: &mut Context<Desk>,
    ) -> (Value, Option<NoteAction>) {
        match self.0 {
            LinkEffect::List(page) => (page, None),
            LinkEffect::Follow(cmd) => {
                desk.dismiss_hover(cx);
                (json!({"dispatched":true}), Some(NoteAction::Command(cmd)))
            }
            LinkEffect::Preview(target, pos, source) => {
                desk.begin_hover(target, pos, Some(source), None, false, cx);
                cx.notify();
                (json!({"pending":true}), None)
            }
        }
    }
}

impl Desk {
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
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
        window_history: Option<&reading::TaskTrail>,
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
            if reader.is_some() || !self.note_live(t) {
                return Err("Use Live Preview");
            }
            let history = if window.is_some() {
                window_history
            } else {
                self.live_task_origin
                    .as_ref()
                    .filter(|(id, text)| {
                        *id == t.e.entity_id()
                            && ropey::extra::esoterica::ropes_are_instances(editor.text(), text)
                    })
                    .map(|_| &self.task_trail)
            };
            let (reply, action) =
                self.note_cards(t, t.surface(), None, window, history, name, a, cx)?;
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
            let history = if window.is_some() {
                window_history
            } else {
                self.live_task_origin.is_none().then_some(&self.task_trail)
            };
            return self.note_markers(t, t.surface(), reader, history, None, name, a, cx);
        }
        Ok(self
            .note_link_request(t, t.surface(), reader, window, None, name, a, w, cx)?
            .apply(self, cx))
    }

    pub(crate) fn split_note_request(
        &mut self,
        pane: PaneTarget,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(Value, Option<NoteAction>), &'static str> {
        let (tab, p) = self.split_note(pane, cx)?;
        let surface = self
            .live_views()
            .find(|s| s.target == pane)
            .ok_or("Pane changed")?;
        let reader = p
            .state
            .reading
            .then_some((p.page.as_slice(), &p.embeds.sources));
        let id = tab.e.entity_id();
        let revision = tab.n.rev.clone();
        let text = tab.e.read(cx).committed_text().clone();
        let sources = reader.map(|(_, sources)| sources.clone());
        let field = surface.e.clone();
        let (reply, action) = match name {
            "desktop_note_cards" | "desktop_card_control" => {
                if reader.is_some() || !self.live_for(surface.e.entity_id()) {
                    return Err("Use Live Preview");
                }
                self.note_cards(tab, surface, None, None, None, name, a, cx)?
            }
            "desktop_note_markers" | "desktop_marker_control" => {
                self.note_markers(tab, surface, reader, None, None, name, a, cx)?
            }
            "desktop_note_links" | "desktop_preview_link" | "desktop_follow_link" => self
                .note_link_request(tab, surface, reader, None, None, name, a, w, cx)?
                .apply(self, cx),
            _ => return Err("Unknown note operation"),
        };

        // Pane-local operations keep the active group and its selection intact.
        let action = match action {
            None => return Ok((reply, None)),
            Some(NoteAction::ReaderJump(row)) => {
                self.reveal_note_row(pane, row)?;
                cx.notify();
                return Ok((reply, None));
            }
            Some(NoteAction::ReaderSource(target, action)) => {
                self.resolve_reader_action(
                    reading::source::Location::Pane(pane),
                    &target,
                    action,
                    w,
                    cx,
                )
                .map_err(|_| "Reader action unavailable. Refresh desktop_note_markers")?;
                cx.notify();
                return Ok((reply, None));
            }
            Some(NoteAction::CardPreview(target, anchor)) => {
                let pos = self.agent_preview_position(w, cx)?;
                let source = Source {
                    text: field.read(cx).text().clone(),
                    editor: field,
                    window: None,
                    reader: None,
                    card: Some(anchor),
                };
                self.begin_hover(target, pos, Some(source), None, false, cx);
                cx.notify();
                return Ok((reply, None));
            }
            Some(action @ NoteAction::CardPicture(..)) => return Ok((reply, Some(action))),
            Some(other) => other,
        };

        // Switching groups can save a draft or replace the active tab.
        if !self.focus_base_host(pane, w, cx) || self.preview() != sources.is_some() {
            return Err("Pane changed. Refresh desktop_views");
        }
        let tab = self
            .visible_note()
            .filter(|t| {
                t.e.entity_id() == id
                    && t.n.rev == revision
                    && !t.opening
                    && t.conflict.is_none()
                    && !t.e.read(cx).is_composing()
                    && ropey::extra::esoterica::ropes_are_instances(
                        &text,
                        t.e.read(cx).committed_text(),
                    )
            })
            .ok_or("Note changed. Refresh desktop_views")?;
        let origin = match &action {
            NoteAction::Command(
                Cmd::Link(from, _)
                | Cmd::SplitLink(from, _, _)
                | Cmd::LinkBeside(from, _)
                | Cmd::WindowLink(from, _),
            ) => sources.as_deref().map(|s| (from, s)),
            NoteAction::CardLink(
                page,
                Cmd::Link(from, _)
                | Cmd::SplitLink(from, _, _)
                | Cmd::LinkBeside(from, _)
                | Cmd::WindowLink(from, _),
            ) => Some((from, &page.sources)),
            NoteAction::CardTask(page, task) => Some((&task.path, &page.sources)),
            _ => None,
        };
        if let Some((from, sources)) = origin
            && !self.current_link_origin(&tab.n.path, from, sources, cx)
        {
            return Err("Embedded note changed");
        }
        Ok((reply, Some(action)))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn note_link_request(
        &self,
        t: &Tab,
        surface: live::Surface<'_>,
        reader: Option<Reader<'_>>,
        window: Option<AnyWindowHandle>,
        mirror: Option<Entity<EditorState>>,
        name: &str,
        a: &Value,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Result<LinkRequest, &'static str> {
        let field = mirror.as_ref().unwrap_or(surface.e);
        let editor = field.read(cx);
        let read = name == "desktop_note_links";
        let mode = if reader.is_some() {
            "reading"
        } else if self.live_for(surface.e.entity_id()) {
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
            (t.e.entity_id(), field.entity_id(), &t.n.rev),
            window.map(|h| h.window_id()),
            reader.map(|(_, s)| Arc::as_ptr(s))
        ));
        hash.update(format!(
            "{:p}/{}",
            Arc::as_ptr(&self.v),
            self.workspace.bases
        ));
        if mirror.is_some() {
            hash.update(format!("linked/{:?}/{}/", field.entity_id(), t.n.rev));
        }
        hash.update(t.n.path.as_bytes());
        hash.update([0]);
        hash.update(editor.value().as_bytes());
        let mut emit = |row: usize,
                        range: Range<usize>,
                        from: &str,
                        target: &str,
                        image: Option<&str>| {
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
                let kind = if vault::launch::is_uri(target) {
                    "uri"
                } else if vault::web::address(target).is_ok() {
                    "web"
                } else {
                    "vault"
                };
                let mut record = json!({"index":index,"row":row,"start":range.start,"end":range.end,
                    "label":label,"from":from,"target":target,"kind":kind});
                if let Some(path) = image {
                    record["imagePath"] = json!(path);
                    record["label"] = json!(path);
                }
                if kind == "vault"
                    && let Some(base) = self.v.base_target(from, target)
                {
                    let view = vault::bases::view_fragment(target);
                    record["baseEnabled"] = json!(self.workspace.bases);
                    record["basePath"] = json!(base.as_ref().ok());
                    record["baseView"] = json!(view.as_ref().ok().and_then(|v| v.as_deref()));
                    record["baseError"] = json!(base.err().or_else(|| view.err()));
                }
                records.push(record);
            }
        };
        if let Some((lines, _)) = reader {
            for (row, line) in visible_note_rows(lines) {
                for (range, span) in &line.spans {
                    if let vault::Inline::Link { from, target } = span {
                        emit(row, range.clone(), from, target, None)
                    } else if let vault::Inline::Picture(pic) = span
                        && let Some((from, target)) = &pic.link
                    {
                        emit(row, range.clone(), from, target, Some(&pic.path))
                    }
                }
            }
        } else {
            surface.each_inline_span(cx, |row, range, style| {
                if let vault::LiveStyle::Link(target) = style {
                    emit(row, range, &t.n.path, target, None)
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
            return Ok(LinkRequest(LinkEffect::List(
                json!({"path":t.n.path,"linked":mirror.is_some(),"mode":mode,"token":token,"previewEnabled":self.workspace.page_preview,
                "items":items,"total":total,"nextOffset":next}),
            )));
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
            let cmd = self.checked_link_command(from, target, a["destination"].as_str())?;
            return Ok(LinkRequest(LinkEffect::Follow(cmd)));
        }
        if !self.workspace.page_preview {
            return Err("Enable page preview first");
        }
        let pos = if let Some(handle) = window.filter(|_| mirror.is_some()) {
            handle
                .update(cx, |_, other, cx| self.agent_preview_position(other, cx))
                .map_err(|_| "Window changed")??
        } else {
            self.agent_preview_position(w, cx)?
        };
        let source = Source {
            card: None,
            editor: field.clone(),
            text: field.read(cx).text().clone(),
            window,
            reader: reader.map(|(_, s)| Arc::downgrade(s)),
        };
        Ok(LinkRequest(LinkEffect::Preview(
            PreviewTarget::Link(from, target),
            pos,
            source,
        )))
    }
}
