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
    CardTaskHistory(Arc<vault::LiveNotes>, vault::Task, bool),
    CardPicture(Arc<vault::LiveNotes>, String),
    CardLink(Arc<vault::LiveNotes>, Cmd),
    ReaderJump(usize),
    ReaderTaskHistory(vault::Task, bool),
    ReaderSource(source::Target, source::Action),
    EditorJump(Option<usize>, Range<usize>),
    EditorTask(usize),
    MirrorImage(String, Option<usize>),
    MirrorCanvas(String, Option<usize>, crate::live_media::CanvasAction),
}

enum Marker {
    Source(usize),
    List(usize, Option<Range<usize>>, Value),
    Tag(String),
    ReaderNote(Arc<vault::ReadingOrigin>, vault::Inline),
    EditorNote(usize, usize, Range<usize>),
    EditorRule(Range<usize>),
    ReaderTask(vault::Task),
    EditorTask(usize, bool),
}

impl Desk {
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep layout inputs separate from the state of the rendered view"
    )]
    pub(crate) fn note_markers(
        &self,
        t: &Tab,
        surface: live::Surface<'_>,
        reader: Option<Reader<'_>>,
        history: Option<&reading::TaskTrail>,
        mirror: Option<&Entity<EditorState>>,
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
                self.appearance.language,
                line.code.as_ref().map(|c| c.info.editable_language),
                line.callout.is_some() || line.parent_callout.is_some(),
                line.heading,
                self.workspace.bookmarks_enabled,
                self.workspace.files_enabled,
            )
        };
        let live = self.live_for(surface.e.entity_id());
        let mode = if reader.is_some() {
            "reading"
        } else if live {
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
        let replay_step = |task: &vault::Task, redo: bool| {
            history
                .and_then(|trail| trail.next(t.e.entity_id(), redo))
                .filter(|step| reader.is_some() && step.same_snapshot(task))
        };
        let mut selected = None;
        let mut records = Vec::new();
        let mut total = 0usize;
        let editor = surface.e.read(cx);
        let mut hash = Sha256::new();
        hash.update(format!(
            "markers/{kind}/{mode}/{:?}/{:?}/",
            (t.e.entity_id(), surface.e.entity_id(), &t.n.rev),
            reader.map(|(_, s)| Arc::as_ptr(s))
        ));
        if let Some(id) = mirror.map(Entity::entity_id) {
            hash.update(format!("linked/{id:?}/{}/", t.n.rev));
        }
        hash.update(t.n.path.as_bytes());
        hash.update([0]);
        let buffer = editor.value();
        hash.update(buffer.as_bytes());
        let bullet = if kind == "list" && mode != "source" {
            let style = reading::colors::tasks(self.appearance.light);
            reading::lists::bullet(style, self.appearance.note_font() as f32)
                .map(|dot| dot.describe())
        } else {
            None
        };
        if kind == "list" {
            hash.update(json!(bullet).to_string().as_bytes());
        }
        let mut emit = |row: usize, path: &str, marker: Marker| {
            let index = total;
            total += 1;
            hash.update(row.to_le_bytes());
            hash.update(path.len().to_le_bytes());
            hash.update(path.as_bytes());
            let details = match &marker {
                Marker::List(_, _, details) => details.clone(),
                Marker::Source(_) => {
                    let line = &reader.expect("source marker requires reader").0[row];
                    if let Some(origin) = &line.origin {
                        hash.update(origin.revision.as_bytes());
                    }
                    hash.update(line.source_row.to_le_bytes());
                    for f in source::formulas(line) {
                        hash.update(f.source.len().to_le_bytes());
                        hash.update(f.source.as_bytes());
                    }
                    hash.update([
                        u8::from(line.code.is_some()),
                        u8::from(line.callout.is_some() || line.parent_callout.is_some()),
                        u8::from(self.workspace.bookmarks_enabled),
                        u8::from(self.workspace.files_enabled),
                    ]);
                    Value::Null
                }
                Marker::EditorRule(span) => json!({"rule":true,"start":span.start,"end":span.end}),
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
                    json!({"done":task.done,"sourceRow":task.row,"canUndo":replay_step(task,false).is_some(),"canRedo":replay_step(task,true).is_some()})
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
                if kind == "rule"
                    && let Some((lines, _)) = reader
                {
                    record["rule"] = json!(true);
                    record["sourceRow"] = json!(lines[row].source_row);
                }
                if kind == "source"
                    && let Some((lines, _)) = reader
                {
                    let line = &lines[row];
                    super::cards::layout_fields(&mut record, line.layout, line.heading_level);
                    record["sourceRow"] = json!(line.source_row);
                    record["actions"] = json!(
                        commands(line)
                            .map(|(key, _, _)| key)
                            .chain(line.table.iter().flat_map(source::table::actions))
                            .collect::<Vec<_>>()
                    );
                    super::cards::math_fields(&mut record, source::formulas(line));
                    if let Some(table) = &line.table {
                        record["table"] = super::cards::table_record(table, &line.text);
                    }
                    if let Some(code) = &line.code {
                        record["language"] = json!(code.info.language.as_ref());
                        record["grammar"] = json!(crate::syntax::grammar(&code.info));
                        record["codeStart"] = json!(code.info.start);
                    }
                }
                if matches!(kind, "source" | "task" | "rule" | "list") {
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
                if kind == "list" {
                    if let Some(marker) = line.layout.marker
                        && !line.embed_warning
                        && line.code.is_none()
                        && let Some(origin) = &line.origin
                    {
                        let ordinal = match marker {
                            vault::ListMarker::Number(n) => Some(n),
                            vault::ListMarker::Bullet => None,
                        };
                        let label = (line.task.is_none() && !line.heading).then(|| {
                            reading::lists::marker_label(line.layout, self.appearance.light)
                        });
                        emit(
                            row,
                            &origin.path,
                            Marker::List(
                                row,
                                None,
                                json!({
                                    "sourceRow":line.source_row,"listDepth":line.layout.list_depth,
                                    "listIndentPx":reading::lists::indent(line.layout.list_depth, self.appearance.note_font(), self.appearance.light),
                                    "listSpacingPx":f32::from(reading::lists::gap(line.layout, self.appearance.note_font(), self.appearance.light)),
                                    "ordinal":ordinal,"listMarker":label,"folded":line.layout.folded,
                                    "taskDone":line.task.as_ref().map(|t|t.done),
                                }),
                            ),
                        );
                    }
                    continue;
                }
                if kind == "rule" {
                    if line.layout.rule
                        && line.code.is_none()
                        && line.table.is_none()
                        && !line.embed_warning
                        && let Some(origin) = &line.origin
                    {
                        emit(row, &origin.path, Marker::Source(row));
                    }
                    continue;
                }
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
        } else if kind == "list" {
            let style = reading::colors::tasks(self.appearance.light);
            let display = mirror.unwrap_or(surface.e).read(cx);
            if display.is_composing() || editor.is_composing() {
                return Err("Finish composing before listing items");
            }
            let step = style.editor_step(live, self.appearance.note_font() as f32);
            let gap = reading::lists::spacing(style, self.appearance.note_font() as f32);
            surface.each_list_item(cx, |row, item, levels| {
                let range = item.marker.clone();
                let raw = &buffer[range.clone()];
                let label = if live {
                    match item.ordinal {
                        Some(n) => style
                            .numbering
                            .map_or_else(|| raw.to_owned(), |v| v.label(n)),
                        None => vault::list_bullet(item.depth).to_string(),
                    }
                } else {
                    raw.to_owned()
                };
                let details = json!({
                    "start":range.start,"end":range.end,"itemEnd":item.end,"sourceMarker":raw,
                    "listDepth":item.depth,"ordinal":item.ordinal,"listMarker":label,
                    "listIndentPx":levels.zip(step).map(|(n,px)| n as f32 * px),"listSpacingPx":gap,
                    "folded":display.display_map().is_folded_at(row),
                    "hidden":display.display_map().is_buffer_line_hidden(row),
                });
                emit(row, &t.n.path, Marker::List(row, Some(range), details));
            })?;
        } else if kind == "rule" && !live {
            for span in vault::horizontal_rules(&buffer) {
                let row = editor
                    .text()
                    .byte_to_line_idx(span.start, ropey::LineType::LF);
                emit(row, &t.n.path, Marker::EditorRule(span));
            }
        } else {
            surface.each_inline_span(cx, |row, range, style| {
                let marker = match style {
                    vault::LiveStyle::HorizontalRule if kind == "rule" => Marker::EditorRule(range),
                    vault::LiveStyle::Tag(tag) if kind == "tag" => Marker::Tag(tag.clone()),
                    vault::LiveStyle::Task(done) if kind == "task" && live => {
                        Marker::EditorTask(range.start + 1, *done)
                    }
                    vault::LiveStyle::Footnote { number, body } if kind == "footnote" && live => {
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
            let mut page = json!({"mode":mode,"linked":mirror.is_some(),"token":token,"kind":kind,"note":t.n.path,"total":total,"items":items,"nextOffset":next});
            if kind == "list" {
                page["bulletStyle"] = json!(bullet);
            }
            return Ok((page, None));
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
            || (a.get("taskHistory").is_some() && (kind != "task" || a.get("done").is_some()))
            || (kind != "source" && a.get("sourceAction").is_some())
            || (a.get("formula").is_some()
                && (kind != "source" || a["sourceAction"] != "copyFormula"))
            || (a.get("column").is_some()
                && (kind != "source"
                    || !matches!(
                        a["sourceAction"].as_str(),
                        Some(
                            "cell" | "copyCell" | "selectColumn" | "copyColumn" | "copyColumnHtml"
                        )
                    )))
        {
            return Err("Unexpected marker argument");
        }
        let action = match marker {
            Marker::Source(row) => {
                let (lines, page) = reader.ok_or("Reader closed")?;
                let line = &lines[row];
                let key = if kind == "rule" {
                    "jump"
                } else {
                    a["sourceAction"].as_str().ok_or("Supply sourceAction")?
                };
                let action = if key == "copyFormula" {
                    let i = a["formula"]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or("Supply formula")?;
                    source::formulas(line).nth(i).ok_or("Unknown formula")?;
                    source::Action::CopyFormula(i)
                } else if crate::reading::source::table::PARTS
                    .iter()
                    .any(|p| p.0 == key)
                {
                    let column = a
                        .get("column")
                        .map(|v| {
                            v.as_u64()
                                .and_then(|n| usize::try_from(n).ok())
                                .ok_or("Invalid column")
                        })
                        .transpose()?;
                    crate::reading::source::table::part_action(
                        line.table.as_ref().ok_or("Choose a table row")?,
                        key,
                        column,
                    )
                    .ok_or("Choose a complete table and supply column only for column actions")?
                } else if matches!(key, "cell" | "copyCell") {
                    let column = a["column"]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or("Supply column")?;
                    source::cell_action(
                        line.table.as_ref().ok_or("Choose a table row")?,
                        column,
                        key == "copyCell",
                    )
                    .ok_or("Unknown column")?
                } else {
                    commands(line)
                        .find(|(k, _, _)| *k == key)
                        .ok_or("Unavailable source action")?
                        .2
                };
                if self.v.changed(&t.n.path, &t.n.rev)
                    || self
                        .tabs
                        .iter()
                        .chain(self.linked_sources.values())
                        .any(|tab| {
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
            Marker::List(row, None, _) => NoteAction::ReaderJump(row),
            Marker::List(_, Some(span), _) | Marker::EditorRule(span) => {
                if self.v.changed(&t.n.path, &t.n.rev) {
                    return Err("Source changed on disk");
                }
                NoteAction::EditorJump(None, span)
            }
            Marker::EditorNote(_, at, body) => NoteAction::EditorJump(Some(at), body),
            task if a.get("taskHistory").is_some() => {
                let Marker::ReaderTask(task) = task else {
                    return Err("Task history requires reading view");
                };
                let redo = match a["taskHistory"].as_str() {
                    Some("undo") => false,
                    Some("redo") => true,
                    _ => return Err("Choose undo or redo"),
                };
                // Only the stored inverse remembers uppercase X after an uncheck.
                let task = replay_step(&task, redo)
                    .ok_or("Not the current history step. Refresh desktop_note_markers")?
                    .clone();
                return Ok((
                    json!({"dispatched":true,"taskHistory":a["taskHistory"],"done":!task.done}),
                    Some(NoteAction::ReaderTaskHistory(task, redo)),
                ));
            }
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
            NoteAction::EditorJump(Some(at), range) => {
                self.follow_editor_marker(id, at, range, w, cx)
            }
            NoteAction::EditorJump(None, range) => self.reveal_editor_range(id, range, w, cx),
            NoteAction::EditorTask(mark) => self
                .toggle_live(id, mark, w, cx)
                .map_err(|_| "Task unavailable. Check source and refresh")?,
            _ => return Err("Not an editor marker"),
        }
        cx.notify();
        Ok(())
    }
}
