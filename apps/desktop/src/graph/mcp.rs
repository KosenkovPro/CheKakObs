use super::*;
use crate::mcp_session::{check_parameters, digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Graph changed. Read desktop_graph again.";
const INVALID: &str = "Invalid or unavailable graph operation";
#[derive(Default)]
pub(crate) struct Session {
    job: std::sync::Weak<AtomicBool>,
    generation: u64,
}

impl Session {
    pub(crate) fn handle(
        &mut self,
        d: &mut Desk,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        let g = d
            .graph
            .as_ref()
            .ok_or("Open graph or local-graph with desktop_execute")?;
        let job = Arc::downgrade(&g.cancel);
        if !job.ptr_eq(&self.job) {
            self.job = job;
            self.generation += 1;
        }
        let state = g.state(true, cx);
        let ready = !g.loading
            && g.error.is_none()
            && g.index.is_some()
            && g.applied
                .as_ref()
                .is_some_and(|p| p.options == state.options && p.groups == state.groups);
        let playing = g.frame < g.layout.frames.len();
        let size = g.bounds.get().size;
        let viewport = [f32::from(size.width), f32::from(size.height)];
        let token = digest_hex(
            &json!([
                self.generation,
                state,
                ready,
                playing,
                g.focused,
                g.error,
                viewport,
                d.tabs.get(d.active).map(|t| &t.n.path)
            ])
            .to_string(),
        );
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        if (name == "desktop_graph_control"
            || offset > 0
            || a.get("itemOffset").is_some()
            || a.get("token").is_some())
            && a["token"] != token
        {
            return Err(STALE);
        }
        if name == "desktop_graph_control" {
            if d.mcp_dialog_open()
                || cx.has_active_drag()
                || g.drag.is_some()
                || g.color_edit.is_some()
                || g.query.read(cx).is_composing()
                || g.inputs.iter().any(|row| row.input.read(cx).is_composing())
                || d.q.read(cx).is_composing()
                || d.tabs.iter().any(|t| t.e.read(cx).is_composing())
            {
                return Err("Finish current operation first");
            }
            return d.control_graph_mcp(a, ready, playing, w, cx);
        }
        let part = a["part"].as_str().unwrap_or("nodes");
        let nodes = if ready { g.layout.nodes.len() } else { 0 };
        let edges = if ready { g.layout.edges.len() } else { 0 };
        let o = &state.options;
        let total = match part {
            "nodes" => nodes,
            "edges" => edges,
            "groups" => state.groups.len(),
            "pins" => o.pins.len(),
            _ => return Err(INVALID),
        };
        if offset > total {
            return Err(STALE);
        }
        let range = offset..total.min(offset + limit);
        let (items,next)=match part{
 "nodes" if ready=>{
 let index=g.index.as_ref().ok_or(STALE)?;
 let applied=g.applied.as_ref().ok_or(STALE)?;
 record_page(a,offset,total,range.map(|i|{
 let v=&g.layout.nodes[i];
 let node=&index.nodes[v.id];
 json!({"index":i,"path":node.path,"kind":format!("{:?}",node.kind),"degree":v.degree,"pinned":v.pinned,"group":applied.selection.group_ids[v.id],"x":v.x,"y":v.y})
 }))?
 },
 "edges"=>record_page(a,offset,total,range.map(|i|{let (from,to,count)=g.layout.edges[i];json!({"index":i,"from":from,"to":to,"count":count})}))?,
 "groups"=>record_page(a,offset,total,range.map(|i|{
 let group=&state.groups[i];
 let count=g.applied.as_ref().filter(|_|ready).and_then(|p|p.counts.get(i));
 json!({"index":i,"query":group.query,"color":format!("#{:06x}",group.color),"count":count})
 }))?,
 "pins"=>record_page(a,offset,total,o.pins.iter().skip(offset).take(limit).map(|(path,xy)|json!({"path":path,"x":xy[0],"y":xy[1]})))?,
 _=>(Vec::new(),None)
 };
        let params=["radius","thickness","fade","center","repel","strength","distance"].into_iter().zip(g.parameters()).enumerate().map(|(i,(key,val))|{
 let (min,max)=Graph::parameter_limits(i);
 json!({"index":i,"key":key,"value":(val*100.).round() as i32,"min":(min*100.).round() as i32,"max":(max*100.).round() as i32})
 }).collect::<Vec<_>>();
        Ok(
            json!({"token":token,"ready":ready,"skippedFiles":g.snapshot.as_ref().map(|s|s.skipped),"firstError":g.snapshot.as_ref().and_then(|s|s.first_error.as_ref()),"filterSkipped":g.applied.as_ref().filter(|_|ready).map(|p|p.selection.skipped),"loading":g.loading,"error":g.error,"part":part,"total":total,"items":items,"nextOffset":next,
 "nodes":nodes,"edges":edges,"groups":state.groups.len(),"pins":o.pins.len(),"focused":g.focused,"playing":playing,"canAnimate":ready&&!g.layout.frames.is_empty(),
 "viewport":viewport,"pan":state.pan,"zoomPercent":state.zoom*100.,"pixelsPerUnit":g.scale(g.bounds.get()),"parameters":params,
 "sections":state.sections,"query":o.query,"local":o.local,"depth":o.depth,"tags":o.tags,"attachments":o.attachments,"existingOnly":o.existing_only,"orphans":o.orphans,"incoming":o.incoming,"outgoing":o.outgoing,"neighborLinks":o.neighbor_links,"arrows":state.arrows}),
        )
    }
}

impl Desk {
    fn control_graph_mcp(
        &mut self,
        a: &Value,
        ready: bool,
        playing: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        use Control::*;
        let op = a["operation"].as_str().ok_or(INVALID)?;
        let fields: &[&str] = match op {
            "groupColor" => &["index", "color"],
            "groupQuery" => &["index", "query"],
            "query" => &["query"],
            "parameter" => &["index", "value"],
            "depth" | "zoom" => &["value"],
            "section" | "removeGroup" | "groupUp" | "groupDown" | "open" | "focus" | "pin"
            | "toggleTag" => &["index"],
            "moveNode" => &["index", "dx", "dy"],
            "pan" => &["dx", "dy"],
            _ => &[],
        };
        check_parameters(a, fields)?;
        if fields.iter().any(|k| a.get(*k).is_none()) {
            return Err(INVALID);
        }
        let i = a["index"].as_u64().unwrap_or(u64::MAX) as usize;
        let value = a["value"].as_u64().unwrap_or(0);
        let delta = || {
            point(
                px(a["dx"].as_i64().unwrap_or_default() as f32),
                px(a["dy"].as_i64().unwrap_or_default() as f32),
            )
        };
        let g = self.graph.as_mut().ok_or(STALE)?;
        let local = g.options.local.is_some();
        let control = match op {
            "local" if local || self.tabs.get(self.active).is_some() => Some(Local),
            "depth" if local && (1..=10).contains(&value) => {
                Some(Depth(value as i32 - g.options.depth as i32))
            }
            "incoming" if local => Some(Incoming),
            "outgoing" if local => Some(Outgoing),
            "neighborLinks" if local => Some(NeighborLinks),
            "section" if i < 4 => Some(Section(i)),
            "tags" => Some(Tags),
            "attachments" => Some(Assets),
            "existingOnly" => Some(Existing),
            "orphans" => Some(Orphans),
            "arrows" => Some(Directions),
            "fit" => Some(Fit),
            "zoom" if (10..=15000).contains(&value) => Some(Zoom(value as f32 / 100. / g.zoom)),
            "parameter" if i < 7 => {
                let (min, max) = Graph::parameter_limits(i);
                let next = value as f32 / 100.;
                if !(min..=max).contains(&next) {
                    return Err(INVALID);
                }
                Some(Value(i, next - g.parameters()[i]))
            }
            "resetDisplay" => Some(ResetParameters(false)),
            "resetForces" => Some(ResetParameters(true)),
            "refresh" => Some(Refresh),
            "animate" if ready && !g.layout.frames.is_empty() => Some(Animate),
            "addGroup" if g.inputs.len() < Group::LIMIT => Some(AddGroup),
            "removeGroup" if i < g.inputs.len() => Some(RemoveGroup(i)),
            "groupUp" if i > 0 && i < g.inputs.len() => Some(MoveGroup(i, false)),
            "groupDown" if i < g.inputs.len().saturating_sub(1) => Some(MoveGroup(i, true)),
            "clearPins" => Some(ClearPins),
            "clearFocus" => Some(ClearFocus),
            "pan" => {
                g.pan = g.pan + delta();
                None
            }
            "groupColor" => {
                let row = g.inputs.get_mut(i).ok_or(INVALID)?;
                row.color =
                    colors::parse_rgb(a["color"].as_str().ok_or(INVALID)?).ok_or(INVALID)?;
                self.poll_graph(cx);
                None
            }
            "query" | "groupQuery" => {
                let query = a["query"]
                    .as_str()
                    .filter(|q| !q.contains(['\n', '\r', '\0']))
                    .ok_or(INVALID)?;
                let field = if op == "query" {
                    &g.query
                } else {
                    &g.inputs.get(i).ok_or(INVALID)?.input
                };
                field.update(cx, |field, cx| field.set_value(query.to_owned(), w, cx));
                self.poll_graph(cx);
                None
            }
            "moveNode" | "pin" | "focus" | "open" | "toggleTag"
                if ready && !playing && i < g.layout.nodes.len() =>
            {
                match op {
                    "pin" | "moveNode" => {
                        let shift = (op == "moveNode").then(delta);
                        g.set_position(i, shift)
                            .map_err(|_| "Cannot pin this node or position")?;
                        g.pending = shift.map(|p| (i, p));
                        self.build_graph(false, cx)
                    }
                    "focus" => {
                        g.focused = Some(i);
                        g.hover = None
                    }
                    _ => {
                        let node = &g.index.as_ref().ok_or(STALE)?.nodes[g.layout.nodes[i].id];
                        if op == "toggleTag" && node.kind != Kind::Tag
                            || node.kind == Kind::Missing
                            || node.kind == Kind::Attachment
                                && self.v.local_media(&node.path).is_none()
                            || node.kind == Kind::Tag && !self.workspace.search_enabled
                        {
                            return Err(INVALID);
                        }
                        self.activate_graph_node(i, op == "toggleTag", w, cx)
                    }
                }
                None
            }
            _ => return Err(INVALID),
        };
        if let Some(c) = control {
            self.graph_control(c, w, cx)
        }
        cx.notify();
        Ok(json!({"operation":op,"dispatched":true}))
    }
}
