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
        let pos = v.scroll.offset();
        let max = v.scroll.max_offset();
        json!({"x":-f32::from(pos.x),"y":-f32::from(pos.y),"maxX":f32::from(max.x),"maxY":f32::from(max.y),"row":row,"from":self.origin(),"file":matches!(self.def,Embed::File{..}).then_some(&v.path),
        "snapshot":v.mcp_token(revision.unwrap_or_default()),"revision":revision,
        "pending":self.pending||v.data.is_none(),"checking":v.checking,"external":v.external,
        "error":v.data.as_ref().and_then(|d|d.as_ref().err()).map(ToString::to_string).or_else(||doc.and_then(|d|d.table.as_ref().err()).map(ToString::to_string)),
        "viewIndex":v.index,"viewCount":doc.map(|d|d.views.len()),"source":v.source,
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
        let (items, next) = match section {
            "views" => record_page(
                a,
                offset,
                doc.views.len(),
                doc.views
                    .iter()
                    .enumerate()
                    .skip(offset)
                    .take(limit)
                    .map(|(i, name)| json!({"viewIndex":i,"name":name})),
            )?,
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
                reply["groupLabel"] = json!(t.group_label);
                reply["skipped"] = json!(t.skipped);
                reply["incompleteYaml"] = json!(t.incomplete_yaml);
                reply["incompleteBacklinks"] = json!(t.incomplete_backlinks);
                record_page(
                    a,
                    offset,
                    t.rows.len(),
                    t.rows.iter().enumerate().skip(offset).take(limit).map(
                        |(i, r)| json!({"index":i,"path":r.path,"group":r.group,"cells":r.cells}),
                    ),
                )?
            }
            _ => return Err("Unknown section"),
        };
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
        let (t, blocks, queries, reader) = match host {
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
            _ => return Err("Focus the pane first"),
        };
        let editor = t.e.read(cx);
        if t.opening
            || t.conflict.is_some()
            || editor.is_composing()
            || !query && !blocks.belongs_to(&t.n.path, &self.window_epoch)
        {
            return Err("Wait for the note and its blocks to refresh");
        }
        if query {
            let action = queries.query_request(self, t, reader, name, a, cx)?;
            let query_blocks::QueryAction::Reveal(row) = action else {
                return self.apply_query_action(host, action, w, cx);
            };
            if reader.is_none() {
                let marker = editor.text().line_to_byte_idx(row, ropey::LineType::LF);
                live::video::reveal_embed(marker, &t.e, cx);
            } else if matches!(host, Host::Pane(_)) {
                let scroll = t.reading_scroll.clone();
                Self::reveal_reading_row(&mut self.page, row);
                scroll.scroll_to_top_of_item(row);
            }
            cx.notify();
            return Ok(json!({"dispatched":true}));
        }
        let live = if reader.is_none() {
            if !self.workspace.live {
                return Err("Use Reading or Live Preview");
            }
            Some(t.visible_base_defs(LIMIT, cx)?)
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
            list.push(s.describe(row));
        }
        let mode = if reader.is_some() { "reading" } else { "live" };
        let token = digest_hex(&format!(
            "{:?}/{mode}/{:?}/{}/{}",
            t.e.entity_id(),
            reader.map(|(_, s)| Arc::as_ptr(s)),
            digest_hex(&editor.value()),
            json!(list)
        ));
        if a.get("token").is_some() && a["token"] != token {
            return Err("Blocks changed. Refresh desktop_base_embeds");
        }
        let read = name == "desktop_base_embeds";
        let mut reply = json!({"token":token,"mode":mode,"note":t.n.path,"blockLimit":LIMIT});
        if read && a.get("row").is_none() {
            if ["section", "offset", "itemOffset", "limit"]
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
        for (key, allowed) in [
            ("x", "scroll"),
            ("y", "scroll"),
            ("index", "openRow"),
            ("path", "openRow"),
            ("page", "page"),
            ("column", "sort"),
            ("descending", "sort"),
            ("viewIndex", "view"),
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
                live::video::reveal_embed(marker, &t.e, cx);
            } else if matches!(host, Host::Pane(_)) {
                let scroll = t.reading_scroll.clone();
                Self::reveal_reading_row(&mut self.page, row);
                scroll.scroll_to_top_of_item(row);
            }
            cx.notify();
            return Ok(done);
        }
        if s.pending || v.checking {
            return Err("Wait for Base refresh");
        }
        let doc = v.data.as_ref().and_then(|d| d.as_ref().ok());
        if op == "refresh" {
            self.inline_reload(at, &weak, doc.map(|_| v.index), cx);
            return Ok(done);
        }
        let doc = doc.ok_or("Base unavailable")?;
        if !v.mcp_idle()
            || doc
                .file_revision()
                .is_some_and(|r| self.v.base_changed(&v.path, r))
        {
            return Err("Base busy or changed. Refresh first");
        }
        let table = || doc.table.as_ref().map_err(|_| "No table");
        if v.source && matches!(op, "sort" | "restoreOrder" | "page" | "openRow" | "scroll") {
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
            "scroll" => {
                table()?;
                let max = v.scroll.max_offset();
                let x = px(number("x")? as f32).min(max.x);
                let y = px(number("y")? as f32).min(max.y);
                v.scroll.set_offset(point(-x, -y));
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
                self.panel_mut(Some(at), &weak)
                    .ok_or("Block changed")?
                    .source = op == "source"
            }
            _ => return Err("Unknown operation"),
        }
        cx.notify();
        Ok(done)
    }
}
