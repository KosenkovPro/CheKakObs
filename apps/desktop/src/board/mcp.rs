use super::*;
use chekakobs_mcp::Reply;
mod cables;
mod pointer;
use serde_json::{Value, json};

fn new_card_plan(
    vault: &Vault,
    draft: &vault::board::ObjectDraft,
    a: &Value,
) -> Result<vault::Result<CardPlan>, &'static str> {
    use vault::board::NewCard;
    let string = |key: &str| a[key].as_str().ok_or("Missing string parameter");
    let kind = match string("kind")? {
        "text" => NewCard::Text,
        "group" => NewCard::Group,
        "file" => NewCard::File,
        "link" => NewCard::Link,
        _ => return Err("Invalid card kind"),
    };
    let part = if a.get("subpath").is_some() {
        if kind != NewCard::File {
            return Err("subpath requires a file card");
        }
        string("subpath")?
    } else {
        ""
    };
    Ok(vault.plan_new_card_with_fragment(draft, kind, string("value")?, part))
}

fn copy_fragment(
    vault: &vault::Vault,
    from: &str,
    source: &vault::board::Board,
    ids: &Value,
) -> Result<String, &'static str> {
    let draft = clip_selection(from, source, ids)?;
    vault
        .canvas_clip(&draft)
        .map_err(|_| "Cannot copy source selection")
}
fn clip_selection(
    from: &str,
    source: &vault::board::Board,
    ids: &Value,
) -> Result<vault::board::CardDraft, &'static str> {
    let ids = ids.as_array().ok_or("Missing IDs")?;
    let selected = ids
        .iter()
        .map(|id| {
            source
                .index
                .get(id.as_str().ok_or("Invalid ID")?)
                .copied()
                .ok_or("Unknown source node")
        })
        .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
    if selected.len() != ids.len() {
        return Err("Duplicate source IDs");
    }
    let first = *selected.first().ok_or("Empty selection")?;
    source
        .selection_draft(from, &source.nodes[first].id, &selected)
        .ok_or("Invalid selection")
}
fn card(n: &Node, selected: bool) -> Value {
    let details = match &n.kind {
        Kind::Text { text } => json!({"type":"text","text":text}),
        Kind::File { file, subpath } => json!({"type":"file","file":file,"subpath":subpath}),
        Kind::Link { url } => json!({"type":"link","url":url}),
        Kind::Group {
            label,
            background,
            background_style,
        } => {
            json!({"type":"group","label":label,"background":background,"backgroundStyle":background_style})
        }
    };
    json!({"id":n.id,"x":n.x,"y":n.y,"width":n.width,"height":n.height,"color":n.color,"selected":selected,"content":details})
}

fn traversal_token(v: &View) -> String {
    let size = v.bounds.get().size;
    mcp_session::digest_hex(
        &json!([
            v.path,
            v.data.file_revision(),
            format!("{:p}", Arc::as_ptr(&v.generation)),
            v.selected_node,
            v.selected_edge,
            v.multi,
            v.marked.as_ref().map(|m| match m {
                vault::CanvasMatch::Node(id) => ("node", id),
                vault::CanvasMatch::Edge(id) => ("edge", id),
            }),
            v.excerpt.is_some(),
            v.excerpt.as_ref().and_then(|e| e.location.as_ref()),
            f32::from(v.center.x),
            f32::from(v.center.y),
            v.scale(),
            v.zoom,
            f32::from(v.pan.x),
            f32::from(v.pan.y),
            f32::from(size.width),
            f32::from(size.height)
        ])
        .to_string(),
    )
}

fn movement(v: &View, options: Options) -> Value {
    let preview = v.nudge_preview().and_then(|(draft, g)| {
        let gesture = v.gesture.as_ref()?;
        let old = draft.geometry();
        let kind = gesture.kind();
        let count = if kind == "resize" { 1 } else { draft.count() };
        let start = gesture
            .start
            .map(|p| [f32::from(p.x), f32::from(p.y) - 48.]);
        Some(
            json!({"id":draft.id(),"kind":kind,"start":start,"affectedNodes":count,
            "compatible":v.compatible_preview(options),
            "x":g.x,"y":g.y,"width":g.width,"height":g.height,
            "dx":g.x-old.x,"dy":g.y-old.y,"dw":g.width as i64-old.width as i64,
            "dh":g.height as i64-old.height as i64,"guides":gesture.guides,"changed":g!=old}),
        )
    });
    let token = mcp_session::digest_hex(
        &json!([
            traversal_token(v),
            option_snapshot(v, options)["token"],
            format!("{:p}", Arc::as_ptr(&v.write_scope)),
            preview
        ])
        .to_string(),
    );
    json!({"token":token,"preview":preview})
}

fn option_snapshot(v: &View, o: Options) -> Value {
    let mut options = json!({"dots":o.dots,"snap":o.snap,"spacing":o.spacing,"objects":o.objects,
        "verticalWheel":o.vertical_wheel,"ctrlDrag":o.ctrl_drag,"titles":o.titles,"open":v.options_open,"readOnly":v.read_only});
    let token = mcp_session::digest_hex(
        &json!([
            v.path,
            v.data.file_revision(),
            format!("{:p}", Arc::as_ptr(&v.generation)),
            options
        ])
        .to_string(),
    );
    options["token"] = json!(token);
    options
}

impl Desk {
    fn mcp_canvas_options(&mut self, a: &Value, cx: &mut Context<Self>) -> Reply {
        let v = self
            .board
            .as_mut()
            .filter(|v| a["path"] == v.path && v.viewport_ready() && v.external.is_none())
            .ok_or("Canvas unavailable or busy")?;
        let mut next = self.workspace.canvas_options;
        if a["revision"] != v.data.file_revision()
            || a["token"] != option_snapshot(v, next)["token"]
            || !matches!(
                self.v.board_if_changed(&v.path, v.data.file_revision()),
                Ok(None)
            )
        {
            return Err("Canvas or options changed. Refresh desktop_canvas");
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        if op != "set" {
            mcp_session::check_parameters(a, &[])?;
        }
        match op {
            "open" | "close" => v.options_open = op == "open",
            "lock" | "unlock" => v.set_read_only(op == "lock"),
            "reset" => next = Options::default(),
            "set" => {
                let mut supplied = false;
                for (key, field) in [
                    ("dots", &mut next.dots),
                    ("snap", &mut next.snap),
                    ("objects", &mut next.objects),
                    ("verticalWheel", &mut next.vertical_wheel),
                    ("ctrlDrag", &mut next.ctrl_drag),
                    ("titles", &mut next.titles),
                ] {
                    if let Some(value) = a.get(key) {
                        *field = value.as_bool().ok_or("Expected boolean option")?;
                        supplied = true;
                    }
                }
                if let Some(value) = a.get("spacing") {
                    next.spacing = value
                        .as_i64()
                        .filter(|n| matches!(n, 12 | 24 | 48))
                        .ok_or("Expected 12, 24 or 48")? as i32;
                    supplied = true;
                }
                if !supplied {
                    return Err("Specify at least one canvas option");
                }
            }
            _ => return Err("Unknown canvas option action"),
        }
        if next != self.workspace.canvas_options {
            self.change_canvas_options(next, cx)
                .map_err(|_| "Could not save options. Refresh workspace settings")?;
        }
        cx.notify();
        let v = self.board.as_ref().ok_or("Canvas closed")?;
        Ok(json!({"options":option_snapshot(v,self.workspace.canvas_options)}))
    }

    pub(crate) fn mcp_canvas(&mut self, name: &str, a: &Value, cx: &mut Context<Self>) -> Reply {
        let navigate = name == "desktop_canvas_navigate";
        if name == "desktop_canvas" && (a.get("filter").is_some() || a.get("snapshot").is_some()) {
            return Err("Use filter and snapshot with section=history");
        }
        if !self.workspace.canvas
            || (name != "desktop_canvas"
                && (self.mcp_dialog_open() || self.jump_busy(cx) || cx.has_active_drag()))
        {
            return Err("Canvas disabled or workspace busy");
        }
        if name == "desktop_canvas_options" {
            return self.mcp_canvas_options(a, cx);
        }
        let v = self
            .board
            .as_mut()
            .filter(|v| a["path"] == v.path)
            .ok_or("Focus the requested canvas first")?;
        if v.pending.is_some() || v.error.is_some() || v.data.file_revision().is_empty() {
            return Err("Canvas loading or unavailable");
        }
        let revision = v.data.file_revision();
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (navigate || offset > 0 || a.get("itemOffset").is_some() || a.get("revision").is_some())
            && a["revision"] != revision
        {
            return Err("Canvas changed. Restart desktop_canvas at offset zero");
        }
        if name == "desktop_canvas"
            && (a.get("findToken").is_some() || a.get("findObjects").is_some())
        {
            mcp_session::check_parameters(
                a,
                &["findToken", "findObjects", "offset", "limit", "itemOffset"],
            )?;
            if a["revision"] != revision || a["findToken"] != v.find_state()["token"] {
                return Err("Refresh desktop_canvas find state");
            }
            return v.find_page(a, offset);
        }
        if name=="desktop_canvas_code_control" || (name=="desktop_canvas" && (a.get("codeFor").is_some() || a.get("codeToken").is_some())) {
            return v.card_code_report(a,name=="desktop_canvas_code_control",&self.v,cx)
        }
        if name == "desktop_canvas" && (a.get("figuresFor").is_some() || a.get("figureToken").is_some()) {
            mcp_session::check_parameters(a,&["figuresFor","figureToken","offset","limit","itemOffset"])?;
            if a["revision"]!=revision || a.get("token").is_some() {return Err("Supply current Canvas revision")}
            return v.card_figure_report(a,offset,&self.figures,false);
        }
        if name == "desktop_canvas" && (a.get("previewFor").is_some() || a.get("previewToken").is_some()) {
            mcp_session::check_parameters(a,&["previewFor","previewToken","itemOffset"])?;
            if a["revision"]!=revision || a.get("token").is_some() {return Err("Supply current Canvas revision")}
            return v.card_preview_report(a,false);
        }
        if name == "desktop_canvas" && a.get("tasksFor").is_some() {
            mcp_session::check_parameters(a, &["tasksFor", "offset", "limit", "itemOffset", "noteRevision"])?;
            if a["revision"] != revision || a.get("token").is_some() {
                return Err("Supply current Canvas revision");
            }
            let id = a["tasksFor"].as_str().ok_or("Missing node ID")?;
            let node = v.data.index.get(id).and_then(|i| v.data.nodes.get(*i)).ok_or("Unknown node")?;
            if let Kind::File{file,..} = &node.kind {
                let card = v.previews.get(id).ok_or("Missing preview")?;
                let rows = &card.note_tasks;
                let rev = rows.first().map(|(_,task)|task.file_revision());
                if (offset>0 || a.get("noteRevision").is_some() || a.get("itemOffset").is_some()) && (rev.is_none() || a["noteRevision"].as_str()!=rev) {
                    return Err("Refresh linked note tasks at offset zero");
                }
                if rev.is_some_and(|rev| self.v.changed(file,rev)) {return Err("Note changed. Wait for Canvas refresh")}
                let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                let records = rows.iter().skip(offset).take(limit).map(|(index,task)| {
                    let block=&card.blocks[*index];
                    let label=&card.text[block.text.start+block.marker..block.text.end];
                    let mut chars = label.chars();
                    let caption:String = chars.by_ref().take(240).collect();
                    json!({"line":task.row+1,"checked":task.done,"caption":caption,"truncated":chars.next().is_some()})
                });
                let (items,next)=mcp_session::record_page(a,offset,rows.len(),records)?;
                return Ok(json!({"path":v.path,"revision":revision,"tasksFor":id,"notePath":file,"noteRevision":rev,"collection":"tasks","previewOnly":true,"total":rows.len(),"items":items,"nextOffset":next,"readOnly":v.read_only}));
            }
            if a.get("noteRevision").is_some(){ return Err("Unexpected note revision"); }
            let Kind::Text { text } = &node.kind else { return Err("Expected a text card") };
            let rows = v.previews.get(id).ok_or("Missing preview")?.tasks.rows();
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let records = rows.iter().skip(offset).take(limit).map(|row| {
                let mut chars = row.caption(text).chars();
                let caption: String = chars.by_ref().take(240).collect();
                json!({"line":row.line,"checked":row.done,"caption":caption,"truncated":chars.next().is_some()})
            });
            let (items, next) = mcp_session::record_page(a, offset, rows.len(), records)?;
            return Ok(json!({"path":v.path,"revision":revision,"tasksFor":id,"collection":"tasks","total":rows.len(),"items":items,"nextOffset":next,"readOnly":v.read_only}));
        }
        if name == "desktop_canvas" && a.get("actionsFor").is_some() {
            mcp_session::check_parameters(a, &["actionsFor", "offset", "limit", "itemOffset"])?;
            if a["revision"] != revision || a.get("token").is_some() {
                return Err("Supply current Canvas revision");
            }
            let id = a["actionsFor"].as_str().ok_or("Missing node ID")?;
            let node = v
                .data
                .index
                .get(id)
                .and_then(|i| v.data.nodes.get(*i))
                .ok_or("Unknown node")?;
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let total =
                usize::from(v.card_destination(node, &self.v).is_some()) + v.inline_actions(node);
            let records = v
                .card_actions(node, &self.v)
                .skip(offset)
                .take(limit)
                .map(|(_, item)| item);
            let (items, next) = mcp_session::record_page(a, offset, total, records)?;
            return Ok(
                json!({"path":v.path,"revision":revision,"actionsFor":id,"collection":"actions","total":total,"items":items,"nextOffset":next}),
            );
        }
        if name == "desktop_canvas" && a.get("copyIds").is_some() {
            if a["revision"] != revision
                || offset != 0
                || a.get("edges").is_some()
                || a.get("limit").is_some()
            {
                return Err("Use copyIds with revision and optional itemOffset only");
            }
            let clip = copy_fragment(&self.v, &v.path, &v.data, &a["copyIds"])?;
            let (items, next) =
                mcp_session::record_page(a, 0, 1, std::iter::once(json!({"value":clip})))?;
            return Ok(
                json!({"path":v.path,"revision":revision,"collection":"clip","items":items,"nextOffset":next}),
            );
        }
        if name == "desktop_canvas_wire" {
            let options = self.workspace.canvas_options;
            if a["token"] != movement(v, options)["token"]
                || !v.mcp_idle()
                || v.read_only
                || !matches!(self.v.board_if_changed(&v.path, revision), Ok(None))
            {
                return Err("Canvas locked, busy or stale. Refresh desktop_canvas");
            }
            return cables::probe(v, a, options).map(|(report, _)| report);
        }
        if name == "desktop_canvas_nudge" {
            let opts = self.workspace.canvas_options;
            if a["revision"] != revision || a["token"] != movement(v, opts)["token"] {
                return Err("Selection or preview changed. Refresh desktop_canvas");
            }
            if a["operation"] == "cancel" {
                mcp_session::check_parameters(a, &[])?;
                if v.nudge_preview().is_none() {
                    return Err("No active preview");
                }
                v.gesture = None;
            } else if matches!(
                a["operation"].as_str(),
                Some("drag" | "resize" | "duplicate" | "updateDrag")
            ) {
                if !matches!(self.v.board_if_changed(&v.path, revision), Ok(None)) {
                    return Err("Canvas changed on disk");
                }
                pointer::preview(v, a, opts)?;
            } else {
                mcp_session::check_parameters(a, &["coarse"])?;
                let step = if a["coarse"] == true { opts.spacing } else { 1 };
                let (dx, dy) = match a["operation"].as_str() {
                    Some("up") => (0, -step),
                    Some("down") => (0, step),
                    Some("left") => (-step, 0),
                    Some("right") => (step, 0),
                    _ => return Err("Expected direction"),
                };
                if !matches!(self.v.board_if_changed(&v.path, revision), Ok(None))
                    || !v.nudge(dx, dy, opts)
                {
                    return Err("Select nodes in an idle, unchanged canvas first");
                }
            }
            cx.notify();
            return Ok(movement(v, opts));
        }
        if !navigate {
            let edges = a["edges"] == true;
            let total = if edges {
                v.data.edges.len()
            } else {
                v.data.nodes.len()
            };
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let selected = v.selection();
            let records=(offset..total.min(offset+limit)).map(|i|{
                if edges {
                    let e = &v.data.edges[i];
                    let (curve, label) = pointer::curve(v, i);
                    json!({"viewportCurve":curve,"viewportLabel":label,"id":e.id,"fromNode":e.from_node,"toNode":e.to_node,"fromSide":e.from_side,"toSide":e.to_side,
                        "fromEnd":if e.from_end==End::Arrow {"arrow"} else {"none"},"toEnd":if e.to_end==End::Arrow {"arrow"} else {"none"},
                        "label":e.label,"color":e.color,"selected":v.selected_edge==Some(i),"findMatch":v.find_hit(true,i)})
                } else {
                    let mut item=card(&v.data.nodes[i], selected.contains(&i));
                    item["layer"]=json!(i+1);
                    item["viewportRect"]=pointer::rectangle(v,&v.data.nodes[i]);
                    item["resizeHandle"]=pointer::resize_handle(v,&v.data.nodes[i]);
                    item["ports"]=cables::ports(v,i);
                    item["findMatch"]=json!(v.find_hit(false,i));
                    item["findEndpoint"]=json!(v.find_endpoint(i));
                    item["canOpen"]=json!(v.card_destination(&v.data.nodes[i],&self.v).is_some());
                    item["inlineActions"]=json!(v.inline_actions(&v.data.nodes[i]));
                    if let Some(p) = v.previews.get(&v.data.nodes[i].id) {
                        item["taskCount"]=json!(p.tasks.rows().len()+p.note_tasks.len());
                        if !p.text.is_empty() || !p.blocks.is_empty(){
                            item["previewTruncated"]=json!(p.truncated);
                            item["figureCount"]=json!(p.visible_figures().count());
                            item["scroll"]=v.card_scroll_state(&v.data.nodes[i].id);
                        }
                    }
                    item
                }
            });
            let (items, next) = mcp_session::record_page(a, offset, total, records)?;
            let center = v.center - v.pan * (1. / v.scale());
            let bounds = v.bounds.get().size;
            let source_range = v.marked_source().and_then(|(target, span)| {
                let (line, column, _) = v.excerpt.as_ref()?.location.as_ref()?;
                let id = match target {
                    vault::CanvasMatch::Node(id) | vault::CanvasMatch::Edge(id) => id,
                };
                let (field, text) = target.editable_field(&v.data)?;
                let source = text.get(span.clone())?;
                let matched: String = source.chars().take(180).collect();
                Some(json!({"id":id,"field":field,"line":line,"column":column,"start":span.start,"end":span.end,
                    "matched":matched,"truncated":matched.len() < source.len()}))
            });
            let source_card_range = source_range.as_ref().filter(|r| r["field"] == "text");
            return Ok(
                json!({"path":v.path,"revision":revision,"sourceRange":source_range,"sourceCardRange":source_card_range,"nodes":v.data.nodes.len(),"edges":v.data.edges.len(),
                "historyEnabled":self.workspace.recovery_enabled,"undoSteps":v.steps.len(false),"redoSteps":v.steps.len(true),
                "stepToken":traversal_token(v),"externalChange":v.external.is_some(),"zoomPercent":v.zoom*100.0,
                "actualPercent":v.scale()*100.0,"center":[f32::from(center.x),f32::from(center.y)],
                "viewport":[f32::from(bounds.width),f32::from(bounds.height-px(48.)).max(0.)],
                "find":v.find_state(),"movement":movement(v,self.workspace.canvas_options),"options":option_snapshot(v,self.workspace.canvas_options),"pan":[f32::from(v.pan.x),f32::from(v.pan.y)],
                "collection":if edges {"edges"} else {"nodes"},"items":items,"nextOffset":next}),
            );
        }
        if !v.mcp_idle() || !matches!(self.v.board_if_changed(&v.path, revision), Ok(None)) {
            return Err("Canvas busy or changed on disk");
        }
        if navigate && ["figuresFor","figureIndex","showSource","figureToken"].iter().any(|k|a.get(*k).is_some()) {
            mcp_session::check_parameters(a,&["figuresFor","figureIndex","showSource","figureToken"])?;
            if a.get("token").is_some() || v.cards.changed(&self.v){return Err("Refresh Canvas preview")}
            let result=v.card_figure_report(a,0,&self.figures,true)?;
            cx.notify();
            return Ok(result)
        }
        if navigate && (a.get("scrollNode").is_some() || a.get("scrollY").is_some() || a.get("previewToken").is_some()) {
            mcp_session::check_parameters(a,&["scrollNode","scrollY","previewToken"])?;
            if a.get("token").is_some() || v.cards.changed(&self.v){return Err("Refresh Canvas preview")}
            let result=v.card_preview_report(a,true)?;
            cx.notify();
            return Ok(result)
        }
        if a.get("gesture").is_some() {
            let result = pointer::apply(v, a)?;
            cx.notify();
            return Ok(result);
        }
        if ["x", "y", "endX", "endY"]
            .iter()
            .any(|key| a.get(*key).is_some())
        {
            return Err("Supply viewport coordinates with gesture only");
        }
        if let Some(step) = a.get("step") {
            if a.get("operation").is_some() || a.get("token").is_some() {
                return Err("Supply only path, revision, step and stepToken");
            }
            mcp_session::check_parameters(a, &["step", "stepToken"])?;
            if a["stepToken"] != traversal_token(v) {
                return Err("Selection or viewport changed. Refresh desktop_canvas");
            }
            let (edge, id) = v
                .traverse(step.as_str().ok_or("Expected step")?)
                .ok_or("No target in this direction or canvas not visible")?;
            cx.notify();
            return Ok(
                json!({"dispatched":true,"edge":edge,"id":id,"stepToken":traversal_token(v)}),
            );
        }
        if a.get("stepToken").is_some() {
            return Err("Use stepToken with step only");
        }
        if [
            "node",
            "nodes",
            "edge",
            "fit",
            "fitSelection",
            "clearSelection",
            "actualPercent",
            "centerX",
            "zoomPercent",
        ]
        .iter()
        .filter(|k| a.get(**k).is_some())
        .count()
            != 1
            || (a.get("extend").is_some() && a.get("node").is_none())
            || a.get("centerX").is_some() != a.get("centerY").is_some()
        {
            return Err("Choose one navigation action");
        }
        if a["fit"] == true {
            v.fit()
        } else if a["fitSelection"] == true {
            if !v.frame_selection() {
                return Err("Select nodes or an edge in a visible canvas first");
            }
        } else if a["clearSelection"] == true {
            v.set_nodes(Default::default());
            v.excerpt = None;
        } else if let Some(ids) = a["nodes"].as_array() {
            let set = ids
                .iter()
                .map(|id| {
                    v.data
                        .index
                        .get(id.as_str().ok_or("Expected node ID")?)
                        .copied()
                        .ok_or("Unknown node")
                })
                .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
            if set.is_empty() || set.len() != ids.len() {
                return Err("Supply unique node IDs");
            }
            v.set_nodes(set);
            v.excerpt = None;
        } else if let (Some(x), Some(y)) = (a["centerX"].as_i64(), a["centerY"].as_i64()) {
            v.marked = None;
            v.pan = (v.center - point(px(x as f32), px(y as f32))) * v.scale();
        } else if let Some(percent) = a["actualPercent"].as_u64() {
            v.magnify(percent as f32 / 100. / v.scale(), Point::default());
        } else if let Some(percent) = a["zoomPercent"].as_u64() {
            v.magnify(percent as f32 / 100.0 / v.zoom, Point::default());
        } else {
            let target = if let Some(id) = a["node"].as_str() {
                let index = *v.data.index.get(id).ok_or("Unknown node")?;
                if a["extend"] == true {
                    v.toggle_node(index)
                } else {
                    v.set_nodes([index].into())
                }
                vault::CanvasMatch::Node(id.to_owned())
            } else {
                let id = a["edge"].as_str().ok_or("Expected edge ID")?;
                let index = v
                    .data
                    .edges
                    .iter()
                    .position(|e| e.id == id)
                    .ok_or("Unknown edge")?;
                v.set_nodes(Default::default());
                v.selected_edge = Some(index);
                vault::CanvasMatch::Edge(id.to_owned())
            };
            let bounds = v.bounds.clone();
            v.marked = Some(target);
            v.excerpt = None;
            self.center_canvas_match(&bounds, cx);
            if let Some(v) = &mut self.board {
                v.marked = None
            }
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}

use std::sync::Weak;
use vault::board::{CardPlan, Geometry, NewCard};

impl View {
    pub(crate) fn ready_for_fragments(&self, path: &str, rev: &Value) -> bool {
        self.path == path
            && self.pending.is_none()
            && self.error.is_none()
            && self.external.is_none()
            && !self.data.file_revision().is_empty()
            && *rev == self.data.file_revision()
    }
    pub(super) fn mcp_idle(&self) -> bool {
        self.external.is_none() && self.viewport_ready() && !self.options_open
    }
}

impl Desk {
    pub(crate) fn canvas_geometry_selection(&self, a: &Value) -> Vec<String> {
        let Some(v) = &self.board else { return vec![] };
        match a["operation"].as_str() {
            Some("movePreview") => {
                let Some((draft, _)) = v.nudge_preview() else {
                    return vec![];
                };
                if v.data
                    .index
                    .get(draft.id())
                    .is_some_and(|i| v.multi.contains(i))
                {
                    v.multi
                        .iter()
                        .map(|&i| v.data.nodes[i].id.clone())
                        .collect()
                } else {
                    vec![draft.id().to_owned()]
                }
            }
            Some("moveNodes" | "duplicateNodes" | "arrange") => a["ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect(),
            Some("geometry" | "duplicate") => {
                a["id"].as_str().map(str::to_owned).into_iter().collect()
            }
            _ => vec![],
        }
    }

    pub(crate) fn mcp_plan_canvas(
        &mut self,
        a: &Value,
        session_cut: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Result<(CardPlan, Weak<()>, Option<Vec<u8>>), &'static str> {
        if a["operation"] == "movePreview" {
            mcp_session::check_parameters(a, &[])?;
            let v = self
                .board
                .as_mut()
                .filter(|v| {
                    self.workspace.canvas
                        && a["path"] == v.path
                        && a["revision"] == v.data.file_revision()
                        && !v.read_only
                        && v.external.is_none()
                })
                .ok_or("Canvas unavailable or changed")?;
            if a["token"] != movement(v, self.workspace.canvas_options)["token"] {
                return Err("Movement changed. Refresh desktop_canvas");
            }
            if !v.compatible_preview(self.workspace.canvas_options) {
                return Err("Viewport or snap settings changed. Cancel and restart the gesture");
            }
            let (draft, geometry) = v.nudge_preview().ok_or("No pending movement")?;
            if draft.geometry() == geometry {
                return Err("No movement");
            }
            let plan = if v.gesture.as_ref().is_some_and(|g| g.kind() == "duplicate") {
                self.v.plan_duplicate(draft, geometry)
            } else {
                self.v.plan_card_geometry(draft, geometry)
            }
            .map_err(|_| "Cannot prepare gesture. Check revision and format")?;
            v.gesture = None;
            cx.notify();
            return Ok((plan, Arc::downgrade(&v.write_scope), None));
        }
        if a.get("token").is_some() && a["operation"] != "wire" {
            return Err("Unexpected movement token");
        }
        let view = self
            .board
            .as_ref()
            .filter(|v| {
                self.workspace.canvas
                    && a["path"] == v.path
                    && !v.read_only
                    && v.mcp_idle()
                    && a["revision"] == v.data.file_revision()
            })
            .ok_or("Canvas unavailable, busy or stale")?;
        let path = &view.path;
        let board = &view.data;
        let string = |key: &str| a[key].as_str().ok_or("Missing string parameter");
        let operation = string("operation")?;
        let edge = a["edge"] == true;
        let parameters = |keys: &[&str]| mcp_session::check_parameters(a, keys);
        let side = |key: &str| {
            serde_json::from_value::<Side>(a[key].clone()).map_err(|_| "Invalid connection side")
        };
        let mut sample = None;
        let plan = match operation {
            "wire" => cables::plan(&self.v, view, a, self.workspace.canvas_options)?,
            "background" => {
                use vault::board::BackgroundMode;
                parameters(&["id", "value", "backgroundStyle"])?;
                let draft = board
                    .background_draft(path, string("id")?)
                    .ok_or("Expected a group")?;
                let value = string("value")?;
                if value.is_empty()
                    && (draft.image().is_empty() || a.get("backgroundStyle").is_some())
                {
                    return Err(
                        "To clear a background specify an existing image group and omit backgroundStyle",
                    );
                }
                let mode = match a["backgroundStyle"].as_str() {
                    Some("cover") => BackgroundMode::Cover,
                    Some("ratio") => BackgroundMode::Ratio,
                    Some("repeat") => BackgroundMode::Repeat,
                    None => draft
                        .mode()
                        .map_err(|_| "Unsupported existing background style")?,
                    _ => return Err("Invalid background style"),
                };
                self.v
                    .plan_background(&draft, value, mode)
                    .map(|(plan, bytes)| {
                        sample = bytes;
                        plan
                    })
            }
            "arrange" | "group" | "colorNodes" | "moveNodes" | "duplicateNodes" | "removeNodes" => {
                let ids = a["ids"].as_array().ok_or("Missing node IDs")?;
                let selected = ids
                    .iter()
                    .map(|id| {
                        board
                            .index
                            .get(id.as_str().ok_or("Invalid ID")?)
                            .copied()
                            .ok_or("Unknown node")
                    })
                    .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
                match operation {
                    "arrange" => {
                        use vault::board::Arrangement::*;
                        parameters(&["ids", "mode"])?;
                        let mode = match string("mode")? {
                            "left" => Left,
                            "right" => Right,
                            "top" => Top,
                            "bottom" => Bottom,
                            "centerX" => CenterX,
                            "centerY" => CenterY,
                            "spaceX" => SpaceX,
                            "spaceY" => SpaceY,
                            "front" => Front,
                            "forward" => Forward,
                            "backward" => Backward,
                            "back" => Back,
                            _ => return Err("Invalid arrangement"),
                        };
                        let draft = board
                            .arrange_selection(path, &selected, mode)
                            .map_err(|_| "Cannot arrange this selection")?;
                        self.v.plan_arrangement(&draft)
                    }
                    "group" => {
                        parameters(&["ids", "value"])?;
                        let d = board
                            .group_selection(path, &selected)
                            .map_err(|_| "Cannot group this selection")?;
                        self.v.plan_new_card(&d, NewCard::Group, string("value")?)
                    }
                    "colorNodes" => {
                        parameters(&["ids", "value"])?;
                        if selected.len() != ids.len() {
                            return Err("Duplicate node IDs".into());
                        }
                        let d = board
                            .style_selection(path, &selected)
                            .ok_or("Invalid selection")?;
                        self.v.plan_style(&d, string("value")?, None)
                    }
                    "removeNodes" => {
                        parameters(&["ids"])?;
                        let d = board
                            .remove_selection(path, &selected)
                            .ok_or("Invalid selection")?;
                        self.v.plan_remove_object(&d)
                    }
                    _ => {
                        parameters(&["ids", "dx", "dy"])?;
                        let first = ids
                            .first()
                            .and_then(Value::as_str)
                            .ok_or("Empty selection")?;
                        let d = board
                            .selection_draft(path, first, &selected)
                            .ok_or("Invalid selection")?;
                        let dx = a["dx"].as_i64().ok_or("Missing dx")? as i32;
                        let dy = a["dy"].as_i64().ok_or("Missing dy")? as i32;
                        let next = d.moved(dx, dy);
                        if next.x - d.geometry().x != dx || next.y - d.geometry().y != dy {
                            return Err("Movement exceeds Canvas bounds");
                        }
                        if operation == "duplicateNodes" {
                            self.v.plan_duplicate(&d, next)
                        } else {
                            self.v.plan_card_geometry(&d, next)
                        }
                    }
                }
            }
            "redirect" => {
                parameters(&["id", "source", "node", "side"])?;
                let c = board
                    .redirect(
                        path,
                        string("id")?,
                        a["source"].as_bool().ok_or("Missing source flag")?,
                        string("node")?,
                        side("side")?,
                    )
                    .map_err(|_| "Invalid connection")?;
                self.v.plan_connection(&c)
            }
            "setTask" => {
                parameters(&["id","line","checked"])?;
                let id = string("id")?;
                let line = a["line"].as_u64().and_then(|n| usize::try_from(n).ok()).ok_or("Expected task line")?;
                let checked = a["checked"].as_bool().ok_or("Expected desired checked state")?;
                let index = &view.previews.get(id).ok_or("Missing preview")?.tasks;
                let task = index.get(line).ok_or("Refresh tasksFor and choose a standard task on a text card")?;
                if task.done == checked { return Err("Task already has this state"); }
                let draft = board.card_draft(path, id).ok_or("Expected text card")?;
                self.v.plan_card_task(&draft, index, line, checked)
            }
            "replaceSource" => {
                parameters(&["id", "field", "value", "stepToken"])?;
                let (target, span) = view.marked_source().ok_or("No highlighted Canvas source")?;
                let id = match target {
                    vault::CanvasMatch::Node(id) | vault::CanvasMatch::Edge(id) => id,
                };
                let (field, source) = target.editable_field(board).ok_or("Unsupported Canvas field")?;
                let requested = if a.get("field").is_some() { string("field")? } else { "text" };
                if id != string("id")? || requested != field || a["stepToken"] != traversal_token(view) {
                    return Err("Canvas source changed. Refresh desktop_canvas");
                }
                source.get(span.clone()).ok_or("Invalid Canvas source range")?;
                let mut text = source.to_owned();
                text.replace_range(span, string("value")?);
                if field != "text" && text.trim() != text {
                    return Err("Replacement would trim the label. Review the entire label instead");
                }
                match target {
                    vault::CanvasMatch::Node(_) => {
                        let draft = board.card_draft(path, id).ok_or("Unknown card")?;
                        self.v.plan_card_text(&draft, &text)
                    }
                    vault::CanvasMatch::Edge(_) => {
                        let draft = board.edge_draft(path, id).ok_or("Unknown edge")?;
                        self.v.plan_edge_label(&draft, &text)
                    }
                }
            }
            "text" => {
                parameters(&["id", "value"])?;
                let draft = board
                    .card_draft(path, string("id")?)
                    .ok_or("Expected a text card or group")?;
                self.v.plan_card_text(&draft, string("value")?)
            }
            "label" => {
                parameters(&["id", "value"])?;
                let draft = board
                    .edge_draft(path, string("id")?)
                    .ok_or("Unknown edge")?;
                self.v.plan_edge_label(&draft, string("value")?)
            }
            "geometry" | "duplicate" => {
                parameters(&["id", "x", "y", "width", "height"])?;
                let draft = board
                    .geometry_draft(path, string("id")?)
                    .ok_or("Unknown node")?;
                let mut next = draft.geometry();
                if let Some(x) = a["x"].as_i64() {
                    next.x = x as i32
                }
                if let Some(y) = a["y"].as_i64() {
                    next.y = y as i32
                }
                if let Some(width) = a["width"].as_u64() {
                    next.width = width as u32
                }
                if let Some(height) = a["height"].as_u64() {
                    next.height = height as u32
                }
                if next == draft.geometry() {
                    return Err("Specify a changed position or size");
                }
                if operation == "duplicate" {
                    self.v.plan_duplicate(&draft, next)
                } else {
                    self.v.plan_card_geometry(&draft, next)
                }
            }
            "cutNodes" => {
                parameters(&["ids"])?;
                let draft = clip_selection(path, board, &a["ids"])?;
                self.v.plan_cut(&draft)
            }
            "pasteCut" => {
                parameters(&["clipToken", "x", "y"])?;
                let x = a["x"].as_i64().ok_or("Missing x")? as i32;
                let y = a["y"].as_i64().ok_or("Missing y")? as i32;
                self.v.plan_canvas_paste(
                    path,
                    board.file_revision(),
                    session_cut.ok_or("Missing or superseded cut fragment")?,
                    x,
                    y,
                )
            }
            "copyNodes" | "paste" => {
                let x = a["x"].as_i64().ok_or("Missing x")? as i32;
                let y = a["y"].as_i64().ok_or("Missing y")? as i32;
                let clip = if operation == "paste" {
                    parameters(&["value", "x", "y"])?;
                    string("value")?.to_owned()
                } else {
                    parameters(&["sourcePath", "sourceRevision", "ids", "x", "y"])?;
                    let from = string("sourcePath")?;
                    let source = self
                        .v
                        .board(from)
                        .map_err(|_| "Source canvas unavailable")?;
                    if source.file_revision() != string("sourceRevision")? {
                        return Err("Source canvas changed");
                    }
                    copy_fragment(&self.v, from, &source, &a["ids"])?
                };
                self.v
                    .plan_canvas_paste(path, board.file_revision(), &clip, x, y)
            }
            "createFiles" => {
                if !view.accepts_file_cards() {
                    return Err("Finish the current Canvas interaction first");
                }
                let centered = a["atCenter"] == true;
                if centered {
                    parameters(&["files", "atCenter"])?;
                } else {
                    parameters(&["files", "x", "y", "width", "height"])?;
                }
                let files = a["files"]
                    .as_array()
                    .ok_or("Missing files")?
                    .iter()
                    .map(|file| {
                        file.as_str()
                            .map(str::to_owned)
                            .ok_or("Expected a vault-relative path")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let geometry = if centered {
                    view.file_drop_geometry(middle(view), self.workspace.canvas_options)
                } else {
                    Geometry {
                        x: a["x"].as_i64().ok_or("Missing x")? as i32,
                        y: a["y"].as_i64().ok_or("Missing y")? as i32,
                        width: a["width"].as_u64().unwrap_or(260) as u32,
                        height: a["height"].as_u64().unwrap_or(140) as u32,
                    }
                };
                let draft = board
                    .file_cards(path, geometry, files)
                    .map_err(|_| "Invalid geometry or node count")?;
                self.v.plan_file_cards(&draft)
            }
            "target" => {
                parameters(&["id", "value", "subpath"])?;
                let draft = board
                    .target_draft(path, string("id")?)
                    .ok_or("Expected a file or link card")?;
                if !draft.file() && a.get("subpath").is_some() {
                    return Err("Specify a URL with its own fragment");
                }
                let part = a.get("subpath").map(|_| string("subpath")).transpose()?;
                self.v.plan_target(&draft, string("value")?, part)
            }
            "create" | "createConnected" => {
                if operation == "createConnected" {
                    parameters(&[
                        "value", "subpath", "kind", "x", "y", "width", "height", "from",
                        "fromSide", "toSide",
                    ])?;
                } else {
                    parameters(&["value", "subpath", "kind", "x", "y", "width", "height"])?;
                }
                let geometry = Geometry {
                    x: a["x"].as_i64().ok_or("Missing x")? as i32,
                    y: a["y"].as_i64().ok_or("Missing y")? as i32,
                    width: a["width"].as_u64().ok_or("Missing width")? as u32,
                    height: a["height"].as_u64().ok_or("Missing height")? as u32,
                };
                let draft = if operation == "createConnected" {
                    board.connected_card(
                        path,
                        geometry,
                        string("from")?,
                        side("fromSide")?,
                        side("toSide")?,
                    )
                } else {
                    board.new_card(path, geometry)
                }
                .map_err(|_| "Invalid geometry, unknown source or Canvas limit reached")?;
                new_card_plan(&self.v, &draft, a)?
            }
            "reverse" => {
                parameters(&["id"])?;
                let c = board
                    .reverse_connection(path, string("id")?)
                    .map_err(|_| "Unknown edge or identical endpoints")?;
                self.v.plan_connection(&c)
            }
            "connect" => {
                parameters(&["from", "to", "fromSide", "toSide"])?;
                let c = board
                    .connect(
                        path,
                        (string("from")?, side("fromSide")?),
                        (string("to")?, side("toSide")?),
                    )
                    .map_err(|_| "Invalid connection")?;
                self.v.plan_connection(&c)
            }
            "color" => {
                if edge {
                    parameters(&["id", "value", "edge", "fromArrow", "toArrow"])?
                } else {
                    parameters(&["id", "value", "edge"])?
                }
                let d = board
                    .style_draft(path, string("id")?, edge)
                    .ok_or("Unknown object")?;
                let ends = d.arrows().map(|[from, to]| {
                    [
                        a["fromArrow"].as_bool().unwrap_or(from),
                        a["toArrow"].as_bool().unwrap_or(to),
                    ]
                });
                self.v.plan_style(&d, string("value")?, ends)
            }
            "remove" => {
                parameters(&["id", "edge"])?;
                let d = board
                    .remove_object(path, string("id")?, edge)
                    .ok_or("Unknown object")?;
                self.v.plan_remove_object(&d)
            }
            _ => return Err("Unknown canvas operation"),
        };
        let plan = plan.map_err(|_|"Cannot prepare this change. Check source revision, object type, values and format.")?;
        Ok((plan, Arc::downgrade(&view.write_scope), sample))
    }

    pub(crate) fn mcp_commit_canvas(
        &mut self,
        path: &str,
        plan: &CardPlan,
        focus: Vec<vault::CanvasMatch>,
        generation: &Weak<()>,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let view = self
            .board
            .as_mut()
            .filter(|v| {
                self.workspace.canvas
                    && v.path == path
                    && v.mcp_idle()
                    && !v.read_only
                    && generation.ptr_eq(&Arc::downgrade(&v.write_scope))
            })
            .ok_or("Canvas changed or busy. Prepare again.")?;
        let step = self
            .v
            .apply_card_with_undo(plan, true)
            .map_err(|_| "Save unconfirmed. Re-read the Canvas before retrying.")?;
        view.steps.record(None, step);
        let selection = view
            .selection()
            .into_iter()
            .map(|i| view.data.nodes[i].id.clone())
            .collect();
        self.reload_cards(path, false, cx);
        if let Some(v) = &mut self.board {
            v.queue_selection(focus, selection);
        }
        self.status = "Холст сохранён через MCP".into();
        Ok(())
    }
}

use super::open::Destination;

impl View {
    fn card_folds<'a>(line: &'a vault::board::CardPreview) -> impl Iterator<Item=(usize, &'a vault::board::CardBlock, &'a str, bool)> {
        line.blocks.iter().enumerate().filter_map(|(i,b)| {
            let vault::board::CardStyle::Callout(c) = &b.style else { return None };
            Some((i, b, c.identifier.as_ref(), c.fold?))
        })
    }

    fn inline_actions(&self, node: &Node) -> usize {
        self.previews.get(&node.id).map_or(0, |line| {
            line.spans
                .iter()
                .filter(|(range, action)| {
                    matches!(action, vault::Inline::Link { .. } | vault::Inline::Tag(_))
                        && line.text.get(range.clone()).is_some()
                })
                .count() + Self::card_folds(line).count()
                + line.spans.iter().map(|(_,a)|match a{
                    vault::Inline::Picture(pic)=>1+usize::from(pic.link.is_some()),
                    _=>0
                }).sum::<usize>()
        })
    }
    fn card_actions<'a>(
        &'a self,
        node: &'a Node,
        vault: &'a vault::Vault,
    ) -> impl Iterator<Item = (Destination, Value)> + 'a {
        let preview = self.previews.get(&node.id);
        let primary = self.card_destination(node, vault).map(|dest| (dest, None));
        let links = preview.into_iter().flat_map(move |line| {
            line.spans.iter().filter_map(move |(range, action)| {
                let target = Destination::inline(self, node, vault, action)?;
                let text = line.text.get(range.clone())?;
                Some((target, Some((range, text))))
            })
        });
        let folds = preview.into_iter().flat_map(move |line| {
            Self::card_folds(line).map(move |(i, b, identifier, collapsed)| {
                let target = Destination::Fold(node.id.clone(), i, identifier.to_owned(), collapsed);
                (target, Some((&b.text, &line.text[b.text.clone()])))
            })
        });
        let image_links = preview.into_iter().flat_map(move |line| {
            line.spans.iter().filter_map(move |(range,action)|{
                let vault::Inline::Picture(pic)=action else {return None};
                let target=Destination::picture_link(self,node,vault,pic)?;
                Some((target,Some((range,line.text.get(range.clone())?))))
            })
        });
        let digest = preview.map(|line| mcp_session::digest_hex(&line.text));
        primary
            .into_iter()
            .chain(links)
            .chain(folds)
            .chain(image_links)
            .enumerate()
            .map(move |(index, (target, span))| {
                let mut item = target.describe();
                item["modes"] = json!(target.modes());
                item["index"] = json!(index);
                item["primary"] = json!(span.is_none());
                if let Some((r, label)) = span {
                    if let Some(line)=preview
                        && let Some((span,vault::Inline::Picture(pic)))=line.spans.get(line.spans.partition_point(|(q,_)|q.start<r.start))
                        && span==r
                    {
                        item["imagePath"]=json!(pic.path);
                        item["imageSize"]=json!(pic.size);
                        item["imageAction"]=json!(if matches!(target,Destination::Picture(_)) {"open"}else{"follow"});
                    }
                    item["label"] = json!(label);
                    item["startByte"] = json!(r.start);
                    item["endByte"] = json!(r.end);
                }
                item["token"] = json!(mcp_session::digest_hex(
                    &json!([self.path, self.data.file_revision(), node.id, digest, item])
                        .to_string()
                ));
                (target, item)
            })
    }
}

impl Desk {
    pub(crate) fn mcp_canvas_open(
        &mut self,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if !self.workspace.canvas
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || !self.guard_file_edit(cx)
        {
            return Err("Canvas unavailable or busy");
        }
        let v = self
            .board
            .as_ref()
            .filter(|v| {
                v.mcp_idle() && a["path"] == v.path && a["revision"] == v.data.file_revision()
            })
            .ok_or("Focus the current Canvas and refresh its revision")?;
        let revision = v.data.file_revision();
        if !matches!(self.v.board_if_changed(&v.path, revision), Ok(None)) {
            return Err("Canvas changed on disk");
        }
        let id = a["node"].as_str().ok_or("Missing node ID")?;
        let node = v
            .data
            .index
            .get(id)
            .and_then(|i| v.data.nodes.get(*i))
            .ok_or("Unknown node")?;
        let index = a["index"].as_u64().ok_or("Missing action index")? as usize;
        let (target, item) = v
            .card_actions(node, &self.v)
            .nth(index)
            .filter(|(_, item)| item["token"] == a["token"])
            .ok_or("Action changed. Refresh actionsFor")?;
        if !item["primary"].as_bool().unwrap_or_default()
            && matches!(node.kind, Kind::File { .. })
            && v.cards.changed(&self.v)
        {
            return Err("File preview changed. Refresh Canvas before opening this link");
        }
        let mode = a["mode"].as_str().unwrap_or("default");
        if !target.modes().contains(&mode) {
            return Err("Unsupported mode for this action");
        }
        let mode = match mode {
            "beside" => open::OpenMode::Beside,
            "window" => open::OpenMode::Window,
            "toggle" => open::OpenMode::Toggle,
            _ => open::OpenMode::Default,
        };
        target.activate(self, mode, w, cx);
        Ok(json!({"dispatched":true,"node":id,"index":index,"kind":item["kind"]}))
    }
}
