use super::*;
use crate::mcp_session::{digest_hex, record_page};
use card::{Destination, Navigation};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

fn describe(destination: &Destination) -> Value {
    match destination {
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
        Destination::Resolved(path,fragment) => json!({"kind":"resolved","path":path,"fragment":fragment}),
        Destination::Tag(tag) => json!({"kind":"tag","tag":tag}),
    }
}

impl Desk {
    pub(crate) fn preview_visit(
        &mut self,
        target: PreviewTarget,
        window: Option<AnyWindowHandle>,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if !self.workspace.page_preview || self.file_host.is_some() {
            return Err("Enable page preview and finish file operations");
        }
        let pos = self.agent_preview_position(w, cx)?;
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
        if !self.workspace.page_preview || !origin.current(self, cx) || !self.previewable_file(&path) {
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
            "{}/{:?}/{:?}",
            h.serial,
            h.target,
            window.map(|w| w.window_id())
        ));
        if (!read || a.get("token").is_some()) && a["token"] != token {
            return Err("Preview changed. Refresh desktop_hover");
        }
        let title = Destination::Target(h.target.clone());
        if read {
            let mut answer = json!({"active":true,"strictLineBreaks":h.strict_line_breaks,"token":token,"pending":h.result.is_none(),"title":describe(&title),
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
                    if let Some((_, [width, height])) = &data.picture {
                        answer["image"] =
                            json!({"width":width,"height":height,"description":data.text});
                    } else {
                        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
                        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                        answer["page"] = json!(data.pages.index);
                        answer["pages"] = json!(data.pages.count());
                        answer["truncated"] = json!(data.pages.truncated);
                        if let Some(base)=&data.base {
                            answer["base"]=json!({"viewIndex":base.index,"name":base.name,"revision":base.revision,
                                "definitionChanged":self.v.base_changed(&data.path,&base.revision),
                                "presentation":base.presentation,"appearance":base.appearance(),"covers":base.cover_progress(),"total":base.total,"retained":base.rows.len(),
                                "groupLabel":base.group_label,"emptySummary":if base.total==0{base.summaries.get(&0)}else{None},
                                "skipped":base.skipped,"incompleteYaml":base.incomplete_yaml,
                                "incompleteBacklinks":base.incomplete_backlinks,"savedData":true});
                            let total=data.pages.indices().count();
                            if offset>total{return Err("Invalid base preview offset");}
                            let records=data.pages.indices().skip(offset).take(limit).map(|row|{
                                let item=&base.rows[row];
                                let mut targets=item.destination().map(|dest|json!({"index":0,"available":true,"canPeek":true,"label":item.path,
                                    "destination":describe(&dest)})).into_iter().collect::<Vec<_>>();
                                targets.extend(item.cell_targets().map(|(index,column,link)|json!({
                                    "index":index,"column":column,"label":link.label,"available":link.available,
                                    "canPeek":link.available && (link.fragment.is_empty() || link.fragment.starts_with('#')),
                                    "destination":{"kind":"resolved","path":link.path,"fragment":link.fragment}
                                })));
                                let summary = match &item.range {
                                    Some(range) if row==range.start || data.pages.is_first(row)=>base.summaries.get(&range.start),
                                    None if row+1==base.total=>base.summaries.get(&0),
                                    _=>None,
                                };
                                json!({"row":row,"path":item.path,"group":item.group,"headers":base.headers,
                                    "groupRange":item.range,"summary":summary,
                                    "cells":item.cells,"cover":item.cover_description(),"targets":targets})
                            });
                            let (items,next)=record_page(a,offset,total,records)?;
                            answer["items"]=json!(items);
                            answer["nextOffset"]=json!(next);
                            answer["total"]=json!(total);
                            return Ok(answer);
                        }
                        answer["startRow"] = json!(data.pages.start);
                        let total = data.page_lines().count();
                        let records=data.page_lines().skip(offset).take(limit).map(|(row,line)|{
                            let targets=Navigation::targets(line).iter().enumerate().map(|(index,(range,dest))|{
                                let column = line.table.as_ref().and_then(|t| t.cells.iter()
                                    .position(|c| c.start <= range.start && range.end <= c.end));
                                json!({"index":index,"column":column,"label":line.text.get(range.clone()),"canPeek":dest.preview_target().is_some(),"destination":describe(dest)})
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
        for key in ["x", "y", "row", "index", "column", "formula", "modified", "window", "kind", "collapsed", "nested", "page"] {
            if a.get(key).is_some()
                && !match key {
                    "x" | "y" => matches!(op, "scroll" | "move"),
                    "page" => op == "page",
                    "row" => matches!(op, "follow" | "peek" | "copyCellText" | "copyCode" | "copyFormula" | "fold"),
                    "kind" | "collapsed" | "nested" => op == "fold",
                    "index" => matches!(op, "follow" | "peek"),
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
            if h.result.is_none() { return Err("Wait for preview loading"); }
            let at = if op == "move" {
                let coord = |key: &str| a[key].as_u64().map(|n| px(n as f32))
                    .ok_or("Supply both x and y in logical pixels");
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
        if matches!(op,"open"|"follow"|"peek") && let Some(base)=&data.base && self.v.base_changed(&data.path,&base.revision) {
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
                self.set_preview_fold(number("row")?, kind, collapsed, a["nested"].as_bool().unwrap_or(false), cx)?;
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
                let current=h.scroll.offset();
                let max=h.scroll.max_offset();
                if a.get("x").is_none() && a.get("y").is_none() {
                    return Err("Supply x or y for scrolling");
                }
                if a.get("x").is_some() && !data.base.as_ref().is_some_and(|b|matches!(b.style,vault::bases::Presentation::Table)){
                    return Err("Horizontal scrolling requires a base table");
                }
                let x=if a.get("x").is_some(){-px(number("x")? as f32).min(max.x)}else{current.x};
                let y=if a.get("y").is_some(){-px(number("y")? as f32).min(max.y)}else{current.y};
                h.scroll.set_offset(point(x,y));
                cx.notify();
                return Ok(json!({"dispatched":true}));
            }
            "open" => title,
            "follow" | "peek" if data.base.is_some() => {
                let row = number("row")?;
                let index = number("index")?;
                if !data.pages.indices().any(|i|i==row) {
                    return Err("Select a visible base preview row");
                }
                data.base.as_ref().and_then(|b|b.rows.get(row)).and_then(|r|r.destination_at(index))
                    .ok_or("Base row or cell target unavailable")?
            }
            "follow" | "peek" => {
                let row = number("row")?;
                let (_, line) = data.page_lines()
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
        if op == "peek" {
            self.travel_preview(Some(dest), false, cx)?;
            return Ok(json!({"pending":true}));
        }
        let pop = a["window"] == true;
        if pop && !matches!(dest, Destination::Target(PreviewTarget::Link(..))) {
            return Err("Only links support window");
        }
        let mods = Modifiers {
            control: pop || a["modified"] == true,
            shift: pop,
            alt: pop,
            ..Default::default()
        };
        let nav = Navigation::new(h, host);
        // Release the Desk borrow before the same callback used by the title and links.
        w.defer(cx, move |w, cx| nav.visit(dest, mods, w, cx));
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
