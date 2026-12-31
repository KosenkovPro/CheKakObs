use super::*;
pub(crate) mod context;
use crate::mcp_session::{check_parameters, digest_hex};
use crate::reading::find::Host;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

pub(crate) fn action<'a>(a: &'a Value, path: &str, token: &str) -> Result<&'a str, &'static str> {
    if a["path"] != path || a["token"] != token {
        return Err("Find panel changed. Refresh desktop_find");
    }
    let op = a["operation"].as_str().ok_or("Missing operation")?;
    check_parameters(
        a,
        match op {
            "search" => &["view", "query", "caseSensitive", "wholeWord"],
            "goTo" => &["view", "matchNumber"],
            "setReplacement" => &["view", "replacement"],
            "replaceSelection" => &["view", "field", "text"],
            "undoInput" | "redoInput" => &["view", "field"],
            "focusQuery" | "focusReplacement" => &["view", "anchor", "head"],
            "selectAll" => &["view", "expectedCount"],
            "replace" | "replaceAll" | "previewReplace" | "previewReplaceAll" => &[
                "view",
                "replacement",
                "expectedCount",
                "usePanelReplacement",
            ],
            _ => &["view"],
        },
    )?;
    Ok(op)
}
pub(crate) fn field_selection(input: &InputState) -> Value {
    let range = input.selected_range();
    let head = input.cursor();
    let anchor = if head == range.start {
        range.end
    } else {
        range.start
    };
    let text = input.text();
    json!({"anchor":text.byte_to_char_idx(anchor),"head":text.byte_to_char_idx(head),
        "length":text.len_chars()})
}

pub(crate) fn focus_field(
    field: &Entity<InputState>,
    args: &Value,
    w: &mut Window,
    cx: &mut App,
) -> Reply {
    let input = field.read(cx);
    if input.is_composing() {
        return Err("Finish IME composition first");
    }
    let text = input.text();
    let position = |key: &str| {
        args[key]
            .as_u64()
            .filter(|&n| n <= text.len_chars() as u64)
            .map(|n| text.char_to_byte_idx(n as usize))
            .ok_or("Supply both anchor and head within the field in Unicode characters")
    };
    let range = if args.get("anchor").is_some() || args.get("head").is_some() {
        Some((position("anchor")?, position("head")?))
    } else {
        None
    };
    field.update(cx, |input, cx| {
        input.focus(w, cx);
        if let Some((a, b)) = range {
            input.set_selected_range_with_direction(a.min(b)..a.max(b), b < a, cx);
        }
    });
    w.refresh();
    Ok(
        json!({"operation":args["operation"],"dispatched":true,"textChanged":false,
        "fieldSelection":field_selection(field.read(cx))}),
    )
}

pub(crate) fn edit_find_field(
    input: &Entity<InputState>,
    op: &str,
    a: &Value,
    w: &mut Window,
    cx: &mut App,
) -> Reply {
    use crate::field_history::{FieldEdit, Limit};
    let edit = match op {
        "undoInput" => FieldEdit::Undo,
        "redoInput" => FieldEdit::Redo,
        "replaceSelection" => FieldEdit::Replace(
            a["text"]
                .as_str()
                .filter(|s| {
                    !s.chars().any(char::is_control) && s.chars().take(4097).count() <= 4096
                })
                .ok_or("Supply single-line text up to 4096 characters, or empty text to delete")?
                .to_owned(),
        ),
        _ => return Err("Invalid find field edit"),
    };
    edit.apply(input, Limit::FindCharacters, w, cx)?;
    w.refresh();
    let field = input.read(cx);
    let (undo, redo) = field.field_history_steps();
    Ok(
        json!({"operation":op,"field":a["field"],"dispatched":true,"textChanged":false,
        "fieldSelection":field_selection(field),"undo":undo,"redo":redo}),
    )
}

pub(crate) fn match_index(a: &Value, total: usize) -> Result<usize, &'static str> {
    a["matchNumber"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| (1..=total).contains(n))
        .map(|n| n - 1)
        .ok_or("Choose a one-based matchNumber within the current total")
}

pub(crate) fn query(a: &Value) -> Result<&str, &'static str> {
    a["query"]
        .as_str()
        .filter(|q| !q.chars().any(char::is_control))
        .ok_or("Specify a single-line literal query")
}

impl Desk {
    pub(crate) fn mcp_find(
        &mut self,
        split: Option<PaneTarget>,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if let Some(target) = split {
            if self.mcp_dialog_open() || cx.has_active_drag() {
                return Err("Finish current operation first");
            }
            let pane = target.pane(self).ok_or("Reading pane changed")?;
            let tab = self
                .tabs
                .iter()
                .find(|t| t.n.path == pane.state.selected && !t.opening)
                .ok_or("Note unavailable")?;
            if !pane.state.reading {
                return self.find_in_buffer(tab, &pane.mirror, name, a, w, cx);
            }
            let generation = pane
                .embeds
                .media_ready(tab, cx)
                .then_some(Arc::as_ptr(&pane.embeds.sources) as usize);
            return self.mcp_reading_find(
                pane.mirror.entity_id(),
                &tab.n.path.clone(),
                generation,
                self.appearance.language,
                name,
                a,
                w,
                cx,
            );
        }
        if self.graph.is_none()
            && let Some(link) = self.selected_link(false)
        {
            return self.link_find(link, name, a, w, cx);
        }
        if self.special_view() || self.graph.is_some() || self.mcp_dialog_open() {
            return Err("Focus a Markdown tab and close dialogs first");
        }
        let tab = self
            .tabs
            .get(self.active)
            .filter(|t| !t.opening)
            .ok_or("Note unavailable")?;
        if self.preview() {
            let generation = self
                .embeds
                .media_ready(tab, cx)
                .then_some(Arc::as_ptr(&self.embeds.sources) as usize);
            return self.mcp_reading_find(
                tab.e.entity_id(),
                &tab.n.path.clone(),
                generation,
                self.appearance.language,
                name,
                a,
                w,
                cx,
            );
        }
        self.editor_find(tab, name, a, w, cx)
    }
    pub(crate) fn editor_find(
        &self,
        tab: &Tab,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut App,
    ) -> Reply {
        self.find_in_buffer(tab, &tab.e, name, a, w, cx)
    }
    pub(crate) fn link_find(
        &self,
        link: &popout::linked::Linked,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut App,
    ) -> Reply {
        let (_, editor) = self
            .linked_input(link, cx)
            .map_err(|_| "Wait for linked view to synchronize")?;
        let tab = self.link_source(link.source).ok_or("Source unavailable")?;
        self.find_in_buffer(tab, &editor, name, a, w, cx)
    }
    fn find_in_buffer(
        &self,
        tab: &Tab,
        editor: &Entity<EditorState>,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut App,
    ) -> Reply {
        let linked = editor != &tab.e;
        let state = editor.read(cx);
        if state.is_composing() || tab.opening || self.mcp_dialog_open() || cx.has_active_drag() {
            return Err("Finish current operation first");
        }
        let session = state.search_session();
        if !session.open {
            return Err("Open find-in-note first");
        }
        let fields = gpui_component::input::editor_search_fields(editor, cx);
        if fields
            .as_ref()
            .is_some_and(|(q, r)| q.read(cx).is_composing() || r.read(cx).is_composing())
        {
            return Err("Finish composing in the find panel first");
        }
        let replace_mode = session.replace_mode && state.is_replaceable() && !linked;
        let focused_field = fields.as_ref().and_then(|(q, r)| {
            if q.read(cx).focus_handle(cx).is_focused(w) {
                Some("query")
            } else if replace_mode && r.read(cx).focus_handle(cx).is_focused(w) {
                Some("replacement")
            } else {
                None
            }
        });
        let query_history = fields.as_ref().map(|(q, _)| q.read(cx).editor_history());
        let replacement_history = fields
            .as_ref()
            .filter(|_| replace_mode)
            .map(|(_, r)| r.read(cx).editor_history());
        let synced = fields
            .as_ref()
            .is_some_and(|(q, _)| q.read(cx).value().as_ref() == session.query);
        let query_selection = fields.as_ref().map(|(q, _)| field_selection(q.read(cx)));
        let replacement_selection = fields
            .as_ref()
            .filter(|_| replace_mode)
            .map(|(_, r)| field_selection(r.read(cx)));
        let draft = fields
            .as_ref()
            .filter(|_| replace_mode)
            .map(|(_, r)| r.read(cx).value());
        let shown = draft
            .as_ref()
            .filter(|s| s.chars().take(4097).count() <= 4096);
        let path = &tab.n.path;
        let src = state.value();
        if !state.search_text_is_current() {
            return Err("Search results are out of date. Reopen find and refresh desktop_find");
        }
        let matcher = &session.matcher;
        let current = matcher.current();
        let ranges = matcher.matched_ranges();
        let total = ranges.len();
        let sensitive = !session.case_insensitive;
        let whole = session.is_whole_word();
        let writable = !linked
            && state.is_replaceable()
            && tab.conflict.is_none()
            && !self
                .pending_save
                .as_ref()
                .is_some_and(|s| s.contains(editor.entity_id()));
        let token = digest_hex(
            &json!([
                format!(
                    "{:?}/{:?}",
                    editor.entity_id(),
                    w.window_handle().window_id()
                ),
                a.get("view"),
                path,
                tab.n.rev,
                digest_hex(&src),
                session.query,
                matcher.selection_scope(),
                matcher.body_only(),
                session.can_toggle_body(),
                query_selection,
                replacement_selection,
                query_history,
                replacement_history,
                synced,
                session.replace_mode,
                fields
                    .as_ref()
                    .map(|(q, r)| format!("{:?}/{:?}", q.entity_id(), r.entity_id())),
                draft.as_ref().map(|s| digest_hex(s.as_ref())),
                sensitive,
                whole,
                current,
                total,
                state.search_activation_revision(),
                state.editor_history().0,
                session.selection_restore_pending()
            ])
            .to_string(),
        );
        if name == "desktop_find" {
            let range = current.and_then(|i| ranges.get(i));
            let offset = a["offset"].as_u64().unwrap_or(0) as usize;
            if offset > total || ((offset != 0 || a.get("token").is_some()) && a["token"] != token)
            {
                return Err("Refresh desktop_find and use the same token for pagination");
            }
            let limit = a["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
            let end = (offset + limit).min(total);
            let text = state.text();
            let width = context::width(a)?;
            let mut page = context::Page::default();
            for (i, hit) in ranges[offset..end].iter().enumerate() {
                let row = text.byte_to_line_idx(hit.start, ropey::LineType::LF);
                let line_start = text.line_to_byte_idx(row, ropey::LineType::LF);
                let start = text.byte_to_char_idx(hit.start);
                let mut item = json!({"matchNumber":offset+i+1,"line":row+1,"column":start-text.byte_to_char_idx(line_start)+1,
                    "start":start,"end":text.byte_to_char_idx(hit.end),"startByte":hit.start,"endByte":hit.end});
                context::attach(&mut item, &src, hit.clone(), width)
                    .ok_or("Search results changed. Refresh desktop_find")?;
                if !page.push(item) {
                    break;
                }
            }
            let items = page.items;
            let end = offset + items.len();
            return Ok(
                json!({"path":path,"token":token,"mode":"editor","linked":linked,
                "querySelection":query_selection,"replacementSelection":replacement_selection,
                "queryHistory":query_history.map(|(_,undo,redo)| json!({"undo":undo,"redo":redo})),
                "replacementHistory":replacement_history.map(|(_,undo,redo)| json!({"undo":undo,"redo":redo})),
                "panelReady":synced,"replaceMode":replace_mode,"focusedField":focused_field,
                "replacement":shown.map(|s| s.as_ref()),"replacementTooLong":draft.is_some() && shown.is_none(),
                "canSelectCurrent":state.search_selection_available(false),
                "canSelectAll":state.search_selection_available(true),
                "bodyOnly":matcher.body_only(),"canToggleBody":session.can_toggle_body(),
                "replacementError":matcher.replacement_error(),"selectionScope":matcher.selection_scope().map(|s| json!({
                    "kind":if matcher.body_only() { "body" } else { "selection" },
                    "ranges":s.len(),"invalidated":s.is_empty(),
                    "exactRestorePending":session.selection_restore_pending()})),
                "query":session.query,"caseSensitive":sensitive,"wholeWord":whole,"replaceable":writable && matcher.selection_scope().is_none_or(|s| !s.is_empty()),
                "total":total,"current":current.map(|i|i+1),"start":range.map(|r|text.byte_to_char_idx(r.start)),
                "end":range.map(|r|text.byte_to_char_idx(r.end)),"items":items,"nextOffset":(end<total).then_some(end)}),
            );
        }
        let op = action(a, path, &token)?;
        // The overlay and matcher synchronize on the next frame. Never act on
        // old hits while the visible field already contains a different query.
        if fields.is_some() && !synced && !matches!(op, "close" | "search") {
            return Err("Wait for panelReady and refresh desktop_find");
        }
        match op {
            "bodyOnly" | "wholeNote" => {
                if !session.can_toggle_body() {
                    return Err("Cannot change a selection search. Reopen find in note.");
                }
                let body = op == "bodyOnly";
                if !editor.update(cx, |field, cx| field.set_search_body_only(body, cx)) {
                    return Err("Cannot change search scope");
                }
                w.refresh();
                let matcher = &editor.read(cx).search_session().matcher;
                return Ok(json!({"bodyOnly":matcher.body_only(),"total":matcher.len(),
                    "invalidated":matcher.selection_scope().is_some_and(|s| s.is_empty()),"textChanged":false}));
            }
            "replaceSelection" | "undoInput" | "redoInput" => {
                let (q, r) = fields
                    .as_ref()
                    .filter(|_| synced)
                    .ok_or("Wait for panelReady")?;
                let input = match a["field"].as_str() {
                    Some("query") => q,
                    Some("replacement") if replace_mode && writable => r,
                    _ => return Err("Specify query or an available replacement field"),
                };
                return edit_find_field(input, op, a, w, cx);
            }
            "showReplacement" | "hideReplacement" | "setReplacement" | "focusReplacement"
            | "focusQuery" => {
                let (query, replacement) =
                    fields.as_ref().ok_or("Wait for the find panel to render")?;
                if op != "focusQuery" && (linked || (!writable && op != "hideReplacement")) {
                    return Err("Replacement unavailable in this editor");
                }
                if op == "focusQuery" || op == "focusReplacement" {
                    let field = if op == "focusQuery" {
                        query
                    } else {
                        if !session.replace_mode {
                            return Err("Show the replacement field first");
                        }
                        replacement
                    };
                    let mut reply = focus_field(field, a, w, cx)?;
                    reply["replaceMode"] = json!(replace_mode);
                    return Ok(reply);
                } else {
                    if op == "setReplacement" {
                        let value = a["replacement"]
                            .as_str()
                            .filter(|s| {
                                s.chars().take(4097).count() <= 4096
                                    && !s.chars().any(char::is_control)
                            })
                            .ok_or("Supply a single-line replacement up to 4096 characters")?;
                        if replacement.read(cx).value().as_ref() != value {
                            replacement
                                .update(cx, |input, cx| input.replace_all(value.to_owned(), w, cx));
                        }
                    }
                    let show = op != "hideReplacement";
                    editor.update(cx, |field, cx| field.set_search_replace_mode(show, cx));
                }
                w.refresh();
                return Ok(
                    json!({"replaceMode":editor.read(cx).search_session().replace_mode,
                    "operation":op,"textChanged":false}),
                );
            }
            "search" => {
                let text = query(a)?;
                editor.update(cx, |field, cx| {
                    field.set_search_options(
                        text.to_owned(),
                        !a["caseSensitive"].as_bool().unwrap_or(sensitive),
                        a["wholeWord"].as_bool().unwrap_or(whole),
                        cx,
                    );
                });
            }
            "selectCurrent" | "selectAll" => {
                let primary = current.ok_or("No matches")?;
                let all = op == "selectAll";
                if all && (a["expectedCount"].as_u64() != Some(total as u64) || total > 4096) {
                    return Err("Use expectedCount equal to total, up to 4096 matches");
                }
                if all && ranges.windows(2).any(|p| p[0].end >= p[1].start) {
                    return Err("Adjacent matches would merge. Use selectCurrent instead");
                }
                let selected = editor
                    .update(cx, |field, cx| {
                        field.select_search_matches(all, &ranges, w, cx)
                    })
                    .ok_or("Cannot select stale, hidden or empty matches")?;
                w.refresh();
                return Ok(json!({"selected":selected,"primaryMatch":primary+1}));
            }
            "goTo" => {
                let index = match_index(a, total)?;
                let start = ranges[index].start;
                editor.update(cx, |field, cx| field.reveal_search_from(start, cx));
            }
            "reveal" => {
                if total == 0 {
                    return Err("No matches");
                }
                editor.update(cx, |field, cx| {
                    field.reveal_current_search_match(cx);
                });
            }
            "next" | "previous" => {
                if total == 0 {
                    return Err("No matches");
                }
                editor.update(cx, |field, cx| {
                    if op == "next" {
                        field.next_search_match(cx)
                    } else {
                        field.previous_search_match(cx)
                    }
                });
            }
            "close" => editor.update(cx, |field, cx| {
                field.close_search(cx);
                field.focus(w, cx);
            }),
            "replace" | "replaceAll" | "previewReplace" | "previewReplaceAll" => {
                if !writable
                    || self.v.changed(path, &tab.n.rev)
                    || a["expectedCount"].as_u64() != Some(total as u64)
                {
                    return Err("Locked editor, changed disk revision or unexpected match count");
                }
                let replacement = match (a.get("usePanelReplacement"), a.get("replacement")) {
                    (Some(Value::Bool(true)), None) => shown
                        .map(|s| s.as_ref())
                        .ok_or("Show a replacement of at most 4096 characters first")?,
                    (None, Some(Value::String(s))) => s.as_str(),
                    _ => return Err("Specify replacement or usePanelReplacement=true, not both"),
                };
                current.ok_or("No matches")?;
                let all = matches!(op, "replaceAll" | "previewReplaceAll");
                if matches!(op, "previewReplace" | "previewReplaceAll") {
                    let summary = state.preview_search_replacement(all, replacement).ok_or(
                        "Check YAML, replacement size, unchanged text and control characters",
                    )?;
                    return Ok(
                        json!({"preview":true,"token":token,"matched":summary.matched,
                        "changed":summary.changed,"expectedCount":total,
                        "firstLine":summary.lines.start(),"lastLine":summary.lines.end(),
                        "startByte":summary.span.start,"endByte":summary.span.end,
                        "beforeBytes":summary.before_bytes,"afterBytes":summary.after_bytes}),
                    );
                }
                let count = editor.update(cx, |field, cx| {
                    field.replace_planned_matches(all, replacement, w, cx)
                });
                if count == 0 {
                    return Err("Replacement rejected. Check YAML, replacement and desktop_find");
                }
                w.refresh();
                return Ok(json!({"replaced":count}));
            }
            _ => return Err("Unknown find operation"),
        }
        w.refresh();
        Ok(json!({"dispatched":true}))
    }
}
