use super::links::{Reader, visible_note_rows};
use super::*;
use crate::mcp_session::record_page;
use crate::reading::source;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::ops::Range;

pub(crate) enum NoteAction {
    Command(Cmd),
    CardPreview(PreviewTarget, CardAnchor),
    CardMarker(Arc<vault::LiveNotes>, crate::live_cards::Target, bool),
    CardTask(Arc<vault::LiveNotes>, vault::Task),
    CardLink(Arc<vault::LiveNotes>, Cmd),
    ReaderJump(usize),
    ReaderSource(source::Target, source::Action),
    EditorJump(usize, Range<usize>),
    EditorTask(usize),
}

enum Marker {
    Source(usize),
    Tag(String),
    ReaderNote(Arc<vault::ReadingOrigin>, vault::Inline),
    EditorNote(usize, usize, Range<usize>),
    ReaderTask(vault::Task),
    EditorTask(usize, bool),
}

impl Desk {
    pub(super) fn note_markers(
        &self,
        t: &Tab,
        reader: Option<Reader<'_>>,
        name: &str,
        a: &Value,
        cx: &App,
    ) -> Result<(Value, Option<NoteAction>), &'static str> {
        let kind = a["kind"].as_str().ok_or("Choose a marker kind")?;
        let read = name == "desktop_note_markers";
        if kind == "source" && reader.is_none() {
            return Err("Use reading view for source markers");
        }
        let commands = |line: &vault::ReadingLine| {
            source::commands(
                line.code.as_ref().map(|c| c.info.editable_language),
                line.callout.is_some() || line.parent_callout.is_some(),
                self.workspace.bookmarks_enabled,
                self.workspace.files_enabled,
            )
        };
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
            Some(a["index"].as_u64().ok_or("Missing marker index")? as usize)
        };
        let mut selected = None;
        let mut records = Vec::new();
        let mut total = 0usize;
        let editor = t.e.read(cx);
        let mut hash = Sha256::new();
        hash.update(format!(
            "markers/{kind}/{mode}/{:?}/{:?}/",
            t.e.entity_id(),
            reader.map(|(_, s)| Arc::as_ptr(s))
        ));
        hash.update(t.n.path.as_bytes());
        hash.update([0]);
        hash.update(editor.value().as_bytes());
        let mut emit = |row: usize, path: &str, marker: Marker| {
            let index = total;
            total += 1;
            hash.update(row.to_le_bytes());
            hash.update(path.len().to_le_bytes());
            hash.update(path.as_bytes());
            let details = match &marker {
                Marker::Source(_) => {
                    let line = &reader.expect("source marker requires reader").0[row];
                    if let Some(origin) = &line.origin {
                        hash.update(origin.revision.as_bytes());
                    }
                    hash.update(line.source_row.to_le_bytes());
                    hash.update([
                        u8::from(line.code.is_some()),
                        u8::from(line.callout.is_some() || line.parent_callout.is_some()),
                        u8::from(self.workspace.bookmarks_enabled),
                        u8::from(self.workspace.files_enabled),
                    ]);
                    Value::Null
                }
                Marker::Tag(tag) => json!({"tag":tag}),
                Marker::ReaderNote(origin, action) => {
                    hash.update(origin.revision.as_bytes());
                    match action {
                        vault::Inline::Footnote(number) => json!({"number":number,"return":false}),
                        vault::Inline::Return(number, source) => {
                            json!({"number":number,"return":true,"referenceRow":source})
                        }
                        _ => unreachable!(),
                    }
                }
                Marker::EditorNote(number, at, body) => {
                    json!({"number":number,"return":false,"start":at,"bodyStart":body.start,"bodyEnd":body.end})
                }
                Marker::ReaderTask(task) => {
                    if let Some((lines, _)) = reader {
                        if let Some(origin) = &lines[row].origin {
                            hash.update(origin.revision.as_bytes());
                        }
                        hash.update(lines[row].text.len().to_le_bytes());
                        hash.update(lines[row].text.as_bytes());
                    }
                    json!({"done":task.done,"sourceRow":task.row})
                }
                Marker::EditorTask(at, done) => json!({"done":done,"start":at}),
            };
            hash.update(details.to_string().as_bytes());
            if wanted == Some(index) {
                selected = Some((path.to_owned(), marker))
            }
            if read && (offset..offset + limit).contains(&index) {
                let mut record = details;
                record["index"] = json!(index);
                record["row"] = json!(row);
                record["path"] = json!(path);
                if kind == "source"
                    && let Some((lines, _)) = reader
                {
                    let line = &lines[row];
                    super::cards::layout_fields(&mut record, line.layout, line.heading_level);
                    record["sourceRow"] = json!(line.source_row);
                    record["actions"] =
                        json!(commands(line).map(|(key, _, _)| key).collect::<Vec<_>>());
                    if let Some(code) = &line.code {
                        record["language"] = json!(code.info.language.as_ref());
                        record["grammar"] = json!(crate::syntax::grammar(&code.info));
                        record["codeStart"] = json!(code.info.start);
                    }
                }
                if matches!(kind, "source" | "task") {
                    let text: String = if let Some((lines, _)) = reader {
                        let line = &lines[row];
                        line.text[line.layout.prefix_bytes..]
                            .chars()
                            .take(512)
                            .collect()
                    } else {
                        let text = editor.text();
                        let start = text.line_to_byte_idx(row, ropey::LineType::LF);
                        text.slice(start..)
                            .chars()
                            .take_while(|c| *c != '\n')
                            .take(512)
                            .collect()
                    };
                    record["text"] = json!(text)
                }
                records.push(record);
            }
        };
        if let Some((lines, _)) = reader {
            let mut hidden_code = false;
            for (row, line) in visible_note_rows(lines) {
                if kind == "source" {
                    if let Some(code) = &line.code {
                        if let Some(header) = &code.header {
                            hidden_code = !code.last
                                && ((self.workspace.bases && line.base.is_some())
                                    || (self.workspace.search_enabled
                                        && header.language == "query")
                                    || header
                                        .diagram
                                        .as_ref()
                                        .is_some_and(|f| self.figures.ready(f)));
                        } else if hidden_code {
                            hidden_code = !code.last;
                            continue;
                        }
                    }
                    if let Some(origin) = &line.origin
                        && !line.embed_warning
                    {
                        emit(row, &origin.path, Marker::Source(row));
                    }
                    continue;
                }
                if kind == "task" {
                    if let Some(task) = &line.task {
                        emit(row, &task.path, Marker::ReaderTask(task.clone()))
                    }
                    continue;
                }
                let path = line
                    .origin
                    .as_ref()
                    .map_or(t.n.path.as_str(), |origin| origin.path.as_str());
                for (_, span) in &line.spans {
                    match span {
                        vault::Inline::Tag(tag) if kind == "tag" => {
                            emit(row, path, Marker::Tag(tag.clone()))
                        }
                        vault::Inline::Footnote(_) | vault::Inline::Return(..)
                            if kind == "footnote" =>
                        {
                            if let Some(origin) = &line.origin {
                                emit(row, path, Marker::ReaderNote(origin.clone(), span.clone()))
                            }
                        }
                        _ => {}
                    }
                }
            }
        } else {
            t.each_inline_span(cx, |row, range, style| {
                let marker = match style {
                    vault::LiveStyle::Tag(tag) if kind == "tag" => Marker::Tag(tag.clone()),
                    vault::LiveStyle::Task(done) if kind == "task" && self.workspace.live => {
                        Marker::EditorTask(range.start + 1, *done)
                    }
                    vault::LiveStyle::Footnote { number, body }
                        if kind == "footnote" && self.workspace.live =>
                    {
                        Marker::EditorNote(*number, range.start, body.clone())
                    }
                    _ => return,
                };
                emit(row, &t.n.path, marker)
            })?;
        }
        let token: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if (!read || offset > 0 || a.get("token").is_some() || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err("Markers changed. Refresh desktop_note_markers");
        }
        if read {
            let (items, next) = record_page(a, offset, total, records.into_iter())?;
            return Ok((
                json!({"mode":mode,"token":token,"kind":kind,"note":t.n.path,"total":total,"items":items,"nextOffset":next}),
                None,
            ));
        }
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.zoom.is_some()
            || self.picker.is_some()
        {
            return Err("Finish the current interaction");
        }
        let (path, marker) = selected.ok_or("Unknown marker index")?;
        if a["path"] != path {
            return Err("Use exact marker path");
        }
        if let Some((_, sources)) = reader
            && !self.current_link_origin(&t.n.path, &path, sources, cx)
        {
            return Err("Embedded note changed");
        }
        if (kind != "tag" && (a.get("tag").is_some() || a.get("toggle").is_some()))
            || (kind != "task" && a.get("done").is_some())
            || (kind != "source" && a.get("sourceAction").is_some())
        {
            return Err("Unexpected marker argument");
        }
        let action = match marker {
            Marker::Source(row) => {
                let (lines, page) = reader.ok_or("Reader closed")?;
                let line = &lines[row];
                let key = a["sourceAction"].as_str().ok_or("Supply sourceAction")?;
                let (_, _, action) = commands(line)
                    .find(|(k, _, _)| *k == key)
                    .ok_or("Unavailable source action")?;
                if self.v.changed(&t.n.path, &t.n.rev)
                    || self.tabs.iter().any(|tab| {
                        tab.n.path == path
                            && path != t.n.path
                            && self.v.changed(&tab.n.path, &tab.n.rev)
                    })
                {
                    return Err("Source changed on disk");
                }
                NoteAction::ReaderSource(
                    source::Target::new(line, page).ok_or("Missing source")?,
                    action,
                )
            }
            Marker::Tag(tag) => {
                if !self.workspace.search_enabled || a["tag"] != tag {
                    return Err("Enable search and supply the exact tag");
                }
                NoteAction::Command(Cmd::SearchTag(tag, a["toggle"] == true))
            }
            Marker::ReaderNote(origin, action) => {
                let (rows, _) = reader.ok_or("Reader closed")?;
                NoteAction::ReaderJump(
                    Self::footnote_row(rows, &origin, &action)
                        .ok_or("Footnote target unavailable")?,
                )
            }
            Marker::EditorNote(_, at, body) => NoteAction::EditorJump(at, body),
            task => {
                let done = a["done"].as_bool().ok_or("Supply desired done state")?;
                let (current, act) = match task {
                    Marker::ReaderTask(t) => (t.done, NoteAction::Command(Cmd::ToggleTask(t))),
                    Marker::EditorTask(at, state) => (state, NoteAction::EditorTask(at)),
                    _ => unreachable!(),
                };
                if current == done {
                    return Ok((json!({"unchanged":true}), None));
                }
                act
            }
        };
        Ok((json!({"dispatched":true}), Some(action)))
    }

    pub(crate) fn apply_editor_marker(
        &mut self,
        action: NoteAction,
        id: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        match action {
            NoteAction::EditorJump(at, range) => self.follow_editor_marker(id, at, range, w, cx),
            NoteAction::EditorTask(mark) => self
                .toggle_live(id, mark, w, cx)
                .map_err(|_| "Task unavailable. Check source and refresh")?,
            _ => return Err("Not an editor marker"),
        }
        cx.notify();
        Ok(())
    }
}
