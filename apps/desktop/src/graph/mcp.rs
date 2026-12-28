use super::*;
use crate::mcp_session::{check_parameters, digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Graph changed. Read desktop_graph again.";
const INVALID: &str = "Invalid or unavailable graph operation";
#[derive(Default)]
pub(crate) struct Session {
    jobs: std::collections::HashMap<EntityId, (std::sync::Weak<AtomicBool>, u64)>,
    generation: u64,
}

// Stage note activation until the nested graph window update releases its Desk.
struct Navigation {
    route: navigation::NoteRoute,
    missing: Option<missing::Sources>,
    source: Option<(String, connections::Source)>,
    note: Option<(String, navigation::Destination)>,
}

impl Navigation {
    fn finish(
        self,
        owner: &mut Desk,
        mut result: Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        if let Some((path, hit)) = self.source {
            result["path"] = json!(path);
            match &hit {
                connections::Source::Markdown(h) => result["line"] = json!(h.row + 1),
                connections::Source::Card(id, _, location) => {
                    result["card"] = json!(id);
                    result["sourceCardRange"] = json!(location.as_ref().map(|(row, column, span)| json!({
                        "line":row + 1, "column":column + 1, "start":span.start, "end":span.end
                    })));
                }
            }
            hit.open(path, owner, w, cx)?;
        }
        if let Some(sources) = self.missing {
            result["sourceCount"] = json!(sources.len());
            owner.prepare_graph_note(sources, w, cx)?;
            result["picker"] = json!(true);
        }
        if let Some((path, destination)) = self.note {
            owner.open_graph_note(destination, path.clone(), w, cx)?;
            result["noteEditor"] = json!(destination.key());
            result["path"] = json!(path);
        }
        Ok(result)
    }
}

impl Session {
    pub(crate) fn handle(
        &mut self,
        d: &mut Desk,
        views: &mut crate::tab_search::Views,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        if name == "desktop_graph" && matches!(a["part"].as_str(), Some("windows" | "editors")) {
            if a.get("window").is_some() {
                return Err(INVALID);
            }
            let target = views.graph_targets(d);
            let active = d.graph_editor.get().filter(|h| d.has_window(*h));
            let follow_target = target(active);
            let mut rows = Vec::new();
            if a["part"] == "editors" {
                for (id, h) in d.graph_sources() {
                    let window =
                        h.map_or_else(|| "main".to_owned(), |h| format!("{:?}", h.window_id()));
                    rows.push(json!({"editor":editor::key(Some(id)), "window":window,
                        "active":h==active, "target":target(h)}));
                }
            } else {
                let row = |g: &Graph, key: &str| {
                    let selected = match g.follow_editor {
                        _ if !g.follow_note => None,
                        None => follow_target.clone(),
                        Some(id) => d
                            .graph_sources()
                            .find(|(k, _)| *k == id)
                            .and_then(|(_, h)| target(h)),
                    };
                    json!({"window":key,"local":g.options.local,"tabPinned":g.tab_pinned,"followNote":g.follow_note,
                        "editor":g.follow_note.then(||editor::key(g.follow_editor)),"followTarget":selected})
                };
                for g in d.graph_tabs() {
                    let id = g.query.entity_id();
                    let primary = d
                        .graph
                        .as_ref()
                        .or(d.graph_tab.as_ref())
                        .is_some_and(|p| p.query.entity_id() == id);
                    let tab = g.tab_key();
                    let mut main = row(g, if primary { "main" } else { &tab });
                    main["tab"] = json!(tab);
                    main["active"] = json!(d.graph_active(id));
                    main["visible"] = json!(d.graph_visible(id));
                    main["group"] = json!(d.graph_position(g));
                    rows.push(main);
                }
                let can_dock = true;
                for (key, link) in &d.graph_windows {
                    if let Some(g) = &link.view.read(cx).graph {
                        let mut child = row(g, key);
                        child["active"] = json!(true);
                        child["visible"] = json!(true);
                        child["canDock"] = json!(can_dock);
                        rows.push(child);
                    }
                }
            }
            let token =
                digest_hex(&json!([a["part"], rows, d.graph_pending, follow_target]).to_string());
            let offset = a["offset"].as_u64().unwrap_or(0) as usize;
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let total = rows.len();
            if offset > total
                || ((offset > 0 || a.get("token").is_some() || a.get("itemOffset").is_some())
                    && a["token"] != token)
            {
                return Err(STALE);
            }
            let (items, next) =
                record_page(a, offset, total, rows.into_iter().skip(offset).take(limit))?;
            return Ok(
                json!({"part":a["part"],"followTarget":follow_target,"token":token,"items":items,"total":total,"nextOffset":next,"opening":!d.graph_pending.is_empty()}),
            );
        }
        if let Some(editor) = a.get("editor") {
            let known = d
                .graph_sources()
                .any(|(id, _)| editor == &editor::key(Some(id)));
            if name != "desktop_graph_control"
                || !match a["operation"].as_str() {
                    Some("followNote") => a["enabled"] == true && (editor == "active" || known),
                    Some("open") => editor == "new" || known,
                    _ => false,
                }
            {
                return Err("Refresh desktop_graph with part editors");
            }
        }
        let key = match a.get("window") {
            None => "main",
            Some(v) => v.as_str().ok_or(INVALID)?,
        };
        let mut args = a.clone();
        if let Some(map) = args.as_object_mut() {
            map.remove("window");
        }
        if key == "main" || key.starts_with("tab-") {
            let graph = if key == "main" {
                d.graph.as_ref().or(d.graph_tab.as_ref())
            } else {
                d.graph_tabs().find(|g| g.tab_key() == key)
            }
            .ok_or("Refresh desktop_graph with part windows")?;
            let id = graph.query.entity_id();
            let mut nav = Navigation {
                route: d.graph_note_route(graph),
                missing: None,
                source: None,
                note: None,
            };
            let result = self.one(d, name, &args, &mut nav, key, id, w, cx)?;
            return nav.finish(d, result, w, cx);
        }
        if name == "desktop_graph_control" && (d.mcp_dialog_open() || d.jump_busy(cx)) {
            return Err("Finish current operation first");
        }
        let link = d
            .graph_windows
            .get(key)
            .ok_or("Refresh desktop_graph with part windows")?;
        let graph = link.view.read(cx).graph.as_ref().ok_or(STALE)?;
        let mut nav = Navigation {
            route: d.graph_note_route(graph),
            source: None,
            missing: None,
            note: None,
        };
        let id = graph.query.entity_id();
        let result = link
            .window
            .update(cx, |_, win, cx| {
                link.view.update(cx, |child, cx| {
                    link.session
                        .borrow_mut()
                        .one(child, name, &args, &mut nav, key, id, win, cx)
                })
            })
            .map_err(|_| STALE)??;
        if name == "desktop_graph_control" && args["operation"] == "dock" {
            d.dock_graph(key, w, cx)?;
        }
        nav.finish(d, result, w, cx)
    }

    fn one(
        &mut self,
        d: &mut Desk,
        name: &str,
        a: &Value,
        nav: &mut Navigation,
        window: &str,
        id: EntityId,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        let detached = d.graph_host.is_some();
        let active = d.graph_active(id);
        let g = d.graph_by_id(id).ok_or(STALE)?;
        let job = Arc::downgrade(&g.cancel);
        // Reading a second visible pane must not invalidate pagination in the first.
        self.jobs.retain(|_, (weak, _)| weak.strong_count() > 0);
        let generation = match self.jobs.get(&id) {
            Some((prior, generation)) if job.ptr_eq(prior) => *generation,
            _ => {
                self.generation += 1;
                self.jobs.insert(id, (job, self.generation));
                self.generation
            }
        };
        let state = g.state(active, cx);
        let groups = d.graph_groups();
        let group = d.graph_position(g);
        let group_ids = groups
            .iter()
            .map(|g| format!("{:p}", Arc::as_ptr(g)))
            .collect::<Vec<_>>();
        let visible = d.graph_visible(id);
        let ready = visible
            && !g.loading
            && g.error.is_none()
            && g.index.is_some()
            && g.applied
                .as_ref()
                .is_some_and(|p| p.options == state.options && p.groups == state.groups);
        let playing = g.frame < g.layout.frames.len();
        let size = g.bounds.get().size;
        let viewport = [f32::from(size.width), f32::from(size.height)];
        // Draft colors do not belong in persisted GraphState.
        let draft = g.color_edit.as_ref().map(|edit| {
            let input = edit.input.read(cx);
            (format!("{:?}/{:?}", edit.group, edit.input.entity_id()),
                digest_hex(&input.value()), input.is_composing())
        });
        let token = digest_hex(
            &json!([
                draft,
                format!("{:?}", g.group_order()),
                generation,
                window,
                format!("{:?}", nav.route),
                d.graph_host.as_ref().and_then(|host| host.anchor.as_ref()),
                group_ids,
                d.graph_tabs()
                    .map(|g| (g.tab_key(), d.graph_position(g)))
                    .collect::<Vec<_>>(),
                visible,
                active && d.right,
                format!("{:p}", Arc::as_ptr(&d.main_links[0].group)),
                group,
                state,
                ready,
                playing,
                g.focused,
                g.link_offset,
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
                || g.color_edit.as_ref().is_some_and(|e| e.input.read(cx).is_composing()
                    || !matches!(a["operation"].as_str(), Some("previewColor" | "applyColor" | "cancelColor")))
                || g.query.read(cx).is_composing()
                || g.inputs.iter().any(|row| row.input.read(cx).is_composing())
                || d.q.read(cx).is_composing()
                || d.tabs.iter().any(|t| t.e.read(cx).is_composing())
            {
                return Err("Finish current operation first");
            }
            if (a["operation"] == "detach" || a["operation"] == "duplicate") && !detached {
                check_parameters(a, &[])?;
                let key =
                    d.spawn_graph_tab(a["operation"] == "duplicate", g.query.entity_id(), w, cx)?;
                return Ok(json!({"operation":a["operation"],"window":key,"dispatched":true}));
            }
            if matches!(a["operation"].as_str(), Some("beforeTab" | "afterTab")) && !detached {
                check_parameters(a, &["anchor"])?;
                let key = a["anchor"].as_str().ok_or(INVALID)?;
                let anchor = d
                    .graph_tabs()
                    .find(|g| g.tab_key() == key)
                    .ok_or(STALE)?
                    .query
                    .entity_id();
                if !d.reorder_graph(id, anchor, Some(a["operation"] == "afterTab")) {
                    return Err("Choose a different graph tab in the same group");
                }
                cx.notify();
                return Ok(json!({"operation":a["operation"],"dispatched":true}));
            }
            if matches!(a["operation"].as_str(), Some("splitRight" | "splitDown")) && !detached {
                check_parameters(a, &[])?;
                if !d.split_graph_tab(id, a["operation"] == "splitDown", w, cx) {
                    return Err(STALE);
                }
                return Ok(json!({"operation":a["operation"],"dispatched":true}));
            }
            if a["operation"] == "duplicateTab" && !detached {
                check_parameters(a, &[])?;
                if !d.copy_graph_tab(id, w, cx) {
                    return Err(STALE);
                }
                return Ok(json!({"operation":"duplicateTab","dispatched":true}));
            }
            if a["operation"] == "focusWindow" {
                check_parameters(a, &[])?;
                w.activate_window();
                return Ok(json!({"operation":"focusWindow","dispatched":true}));
            }
            if detached && matches!(a["operation"].as_str(), Some("dock" | "close")) {
                check_parameters(a, &[])?;
                if a["operation"] == "close" {
                    w.remove_window();
                }
                // The caller docks only after this child update has returned.
                return Ok(json!({"operation":a["operation"],"dispatched":true}));
            }
            if a["operation"] == "move" {
                check_parameters(a, &["group"])?;
                let position = a["group"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or(INVALID)?;
                let to = groups
                    .get(position.checked_sub(1).ok_or(INVALID)?)
                    .ok_or(INVALID)?;
                if position == group {
                    return Err("Graph is already in this group");
                }
                if !d.place_graph(g.query.entity_id(), to, w, cx) {
                    return Err(
                        "Cannot activate destination. Refresh desktop_graph and desktop_groups",
                    );
                }
                return Ok(
                    json!({"operation":"move","dispatched":true,"active":true,"group":position}),
                );
            }
            if matches!(a["operation"].as_str(), Some("resume" | "close")) {
                check_parameters(a, &[])?;
                let id = g.query.entity_id();
                if a["operation"] == "close" {
                    if !d.close_graph_tab(id, w, cx) {
                        return Err(STALE);
                    }
                } else if active {
                    return Err("Graph is already active");
                } else {
                    if !d.place_graph(id, &d.graph_owner(g), w, cx) {
                        return Err(STALE);
                    }
                }
                return Ok(json!({"operation":a["operation"],"dispatched":true,
                    "active":d.graph.as_ref().is_some_and(|g|g.query.entity_id()==id)}));
            }
            if a["operation"] == "pinTab" {
                check_parameters(a, &["enabled"])?;
                let enabled = a["enabled"].as_bool().ok_or(INVALID)?;
                let graph = d.graph_by_id_mut(id).ok_or(STALE)?;
                graph.tab_pinned = enabled;
                cx.notify();
                return Ok(json!({"operation":"pinTab","tabPinned":enabled}));
            }
            if a["operation"] == "followNote" {
                check_parameters(a, &["enabled", "editor"])?;
                let enabled = a["enabled"].as_bool().ok_or(INVALID)?;
                let source = match a["editor"].as_str() {
                    None | Some("active") => None,
                    Some("main") => Some(0),
                    Some(key) => Some(
                        key.strip_prefix("editor-")
                            .and_then(|v| v.parse().ok())
                            .ok_or(INVALID)?,
                    ),
                };
                let graph = d.graph_by_id_mut(id).ok_or(STALE)?;
                if !graph.set_follow_note(enabled, cx) {
                    return Err(INVALID);
                }
                graph.follow_editor = source;
                cx.notify();
                return Ok(
                    json!({"operation":"followNote","followNote":enabled,"editor":enabled.then(||editor::key(source))}),
                );
            }
            if visible && matches!(a["operation"].as_str(), Some("zoom" | "pan" | "fit")) {
                let graph = d.graph_by_id_mut(id).ok_or(STALE)?;
                match a["operation"].as_str() {
                    Some("zoom") => {
                        check_parameters(a, &["value"])?;
                        let percent = a["value"]
                            .as_u64()
                            .filter(|v| (10..=15000).contains(v))
                            .ok_or(INVALID)?;
                        graph.zoom = percent as f32 / 100.;
                    }
                    Some("pan") => {
                        check_parameters(a, &["dx", "dy"])?;
                        graph.pan = graph.pan
                            + point(
                                px(a["dx"].as_i64().unwrap_or_default() as f32),
                                px(a["dy"].as_i64().unwrap_or_default() as f32),
                            );
                    }
                    _ => {
                        check_parameters(a, &[])?;
                        graph.zoom = 1.;
                        graph.pan = Point::default();
                    }
                }
                cx.notify();
                return Ok(json!({"operation":a["operation"],"dispatched":true}));
            }
            if !active {
                return Err("Resume the graph tab and request a new token first");
            }
            return d.control_graph_mcp(a, ready, playing, nav, w, cx);
        }
        let part = a["part"].as_str().unwrap_or("nodes");
        let nodes = if ready { g.layout.nodes.len() } else { 0 };
        let edges = if ready { g.layout.edges.len() } else { 0 };
        let o = &state.options;
        let total = match part {
            "nodes" => nodes,
            "edges" => edges,
            "links" => if ready { g.connections().len() } else { 0 },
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
 "links" if ready && g.focused.is_some() => {
     let index = g.index.as_ref().ok_or(STALE)?;
     let rows = g.connections();
     record_page(a, offset, total, range.map(|i| {
         let (edge, source) = rows[i];
         let (from, to, _) = g.layout.edges[edge];
         let link = &index.links[source];
         let outgoing = Some(from) == g.focused;
         json!({"index":i,"edge":edge,"from":from,"to":to,
             "direction":if outgoing {"outgoing"} else {"incoming"},
             "neighbor":if outgoing {to} else {from},
             "sourcePath":index.nodes[link.from].path,"targetPath":index.nodes[link.to].path,
             "target":link.raw,"ambiguous":link.ambiguous,
             "sourceLine":link.source_row().map(|r| r+1),"sourceCard":link.source_card().map(|(id,_)|id),
             "sourceCardRange":link.card_location().map(|(row, column, span)| json!({"line":row+1,"column":column+1,"start":span.start,"end":span.end})),
             "canOpenSource":link.source_row().is_some() || (d.workspace.canvas && link.source_card().is_some())})
     }))?
 },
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
        let mut result = json!({"token":token,"active":active,"visible":visible,"window":window,"group":(!detached).then_some(group),"groupCount":if detached{0}else{groups.len()},"panelVisible":active && d.right,"ready":ready,"skippedFiles":g.snapshot.as_ref().map(|s|s.skipped),"firstError":g.snapshot.as_ref().and_then(|s|s.first_error.as_ref()),"filterSkipped":g.applied.as_ref().filter(|_|ready).map(|p|p.selection.skipped),"loading":visible && g.loading,"error":g.error,"part":part,"total":total,"items":items,"nextOffset":next,
 "nodes":nodes,"edges":edges,"groups":state.groups.len(),"pins":o.pins.len(),"focused":g.focused,"playing":playing,"canAnimate":ready&&!g.layout.frames.is_empty(),
 "viewport":viewport,"pan":state.pan,"zoomPercent":state.zoom*100.,"pixelsPerUnit":g.scale(g.bounds.get()),"parameters":params,
 "sections":state.sections,"query":o.query,"local":o.local,"depth":o.depth,"tags":o.tags,"attachments":o.attachments,"existingOnly":o.existing_only,"orphans":o.orphans,"incoming":o.incoming,"outgoing":o.outgoing,"neighborLinks":o.neighbor_links,"arrows":state.arrows});
        result["noteEditor"] = json!(nav.route.destination().key());
        result["linkCount"] = json!(if ready {g.connections().len()} else {0});
        result["linkOffset"] = json!(g.link_offset.filter(|_| ready && !g.connections().is_empty()));
        result["linkPageSize"] = json!(connections::PAGE);
        result["lastFilter"] = json!(g.applied.as_ref().filter(|_| ready).map(|p| json!({
            "documentAttempts":p.selection.document_attempts,
            "reusedPredicates":p.selection.reused_predicates
        })));
        result["colorEditor"] = g.color_edit.as_ref().and_then(|edit| {
            let index = g.inputs.iter().position(|row| row.input.entity_id() == edit.group)?;
            let input = edit.input.read(cx);
            let color = colors::parse_rgb(&input.value());
            Some(json!({
                "index":index, "color":color.map(|c| format!("#{c:06X}")),
                "original":format!("#{:06X}",g.inputs[index].color),
                "composing":input.is_composing(),
                "preview":active && d.right && g.color_preview(cx).is_some(),
                "palette":colors::palette().map(|c| format!("#{c:06X}")).collect::<Vec<_>>()
            }))
        }).unwrap_or(Value::Null);
        result["tab"] = json!((!detached).then(|| g.tab_key()));
        result["tabPinned"] = json!(g.tab_pinned);
        result["followNote"] = json!(g.follow_note);
        result["editor"] = json!(g.follow_note.then(|| editor::key(g.follow_editor)));
        Ok(result)
    }
}

impl Desk {
    fn control_graph_mcp(
        &mut self,
        a: &Value,
        ready: bool,
        playing: bool,
        nav: &mut Navigation,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        use Control::*;
        let op = a["operation"].as_str().ok_or(INVALID)?;
        let fields: &[&str] = match op {
            "panel" => &["visible"],
            "groupColor" | "previewColor" => &["index", "color"],
            "beginColor" | "applyColor" | "cancelColor" => &["index"],
            "groupQuery" => &["index", "query"],
            "moveGroup" => &["index", "toIndex"],
            "showLinks" | "focusLink" | "openSource" => &["index"],
            "query" => &["query"],
            "parameter" => &["index", "value"],
            "depth" => &["value"],
            "open" if a.get("editor").is_some() => &["index", "editor"],
            "section" | "removeGroup" | "groupUp" | "groupDown" | "open" | "focus" | "pin"
            | "prepareNote" | "toggleTag" => &["index"],
            "moveNode" => &["index", "dx", "dy"],
            _ => &[],
        };
        check_parameters(a, fields)?;
        if fields.iter().any(|k| a.get(*k).is_none()) {
            return Err(INVALID);
        }
        if op == "panel" {
            let visible = a["visible"].as_bool().ok_or(INVALID)?;
            if self.right != visible {
                self.action(Cmd::ToggleRight, w, cx);
            }
            return Ok(json!({"operation":op, "panelVisible":self.right}));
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
            "local"
                if local
                    || self.tabs.get(self.active).is_some()
                    || self
                        .graph_host
                        .as_ref()
                        .is_some_and(|host| host.anchor.is_some()) =>
            {
                Some(Local)
            }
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
            "groupUp" if i > 0 && i < g.inputs.len() => Some(MoveGroup(i, i - 1)),
            "groupDown" if i < g.inputs.len().saturating_sub(1) => Some(MoveGroup(i, i + 1)),
            "moveGroup" if i < g.inputs.len() && g.can_move_group(cx) => {
                let to = a["toIndex"].as_u64().and_then(|v| usize::try_from(v).ok())
                    .filter(|&to| to < g.inputs.len() && to != i).ok_or(INVALID)?;
                Some(MoveGroup(i, to))
            }
            "clearPins" => Some(ClearPins),
            "clearFocus" => Some(ClearFocus),
            "hideLinks" => {
                g.link_offset = None;
                None
            }
            "showLinks" if ready && i < g.connections().len() => {
                g.link_offset = Some(i / connections::PAGE * connections::PAGE);
                None
            }
            "focusLink" if ready && !playing && i < g.connections().len() => {
                let (edge, _) = g.connections()[i];
                let (a, b, _) = g.layout.edges[edge];
                g.focused = Some(if g.focused == Some(a) { b } else { a });
                g.link_offset = Some(0);
                g.hover = None;
                None
            }
            "openSource" if ready && !playing => {
                nav.source = Some(g.source_at(i).ok_or(INVALID)?);
                None
            }
            "beginColor" => {
                let group = g.inputs.get(i).ok_or(INVALID)?.input.entity_id();
                if g.color_edit.is_some() {
                    return Err(STALE);
                }
                self.right = true;
                g.sections[1] = true;
                self.pick_graph_color(group, w, cx);
                return Ok(json!({"operation":op,"index":i}));
            }
            "previewColor" | "applyColor" | "cancelColor" => {
                let group = g.inputs.get(i).ok_or(INVALID)?.input.entity_id();
                let edit = g.color_edit.as_ref().filter(|e| e.group == group).ok_or(STALE)?;
                let editor = edit.input.entity_id();
                if op == "previewColor" {
                    let color = colors::parse_rgb(a["color"].as_str().ok_or(INVALID)?).ok_or(INVALID)?;
                    if !self.preview_graph_color(editor, color, w, cx) {
                        return Err(STALE);
                    }
                } else {
                    if op == "applyColor" && colors::parse_rgb(&edit.input.read(cx).value()).is_none() {
                        return Err("Enter a valid RGB color before applying");
                    }
                    self.finish_graph_color(editor, op == "applyColor", w, cx);
                }
                return Ok(json!({"operation":op,"index":i}));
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
            "prepareNote" | "moveNode" | "pin" | "focus" | "open" | "toggleTag"
                if ready && !playing && i < g.layout.nodes.len() =>
            {
                match op {
                    "prepareNote" => {
                        let index = g.index.as_ref().ok_or(STALE)?;
                        if index.nodes[g.layout.nodes[i].id].kind != Kind::Missing {
                            return Err(INVALID);
                        }
                        nav.missing = Some(index.missing_sources(&g.layout, i));
                    }
                    "pin" | "moveNode" => {
                        let shift = (op == "moveNode").then(delta);
                        g.set_position(i, shift)
                            .map_err(|_| "Cannot pin this node or position")?;
                        g.pending = shift.map(|p| (i, p));
                        self.build_graph(false, cx)
                    }
                    "focus" => {
                        g.link_offset = None;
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
                        if node.kind == Kind::Note {
                            let destination = match a["editor"].as_str() {
                                None => nav.route.destination(),
                                Some("new") => navigation::Destination::New,
                                Some("main") => navigation::Destination::Editor(0),
                                Some(key) => navigation::Destination::Editor(
                                    key.strip_prefix("editor-")
                                        .and_then(|v| v.parse().ok())
                                        .ok_or(INVALID)?,
                                ),
                            };
                            nav.note = Some((node.path.clone(), destination));
                        } else if a.get("editor").is_some() {
                            return Err(INVALID);
                        } else {
                            self.activate_graph_node(i, op == "toggleTag", w, cx)
                        }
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
