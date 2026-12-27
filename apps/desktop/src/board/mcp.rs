use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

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
            v.zoom,
            f32::from(v.pan.x),
            f32::from(v.pan.y),
            f32::from(size.width),
            f32::from(size.height)
        ])
        .to_string(),
    )
}

fn movement(v: &View, spacing: i32) -> Value {
    let preview = v.nudge_preview().map(|(draft, g)| {
        let old = draft.geometry();
        json!({"id":draft.id(),"x":g.x,"y":g.y,"dx":g.x-old.x,"dy":g.y-old.y})
    });
    let token = mcp_session::digest_hex(
        &json!([
            v.path,
            v.data.file_revision(),
            format!("{:p}", Arc::as_ptr(&v.generation)),
            v.selected_node,
            v.selected_edge,
            v.multi,
            spacing,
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
        if name == "desktop_canvas" && a.get("findToken").is_some() {
            mcp_session::check_parameters(a, &["findToken", "offset", "limit", "itemOffset"])?;
            if a["revision"] != revision || a["findToken"] != v.find_state()["token"] {
                return Err("Refresh desktop_canvas find state");
            }
            return v.find_page(a, offset);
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
        if name == "desktop_canvas_nudge" {
            let opts = self.workspace.canvas_options;
            if a["revision"] != revision || a["token"] != movement(v, opts.spacing)["token"] {
                return Err("Selection or preview changed. Refresh desktop_canvas");
            }
            if a["operation"] == "cancel" {
                if a.get("coarse").is_some() || v.nudge_preview().is_none() {
                    return Err("No active preview or unexpected coarse option");
                }
                v.gesture = None;
            } else {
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
            return Ok(movement(v, opts.spacing));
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
                    json!({"id":e.id,"fromNode":e.from_node,"toNode":e.to_node,"fromSide":e.from_side,"toSide":e.to_side,
                        "fromEnd":if e.from_end==End::Arrow {"arrow"} else {"none"},"toEnd":if e.to_end==End::Arrow {"arrow"} else {"none"},
                        "label":e.label,"color":e.color,"selected":v.selected_edge==Some(i)})
                } else {
                    let mut item=card(&v.data.nodes[i], selected.contains(&i));
                    item["layer"]=json!(i+1);
                    item["canOpen"]=json!(v.card_destination(&v.data.nodes[i],&self.v).is_some());
                    item["inlineActions"]=json!(v.inline_actions(&v.data.nodes[i]));
                    item
                }
            });
            let (items, next) = mcp_session::record_page(a, offset, total, records)?;
            let center = v.center - v.pan * (1. / v.scale());
            let bounds = v.bounds.get().size;
            return Ok(
                json!({"path":v.path,"revision":revision,"nodes":v.data.nodes.len(),"edges":v.data.edges.len(),
                "stepToken":traversal_token(v),"externalChange":v.external.is_some(),"zoomPercent":v.zoom*100.0,
                "actualPercent":v.scale()*100.0,"center":[f32::from(center.x),f32::from(center.y)],
                "viewport":[f32::from(bounds.width),f32::from(bounds.height-px(48.)).max(0.)],
                "find":v.find_state(),"movement":movement(v,self.workspace.canvas_options.spacing),"options":option_snapshot(v,self.workspace.canvas_options),"pan":[f32::from(v.pan.x),f32::from(v.pan.y)],
                "collection":if edges {"edges"} else {"nodes"},"items":items,"nextOffset":next}),
            );
        }
        if !v.mcp_idle() || !matches!(self.v.board_if_changed(&v.path, revision), Ok(None)) {
            return Err("Canvas busy or changed on disk");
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
    fn mcp_idle(&self) -> bool {
        self.external.is_none() && self.viewport_ready() && !self.options_open
    }
}

impl Desk {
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
            if a["token"] != movement(v, self.workspace.canvas_options.spacing)["token"] {
                return Err("Movement changed. Refresh desktop_canvas");
            }
            let (draft, geometry) = v.nudge_preview().ok_or("No pending movement")?;
            if draft.geometry() == geometry {
                return Err("No movement");
            }
            let plan = self
                .v
                .plan_card_geometry(draft, geometry)
                .map_err(|_| "Cannot prepare movement. Check revision and format")?;
            v.gesture = None;
            cx.notify();
            return Ok((plan, Arc::downgrade(&v.write_scope), None));
        }
        if a.get("token").is_some() {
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
                parameters(&["files", "x", "y", "width", "height"])?;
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
                let geometry = Geometry {
                    x: a["x"].as_i64().ok_or("Missing x")? as i32,
                    y: a["y"].as_i64().ok_or("Missing y")? as i32,
                    width: a["width"].as_u64().unwrap_or(260) as u32,
                    height: a["height"].as_u64().unwrap_or(140) as u32,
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
                let kind = match string("kind")? {
                    "text" => NewCard::Text,
                    "group" => NewCard::Group,
                    "file" => NewCard::File,
                    "link" => NewCard::Link,
                    _ => return Err("Invalid card kind"),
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
                let part = if a.get("subpath").is_some() {
                    if kind != NewCard::File {
                        return Err("subpath requires a file card");
                    }
                    string("subpath")?
                } else {
                    ""
                };
                self.v
                    .plan_new_card_with_fragment(&draft, kind, string("value")?, part)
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
            v.queue_selection(plan.selection_targets().to_vec(), selection);
        }
        self.status = "Холст сохранён через MCP".into();
        Ok(())
    }
}

use super::open::Destination;

impl View {
    fn inline_actions(&self, node: &Node) -> usize {
        self.previews.get(&node.id).map_or(0, |line| {
            line.spans
                .iter()
                .filter(|(range, action)| {
                    matches!(action, vault::Inline::Link { .. } | vault::Inline::Tag(_))
                        && line.text.get(range.clone()).is_some()
                })
                .count()
        })
    }
    fn card_actions<'a>(
        &'a self,
        node: &'a Node,
        vault: &vault::Vault,
    ) -> impl Iterator<Item = (Destination, Value)> + 'a {
        let preview = self.previews.get(&node.id);
        let primary = self.card_destination(node, vault).map(|dest| (dest, None));
        let links = preview.into_iter().flat_map(|line| {
            line.spans.iter().filter_map(move |(range, action)| {
                let target = Destination::inline(action)?;
                let text = line.text.get(range.clone())?;
                Some((target, Some((range, text))))
            })
        });
        let digest = preview.map(|line| mcp_session::digest_hex(&line.text));
        primary
            .into_iter()
            .chain(links)
            .enumerate()
            .map(move |(index, (target, span))| {
                let mut item = target.describe();
                item["modes"] = json!(target.modes());
                item["index"] = json!(index);
                item["primary"] = json!(span.is_none());
                if let Some((r, label)) = span {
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
