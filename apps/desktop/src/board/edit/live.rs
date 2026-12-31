use super::*;
use crate::mcp_session::{check_parameters, digest_hex};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

fn draft_kind(a: &Value) -> Result<NewCard, &'static str> {
    match a["kind"].as_str() {
        Some("text") => Ok(NewCard::Text),
        Some("file") => Ok(NewCard::File),
        Some("group") => Ok(NewCard::Group),
        Some("link") => Ok(NewCard::Link),
        _ => Err("Unknown card kind"),
    }
}

impl Edit {
    fn live_field(&self, name: &Value) -> Result<&Entity<TextareaState>, &'static str> {
        match name.as_str() {
            Some("input") => self.input.as_ref(),
            Some("fragment") if self.kind == NewCard::File => self.fragment.as_ref(),
            _ => None,
        }
        .ok_or("Field unavailable in this Canvas draft")
    }
}

fn describe(field: &Entity<TextareaState>, w: &Window, cx: &App) -> Value {
    let input = field.read(cx);
    let r = input.selected_range();
    let head = input.cursor();
    let anchor = if head == r.start { r.end } else { r.start };
    let text = input.text();
    json!({"length":text.len_chars(),"anchor":text.byte_to_char_idx(anchor),
        "head":text.byte_to_char_idx(head),"focused":input.focus_handle(cx).is_focused(w)})
}

impl View {
    pub(in crate::board) fn draft_openings(&self, options: Options) -> Vec<&'static str> {
        if self.arrange.is_some() && self.arrangement_ready() {
            return vec!["arrangePreview"];
        }
        if !self.read_only
            && self.external.is_none()
            && self.edit.is_none()
            && self.pending.is_none()
            && self.history.is_none()
            && self.error.is_none()
            && !self.options_open
            && self.compatible_preview(options)
            && self
                .nudge_preview()
                .is_some_and(|(draft, next)| draft.geometry() != next)
        {
            return vec!["movePreview"];
        }
        if !self.mcp_idle() || self.read_only {
            return vec![];
        }
        let mut actions = Vec::new();
        let space = self.data.nodes.len() < 3000;
        if space && self.bounds.get().size.width > px(0.) && self.bounds.get().size.height > px(48.)
        {
            actions.extend(["newCard", "paste"]);
            if self.accepts_file_cards() {
                actions.push("createFiles");
            }
            if !self.data.nodes.is_empty() && self.data.edges.len() < 6000 {
                actions.push("wireCard");
            }
        }
        if self.selected_edge.is_some()
            || (!self.data.nodes.is_empty() && self.data.edges.len() < 6000)
        {
            actions.push("wirePreview");
        }
        if self
            .previews
            .values()
            .any(|card| !card.tasks.rows().is_empty())
        {
            actions.push("task");
        }
        if self.selected_edge.is_some() || self.selected_node.is_some() {
            actions.extend(["openStyle", "removeSelection"]);
            if self.multi.is_empty() {
                actions.push("open");
            }
        }
        if let Some(edge) = self.selected_edge.and_then(|i| self.data.edges.get(i)) {
            actions.push("reverseConnection");
            if edge.from_side.is_some() {
                actions.push("autoStart");
            }
            if edge.to_side.is_some() {
                actions.push("autoEnd");
            }
            if edge.from_side.is_some() && edge.to_side.is_some() {
                actions.push("autoBoth");
            }
        }
        if let Some(i) = self.selected_node {
            if !self.diagram_pending() {
                actions.push("cutSelection");
            }
            if space {
                actions.extend(["groupSelection", "duplicateSelection"]);
            }
            if self.multi.is_empty() && matches!(self.data.nodes[i].kind, Kind::Text { .. }) {
                actions.extend(["convertToNote", "convertWithLinks"]);
            }
            if self.multi.is_empty()
                && matches!(&self.data.nodes[i].kind, Kind::File { file, .. } if file.to_ascii_lowercase().ends_with(".md"))
            {
                actions.extend(["inlineNote", "inlineWithLinks"]);
            }
            if self.multi.is_empty() && matches!(self.data.nodes[i].kind, Kind::Group { .. }) {
                actions.push("openBackground");
            }
        }
        actions
    }

    pub(super) fn selected_input_draft(&self) -> Option<Draft> {
        if self.read_only || !self.mcp_idle() || !self.multi.is_empty() {
            return None;
        }
        if let Some(i) = self.selected_edge {
            return self
                .data
                .edge_draft(&self.path, &self.data.edges.get(i)?.id)
                .map(Draft::Edge);
        }
        let id = &self.data.nodes.get(self.selected_node?)?.id;
        self.data
            .card_draft(&self.path, id)
            .map(Draft::Card)
            .or_else(|| self.data.target_draft(&self.path, id).map(Draft::Target))
    }

    pub(in crate::board) fn card_draft_snapshot(&self, w: &Window, cx: &App) -> Value {
        let Some(e) = &self.edit else {
            return Value::Null;
        };
        let input = e.input.as_ref();
        let fragment = e.fragment.as_ref().filter(|_| e.kind == NewCard::File);
        let kind = match e.draft.as_ref() {
            Draft::ReplaceMatches {
                current: Some(_), ..
            } => "replaceCurrent",
            Draft::ReplaceMatches { .. } => "replaceAll",
            Draft::InlineNote(_, false) => "inlineNote",
            Draft::InlineNote(_, true) => "inlineWithLinks",
            Draft::ExtractNote(_, false) => "convertToNote",
            Draft::ExtractNote(_, true) => "convertWithLinks",
            Draft::Cut(_) => "cutSelection",
            Draft::Paste { .. } => "paste",
            Draft::Duplicate(_) => "duplicateSelection",
            Draft::Object(d) if d.removing() => "removeSelection",
            Draft::Arrange(..) => "arrangePreview",
            Draft::Card(_) if e.geometry.is_some() => "geometry",
            Draft::Task(..) => "task",
            Draft::Connection(c) if c.reversing() => "reverseConnection",
            Draft::Connection(c) if c.resetting_sides() => "automaticSides",
            Draft::Connection(_) => "connection",
            Draft::Edge(_) => "edge",
            Draft::Card(c) if c.is_group() => "group",
            Draft::Background(_) => "background",
            Draft::Style(_) => "style",
            Draft::Object(d) if d.files() => "files",
            _ if input.is_none() => "review",
            _ => match e.kind {
                NewCard::Text => "text",
                NewCard::File => "file",
                NewCard::Link => "link",
                NewCard::Group => "group",
            },
        };
        let mut state = json!({"id":e.draft.id(),
            "canPlan":self.live_preview(cx).is_some(),"kind":kind,"creating":e.draft.creating(),
            "canChangeKind":input.is_some() && e.draft.creating() && e.draft.wrapped_extra().is_none(),
            "input":input.map(|f|describe(f,w,cx)),"fragment":fragment.map(|f|describe(f,w,cx)),
            "pending":e.pending,"preview":e.plan.is_some(),"reviewed":e.reviewed,
            "unknownFieldCount":e.plan.as_ref().map(|p|p.fields().len()),
            "error":e.error.as_deref().map(|s|s.chars().take(512).collect::<String>()),
            "background":(kind=="background").then(||e.mode.key()),"arrows":e.ends,
            "composing":e.composing(cx),"editable":input.is_some() && e.menu.is_none() && !e.pending
                && e.plan.is_none() && !e.composing(cx) && !self.read_only && self.external.is_none()});
        if let Draft::Card(card) = e.draft.as_ref()
            && let Some((path, revision, address)) = card.mention_target()
        {
            state["mentionTarget"] = json!({"path":path,"revision":revision,"address":address});
        }
        match e.draft.as_ref() {
            Draft::Object(d) if d.removing() => {
                state["removal"] = json!({"edge":d.edge(), "keepsVaultFiles":true,
                    "removesIncidentEdges":!d.edge()});
            }
            Draft::Arrange(title, d) => {
                state["arrangement"] = json!({"label":title,"changesSize":d.changes_size(),
                    "changesLayers":d.changes_layers(),
                    "autoAttach":d.anchor_counts().map(|(edges,ends)|json!({"edges":edges,"endpoints":ends}))});
            }
            Draft::Card(d) | Draft::Duplicate(d) if e.geometry.is_some() => {
                let rect = |g: Geometry| json!({"x":g.x,"y":g.y,"width":g.width,"height":g.height});
                state["geometry"] = json!({"count":d.count(),"before":rect(d.geometry()),
                    "after":e.geometry.map(rect)});
            }
            Draft::Task(_, _, line, checked) => {
                state["task"] = json!({"line":line,"checked":checked});
            }
            Draft::Cut(d) => {
                state["clipboard"] =
                    json!({"writeOnApply":true,"nodes":d.count(),"externalEdgesRemoved":true});
            }
            Draft::Paste { x, y, .. } => {
                state["pasteCenter"] = json!({"x":x,"y":y});
            }
            _ => {}
        }
        if let Some(plan) = &e.plan {
            state["clipboardReferenceCount"] = json!(plan.clipboard_reference_count());
            state["extraFields"] = json!({
                "preserved":plan.preserved_fields(),"removed":plan.removed_fields(),
                "copied":plan.copied_fields(),"pages":plan.field_pages(),
                "page":(plan.field_pages()>0).then_some(e.field_page)
            });
        }
        if let Some((pages, _)) = e.replacement_review() {
            state["reviewPages"] = json!(pages);
            state["reviewPage"] = json!(e.replacement_page);
        }
        if let Draft::ReplaceMatches {
            count,
            patches,
            current,
            ..
        } = e.draft.as_ref()
        {
            if let Some(index) = current {
                let p = &patches[0];
                let span = &p.spans[0];
                state["currentMatch"] = json!({"index":index,"id":p.id,"edge":p.edge,
                    "startByte":span.start,"endByte":span.end,"matched":&p.before[span.clone()]});
            }
            state["matchCount"] = json!(count);
            state["objectCount"] = json!(patches.len());
        }
        if let Draft::Object(d) = e.draft.as_ref()
            && let Some(g) = d.placement()
        {
            state["placement"] = json!({"x":g.x,"y":g.y,"width":g.width,"height":g.height,
                "wrappedExtra":d.wrapped_extra(),"source":d.incoming_source(),
                "connection":d.connected_geometry().map(|(_,from,to)|json!({"fromSide":from,"toSide":to}))});
        }
        if kind == "files"
            && let Some(plan) = &e.plan
        {
            let total = plan.file_placements().len();
            let start = e.placement_start;
            let end = (start + placements::PAGE).min(total);
            let (count, next) = placements::overlaps(plan, start);
            let moves = e
                .placement_moves()
                .iter()
                .filter(|_| !self.read_only && self.external.is_none())
                .map(|m| json!({"direction":m.key,"dx":m.dx,"dy":m.dy}))
                .collect::<Vec<_>>();
            let limits = plan
                .file_column_options()
                .filter(|_| !self.read_only && self.external.is_none());
            state["placements"] = json!({"minColumns":limits.map(|v|v.0),"maxColumns":limits.map(|v|v.1),
                "autoColumns":limits.map(|v|v.2),"moves":moves,"overlapCount":count,"nextOverlapStart":next,"start":start,"end":end,"total":total,"columns":plan.file_columns(),
                "pageSize":placements::PAGE,"json":e.placement_json,"hasNext":end<total,"hasPrevious":start>0});
        }
        if let Draft::Style(d) = e.draft.as_ref() {
            state["style"] = json!({"count":d.count(),"mixed":d.mixed()});
        }
        if let Some(selected) = e.menu {
            state["wireMenu"] = json!({"selected":selected,"items":WIRE_ITEMS.iter().map(|item|item.0).collect::<Vec<_>>()});
        }
        if kind == "file" && state["editable"] == true {
            state["choices"] = e.choices.snapshot(e.choices_current(cx));
            if let Some((file, part, revision)) = &e.picked_fragment
                && e.values(cx)
                    .is_some_and(|(path, fragment)| path == *file && fragment.as_str() == part)
            {
                state["pickedFragmentRevision"] = json!(revision);
            }
        }
        let signature = |f: &Entity<TextareaState>| {
            (
                format!("{:?}", f.entity_id()),
                digest_hex(&f.read(cx).value()),
            )
        };
        let token = digest_hex(
            &json!([
                self.path,
                self.data.file_revision(),
                format!("{:p}", Arc::as_ptr(&e.stage)),
                state,
                e.menu,
                input.map(signature),
                e.fragment.as_ref().map(signature),
                e.plan.as_ref().map(|p| p.token()),
                e.plan.as_ref().and_then(|p| p.clipboard_revision()),
                self.external.is_some()
            ])
            .to_string(),
        );
        state["token"] = json!(token);
        state
    }

    pub(in crate::board) fn read_card_draft(
        &self,
        a: &Value,
        vault: &Vault,
        w: &Window,
        cx: &App,
    ) -> Reply {
        let choice = matches!(
            a["draftField"].as_str(),
            Some("choiceValue" | "choiceLabel")
        );
        check_parameters(
            a,
            if a["draftField"] == "placements" {
                &["draftField", "offset", "itemOffset"]
            } else if choice {
                &["draftField", "offset", "index"]
            } else {
                &["draftField", "offset"]
            },
        )?;
        let state = self.card_draft_snapshot(w, cx);
        if a["revision"] != self.data.file_revision()
            || !a["token"].is_string()
            || a["token"] != state["token"]
        {
            return Err("Refresh desktop_canvas draft");
        }
        let edit = self.edit.as_ref().ok_or("No Canvas draft")?;
        if edit.composing(cx) {
            return Err("Finish composing first");
        }
        if a["draftField"] == "extraFields" {
            check_parameters(a, &["draftField"])?;
            let plan = edit.plan.as_ref().ok_or("Wait for the Canvas preview")?;
            let items = plan.field_page(edit.field_page).map(|(index, action, start, text, more)| {
                json!({"index":index,"action":action,"byteOffset":start,"text":text,"more":more})
            }).collect::<Vec<_>>();
            return Ok(
                json!({"path":self.path,"revision":self.data.file_revision(),"token":state["token"],
                "draftField":"extraFields","extraFields":state["extraFields"],"items":items}),
            );
        }
        if a["draftField"] == "placements" {
            return edit.placement_report(a, &state);
        }
        if a["draftField"] == "images" {
            check_parameters(a, &["draftField"])?;
            if state["kind"] != "background" || state["editable"] != true {
                return Err("Open the background input first");
            }
            let query = edit.live_field(&json!("input"))?.read(cx).value();
            return Ok(
                json!({"path":self.path,"revision":self.data.file_revision(),"token":state["token"],
                "draftField":"images","items":vault.image_choices(&query)}),
            );
        }
        if choice || a["draftField"] == "review" {
            let (index, row) = if choice {
                let index = a["index"].as_u64().ok_or("Supply visible index")? as usize;
                if state["choices"]["ready"] != true {
                    return Err("Refresh Canvas choices");
                }
                let row = edit
                    .choices
                    .choice(index, a["draftField"] == "choiceLabel")
                    .ok_or("Choose a visible row")?;
                (index, row)
            } else {
                if self.external.is_some()
                    || edit.pending
                    || !matches!(
                        vault.board_if_changed(&self.path, self.data.file_revision()),
                        Ok(None)
                    )
                {
                    return Err("Review unavailable or canvas changed");
                }
                let (_, page) = edit.replacement_review().ok_or("No paged review open")?;
                (edit.replacement_page, page)
            };
            let start = a["offset"].as_u64().unwrap_or(0) as usize;
            let mut chars = row.chars();
            if start > 0 && chars.nth(start - 1).is_none() {
                return Err("Invalid offset");
            }
            let text = chars.by_ref().take(4096).collect::<String>();
            return Ok(
                json!({"path":self.path,"revision":self.data.file_revision(),"token":state["token"],
                "draftField":a["draftField"],"index":index,"offset":start,"text":text,"nextOffset":chars.next().map(|_|start+4096)}),
            );
        }
        let field = edit.live_field(&a["draftField"])?.read(cx);
        let text = field.text();
        let start = a["offset"].as_u64().unwrap_or(0) as usize;
        if start > text.len_chars() {
            return Err("Invalid draft offset");
        }
        let end = (start + 4096).min(text.len_chars());
        let value = text
            .slice(text.char_to_byte_idx(start)..text.char_to_byte_idx(end))
            .to_string();
        Ok(
            json!({"path":self.path,"revision":self.data.file_revision(),"token":state["token"],
            "draftField":a["draftField"],"offset":start,"text":value,"nextOffset":(end<text.len_chars()).then_some(end)}),
        )
    }
}

impl Desk {
    pub(in crate::board) fn control_card_draft(
        &mut self,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let v = self
            .board
            .as_mut()
            .filter(|v| {
                a["path"] == v.path
                    && a["revision"] == v.data.file_revision()
                    && !v.read_only
                    && v.external.is_none()
                    && v.pending.is_none()
            })
            .ok_or("Canvas unavailable or changed")?;
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        if matches!(
            op,
            "open"
                | "convertToNote"
                | "convertWithLinks"
                | "inlineNote"
                | "inlineWithLinks"
                | "openStyle"
                | "openBackground"
                | "groupSelection"
                | "newCard"
                | "paste"
                | "cutSelection"
                | "duplicateSelection"
                | "removeSelection"
                | "reverseConnection"
                | "autoStart"
                | "autoEnd"
                | "autoBoth"
                | "arrangePreview"
                | "movePreview"
                | "wireCard"
                | "wirePreview"
                | "task"
                | "createFiles"
        ) {
            if !v
                .draft_openings(self.workspace.canvas_options)
                .contains(&op)
                || !matches!(
                    self.v.board_if_changed(&v.path, v.data.file_revision()),
                    Ok(None)
                )
            {
                return Err(
                    "Canvas or selection unavailable. Refresh desktop_canvas draftOpenings",
                );
            }
            match op {
                "arrangePreview" => {
                    check_parameters(a, &[])?;
                    let title = v
                        .arrangement_preview_title(self.appearance.language)
                        .ok_or("Select an arrangement first")?;
                    let draft = v.menu_arrangement(a, cx)?;
                    v.arrange = None;
                    self.review_arrangement(title, draft, w, cx);
                }
                "duplicateSelection" | "movePreview" => {
                    check_parameters(a, &[])?;
                    // Both a live gesture and the default duplicate offset depend on grid spacing.
                    v.draft_point(a, self.workspace.canvas_options)?;
                    if op == "movePreview" {
                        self.end_nudge(true, w, cx);
                    } else {
                        self.edit_selection(Tool::Duplicate, w, cx);
                    }
                }
                "createFiles" => {
                    check_parameters(a, &["files", "x", "y"])?;
                    let pos = v
                        .draft_point(a, self.workspace.canvas_options)?
                        .unwrap_or_else(|| middle(v));
                    let files = a["files"]
                        .as_array()
                        .ok_or("Supply files or a tree selection")?
                        .iter()
                        .map(|f| {
                            f.as_str()
                                .map(str::to_owned)
                                .ok_or("Expected a vault-relative path")
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    self.drop_canvas_files(files, pos, w, cx);
                }
                "paste" => {
                    check_parameters(a, &["x", "y", "text"])?;
                    let pos = v
                        .draft_point(a, self.workspace.canvas_options)?
                        .unwrap_or_else(|| middle(v));
                    let text = a["text"]
                        .as_str()
                        .filter(|s| !s.is_empty() && s.len() <= 8 * 1024 * 1024)
                        .ok_or("Supply non-empty Canvas JSON or text up to 8 MiB")?;
                    self.paste_card_text(text.to_owned(), pos, w, cx);
                }
                "newCard" => {
                    check_parameters(a, &["x", "y", "kind"])?;
                    let kind = if a.get("kind").is_some() {
                        draft_kind(a)?
                    } else {
                        NewCard::Text
                    };
                    let pos = v.draft_point(a, self.workspace.canvas_options)?;
                    if !self.new_canvas_card(pos, w, cx)
                        || self.board.as_ref().is_none_or(|v| v.edit.is_none())
                    {
                        return Err("Cannot place a new card here");
                    }
                    if kind != NewCard::Text {
                        self.card_action(Action::Kind(kind), w, cx);
                    }
                }
                "wireCard" | "wirePreview" => {
                    use super::super::wire::WireDrop;
                    let mut keys = vec!["x", "y", "endX", "endY", "fromBody"];
                    if op == "wirePreview" {
                        keys.push("wireAction");
                    }
                    check_parameters(a, &keys)?;
                    match v.wire_draft(a, self.workspace.canvas_options)? {
                        WireDrop::Card(draft) => self.choose_wire_card(draft, w, cx),
                        WireDrop::Remove(draft) => self.review_wire_removal(draft, w, cx),
                        WireDrop::Connection(draft) => self.review_connection(draft, w, cx),
                    }
                }
                "task" => {
                    check_parameters(a, &["id", "line", "checked"])?;
                    let id = a["id"].as_str().ok_or("Supply a text card ID")?;
                    let line = a["line"]
                        .as_u64()
                        .and_then(|i| usize::try_from(i).ok())
                        .ok_or("Supply a one-based task line")?;
                    let checked = a["checked"]
                        .as_bool()
                        .ok_or("Supply the new checked state")?;
                    let card = v.previews.get(id).ok_or("Refresh tasksFor")?;
                    let display = v.displayed_card(id, card);
                    if a["token"] != display.token
                        || display.task(card, line, None)["inPreview"] != true
                        || !card.tasks.get(line).is_some_and(|row| row.done != checked)
                    {
                        return Err(
                            "Task changed, hidden or already in requested state. Refresh tasksFor",
                        );
                    }
                    self.review_card_task(id, line, checked, w, cx);
                }
                _ => {
                    check_parameters(a, &[])?;
                    if a["token"] != super::super::mcp::traversal_token(v) {
                        return Err("Selection changed. Refresh desktop_canvas");
                    }
                    match op {
                        "inlineNote" | "inlineWithLinks" => self.edit_selection(
                            Tool::InlineNote {
                                update_links: op == "inlineWithLinks",
                            },
                            w,
                            cx,
                        ),
                        "convertToNote" | "convertWithLinks" => self.edit_selection(
                            Tool::ExtractNote {
                                update_links: op == "convertWithLinks",
                            },
                            w,
                            cx,
                        ),
                        "openStyle" => self.edit_selection(Tool::Style, w, cx),
                        "openBackground" => self.edit_selection(Tool::Background, w, cx),
                        "removeSelection" => self.edit_selection(Tool::Remove, w, cx),
                        "reverseConnection" => self.edit_selection(Tool::Reverse, w, cx),
                        "autoStart" | "autoEnd" | "autoBoth" => self.edit_selection(
                            Tool::AutoSides {
                                from: op != "autoEnd",
                                to: op != "autoStart",
                            },
                            w,
                            cx,
                        ),
                        "cutSelection" => {
                            let draft = v.selected_clip().ok_or("Select cards first")?;
                            self.cut_cards(draft, w, cx);
                        }
                        "groupSelection" => self.edit_selection(Tool::Group, w, cx),
                        _ => {
                            let draft = v
                                .selected_input_draft()
                                .ok_or("Choose one editable card or edge")?;
                            self.open_card_input(draft, w, cx);
                        }
                    }
                }
            }
            let view = self
                .board
                .as_ref()
                .filter(|v| v.edit.is_some())
                .ok_or("Could not open this Canvas form")?;
            return Ok(
                json!({"dispatched":true,"fileChanged":false,"draft":view.card_draft_snapshot(w,cx)}),
            );
        }
        let state = v.card_draft_snapshot(w, cx);
        if !a["token"].is_string()
            || a["token"] != state["token"]
            || !matches!(
                self.v.board_if_changed(&v.path, v.data.file_revision()),
                Ok(None)
            )
        {
            return Err("Canvas or draft changed. Refresh desktop_canvas");
        }
        let e = v.edit.as_mut().ok_or("Open a Canvas draft first")?;
        if op == "fieldPage" {
            check_parameters(a, &["index"])?;
            if e.pending || e.composing(cx) {
                return Err("Canvas preview unavailable or busy");
            }
            let plan = e.plan.as_ref().ok_or("Wait for the Canvas preview")?;
            let page = a["index"]
                .as_u64()
                .filter(|&p| p < plan.field_pages() as u64)
                .ok_or("Unknown extra field page")?;
            self.card_action(Action::FieldPage(page as usize), w, cx);
            return Ok(json!({"fileChanged":false,"dispatched":true,
                "draft":self.board.as_ref().map(|v| v.card_draft_snapshot(w,cx))}));
        }
        if e.review_only() {
            let action = match op {
                "cancel" if a["discard"] == true => {
                    check_parameters(a, &["discard"])?;
                    Action::Cancel
                }
                "reviewPage" => {
                    check_parameters(a, &["index"])?;
                    let (pages, _) = e.replacement_review().ok_or("Wait for the preview")?;
                    let page = a["index"]
                        .as_u64()
                        .filter(|&p| p < pages as u64)
                        .ok_or("Unknown review page")?;
                    Action::ReplacementPage(page as usize)
                }
                _ => return Err("Use draftPreview for review or cancel with discard=true"),
            };
            self.card_action(action, w, cx);
            return Ok(json!({"fileChanged":false,"dispatched":true,
                "draft":self.board.as_ref().map(|v| v.card_draft_snapshot(w,cx))}));
        }
        if e.file_batch() && !e.pending {
            let action = e.placement_action(op, a)?;
            self.card_action(action, w, cx);
            return Ok(
                json!({"draft":self.board.as_ref().map(|v|v.card_draft_snapshot(w,cx)),
                "fileChanged":false,"dispatched":true}),
            );
        }
        if e.composing(cx) || e.pending || e.input.is_none() {
            return Err("Canvas input unavailable or busy");
        }
        check_parameters(
            a,
            match op {
                "focus" => &["field", "anchor", "head"],
                "replace" => &["field", "anchor", "head", "text"],
                "cancel" => &["discard"],
                "files" => &["scope"],
                "fragments" => &["blocks"],
                "reviewPage" | "choose" | "wireSelect" | "wireChoose" => &["index"],
                "navigate" => &["key"],
                "kind" => &["kind"],
                "background" => &["background"],
                "image" | "tint" => &["text"],
                "arrows" => &["fromArrow", "toArrow"],
                _ => &[],
            },
        )?;
        let action = match op {
            "cancel" if a["discard"] == true => Action::Cancel,
            "wireSelect" | "wireChoose" if e.menu.is_some() => {
                let i = a["index"]
                    .as_u64()
                    .filter(|&n| n < WIRE_ITEMS.len() as u64)
                    .ok_or("Choose a wire menu index")? as usize;
                if op == "wireSelect" {
                    e.menu = Some(i);
                    cx.notify();
                    return Ok(
                        json!({"draft":v.card_draft_snapshot(w,cx),"fileChanged":false,"dispatched":true}),
                    );
                }
                if matches!(WIRE_ITEMS[i].3, Action::Cancel) {
                    return Err("Use cancel with discard=true");
                }
                WIRE_ITEMS[i].3
            }
            "reviewPage" => {
                let (pages, _) = e
                    .replacement_review()
                    .ok_or("Preview the replacement draft first")?;
                let page = a["index"]
                    .as_u64()
                    .filter(|&p| p < pages as u64)
                    .ok_or("Unknown review page")?;
                Action::ReplacementPage(page as usize)
            }
            "back" if e.plan.is_some() => Action::Back,
            _ if state["editable"] != true => return Err("Return to editing first"),
            "preview" => Action::Preview,
            "files" if e.kind == NewCard::File => Action::Files(match a["scope"].as_str() {
                Some("all") => CardFiles::All,
                Some("notes") => CardFiles::Notes,
                Some("media") => CardFiles::Media,
                _ => return Err("Choose a file scope"),
            }),
            "fragments" if e.kind == NewCard::File => {
                let blocks = a["blocks"].as_bool().ok_or("Specify blocks")?;
                let path = e.live_field(&json!("input"))?.read(cx).value();
                if !path.to_ascii_lowercase().ends_with(".md") && (blocks || !self.v.is_base(&path))
                {
                    return Err("Use a Markdown file or a Base with blocks=false");
                }
                Action::Fragments(blocks)
            }
            "nextPage" | "previousPage" if state["choices"]["ready"] == true => {
                if state["choices"][if op == "nextPage" {
                    "hasNext"
                } else {
                    "hasPrevious"
                }] != true
                {
                    return Err("No such page");
                }
                Action::Page(op == "nextPage")
            }
            "navigate" if state["choices"]["ready"] == true && !e.choices.rows.is_empty() => {
                let key = a["key"]
                    .as_str()
                    .filter(|k| matches!(*k, "up" | "down" | "pageup" | "pagedown"))
                    .ok_or("Choose a navigation key")?;
                e.choices.navigate(key);
                cx.notify();
                return Ok(
                    json!({"draft":v.card_draft_snapshot(w,cx),"fileChanged":false,"dispatched":true}),
                );
            }
            "choose" if state["choices"]["ready"] == true => {
                let i = a["index"].as_u64().ok_or("Supply visible row index")? as usize;
                let generation = e.choices.generation();
                if !self.select_card_file(i, &generation, w, cx) {
                    return Err("Refresh Canvas choices and choose a visible row");
                }
                return Ok(
                    json!({"draft":self.board.as_ref().map(|v|v.card_draft_snapshot(w,cx)),"fileChanged":false,"dispatched":true}),
                );
            }
            "kind" if state["canChangeKind"] == true => Action::Kind(draft_kind(a)?),
            "image" if state["kind"] == "background" => {
                let name = a["text"]
                    .as_str()
                    .ok_or("Pass a current image path or empty text")?;
                if !self.choose_card_image(name, w, cx) {
                    return Err("Refresh desktop_canvas draftField images");
                }
                return Ok(
                    json!({"draft":self.board.as_ref().map(|v|v.card_draft_snapshot(w,cx)),"fileChanged":false,"dispatched":true}),
                );
            }
            "tint" if state["kind"] == "style" => {
                let color = ["", "1", "2", "3", "4", "5", "6"]
                    .into_iter()
                    .find(|&key| a["text"] == key)
                    .ok_or("Choose a palette number as text or empty text to reset")?;
                Action::Tint(color)
            }
            "background" if state["kind"] == "background" => {
                Action::Mode(match a["background"].as_str() {
                    Some("cover") => BackgroundMode::Cover,
                    Some("ratio") => BackgroundMode::Ratio,
                    Some("repeat") => BackgroundMode::Repeat,
                    _ => return Err("Unknown background mode"),
                })
            }
            "arrows" if e.ends.is_some() => Action::Arrows([
                a["fromArrow"].as_bool().ok_or("Specify fromArrow")?,
                a["toArrow"].as_bool().ok_or("Specify toArrow")?,
            ]),
            "focus" | "replace" => {
                let field = e.live_field(&a["field"])?;
                let text = field.read(cx).text();
                let at = |key: &str| {
                    a[key]
                        .as_u64()
                        .filter(|&n| n <= text.len_chars() as u64)
                        .map(|n| text.char_to_byte_idx(n as usize))
                        .ok_or("Invalid Unicode field position")
                };
                let (anchor, head) = (at("anchor")?, at("head")?);
                let r = anchor.min(head)..anchor.max(head);
                let replacement = if op == "replace" {
                    Some(
                        a["text"]
                            .as_str()
                            .filter(|s| {
                                !s.contains(['\r', '\0'])
                                    && text.len() - r.len() + s.len() <= 8 * 1024 * 1024
                            })
                            .ok_or("Use LF text within 8 MiB")?,
                    )
                } else {
                    None
                };
                field.update(cx, |input, cx| {
                    input.focus(w, cx);
                    input.set_selected_range_with_direction(r, head < anchor, cx);
                    if let Some(value) = replacement {
                        input.replace(value.to_owned(), w, cx);
                    }
                });
                if replacement.is_some() {
                    e.error = None;
                }
                cx.notify();
                return Ok(
                    json!({"dispatched":true,"draft":v.card_draft_snapshot(w,cx),"fileChanged":false}),
                );
            }
            _ => return Err("Unavailable draft action. Cancel requires discard=true"),
        };
        self.card_action(action, w, cx);
        Ok(
            json!({"dispatched":true,"fileChanged":false,"draft":self.board.as_ref().map(|v|v.card_draft_snapshot(w,cx))}),
        )
    }
}

// Keep the exact preview in the window. A discarded or expired MCP review
// never consumes the input dialog or changes the user's review checkbox.
pub(crate) struct LiveReview {
    stage: std::sync::Weak<()>,
    scope: std::sync::Weak<()>,
    token: String,
}

impl View {
    fn live_preview(&self, cx: &App) -> Option<(&Edit, &CardPlan)> {
        let edit = self.edit.as_ref()?;
        let plan = edit.plan.as_ref()?;
        let without_input = edit.file_batch() || edit.review_only();
        if self.read_only
            || self.external.is_some()
            || self.pending.is_some()
            || self.error.is_some()
            || (edit.input.is_none() && !without_input)
            || edit.pending
            || edit.menu.is_some()
            || edit.error.is_some()
            || edit.composing(cx)
            || (edit.submitted.is_none() && !without_input)
            || edit.submitted != edit.values(cx)
            || (plan.cut_fragment().is_some() != matches!(edit.draft.as_ref(), Draft::Cut(_)))
            || (plan.cut_fragment().is_some() && self.diagram_pending())
            || (plan.has_fragment() && plan.fragment_review().is_none())
        {
            return None;
        }
        Some((edit, plan))
    }
}

impl Desk {
    fn live_canvas(&self, path: &str, cx: &Context<Self>) -> Result<&View, &'static str> {
        let v = self
            .board
            .as_ref()
            .filter(|v| self.workspace.canvas && v.path == path)
            .ok_or("Focus the Canvas with the open input dialog")?;
        if cx.has_active_drag()
            || !matches!(
                self.v.board_if_changed(path, v.data.file_revision()),
                Ok(None)
            )
        {
            return Err("Canvas busy or changed on disk");
        }
        Ok(v)
    }

    pub(crate) fn prepare_live_canvas(
        &self,
        a: &Value,
        w: &Window,
        cx: &Context<Self>,
    ) -> Result<(LiveReview, Value), &'static str> {
        check_parameters(a, &[])?;
        let v = self.live_canvas(a["path"].as_str().ok_or("Missing path")?, cx)?;
        let (edit, plan) = v
            .live_preview(cx)
            .ok_or("Wait for a valid Canvas input preview")?;
        let state = v.card_draft_snapshot(w, cx);
        let token = a["token"].as_str().ok_or("Missing draft token")?;
        if a["revision"] != v.data.file_revision() || state["token"] != token {
            return Err("Canvas preview changed. Refresh desktop_canvas");
        }
        let guard = LiveReview {
            stage: Arc::downgrade(&edit.stage),
            scope: Arc::downgrade(&v.write_scope),
            token: token.to_owned(),
        };
        let before = match edit.draft.as_ref() {
            Draft::InlineNote(d, _) | Draft::Target(d) => {
                json!({"value":d.value(),"fragment":d.subpath()})
            }
            Draft::Style(d) => {
                json!({"colors":d.original_colors().map(|(id,color)|json!({"id":id,"color":color})).collect::<Vec<_>>(),"arrows":d.arrows()})
            }
            Draft::Background(d) => json!({"image":d.image(),"mode":d.mode().map(|m|m.key())}),
            Draft::Cut(_) => json!({"systemClipboardWillBeOverwritten":true,
                "clipboardBytes":plan.cut_fragment().map(str::len),
                "externalEdgesDeletedWithoutCopy":true}),
            Draft::Paste { .. }
            | Draft::ExtractNote(..)
            | Draft::Object(_)
            | Draft::ReplaceMatches { .. } => Value::Null,
            _ => json!(edit.draft.text()),
        };
        let targets = plan
            .selection_targets()
            .iter()
            .enumerate()
            .map(|(i, target)| crate::board::target_detail(plan, i, target))
            .collect::<Vec<_>>();
        let review = json!({"request":a,"inlineSource":plan.inline_source(),"newNotePath":plan.new_note_path(),"linkReview":plan.note_link_review(),"draft":state,"before":before,"preview":plan.token(),"clipboardReferenceCount":plan.clipboard_reference_count(),"arrangementImpact":plan.arrangement_impact(),
            "targets":targets,"fragmentReview":plan.fragment_review(),
            "extraFields":plan.fields(),"removedFields":plan.removed_fields(),"copiedFields":plan.copied_fields(),"preservedFields":plan.preserved_fields()});
        Ok((guard, review))
    }

    pub(crate) fn commit_live_canvas(
        &mut self,
        path: &str,
        guard: LiveReview,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<String>, &'static str> {
        let v = self.live_canvas(path, cx)?;
        let (edit, plan) = v
            .live_preview(cx)
            .ok_or("Canvas preview closed or changed")?;
        if !guard.scope.ptr_eq(&Arc::downgrade(&v.write_scope))
            || !guard.stage.ptr_eq(&Arc::downgrade(&edit.stage))
            || v.card_draft_snapshot(w, cx)["token"] != guard.token
        {
            return Err("Canvas preview changed. Review the current draft again");
        }
        let clip = plan.cut_fragment().map(str::to_owned);
        // Only reached after desktop_document_apply checked every review page,
        // the approval for this exact plan, and reviewed=true.
        self.board
            .as_mut()
            .and_then(|v| v.edit.as_mut())
            .ok_or("Canvas preview closed")?
            .reviewed = true;
        self.save_reviewed_card(w, cx)?;
        Ok(clip)
    }
}
