use super::*;
use crate::mcp_session::{digest_hex, record_page};
use card::{Destination, Navigation};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

fn describe(desk: &Desk, destination: &Destination, available: bool) -> Value {
    use crate::search_panel::SearchOpen;
    let mut value = match destination {
        Destination::Canvas(board::thumbnail::Hit::Node(index)) => {
            json!({"kind":"canvasNode","index":index})
        }
        Destination::Canvas(board::thumbnail::Hit::Edge(index)) => {
            json!({"kind":"canvasEdge","index":index})
        }
        Destination::Target(PreviewTarget::Media(path, time)) => {
            let (start, end) = time.milliseconds();
            json!({"kind":"media","path":path,"startMs":start,"endMs":end})
        }
        Destination::Target(PreviewTarget::PdfPage(path, page)) => {
            json!({"kind":"pdf","path":path,"page":page})
        }
        Destination::Target(PreviewTarget::BaseView(path, index, name)) => {
            json!({"kind":"base","path":path,"viewIndex":index,"viewName":name})
        }
        Destination::Target(PreviewTarget::Visit { path, byte, .. }) => {
            json!({"kind":"visit","path":path,"savedByte":byte})
        }
        Destination::Target(PreviewTarget::File(path, row)) => {
            json!({"kind":"file","path":path,"row":row})
        }
        Destination::Target(PreviewTarget::Link(from, link)) => {
            json!({"kind":"link","from":from,"link":link})
        }
        Destination::Resolved(path, fragment)
        | Destination::Target(PreviewTarget::Fragment(path, fragment)) => {
            json!({"kind":"resolved","path":path,"fragment":fragment})
        }
        Destination::Web { url, .. } => json!({"kind":"web","url":url}),
        Destination::Tag(tag) => json!({"kind":"tag","tag":tag}),
    };
    value["canOpenTab"] =
        json!(available && destination.supports_place(desk, SearchOpen::Duplicate));
    value["canSplit"] =
        json!(available && destination.supports_place(desk, SearchOpen::split(false)));
    value["canOpenWindow"] =
        json!(available && destination.supports_place(desk, SearchOpen::WINDOW));
    value
}

impl Desk {
    pub(crate) fn preview_visit(
        &mut self,
        target: PreviewTarget,
        window: Option<AnyWindowHandle>,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let pos = self.agent_preview_position(w, cx)?;
        self.preview_visit_at(target, window, pos, cx)
    }

    pub(crate) fn preview_visit_at(
        &mut self,
        target: PreviewTarget,
        window: Option<AnyWindowHandle>,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> Reply {
        if !self.workspace.page_preview || self.file_host.is_some() {
            return Err("Enable page preview and finish file operations");
        }
        self.begin_hover(target, pos, None, None, false, cx);
        let h = self.hover.as_mut().ok_or("Preview unavailable")?;
        h.visit_window = window;
        h.pinned = true;
        cx.notify();
        Ok(json!({"pending":true,"moved":false,"positionRestored":null}))
    }

    pub(crate) fn agent_search_preview(
        &mut self,
        path: String,
        row: Option<u32>,
        origin: SearchSource,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if !self.workspace.page_preview
            || !origin.current(self, cx)
            || !self.previewable_file(&path)
        {
            return Err("Enable page preview and choose a previewable result");
        }
        let pos = self.agent_preview_position(w, cx)?;
        self.begin_hover(
            PreviewTarget::File(path, row),
            pos,
            None,
            Some(origin),
            false,
            cx,
        );
        cx.notify();
        Ok(json!({"pending":true}))
    }

    pub(crate) fn mcp_hover(
        &mut self,
        host: Option<AnyWindowHandle>,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        self.validate_hover(cx);
        let read = name == "desktop_hover";
        let window = host.map(|_| w.window_handle());
        let Some(h) = self.hover.as_ref().filter(|h| h.in_window(window)) else {
            if read && a.get("token").is_none() {
                return Ok(json!({"active":false}));
            }
            return Err("Preview closed or window changed");
        };
        let token = digest_hex(&format!(
            "{}/{:?}/{:?}/{:?}/{:p}",
            h.serial,
            h.target,
            window.map(|w| w.window_id()),
            self.document_pane_signature(),
            Arc::as_ptr(&self.main_links[0].group)
        ));
        if (!read || a.get("token").is_some()) && a["token"] != token {
            return Err("Preview changed. Refresh desktop_hover");
        }
        let title = Destination::Target(h.target.clone());
        if read {
            let mut answer = json!({"active":true,"strictLineBreaks":h.strict_line_breaks,"token":token,"pending":h.result.is_none(),"title":describe(self, &title, h.result.as_ref().is_some_and(Result::is_ok)),
                "rendered":h.bounds.get().is_some(),"x":-f32::from(h.scroll.offset().x),"maxX":f32::from(h.scroll.max_offset().x),"y":-f32::from(h.scroll.offset().y),"maxY":f32::from(h.scroll.max_offset().y)});
            answer["pinned"] = json!(h.pinned);
            answer["moving"] = json!(h.moving());
            answer["backCount"] = json!(h.history.back.len());
            answer["forwardCount"] = json!(h.history.forward.len());
            answer["positioned"] = json!(h.placement.origin.is_some());
            answer["viewport"] = json!({"width": f32::from(w.viewport_size().width),
                "height": f32::from(w.viewport_size().height)});
            answer["expanded"] = json!(h.expanded);
            answer["bounds"] = json!(h.bounds.get().map(|b| json!({
                "left": f32::from(b.left()), "top": f32::from(b.top()),
                "width": f32::from(b.size.width), "height": f32::from(b.size.height)
            })));
            match &h.result {
                None => {}
                Some(Err(message)) => answer["error"] = json!(message),
                Some(Ok(data)) => {
                    answer["path"] = json!(data.path);
                    if let Some(canvas) = &data.canvas {
                        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
                        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                        let edges = match a.get("canvasLayer").and_then(Value::as_str) {
                            None | Some("nodes") => false,
                            Some("edges") => true,
                            _ => return Err("Unknown Canvas layer"),
                        };
                        let total = if edges {
                            canvas.edges.len()
                        } else {
                            canvas.nodes.len()
                        };
                        answer["canvasLayer"] = json!(if edges { "edges" } else { "nodes" });
                        if (offset > 0 || a.get("itemOffset").is_some()) && a.get("token").is_none()
                        {
                            return Err("Supply the token from the first Canvas preview page");
                        }
                        if offset > total {
                            return Err("Invalid Canvas preview offset");
                        }
                        let records = (offset..total).take(limit).map(|i| {
                            if edges {
                                canvas.edge_record(i)
                            } else {
                                canvas.nodes[i].record(i)
                            }
                        });
                        let (items, next) = record_page(a, offset, total, records)?;
                        answer["canvas"] = canvas.summary.clone();
                        answer["canvas"]["canOpenTab"] =
                            json!(self.can_open_document_tab(&data.path));
                        answer["canvas"]["canSplit"] = json!(self.can_split_quick_file(&data.path));
                        answer["canvas"]["canOpenWindow"] = json!(
                            self.workspace.canvas && !self.file_openings.contains_key(&data.path)
                        );
                        answer["items"] = json!(items);
                        answer["total"] = json!(total);
                        answer["nextOffset"] = json!(next);
                    }
                    if let Some(media) = &data.media {
                        let (start, end) = media.time.milliseconds();
                        answer["media"] = json!({
                            "kind":if media.video {"video"} else {"audio"},
                            "bytes":media.bytes, "durationMs":media.duration_ms, "startMs":start, "endMs":end,
                            "sampleRate":media.sample_rate, "waveformMs":media.waveform_ms,
                            "peaks":media.peaks,
                            "framePending":h.frame_pending,
                            "frame":data.picture.as_ref().map(|(_, [width,height])| json!({"width":width,"height":height,"requestedMs":start})),

                        });
                    } else if let Some((_, [width, height])) = &data.picture {
                        answer["image"] =
                            json!({"width":width,"height":height,"description":data.text});
                    } else {
                        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
                        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                        answer["page"] = json!(data.pages.index);
                        answer["pages"] = json!(data.pages.count());
                        answer["truncated"] = json!(data.pages.truncated);
                        if let Some(base) = &data.base {
                            answer["base"] = json!({"viewIndex":base.index,"name":base.name,"revision":base.revision,
                                "definitionChanged":self.v.base_changed(&data.path,&base.revision),
                                "randomSample":base.random_sample,"presentation":base.presentation,"appearance":base.appearance(),"covers":base.cover_progress(),"total":base.total,"retained":base.rows.len(),
                                "groupLabel":base.group_label,"emptySummary":if base.total==0{base.summaries.get(&0)}else{None},
                                "skipped":base.skipped,"incompleteYaml":base.incomplete_yaml,
                                "incompleteBacklinks":base.incomplete_backlinks,"savedData":true});
                            let total = data.pages.indices().count();
                            if base.presentation == "kanban" {
                                let start = data.pages.indices().next().unwrap_or_default();
                                answer["base"]["emptyLanes"] =
                                    base.empty_lanes.page(start, start + total, base.total);
                            }
                            if offset > total {
                                return Err("Invalid base preview offset");
                            }
                            let records=data.pages.indices().skip(offset).take(limit).map(|row|{
                                let item=&base.rows[row];
                                let mut targets=item.destination().map(|dest|json!({"index":0,"available":true,"canPeek":true,"label":item.path,
                                    "destination":describe(self, &dest, true)})).into_iter().collect::<Vec<_>>();
                                targets.extend(item.cell_targets().map(|(index,column,link)|json!({
                                    "index":index,"column":column,"label":link.label,"available":link.available,
                                    "canPeek":link.available && !link.web && (link.fragment.is_empty() || link.fragment.starts_with('#')),
                                    "destination":describe(self, &super::base::cell_destination(link), link.available)
                                })));
                                let summary = match &item.range {
                                    Some(range) if row==range.start || data.pages.is_first(row)=>base.summaries.get(&range.start),
                                    None if row+1==base.total=>base.summaries.get(&0),
                                    _=>None,
                                };
                                json!({"row":row,"path":item.path,"group":item.group,"headers":base.headers,
                                    "groupRange":item.range,"summary":summary,
                                    "cells":item.cells,"imageCells":item.images,"iconCells":item.icons,"groupIcons":item.group_icons,"htmlCells":item.html,"groupHtml":item.group_html,"cover":item.cover_description(),"targets":targets})
                            });
                            let (items, next) = record_page(a, offset, total, records)?;
                            answer["items"] = json!(items);
                            answer["nextOffset"] = json!(next);
                            answer["total"] = json!(total);
                            return Ok(answer);
                        }
                        answer["startRow"] = json!(data.pages.start);
                        let total = data.page_lines().count();
                        let records=data.page_lines().skip(offset).take(limit).map(|(row,line)|{
                            let targets=Navigation::targets(line).iter().enumerate().map(|(index,(range,dest))|{
                                let mut target = json!({"index":index,"column":null,"label":line.text.get(range.clone()),"canPeek":dest.preview_target().is_some(),"destination":describe(self, dest, true)});
                                cards::table_location(&mut target, line.table.as_ref(), &line.text, range);
                                target
                            }).collect::<Vec<_>>();
                            let mut item = json!({"row":row,"text":line.text,"targets":targets,
                                "sourceRow":data.pages.start.saturating_add(line.source_row),
                                "lastSourceRow":data.pages.start.saturating_add(line.layout.last_source_row.unwrap_or(line.source_row))});
                            cards::math_fields(&mut item, reading::source::formulas(line));
                            cards::layout_fields(&mut item, line.layout, line.heading_level);
                            item["prefixBytes"] = json!(line.layout.prefix_bytes);
                            if let Some(end) = line.layout.fold_end {
                                item["block"] = json!({"collapsed":line.layout.folded,"end":end});
                            }
                            if let Some(c) = &line.callout {
                                item["callout"] = json!({"kind":c.kind,"identifier":c.identifier.as_ref(),"icon":reading::colors::callout_icon(self.appearance.light,&c.identifier,c.kind).name(),"collapsed":c.fold});
                            }
                            if let Some(c) = &line.code {
                                let code = &c.info;
                                item["code"] = json!({"language":code.language.as_ref(),"grammar":syntax::grammar(code),
                                    "first":code.first,"last":code.last,"fenced":code.fenced,
                                    "canCopy":(code.first || data.pages.is_first(row)) && !code.contents.is_empty()});
                            }
                            if let Some(table) = &line.table {
                                item["table"] = cards::table_record(table, &line.text);
                            }
                            item
                        });
                        let (items, next) = record_page(a, offset, total, records)?;
                        answer["items"] = json!(items);
                        answer["nextOffset"] = json!(next);
                        answer["total"] = json!(total);
                    }
                }
            }
            return Ok(answer);
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        for key in [
            "reviewedUrl",
            "nodeId",
            "edgeId",
            "x",
            "y",
            "row",
            "index",
            "column",
            "formula",
            "modified",
            "tab",
            "window",
            "split",
            "below",
            "kind",
            "collapsed",
            "nested",
            "page",
        ] {
            if a.get(key).is_some()
                && !match key {
                    "x" | "y" => matches!(op, "scroll" | "move"),
                    "page" => op == "page",
                    "row" => matches!(
                        op,
                        "follow" | "peek" | "copyCellText" | "copyCode" | "copyFormula" | "fold"
                    ),
                    "kind" | "collapsed" | "nested" => op == "fold",
                    "tab" | "split" | "below" | "window" => {
                        matches!(op, "open" | "follow" | "openCard" | "openEdge")
                    }
                    "reviewedUrl" => op == "follow",
                    "nodeId" => op == "openCard",
                    "edgeId" => op == "openEdge",
                    "index" => matches!(op, "follow" | "peek" | "openCard" | "openEdge"),
                    "column" => op == "copyCellText",
                    "formula" => op == "copyFormula",
                    _ => matches!(op, "open" | "follow"),
                }
            {
                return Err("Unexpected preview argument");
            }
        }
        if h.moving() {
            return Err("Finish moving the preview and refresh desktop_hover");
        }
        if op == "close" {
            self.dismiss_hover(cx);
            return Ok(json!({"closed":true}));
        }
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.zoom.is_some()
            || !self.workspace.page_preview
        {
            return Err("Preview unavailable");
        }
        if matches!(op, "back" | "forward") {
            self.travel_preview(None, op == "forward", cx)?;
            return Ok(json!({"pending":true}));
        }
        if matches!(op, "move" | "resetPosition") {
            if h.result.is_none() {
                return Err("Wait for preview loading");
            }
            let at = if op == "move" {
                let coord = |key: &str| {
                    a[key]
                        .as_u64()
                        .map(|n| px(n as f32))
                        .ok_or("Supply both x and y in logical pixels")
                };
                Some(point(coord("x")?, coord("y")?))
            } else {
                None
            };
            let h = self.hover.as_mut().ok_or("Preview closed")?;
            h.place(at, w.viewport_size())?;
            cx.notify();
            return Ok(json!({"dispatched": true}));
        }
        if matches!(op, "pin" | "unpin" | "expand" | "restore") {
            let command = match op {
                "pin" | "unpin" => controls::Control::Pin(op == "pin"),
                _ => controls::Control::Expand(op == "expand"),
            };
            self.preview_control(command, cx)?;
            return Ok(json!({"done": true}));
        }
        let data = h
            .result
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .ok_or("Wait for a successful preview")?;
        let number = |key: &str| {
            a[key]
                .as_u64()
                .map(|n| n as usize)
                .ok_or("Missing preview coordinate or index")
        };
        if matches!(op, "open" | "follow" | "peek")
            && let Some(base) = &data.base
            && self.v.base_changed(&data.path, &base.revision)
        {
            return Err("Base changed. Reopen preview");
        }
        let dest = match op {
            "page" => {
                let page = number("page")?;
                self.set_preview_page(page, cx)?;
                return Ok(json!({"page":page}));
            }
            "fold" => {
                let kind = a["kind"].as_str().ok_or("Expected block or callout")?;
                let collapsed = a["collapsed"].as_bool().ok_or("Supply collapsed")?;
                self.set_preview_fold(
                    number("row")?,
                    kind,
                    collapsed,
                    a["nested"].as_bool().unwrap_or(false),
                    cx,
                )?;
                return Ok(json!({"collapsed":collapsed}));
            }
            "copyCellText" | "copyCode" | "copyFormula" => {
                let target = match op {
                    "copyCellText" => CopyPreview::Cell(number("column")?),
                    "copyFormula" => CopyPreview::Formula(number("formula")?),
                    _ => CopyPreview::Code,
                };
                self.copy_preview_text(number("row")?, target, cx)?;
                return Ok(json!({"copied":true}));
            }
            "scroll" => {
                let current = h.scroll.offset();
                let max = h.scroll.max_offset();
                if a.get("x").is_none() && a.get("y").is_none() {
                    return Err("Supply x or y for scrolling");
                }
                if a.get("x").is_some() && !data.base.as_ref().is_some_and(|b| b.horizontal()) {
                    return Err("Horizontal scrolling requires a table or kanban");
                }
                let x = if a.get("x").is_some() {
                    -px(number("x")? as f32).min(max.x)
                } else {
                    current.x
                };
                let y = if a.get("y").is_some() {
                    -px(number("y")? as f32).min(max.y)
                } else {
                    current.y
                };
                h.scroll.set_offset(point(x, y));
                cx.notify();
                return Ok(json!({"dispatched":true}));
            }
            "openCard" => {
                let index = number("index")?;
                let node = data
                    .canvas
                    .as_ref()
                    .and_then(|c| c.nodes.get(index))
                    .ok_or("Select an item from the current Canvas preview")?;
                if a.get("nodeId").is_some() && a["nodeId"] != node.id {
                    return Err("Canvas node changed. Refresh desktop_hover");
                }
                Destination::Canvas(board::thumbnail::Hit::Node(index))
            }
            "openEdge" => {
                let index = number("index")?;
                let edge = data
                    .canvas
                    .as_ref()
                    .and_then(|c| c.edges.get(index))
                    .ok_or("Select an edge from the current Canvas preview")?;
                if a.get("edgeId").is_some() && a["edgeId"] != edge.id {
                    return Err("Canvas edge changed. Refresh desktop_hover");
                }
                Destination::Canvas(board::thumbnail::Hit::Edge(index))
            }
            "open" => title,
            "follow" | "peek" if data.base.is_some() => {
                let row = number("row")?;
                let index = number("index")?;
                if !data.pages.indices().any(|i| i == row) {
                    return Err("Select a visible base preview row");
                }
                data.base
                    .as_ref()
                    .and_then(|b| b.rows.get(row))
                    .and_then(|r| r.destination_at(index))
                    .ok_or("Base row or cell target unavailable")?
            }
            "follow" | "peek" => {
                let row = number("row")?;
                let (_, line) = data
                    .page_lines()
                    .find(|(i, _)| *i == row)
                    .ok_or("Hidden or missing preview row")?;
                Navigation::targets(line)
                    .into_iter()
                    .nth(number("index")?)
                    .ok_or("No such preview link")?
                    .1
            }
            _ => return Err("Unknown preview operation"),
        };
        let dest = match dest {
            Destination::Web { url, .. } => {
                if op != "follow" || a["reviewedUrl"] != url || a["modified"] == true {
                    return Err(
                        "Web target requires follow with the exact reviewedUrl and no modified flag",
                    );
                }
                Destination::Web { url, agent: true }
            }
            _ if a.get("reviewedUrl").is_some() => return Err("Not a web destination"),
            other => other,
        };
        if op == "peek" {
            self.travel_preview(Some(dest), false, cx)?;
            return Ok(json!({"pending":true}));
        }
        let pop = a["window"] == true;
        let split = a["split"] == true;
        let below = a["below"] == true;
        let tab = a["tab"] == true;
        if [tab, pop, split, below].into_iter().filter(|v| *v).count() > 1 {
            return Err("Choose one of tab, split, below or window");
        }
        let mods = Modifiers {
            control: pop || split || a["modified"] == true,
            shift: pop,
            alt: pop || split,
            ..Default::default()
        };
        let place = if tab {
            Some(crate::search_panel::SearchOpen::Duplicate)
        } else if below {
            Some(crate::search_panel::SearchOpen::split(true))
        } else {
            dest.gesture(mods)
        };
        if let Some(place) = place
            && !dest.supports_place(self, place)
        {
            return Err("Preview destination unavailable for that pane");
        }
        let nav = Navigation::new(h, host);
        // Release the Desk borrow before the same callback used by the title and links.
        w.defer(cx, move |w, cx| nav.visit_at(dest, mods, place, w, cx));
        Ok(json!({"dispatched":true}))
    }
}

impl Desk {
    pub(crate) fn agent_preview_position(
        &self,
        w: &Window,
        cx: &App,
    ) -> Result<Point<Pixels>, &'static str> {
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.zoom.is_some()
            || self.hover.as_ref().is_some_and(Hover::moving)
        {
            return Err("Finish the current interaction");
        }
        let viewport = w.viewport_size();
        let size = preview_size(viewport).ok_or("Window too small for preview")?;
        let pos = point(
            (viewport.width - size.width) * 0.5 - px(12.),
            (viewport.height - size.height) * 0.5 - px(16.),
        );
        Ok(pos)
    }
}
