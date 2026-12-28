use super::*;
use crate::mcp_session::{digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

impl Slot {
    fn origin(&self) -> &str {
        match &self.def {
            Embed::File { from, .. } | Embed::Block { from, .. } => from,
        }
    }
    fn describe(&self, row: usize) -> Value {
        let v = &self.view;
        let doc = v.data.as_ref().and_then(|d| d.as_ref().ok());
        let revision = doc.and_then(Document::file_revision);
        let table = doc.and_then(|d| d.table.as_ref().ok());
        let pos = v.displayed_scroll().offset();
        let max = v.displayed_scroll().max_offset();
        json!({"x":-f32::from(pos.x),"y":-f32::from(pos.y),"maxX":f32::from(max.x),"maxY":f32::from(max.y),"row":row,"from":self.origin(),"file":matches!(self.def,Embed::File{..}).then_some(&v.path),
        "requestedView":self.def.requested_view().ok().flatten(),"canTryFirst":self.can_try_first(),
        "cardLayout":v.card_metrics(),"viewSearch":doc.filter(|_|v.choosing_inline_view()).and_then(|d|v.search_state(d)),"rowSearch":v.row_search_state(),"editingSummary":v.summary.is_some(),"interruptedRange":v.interrupted_range,"selection":v.range_state(),"linkPanel":v.link_panel(),"snapshot":v.mcp_token(revision.unwrap_or_default()),"revision":revision,
        "pending":self.pending||v.data.is_none(),"checking":v.checking,"external":v.external,
        "error":v.data.as_ref().and_then(|d|d.as_ref().err()).map(ToString::to_string).or_else(||doc.and_then(|d|d.table.as_ref().err()).map(ToString::to_string)),
        "viewIndex":v.index,"viewKind":doc.and_then(|d|d.view_kind(v.index)),"linkName":doc.and_then(|d| d.link_name()),"viewCount":doc.map(|d|d.views.len()),"source":v.source,"found":v.found,"hiddenRows":v.folds.hidden_rows,
        "page":v.offset/PAGE,"pageSize":PAGE,"sortColumn":v.sort.map(|x|x.0),"descending":v.sort.map(|x|x.1),"total":table.map(|t|t.rows.len())})
    }
    fn details(&self, a: &Value, mut reply: Value) -> Reply {
        let doc = self
            .view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Base unavailable")?;
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let section = a["section"].as_str().unwrap_or("table");
        if matches!(section,"summaries"|"summaryDefinitions") {
            return self.view.mcp_summaries(doc,a,reply);
        }
        if section == "views" {return self.view.mcp_views(doc,a,reply);}
        if section == "rows" {
            return self.view.mcp_rows(doc, a, reply);
        }
        if a.get("snapshot").is_some() || a.get("filter").is_some() {
            return Err("Search options require section=rows or views");
        }
        let (items, next) = match section {
            "appearance" => {
                let style=doc.appearance_at(self.view.index).map_err(|_|"Cannot read appearance")?;
                if offset>1{return Err("Invalid appearance offset");}
                let settings=crate::bases::mcp::appearance_settings(style);
                if settings.is_null(){return Err("Choose a cards or list view");}
                record_page(a,offset,1,std::iter::once(settings).skip(offset))?
            }
            "filters" => {
                let filters=doc.filters_at(self.view.index).map_err(|_|"Cannot read filters")?;
                if offset>1{return Err("Invalid filters offset");}
                let settings=json!({"common":filters.common,"local":filters.local});
                record_page(a,offset,1,std::iter::once(settings).skip(offset))?
            }
            "grouping" => {
                let g=doc.grouping_at(self.view.index).map_err(|_|"Cannot read saved grouping")?;
                if offset>1{return Err("Invalid grouping offset");}
                let settings=json!({"property":g.property,"descending":g.descending,"order":g.order,"rowLimit":g.limit});
                record_page(a,offset,1,std::iter::once(settings).skip(offset))?
            }
            "columns" | "sort" => return self.view.mcp_columns(doc,a,reply),
            "formulas" => {
                let formulas=doc.base_formulas().map_err(|_|"Unsupported formula definitions")?;
                reply["total"]=json!(formulas.len());
                if offset>formulas.len(){return Err("Invalid formula offset");}
                record_page(a,offset,formulas.len(),formulas.into_iter().skip(offset).take(limit)
                    .map(|(name,expression)|json!({"key":format!("formula.{name}"),"name":name,"expression":expression})))?
            }
            "source" => record_page(
                a,
                offset,
                1,
                std::iter::once(json!({"source":doc.source})).skip(offset),
            )?,
            "table" => {
                let t = doc
                    .table
                    .as_ref()
                    .map_err(|_| "Table unavailable. Inspect views or source")?;
                reply["presentation"] = json!(match t.presentation {
                    Presentation::Table => "table",
                    Presentation::Cards { .. } => "cards",
                    Presentation::List { .. } => "list",
                });
                reply["headers"] = json!(t.headers);
                if let Ok((rules,names))=doc.summary_options_at(self.view.index) {
                    reply["summary"]=json!({"rules":rules,"definitions":names,
                        "functions":crate::bases::rename::summaries::FUNCTIONS.map(|(key,_)|key)});
                }
                if t.presentation==Presentation::Table{reply["columnWidths"]=json!(t.widths);}
                reply["columnKeys"] = json!((0..t.headers.len()).map(|i| t.column_key(i)).collect::<Vec<_>>());
                reply["noteKeys"] = json!((0..t.headers.len()).map(|i| t.note_key(i)).collect::<Vec<_>>());
                reply["groupLabel"] = json!(t.group_label);
                reply["skipped"] = json!(t.skipped);
                reply["incompleteYaml"] = json!(t.incomplete_yaml);
                reply["incompleteBacklinks"] = json!(t.incomplete_backlinks);
                record_page(
                    a,
                    offset,
                    t.rows.len(),
                    t.rows.iter().enumerate().skip(offset).take(limit).map(
                        |(i, r)| json!({"index":i,"path":r.path,"group":r.group,"groupState":self.view.group_state(t,i),"cells":r.cells,"cellLinks":r.link_cells,"cover":super::super::cards::describe_cover(r)}),
                    ),
                )?
            }
            _ => return Err("Unknown section"),
        };
        if section=="table" && let Ok(table)=&doc.table {
            reply["summaries"]=crate::bases::mcp::summary_page(table,offset,items.len());
        }
        reply["items"] = json!(items);
        reply["section"] = json!(section);
        reply["nextOffset"] = json!(next);
        Ok(reply)
    }
}

impl Desk {
    pub(crate) fn mcp_note_blocks(
        &mut self,
        host: Host,
        window_reader: Option<(&[vault::ReadingLine], &Arc<vault::ReadingSources>)>,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let query = matches!(name, "desktop_query_blocks" | "desktop_query_control");
        let enabled = if query {
            self.workspace.search_enabled
        } else {
            self.workspace.bases
        };
        if !enabled
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.zoom.is_some()
        {
            return Err("Enable the relevant module and finish the current interaction");
        }
        let linked = self.linked_block_host(host, cx);
        let (t, blocks, queries, reader) = if let Some((t, _)) = &linked {
            let (blocks, queries) = match host {
                Host::Pane(PaneTarget::Active) => (&self.embeds.bases, &self.embeds.blocks),
                Host::Pane(p) => {
                    let pane = p.pane(self).ok_or("Pane changed")?;
                    (&pane.embeds.bases, &pane.embeds.blocks)
                }
                Host::Window(id) => {
                    let v = self.window_blocks.get(&id).filter(|v| v.active && v.window == w.window_handle())
                        .ok_or("Window changed")?;
                    (&v.blocks, &v.queries)
                }
            };
            (*t, blocks, queries, None)
        } else {
            match host {
                Host::Pane(PaneTarget::Active) => {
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
                    (t, &self.embeds.bases, &self.embeds.blocks, reader)
                }
                Host::Window(id) => {
                    let h = w.window_handle();
                    let t = self
                        .window_tab(h)
                        .filter(|t| t.e.entity_id() == id)
                        .ok_or("Window changed")?;
                    let win = self
                        .window_blocks
                        .get(&id)
                        .filter(|v| v.active && v.window == h)
                        .ok_or("No active blocks")?;
                    match (&win.page, window_reader) {
                        (window::Page::Reader(weak), Some((_, sources)))
                            if weak.ptr_eq(&Arc::downgrade(sources)) => {}
                        (_, None) if win.live_in(t, cx) => {}
                        _ => return Err("Wait for window refresh"),
                    }
                    (t, &win.blocks, &win.queries, window_reader)
                }
                Host::Pane(target) => {
                    let (tab, p) = self.split_note(target, cx)?;
                    let reader = p.state.reading.then_some((p.page.as_slice(), &p.embeds.sources));
                    (tab, &p.embeds.bases, &p.embeds.blocks, reader)
                }
            }
        };
        let mirror = linked.as_ref().map(|(_, e)| e);
        let field = mirror.or_else(|| match host {
            Host::Pane(p) => p.pane(self).map(|p| &p.mirror),
            _ => None,
        }).unwrap_or(&t.e);
        let editor = field.read(cx);
        if t.opening
            || t.conflict.is_some()
            || editor.is_composing()
            || !query && !blocks.slots.is_empty() && !blocks.belongs_to(&t.n.path, &self.window_epoch)
        {
            return Err("Wait for the note and its blocks to refresh");
        }
        if query {
            let action = queries.query_request(self, t, host, field, mirror.is_some(), reader, name, a, cx)?;
            let query_blocks::QueryAction::Reveal(row) = action else {
                return self.apply_query_action(host, action, w, cx);
            };
            if reader.is_none() {
                let marker = editor.text().line_to_byte_idx(row, ropey::LineType::LF);
                live::video::reveal_embed(marker, field, cx);
            } else if let Host::Pane(pane) = host {
                self.reveal_note_row(pane, row)?;
            }
            cx.notify();
            return Ok(json!({"dispatched":true}));
        }
        let live = if reader.is_none() {
            if !self.workspace.live {
                return Err("Use Reading or Live Preview");
            }
            let defs = self.current_base_defs(host, LIMIT, cx)?;
            if defs.iter().any(|(row, def)| !blocks.slots.get(row).is_some_and(|s| &s.def == def)) {
                return Err("Wait for the Base blocks to refresh");
            }
            Some(defs)
        } else {
            None
        };
        let mut list = Vec::new();
        for (&row, s) in &blocks.slots {
            if let Some((rows, _)) = reader {
                if rows.get(row).and_then(|l| l.base.as_ref()) != Some(&s.def) {
                    return Err("Reader changed");
                }
            } else if live.as_ref().and_then(|defs| defs.get(&row)) != Some(&s.def) {
                continue;
            }
            let mut block=s.describe(row);
            block["canClearAnchor"]=json!(self.can_clear_anchor((host,row)));
            block["pinCandidate"]=json!(self.pin_candidate((host,row)));
            if let Some(Ok(doc))=&s.view.data {
                let path=if doc.file_revision().is_some(){s.view.path.as_str()}else{s.origin()};
                block["propertyHistory"]=self.property_steps.state(path,doc);
            }
            list.push(block);
        }
        let mode = if reader.is_some() { "reading" } else { "live" };
        let token = digest_hex(&format!(
            "{:?}/{mode}/{:?}/{}/{}",
            (t.e.entity_id(), field.entity_id(), &t.n.rev),
            reader.map(|(_, s)| Arc::as_ptr(s)),
            digest_hex(&editor.value()),
            json!(list)
        ));
        if a.get("token").is_some() && a["token"] != token {
            return Err("Blocks changed. Refresh desktop_base_embeds");
        }
        let read = name == "desktop_base_embeds";
        let mut reply = json!({"token":token,"mode":mode,"linked":mirror.is_some(),"note":t.n.path,"ownerRevision":t.n.rev,"blockLimit":LIMIT});
        if read && a.get("row").is_none() {
            if ["section", "offset", "itemOffset", "limit", "snapshot", "filter"]
                .iter()
                .any(|k| a.get(*k).is_some())
            {
                return Err("Choose a block row first");
            }
            reply["blocks"] = json!(list);
            return Ok(reply);
        }
        if a["token"] != token {
            return Err("Supply token from desktop_base_embeds");
        }
        let number = |key: &str| {
            a[key]
                .as_u64()
                .map(|n| n as usize)
                .ok_or("Missing numeric argument")
        };
        let row = number("row")?;
        reply["block"] = list
            .into_iter()
            .find(|b| b["row"] == row)
            .ok_or("Block unavailable")?;
        let s = &blocks.slots[&row];
        if let Some((_, sources)) = reader
            && !self.current_link_origin(&t.n.path, s.origin(), sources, cx)
        {
            return Err("Embedded note changed");
        }
        if read {
            return s.details(a, reply);
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        if !super::super::selection::valid_range_fields(a, op == "range") {
            return Err("Check range parameters");
        }
        if !super::super::cell_links::valid_fields(a, op == "cellLink") {
            return Err("Check cellLink parameters");
        }
        let picking = matches!(op, "chooseResult"|"focusResult");
        let picking_view = picking && s.view.choosing_inline_view();
        let picking_row = picking && !picking_view;
        let searching = matches!(op, "searchRows" | "searchViews");
        for (key, allowed) in [
            ("filter",if searching {op} else {"searchRows"}),
            ("rowPath", "cellLink"),
            ("coverPath","openCover"),
            ("x", "scroll"),
            ("y", "scroll"),
            ("index", if picking_row || matches!(op, "openCover" | "revealRow" | "foldGroup") { op } else { "openRow" }),
            ("path", if picking_row || matches!(op, "openCover" | "revealRow" | "foldGroup") { op } else { "openRow" }),
            ("collapsed", if op == "foldAll" { op } else { "foldGroup" }),
            ("page", "page"),
            ("column", if picking_row {op} else {"sort"}),
            ("descending", "sort"),
            ("viewIndex", if picking_view {op} else {"view"}),
            ("viewName", if picking_view {op} else {"pinView"}),
            ("ownerRevision", if op == "clearAnchor" {op} else {"pinView"}),
        ] {
            if a.get(key).is_some() && op != allowed {
                return Err("Unexpected operation parameter");
            }
        }
        let v = &s.view;
        let weak = Arc::downgrade(&v.generation);
        let at = (host, row);
        let done = json!({"dispatched":true});
        if op == "reveal" {
            if reader.is_none() {
                let marker = editor.text().line_to_byte_idx(row, ropey::LineType::LF);
                live::video::reveal_embed(marker, field, cx);
            } else if let Host::Pane(pane) = host {
                self.reveal_note_row(pane, row)?;
            }
            cx.notify();
            return Ok(done);
        }
        if op == "closeSearch" {
            let field = v.inline_search_id().ok_or("Search closed")?;
            if !self.close_inline_search(field,w,cx) {return Err("Finish composing first")}
            return Ok(done);
        }
        if v.inline_search_id().is_some() && !picking && !searching {
            return Err("Finish the inline search first");
        }
        if s.pending || v.checking {
            return Err("Wait for Base refresh");
        }
        let doc = v.data.as_ref().and_then(|d| d.as_ref().ok());
        if op == "refresh" {
            self.inline_reload(at, &weak, doc.map(|_| v.index), cx);
            return Ok(done);
        }
        if op == "firstView" && s.can_try_first() {
            self.inline_reload(at, &weak, Some(0), cx);
            return Ok(done);
        }
        let doc = doc.ok_or("Base unavailable")?;
        if searching || picking {
            if doc.file_revision().is_some_and(|r| self.v.base_changed(&v.path,r)) {
                return Err("Base changed. Refresh first");
            }
            if picking_view {
                let field = v.inline_search_id().ok_or("Open searchViews first")?;
                let index = number("viewIndex")?;
                if !doc.views.get(index).is_some_and(|name|a["viewName"]==*name) {
                    return Err("Check viewIndex and exact viewName");
                }
                self.pick_view_result(Some(at),field,index,op=="chooseResult",w,cx)?;
            } else if picking_row {
                let field = v.inline_search_id().ok_or("Open searchRows first")?;
                let index = number("index")?;
                let column = a.get("column").map(|_|number("column")).transpose()?;
                doc.table.as_ref().ok().and_then(|t|t.rows.get(index))
                    .filter(|item|a["path"]==item.path).ok_or("Check absolute index and exact path")?;
                self.pick_row_result(field,index,column,op=="chooseResult",w,cx)?;
            } else {
                let filter = a["filter"].as_str().filter(|q|q.chars().count()<=256 && !q.contains(['\n','\r']))
                    .ok_or("Supply a single-line filter up to 256 characters")?;
                self.open_inline_search(at,&weak,filter,op=="searchViews",w,cx)?;
            }
            return Ok(done);
        }
        if matches!(op, "pinView" | "clearAnchor") {
            let clear = op == "clearAnchor";
            if !clear && a["viewName"] != s.pin_name().ok_or("Select a different named view in Live Preview")? {
                return Err("Supply exact pinCandidate");
            }
            if reader.is_some() || a["ownerRevision"] != t.n.rev {
                return Err("Supply ownerRevision in Live Preview");
            }
            let queued = self.edit_embed_anchor(at,clear,&weak,w,cx).map_err(|_|"Refresh the saved note and Base in Live Preview")?;
            return Ok(if queued { json!({"state":"queued"}) } else { done });
        }
        if !v.mcp_idle()
            || doc
                .file_revision()
                .is_some_and(|r| self.v.base_changed(&v.path, r))
        {
            return Err("Base busy or changed. Refresh first");
        }
        if op == "openCover" {
            let path=a["coverPath"].as_str().ok_or("Missing coverPath")?;
            self.open_card_cover(Some(at),&weak,number("index")?,a["path"].as_str().ok_or("Missing row path")?,path,w,cx)?;
            return Ok(json!({"dispatched":true,"path":path}));
        }
        if op == "range" {
            return self.mcp_range(Some(at), &weak, a, w, cx);
        }
        if op == "cellLink" {
            return self.mcp_cell_links(Some(at), &weak, a, w, cx);
        }
        if op == "copyViewLink" {
            return super::super::mcp::copy_view_link(&self.v, &v.path, doc, self.workspace.links.markdown, cx);
        }
        if op == "copyTsv" {
            if v.source {
                return Err("Switch to table first");
            }
            return super::super::mcp::copy_result(doc, cx);
        }
        if op == "copyBlock" {
            let text = vault::base_markdown(&doc.source).map_err(|_| "Review unsupported Base fields before copying as Markdown")?;
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            return Ok(json!({"copied":true}));
        }
        let table = || doc.table.as_ref().map_err(|_| "No table");
        if v.source && matches!(op, "sort" | "restoreOrder" | "page" | "openRow") {
            return Err("Switch to table first");
        }
        match op {
            "view" => {
                let index = number("viewIndex")?;
                if index >= doc.views.len() {
                    return Err("Unknown view");
                }
                self.inline_reload(at, &weak, Some(index), cx);
            }
            "open" | "openRow" => {
                let (path, index) = if op == "open" {
                    if !matches!(s.def, Embed::File { .. }) || !self.v.is_base(&v.path) {
                        return Err("No linked Base");
                    }
                    (v.path.clone(), Some(v.index))
                } else {
                    let i = number("index")?;
                    if v.folds.hidden(table()?, i) { return Err("Expand the group first"); }
                    let path = &table()?
                        .rows
                        .get(i)
                        .filter(|r| (v.offset..v.offset + PAGE).contains(&i) && a["path"] == r.path)
                        .ok_or("Check current page, index and path")?
                        .path;
                    if !self.v.contains_note(path)
                        && !self.v.is_board(path)
                        && !self.v.is_base(path)
                    {
                        return Err("Unsupported row target");
                    }
                    (path.clone(), None)
                };
                match host {
                    Host::Window(id) => {
                        self.open_window_target(id, path, WindowAction::Base(index), w, cx)
                    }
                    Host::Pane(pane) => {
                        if !self.focus_base_host(pane, w, cx) {
                            return Err("Pane changed");
                        }
                        if index.is_some() {
                            self.show_base(path, index, w, cx)
                        } else {
                            self.action(Cmd::Open(path), w, cx)
                        }
                    }
                }
            }
            "foldGroup" | "foldAll" => {
                let index = if op == "foldGroup" {
                    let i = number("index")?;
                    table()?.rows.get(i).filter(|r| a["path"] == r.path)
                        .ok_or("Check row index and exact path")?;
                    Some(i)
                } else { None };
                let closed = a["collapsed"].as_bool().ok_or("Expected boolean collapsed")?;
                self.panel_mut(Some(at), &weak).ok_or("Block changed")?.set_fold(index, closed)?;
            }
            "revealRow" => {
                let index = number("index")?;
                table()?.rows.get(index).filter(|r| a["path"] == r.path)
                    .ok_or("Check row index and exact path")?;
                if !self.panel_mut(Some(at), &weak).ok_or("Block changed")?.reveal_row(index, w, cx) {
                    return Err("Row unavailable");
                }
            }
            "scroll" => {
                let scroll = v.displayed_scroll();
                let max = scroll.max_offset();
                let x = px(number("x")? as f32).min(max.x);
                let y = px(number("y")? as f32).min(max.y);
                scroll.set_offset(point(-x, -y));
            }
            "page" => {
                let start = number("page")?.checked_mul(PAGE).ok_or("Invalid page")?;
                if start >= table()?.rows.len() {
                    return Err("Invalid page");
                }
                self.panel_mut(Some(at), &weak)
                    .ok_or("Block changed")?
                    .move_page(start)
            }
            "sort" | "restoreOrder" => {
                let order = if op == "sort" {
                    Some((number("column")?, a["descending"] == true))
                } else {
                    None
                };
                if !self
                    .panel_mut(Some(at), &weak)
                    .ok_or("Block changed")?
                    .set_order(order)
                {
                    return Err("Column unavailable");
                }
            }
            "source" | "table" => {
                let view = self.panel_mut(Some(at), &weak).ok_or("Block changed")?;
                view.selection = None;
                view.source = op == "source"
            }
            _ => return Err("Unknown operation"),
        }
        cx.notify();
        Ok(done)
    }
}
