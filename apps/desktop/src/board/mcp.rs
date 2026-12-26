use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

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

impl Desk {
    pub(crate) fn mcp_canvas(&mut self, name: &str, a: &Value, cx: &mut Context<Self>) -> Reply {
        let navigate = name == "desktop_canvas_navigate";
        if !self.workspace.canvas || (navigate && (self.mcp_dialog_open() || self.jump_busy(cx))) {
            return Err("Canvas disabled or workspace busy");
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
                    card(&v.data.nodes[i], selected.contains(&i))
                }
            });
            let (items, next) = mcp_session::record_page(a, offset, total, records)?;
            return Ok(
                json!({"path":v.path,"revision":revision,"nodes":v.data.nodes.len(),"edges":v.data.edges.len(),
                "externalChange":v.external.is_some(),"zoomPercent":v.zoom*100.0,"pan":[f32::from(v.pan.x),f32::from(v.pan.y)],
                "collection":if edges {"edges"} else {"nodes"},"items":items,"nextOffset":next}),
            );
        }
        if !v.mcp_idle() || !matches!(self.v.board_if_changed(&v.path, revision), Ok(None)) {
            return Err("Canvas busy or changed on disk");
        }
        if ["node", "edge", "fit", "zoomPercent"]
            .iter()
            .filter(|k| a.get(**k).is_some())
            .count()
            != 1
            || (a.get("extend").is_some() && a.get("node").is_none())
        {
            return Err("Choose one navigation action");
        }
        if a["fit"] == true {
            v.fit()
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
    fn mcp_idle(&self) -> bool {
        self.external.is_none()
            && self.edit.is_none()
            && self.history.is_none()
            && self.arrange.is_none()
            && self.gesture.is_none()
            && self.drag.is_none()
            && self.marquee.is_none()
            && self.wire.is_none()
            && self.pending.is_none()
            && self.error.is_none()
            && !self.options_open
    }
}

impl Desk {
    pub(crate) fn mcp_plan_canvas(
        &self,
        a: &Value,
    ) -> Result<(CardPlan, Weak<()>, Option<Vec<u8>>), &'static str> {
        let view = self
            .board
            .as_ref()
            .filter(|v| {
                self.workspace.canvas
                    && a["path"] == v.path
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
            "arrange" | "group" | "moveNodes" | "duplicateNodes" | "removeNodes" => {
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
            "create" => {
                parameters(&["value", "kind", "x", "y", "width", "height"])?;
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
                let draft = board
                    .new_card(path, geometry)
                    .map_err(|_| "Invalid geometry or node limit reached")?;
                self.v.plan_new_card(&draft, kind, string("value")?)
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
        Ok((plan, Arc::downgrade(&view.generation), sample))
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
                    && generation.ptr_eq(&Arc::downgrade(&v.generation))
            })
            .ok_or("Canvas changed or busy. Prepare again.")?;
        let step = self
            .v
            .apply_card_with_undo(plan, true)
            .map_err(|_| "Save unconfirmed. Re-read the Canvas before retrying.")?;
        view.steps.record(None, step);
        self.reload_cards(path, false, cx);
        self.status = "Холст сохранён через MCP".into();
        Ok(())
    }
}
