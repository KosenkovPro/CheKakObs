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

// Stage document activation until the nested graph window update releases its Desk.
struct Navigation {
    search: Option<String>,
    route: navigation::NoteRoute,
    files: navigation::Files,
    missing: Option<missing::Sources>,
    source: Option<(String, connections::Source)>,
    opening: crate::search_panel::SearchOpen,
    choices: Option<connections::Choices>,
    document: Option<(String, navigation::Destination)>,
    file_action: Option<(String, String, std::sync::Weak<AtomicBool>)>,
}

impl Navigation {
    fn finish(
        self,
        owner: &mut Desk,
        mut result: Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        if let Some(choices) = self.choices {
            result["candidateCount"] = json!(choices.open(self.opening, owner, w, cx)?);
            result["pickerOpened"] = json!(true);
        }
        if let Some((path, hit)) = self.source {
            result["path"] = json!(path);
            match &hit {
                connections::Source::Markdown(h) => result["line"] = json!(h.row + 1),
                connections::Source::Canvas(target, _, location) => {
                    let (key, range, id) = match target {
                        vault::CanvasMatch::Node(id) => ("card", "sourceCardRange", id),
                        vault::CanvasMatch::Edge(id) => ("edge", "sourceEdgeRange", id),
                    };
                    result[key] = json!(id);
                    result[range] = json!(location.as_ref().map(|(row, column, span)| json!({
                        "line":row + 1, "column":column + 1, "start":span.start, "end":span.end
                    })));
                }
            }
            hit.open(path, self.opening, owner, w, cx)?;
        }
        if let Some(sources) = self.missing {
            result["sourceCount"] = json!(sources.len());
            owner.prepare_graph_note(sources, w, cx)?;
            result["picker"] = json!(true);
        }
        if let Some((op, path, job)) = self.file_action {
            owner.graph_file_action(&op, path.clone(), job, w, cx)?;
            result["path"] = json!(path);
        }
        if let Some((path, destination)) = self.document {
            if let Some(key) = owner.open_graph_document(destination, path.clone(), w, cx)? {
                result["openedGraphWindow"] = json!(key);
            }
            if owner.v.contains_note(&path) {
                result["noteEditor"] = json!(destination.key());
            } else {
                result["fileDestination"] = json!(destination.key());
            }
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
                    main["visible"] = json!(d.graph_shown(id));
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
                    Some("openSource" | "openChoices") => editor
                        .as_str()
                        .is_some_and(|key| connections::placement(Some(key)).is_some()),
                    Some("open") => {
                        known
                            || editor
                                .as_str()
                                .and_then(navigation::Destination::from_placement)
                                .is_some()
                    }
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
                search: d.graph_search_expression(cx),
                route: d.graph_note_route(graph),
                files: navigation::Files::capture(d),
                missing: None,
                source: None,
                opening: crate::search_panel::SearchOpen::Current,
                choices: None,
                document: None,
                file_action: None,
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
        let child = link.view.read(cx);
        if child.workspace.search.excluded != d.workspace.search.excluded {
            return Err(STALE);
        }
        let graph = child.graph.as_ref().ok_or(STALE)?;
        let mut nav = Navigation {
            search: d.graph_search_expression(cx),
            route: d.graph_note_route(graph),
            files: navigation::Files::capture(d),
            source: None,
            opening: crate::search_panel::SearchOpen::Current,
            choices: None,
            missing: None,
            document: None,
            file_action: None,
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

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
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
        let bookmark =
            if !detached && state.options.local.is_none() && d.workspace.bookmarks_enabled {
                let mut active_state = state.clone();
                active_state.active = true;
                vault::GraphBookmark::try_from(active_state)
                    .ok()
                    .map(vault::Bookmark::Graph)
            } else {
                None
            };
        let bookmarked = bookmark
            .as_ref()
            .map(|mark| d.workspace.targets.contains(mark));
        let style = style::Style::resolve(&d.appearance);
        let palette = style.describe();
        let center = g.highlight_center();
        let groups = d.graph_groups();
        let group = d.graph_position(g);
        let group_ids = groups
            .iter()
            .map(|g| format!("{:p}", Arc::as_ptr(g)))
            .collect::<Vec<_>>();
        let visible = d.graph_shown(id);
        let ready = visible
            && !g.dirty
            && !g.loading
            && g.error.is_none()
            && g.index.is_some()
            && g.applied.as_ref().is_some_and(|p| {
                p.options == state.options
                    && p.groups == state.groups
                    && p.rules == d.workspace.search.excluded
            });
        let playing = g.playing();
        let show_actions = active
            && ready
            && !playing
            && g.pending.is_none()
            && !g.busy(cx)
            && !d.mcp_dialog_open()
            && !cx.has_active_drag();
        let view = visible.then(|| g.viewport(active)).flatten();
        let geometry = view.map(|v| v.describe());
        let size = g.bounds.get().size;
        let viewport = [f32::from(size.width), f32::from(size.height)];
        let panel_scroll = (active && g.panel_open).then(|| {
            let scroll = &g.group_scroll;
            let height = f32::from(scroll.bounds().size.height);
            let max = f32::from(scroll.max_offset().y).max(0.);
            let y = f32::from(-scroll.offset().y).clamp(0., max);
            json!({"y":y,"max":max,"height":height})
        });
        // Draft colors do not belong in persisted GraphState.
        let draft = g.color_edit.as_ref().map(|edit| {
            let input = edit.input.read(cx);
            (
                format!("{:?}/{:?}", edit.group, edit.input.entity_id()),
                digest_hex(&input.value()),
                input.is_composing(),
            )
        });
        let settings_available = active && !d.mcp_dialog_open();
        let can_reset = settings_available && g.can_restore_settings(false, cx);
        let can_undo = settings_available && g.can_restore_settings(true, cx);
        let import_undo = g.import_undo(cx).filter(|_| settings_available);
        let selection = |input: &Entity<InputState>| {
            let field = input.read(cx);
            let range = field.selected_range();
            let (undo, redo) = field.field_history_steps();
            json!({"start":range.start,"end":range.end,
                "undoSteps":undo,"redoSteps":redo,
                "focused":field.focus_handle(cx).is_focused(w),"composing":field.is_composing()})
        };
        let query_selection = selection(&g.query);
        let group_selections = g
            .inputs
            .iter()
            .map(|row| selection(&row.input))
            .collect::<Vec<_>>();
        let token = digest_hex(
            &json!([
                g.tab_key(),
                query_selection,
                group_selections,
                nav.search,
                d.appearance.language,
                g.inputs
                    .iter()
                    .map(|row| format!("{:?}", row.input.entity_id()))
                    .collect::<Vec<_>>(),
                can_reset,
                can_undo,
                g.before_reset,
                import_undo.map(|plan| &plan.changes),
                bookmarked,
                draft,
                format!("{:?}", g.group_order()),
                generation,
                window,
                format!("{:?}", nav.route),
                nav.files.stamp(),
                d.graph_host.as_ref().and_then(|host| host.anchor.as_ref()),
                group_ids,
                d.graph_tabs()
                    .map(|g| (g.tab_key(), d.graph_position(g)))
                    .collect::<Vec<_>>(),
                visible,
                active && g.panel_open,
                format!("{:p}", Arc::as_ptr(&d.main_links[0].group)),
                group,
                state,
                ready,
                playing,
                g.focused,
                g.link_offset,
                g.error,
                g.current_issues(cx),
                g.issue_position(cx),
                viewport,
                panel_scroll,
                show_actions,
                d.workspace.links.markdown,
                d.workspace.search_enabled,
                d.workspace.search.excluded,
                palette,
                center,
                g.hover,
                geometry,
                g.drag.is_some(),
                g.pending.is_some(),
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
                || g.color_edit.as_ref().is_some_and(|e| {
                    e.input.read(cx).is_composing()
                        || !matches!(
                            a["operation"].as_str(),
                            Some("previewColor" | "applyColor" | "cancelColor" | "scrollPanel")
                        )
                })
                || g.query.read(cx).is_composing()
                || g.inputs.iter().any(|row| row.input.read(cx).is_composing())
                || d.q.read(cx).is_composing()
                || d.tabs.iter().any(|t| t.e.read(cx).is_composing())
            {
                return Err("Finish current operation first");
            }
            if a["operation"] == "bookmarkTab" && !detached {
                check_parameters(a, &[])?;
                let cmd = Cmd::ToggleMark(bookmark.ok_or(INVALID)?);
                if !d.enabled(&cmd) || d.jump_busy(cx) || d.mark_edit.is_some() {
                    return Err(INVALID);
                }
                d.action(cmd, w, cx);
                if d.mark_edit.is_none() {
                    return Err("Could not open graph bookmark editor");
                }
                return Ok(
                    json!({"operation":"bookmarkTab","editingExisting":bookmarked,"dispatched":true}),
                );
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
            if visible
                && matches!(
                    a["operation"].as_str(),
                    Some("centerNode" | "zoomAt" | "navigateNode")
                )
            {
                if !ready || playing || g.pending.is_some() {
                    return Err("Wait for a stable graph layout");
                }
                let view = view.ok_or("Wait for the graph viewport to be measured")?;
                let graph = d.graph_by_id_mut(id).ok_or(STALE)?;
                if a["operation"] == "navigateNode" {
                    check_parameters(a, &["direction"])?;
                    let key = a["direction"]
                        .as_str()
                        .filter(|s| matches!(*s, "left" | "right" | "up" | "down" | "home"))
                        .ok_or(INVALID)?;
                    if graph.busy(cx) {
                        return Err("Finish editing or dragging first");
                    }
                    let i = graph
                        .navigate_node(key, active)
                        .ok_or("No node in that direction or no clear area")?;
                    cx.notify();
                    return Ok(
                        json!({"operation":"navigateNode","index":i,"screen":view.node(graph,i)}),
                    );
                }
                if a["operation"] == "centerNode" {
                    check_parameters(a, &["index", "nodePath"])?;
                    let i = match (a.get("index"), a.get("nodePath")) {
                        (Some(i), None) => i.as_u64().ok_or(INVALID)? as usize,
                        (None, Some(path)) => {
                            let path = path.as_str().filter(|s| !s.is_empty()).ok_or(INVALID)?;
                            let index = graph.index.as_ref().ok_or(STALE)?;
                            let mut matches = graph
                                .layout
                                .nodes
                                .iter()
                                .enumerate()
                                .filter(|(_, n)| index.nodes[n.id].path == path);
                            let (i, _) = matches
                                .next()
                                .ok_or("Node not found in this filtered graph")?;
                            if matches.next().is_some() {
                                return Err("Several nodes match this path. Use index instead");
                            }
                            i
                        }
                        _ => return Err(INVALID),
                    };
                    if i >= graph.layout.nodes.len() {
                        return Err(INVALID);
                    }
                    if !graph.center_node(i, active) {
                        return Err(
                            "No clear area to center the node. Collapse graph settings first",
                        );
                    }
                    cx.notify();
                    return Ok(
                        json!({"operation":"centerNode","index":i,"screen":view.node(graph,i),
                        "zoomPercent":graph.zoom * 100.}),
                    );
                } else {
                    check_parameters(a, &["x", "y", "value"])?;
                    let coord = |key: &str| {
                        a[key]
                            .as_f64()
                            .filter(|n| n.is_finite() && *n >= 0.)
                            .map(|n| px(n as f32))
                            .ok_or(INVALID)
                    };
                    let anchor = view.canvas.origin + point(coord("x")?, coord("y")?);
                    if !view.exposed(anchor) {
                        return Err(INVALID);
                    }
                    let percent = a["value"]
                        .as_u64()
                        .filter(|v| (10..=15000).contains(v))
                        .ok_or(INVALID)?;
                    graph.zoom_at(percent as f32 / 100., anchor);
                }
                cx.notify();
                return Ok(json!({"operation":a["operation"],"dispatched":true}));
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
                        graph.pan += point(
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
            if a["operation"] == "undoImport" {
                check_parameters(a, &[])?;
                let plan = import_undo
                    .cloned()
                    .ok_or("Import can no longer be undone")?;
                if !d.apply_graph_import(&plan, w, cx) {
                    return Err(STALE);
                }
                return Ok(json!({"operation":"undoImport","dispatched":true}));
            }
            if matches!(
                a["operation"].as_str(),
                Some("previewImport" | "applyImport")
            ) {
                let apply = a["operation"] == "applyImport";
                if apply {
                    check_parameters(a, &["source", "confirm"])?;
                } else {
                    check_parameters(a, &["source"])?;
                }
                if !g.can_import(cx) {
                    return Err("Finish editing graph settings first");
                }
                let source = a["source"].as_str().ok_or("Supply graph.json text")?;
                let plan = super::import::Plan::parse(g, source, cx)?;
                let confirm = digest_hex(&json!([g.tab_key(), source, plan.changes]).to_string());
                if !apply {
                    return Ok(
                        json!({"operation":"previewImport","changes":plan.changes,"ignored":plan.ignored,
                        "confirm":(!plan.changes.is_empty()).then_some(confirm)}),
                    );
                }
                if a["confirm"] != confirm || !d.apply_graph_import(&plan, w, cx) {
                    return Err("Review the current graph settings and source again");
                }
                return Ok(json!({"operation":"applyImport","dispatched":true}));
            }
            if matches!(
                a["operation"].as_str(),
                Some("resetSettings" | "undoResetSettings")
            ) {
                check_parameters(a, &[])?;
                let undo = a["operation"] == "undoResetSettings";
                if !d.restore_graph_settings(undo, w, cx) {
                    return Err("Settings unchanged or currently busy. Refresh desktop_graph.");
                }
                return Ok(json!({"operation":a["operation"],"dispatched":true}));
            }
            if a["operation"] == "focusCanvas" {
                check_parameters(a, &[])?;
                if !visible || g.busy(cx) {
                    return Err(INVALID);
                }
                d.view_focus.focus(w, cx);
                cx.notify();
                return Ok(json!({"operation":"focusCanvas","dispatched":true}));
            }
            return d.control_graph_mcp(a, ready, playing, nav, w, cx);
        }
        let part = a["part"].as_str().unwrap_or("nodes");
        let nodes = if ready { g.layout.nodes.len() } else { 0 };
        let edges = if ready { g.layout.edges.len() } else { 0 };
        let o = &state.options;
        let mut menu = Vec::new();
        if part == "tabMenu" && !detached {
            use super::tab::TabAction::*;
            for (label, action) in d.graph_tab_actions(g) {
                let control = match action {
                    Pin(enabled) => json!({"operation":"pinTab","enabled":enabled}),
                    Close => json!({"operation":"close"}),
                    Follow(enabled) => json!({"operation":"followNote","enabled":enabled}),
                    Duplicate => json!({"operation":"duplicateTab"}),
                    Split(down) => json!({"operation":if down {"splitDown"} else {"splitRight"}}),
                    Window(copy) => json!({"operation":if copy {"duplicate"} else {"detach"}}),
                    Move(group, _) => json!({"operation":"move","group":group}),
                };
                menu.push(json!({"index":menu.len(),"label":label,"control":control}));
            }
            if let Some(existing) = bookmarked {
                let lang = d.appearance.language;
                let label = if existing {
                    lang.text("Изменить закладку…", "Edit bookmark…")
                } else {
                    lang.text("Добавить в закладки…", "Bookmark…")
                };
                menu.push(json!({"index":menu.len(),"label":label,"existing":existing,"control":{"operation":"bookmarkTab"}}));
            }
        }
        let total = match part {
            "tabMenu" if !detached => menu.len(),
            "nodes" => nodes,
            "edges" => edges,
            "links" => {
                if ready {
                    g.connections().len()
                } else {
                    0
                }
            }
            "operators" => vault::SearchOperator::ALL.len() + usize::from(nav.search.is_some()),
            "groups" => state.groups.len(),
            "pins" => o.pins.len(),
            _ => return Err(INVALID),
        };
        if offset > total {
            return Err(STALE);
        }
        let range = offset..total.min(offset + limit);
        let (items,next)=match part{
 "tabMenu" => record_page(a,offset,total,range.map(|i| menu[i].clone()))?,
 "nodes" if ready=>{
 let index=g.index.as_ref().ok_or(STALE)?;
 let applied=g.applied.as_ref().ok_or(STALE)?;
 // Keep paging and stop-animation tokens stable across transient frames.
 let screen = view.filter(|_| !playing && g.drag.is_none() && g.pending.is_none());
 let highlighted = style::neighbors(&g.layout, center, g.highlight);
 let preview = if g.panel_open {g.color_preview(cx)} else {None};
 record_page(a,offset,total,range.map(|i|{
 let v=&g.layout.nodes[i];
 let node=&index.nodes[v.id];
 let hot = center == Some(i) || highlighted[i];
 let color = style.node_color(node.kind, applied.group_color(v.id,preview), hot,center.is_some());
 json!({"index":i,"path":node.path,"actions":if show_actions {d.graph_node_actions(g,i,&nav.files).into_iter().map(|action|action.describe()).collect::<Vec<_>>()} else {Vec::new()},"revealFrame":applied.timeline.reveal.get(i),"screen":screen.map(|v|v.node(g,i)),"color":crate::tree_style::hex(color),"highlighted":hot,"kind":format!("{:?}",node.kind),"degree":v.degree,"incomingCount":v.incoming,"outgoingCount":v.degree-v.incoming,
 "radiusPx":(!playing).then(||f32::from(dots::radius(v.incoming,g.radius,nodes>1000,hot))),"hops":v.hops,"pinned":v.pinned,"group":applied.selection.group_ids[v.id],"x":v.x,"y":v.y})
 }))?
 },
 "edges" if ready => {
     let connections = &g.applied.as_ref().ok_or(STALE)?.connections;
     let screen = view.filter(|_| !playing && g.drag.is_none() && g.pending.is_none());
     let highlighted = screen.map(|_| style::neighbors(&g.layout, center, g.highlight));
     record_page(a,offset,total,range.map(|i|{
         let (from,to,count)=g.layout.edges[i];
         let hot=g.highlight.includes(center, from, to);
         let reverse = connections.reverse(i);
         let projected = screen.zip(highlighted.as_ref()).map(|(v, nodes)|
             v.edge(g, i, reverse.is_some(), nodes));
         json!({"index":i,"from":from,"to":to,"count":count,"highlighted":hot,
             "reverseEdge":reverse,"reverseCount":reverse.map_or(0, |j| g.layout.edges[j].2),"projection":projected,
             "color":crate::tree_style::hex(style.edge(hot,center.is_some()))})
     }))?
 },
 "links" if ready && g.focused.is_some() => {
     let index = g.index.as_ref().ok_or(STALE)?;
     let rows = g.connections();
     record_page(a, offset, total, range.map(|i| {
         let (edge, source, occurrence) = rows[i];
         let (from, to, _) = g.layout.edges[edge];
         let link = index.source_at(source,occurrence).expect("connections built from the same index");
         let candidates = index.link_candidates(source);
         let outgoing = Some(from) == g.focused;
         let reverse = g.applied.as_ref().and_then(|a| a.connections.reverse(edge));
         json!({"index":i,"edge":edge,"from":from,"to":to,
             "reverseEdge":reverse,"reverseCount":reverse.map_or(0, |j| g.layout.edges[j].2),
             "highlighted":g.highlight.includes(center, from, to),
             "direction":if outgoing {"outgoing"} else {"incoming"},
             "neighbor":if outgoing {to} else {from},
             "sourcePath":index.nodes[link.from].path,"targetPath":index.nodes[link.to].path,
             "target":link.raw,"ambiguous":link.ambiguous,"occurrence":occurrence,"occurrenceCount":index.source_count(source),
             "candidateCount":candidates.len(),"candidatePreview":candidates.iter().take(5).map(|p|p.as_ref()).collect::<Vec<&str>>(),
             "canOpenChoices":candidates.len()>1 && !playing,
             "choiceEditors":if playing {vec![]} else {nav.files.choice_editors(candidates)},
             "sourceLine":link.source_row().map(|r| r+1),"sourceCard":link.source_card().map(|(id,_)|id),
             "sourceCardRange":link.card_location().map(|(row, column, span)| json!({"line":row+1,"column":column+1,"start":span.start,"end":span.end})),
             "sourceEdge":link.source_edge().map(|(id,_)|id),
             "sourceEdgeRange":link.source_edge().and_then(|_|link.canvas_location()).map(|(row,column,span)| json!({"line":row+1,"column":column+1,"start":span.start,"end":span.end})),
             "sourceEditors": if !playing && ((d.workspace.canvas && link.has_canvas_source()) || link.source_row().is_some()) {
                 nav.files.source_editors(&index.nodes[link.from].path)
             } else {vec![]},
             "canOpenSource":!playing && (link.source_row().is_some() || (d.workspace.canvas && link.has_canvas_source()))})
     }))?
 },
 "operators" => {
     let lang = d.appearance.language;
     let source = usize::from(nav.search.is_some());
     record_page(a, offset, total, range.map(|i| {
         if i < source {
             return json!({"index":i,"label":lang.text("Взять запрос из поиска", "Use vault search query"),
                 "control":{"operation":"useSearch"}});
         }
         let op = vault::SearchOperator::ALL[i - source];
         json!({"index":i,"label":op.label(lang),
             "control":{"operation":"insertOperator","operator":op.id}})
     }))?
 },
 "groups"=>record_page(a,offset,total,range.map(|i|{
 let group=&state.groups[i];
 let count=g.applied.as_ref().filter(|_|ready).and_then(|p|p.counts.get(i));
 json!({"index":i,"query":group.query,"querySelection":group_selections.get(i),"color":format!("#{:06x}",group.color),"count":count})
 }))?,
 "pins"=>record_page(a,offset,total,o.pins.iter().skip(offset).take(limit).map(|(path,xy)|json!({"path":path,"x":xy[0],"y":xy[1]})))?,
 _=>(Vec::new(),None)
 };
        let params=["radius","thickness","fade","center","repel","strength","distance"].into_iter().zip(g.parameters()).enumerate().map(|(i,(key,val))|{
 let (min,max)=Graph::parameter_limits(i);
 json!({"index":i,"key":key,"value":(val*100.).round() as i32,"min":(min*100.).round() as i32,"max":(max*100.).round() as i32})
 }).collect::<Vec<_>>();
        let mut result = json!({"token":token,"active":active,"visible":visible,"window":window,"group":(!detached).then_some(group),"groupCount":if detached{0}else{groups.len()},"panelVisible":active && g.panel_open,"ready":ready,"skippedFiles":g.snapshot.as_ref().map(|s|s.skipped),"firstError":g.snapshot.as_ref().and_then(|s|s.first_error.as_ref()),"filterSkipped":g.applied.as_ref().filter(|_|ready).map(|p|p.selection.skipped),"loading":visible && g.loading,"error":g.error,"part":part,"total":total,"items":items,"nextOffset":next,
 "nodes":nodes,"edges":edges,"groups":state.groups.len(),"pins":o.pins.len(),"focused":g.focused,"playing":playing,"canAnimate":ready&&g.frame_count() > 0,
 "viewport":visible.then_some(viewport),"pan":state.pan,"zoomPercent":state.zoom*100.,"pixelsPerUnit":visible.then(|| g.scale(g.bounds.get())),"parameters":params,
 "sections":state.sections,"query":o.query,"local":o.local,"depth":o.depth,"tags":o.tags,"attachments":o.attachments,"existingOnly":o.existing_only,"orphans":o.orphans,"incoming":o.incoming,"outgoing":o.outgoing,"neighborLinks":o.neighbor_links,"arrows":state.arrows});
        result["lastIssueIndex"] = json!(g.issue_position(cx));
        result["filterIssues"] = json!(g.current_issues(cx));
        result["querySelection"] = query_selection;
        result["canUseSearch"] = json!(nav.search.is_some());
        result["depthControl"] = json!(o.local.as_ref().map(|_| json!({
            "min":Options::MIN_DEPTH,"max":Options::MAX_DEPTH,"step":1,
            "visible":active && g.panel_open && g.sections[0],
            "levels":ready.then_some(&g.layout.levels)
        })));
        result["canUndoImport"] = json!(import_undo.is_some());
        result["canImportSettings"] = json!(settings_available && g.can_import(cx));
        result["canResetSettings"] = json!(can_reset);
        result["canUndoResetSettings"] = json!(can_undo);
        result["noteEditor"] = json!(nav.route.destination().key());
        result["geometry"] = json!(geometry);
        result["timeline"] = json!(g.applied.as_ref().filter(|_| ready).map(|p| json!({
            "frames":p.timeline.frames,"frame":playing.then_some(g.frame),
            "modifiedFallbacks":p.timeline.modified_fallbacks,"undated":p.timeline.undated
        })));
        result["canvasFocused"] = json!(active && d.view_focus.is_focused(w));
        result["style"] = palette;
        result["hovered"] = json!(g.hover);
        result["highlightCenter"] = json!(center);
        result["highlightMode"] = json!(g.highlight);
        result["panelScroll"] = json!(panel_scroll);
        result["panelOpen"] = json!(g.panel_open);
        result["linkCount"] = json!(if ready { g.connections().len() } else { 0 });
        result["linkOffset"] = json!(
            g.link_offset
                .filter(|_| ready && !g.connections().is_empty())
        );
        result["linkPageSize"] = json!(connections::PAGE);
        result["lastIndex"] = json!(g.snapshot.as_ref().filter(|_| ready).map(|s| json!({
            "read":s.reads, "reused":s.reused, "excluded":s.excluded_sources, "failed":s.skipped
        })));
        result["lastFilter"] = json!(g.applied.as_ref().filter(|_| ready).map(|p| json!({
            "documentAttempts":p.selection.document_attempts,
            "reusedPredicates":p.selection.reused_predicates
        })));
        result["colorEditor"] = g
            .color_edit
            .as_ref()
            .and_then(|edit| {
                let index = g
                    .inputs
                    .iter()
                    .position(|row| row.input.entity_id() == edit.group)?;
                let input = edit.input.read(cx);
                let color = colors::parse_rgb(&input.value());
                Some(json!({
                    "index":index, "color":color.map(|c| format!("#{c:06X}")),
                    "original":format!("#{:06X}",g.inputs[index].color),
                    "composing":input.is_composing(),
                    "preview":active && g.panel_open && g.color_preview(cx).is_some(),
                    "palette":colors::palette().map(|c| format!("#{c:06X}")).collect::<Vec<_>>()
                }))
            })
            .unwrap_or(Value::Null);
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
        let grouped = a.get("index").is_some();
        let fields: &[&str] = match op {
            "insertOperator" if grouped => &["index", "operator"],
            "insertOperator" => &["operator"],
            "focusFilter" | "selectError" | "useSearch" if grouped => &["index"],
            "selectText" if grouped => &["index", "start", "end"],
            "selectText" => &["start", "end"],
            "replaceSelection" if grouped => &["index", "query"],
            "replaceSelection" => &["query"],
            "undoInput" | "redoInput" if grouped => &["index"],
            "panel" => &["visible"],
            "scrollPanel" => &["value"],
            "groupColor" | "previewColor" => &["index", "color"],
            "beginColor" | "applyColor" | "cancelColor" => &["index"],
            "groupQuery" => &["index", "query"],
            "moveGroup" => &["index", "toIndex"],
            "openSource" | "openChoices" if a.get("editor").is_some() => &["index", "editor"],
            "showLinks" | "focusLink" | "openSource" | "openChoices" => &["index"],
            "query" => &["query"],
            "parameter" => &["index", "value"],
            "depth" => &["value"],
            "open" if a.get("editor").is_some() => &["index", "editor"],
            "section" | "removeGroup" | "groupUp" | "groupDown" | "open" | "focus" | "hover"
            | "pin" | "copyPath" | "copyLink" | "copyWiki" | "copyMarkdown" | "copyUri"
            | "copyObsidianUri" | "bookmarkFile" | "fileMenu" | "revealFile"
            | "focusConnections" | "prepareNote" | "toggleTag" => &["index"],
            "moveNode" => &["index", "dx", "dy"],
            _ => &[],
        };
        check_parameters(a, fields)?;
        if fields.iter().any(|k| a.get(*k).is_none()) {
            return Err(INVALID);
        }
        if op == "panel" {
            let visible = a["visible"].as_bool().ok_or(INVALID)?;
            if self.right_panel_open() != visible {
                self.action(Cmd::ToggleRight, w, cx);
            }
            if self.right_panel_open() != visible {
                return Err(STALE);
            }
            return Ok(json!({"operation":op, "panelVisible":visible}));
        }
        let i = a["index"].as_u64().unwrap_or(u64::MAX) as usize;
        if matches!(op, "revealFile" | "bookmarkFile" | "fileMenu") {
            let g = self.graph.as_ref().ok_or(STALE)?;
            if !ready || !g.accepts_node_action(cx) {
                return Err(INVALID);
            }
            let node = g
                .index
                .as_ref()
                .and_then(|index| index.nodes.get(g.layout.nodes.get(i)?.id))
                .filter(|node| matches!(node.kind, Kind::Note | Kind::Canvas | Kind::Attachment))
                .ok_or(INVALID)?;
            nav.file_action = Some((op.to_owned(), node.path.clone(), Arc::downgrade(&g.cancel)));
            return Ok(json!({"operation":op,"dispatched":true}));
        }
        if matches!(
            op,
            "copyLink"
                | "copyWiki"
                | "copyMarkdown"
                | "copyUri"
                | "copyObsidianUri"
                | "copyPath"
                | "focusConnections"
        ) {
            if !ready || playing {
                return Err(INVALID);
            }
            self.graph_node_command(i, op, cx)?;
            return Ok(json!({"operation":op,"dispatched":true}));
        }
        let value = a["value"].as_u64().unwrap_or(0);
        let delta = || {
            point(
                px(a["dx"].as_i64().unwrap_or_default() as f32),
                px(a["dy"].as_i64().unwrap_or_default() as f32),
            )
        };
        let g = self.graph.as_mut().ok_or(STALE)?;
        if matches!(op, "selectError" | "nextError" | "previousError") {
            let issues = g.current_issues(cx);
            if issues.is_empty() {
                return Err("No current graph filter errors");
            }
            let current = g.issue_position(cx).unwrap_or(0);
            let position = match op {
                "nextError" => (current + 1) % issues.len(),
                "previousError" => (current + issues.len() - 1) % issues.len(),
                _ => issues
                    .iter()
                    .position(|issue| issue.group == grouped.then_some(i))
                    .ok_or("No current error in this filter")?,
            };
            let group = issues[position].group;
            let range = issues[position].error_range.clone();
            g.select_issue(position, w, cx)?;
            return Ok(
                json!({"operation":op,"issueIndex":position,"group":group,"errorRange":range}),
            );
        }
        if op == "focusFilter" {
            g.focus_filter(grouped.then_some(i), w, cx)?;
            return Ok(json!({"operation":op,"dispatched":true}));
        }
        if matches!(
            op,
            "useSearch"
                | "insertOperator"
                | "selectText"
                | "replaceSelection"
                | "undoInput"
                | "redoInput"
        ) {
            use crate::field_history::{FieldEdit, Limit};
            if !g.panel_open || !g.sections[usize::from(grouped)] {
                return Err("Open graph settings and expand the matching section first");
            }
            let field = if grouped {
                &g.inputs.get(i).ok_or(INVALID)?.input
            } else {
                &g.query
            };
            if op == "useSearch" {
                editor::apply_search(field, nav.search.as_deref(), w, cx)?;
                self.poll_graph(cx);
            } else if op == "insertOperator" {
                let operator = crate::search_panel::Operator::all()
                    .find(|o| a["operator"] == o.0.id)
                    .ok_or(INVALID)?;
                operator.insert_graph(field, w, cx)?;
                self.poll_graph(cx);
            } else if op == "selectText" {
                let offset = |key: &str| {
                    a[key]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or(INVALID)
                };
                crate::search_panel::select_text(field, offset("start")?..offset("end")?, w, cx)?;
            } else {
                let edit = match op {
                    "undoInput" => FieldEdit::Undo,
                    "redoInput" => FieldEdit::Redo,
                    _ => FieldEdit::Replace(
                        a["query"]
                            .as_str()
                            .filter(|s| !s.contains(['\n', '\r', '\0']))
                            .ok_or(INVALID)?
                            .to_owned(),
                    ),
                };
                edit.apply(field, Limit::VaultSearchBytes, w, cx)?;
                self.poll_graph(cx);
            }
            cx.notify();
            return Ok(json!({"operation":op,"dispatched":true}));
        }
        if op == "scrollPanel" {
            let scroll = &g.group_scroll;
            if !g.panel_open || scroll.bounds().size.height <= px(0.) {
                return Err("Open graph settings and wait for layout first");
            }
            let y = a["value"].as_u64().filter(|v| *v <= 70000).ok_or(INVALID)?;
            let target = px(y as f32).min(scroll.max_offset().y).max(px(0.));
            scroll.set_offset(point(px(0.), -target));
            cx.notify();
            return Ok(json!({"operation":op,"y":f32::from(target)}));
        }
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
            "depth"
                if local
                    && (Options::MIN_DEPTH as u64..=Options::MAX_DEPTH as u64).contains(&value) =>
            {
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
            "highlightBoth" => Some(Highlight(vault::GraphHighlight::Both)),
            "highlightIncoming" => Some(Highlight(vault::GraphHighlight::Incoming)),
            "highlightOutgoing" => Some(Highlight(vault::GraphHighlight::Outgoing)),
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
            "animate" if ready && g.frame_count() > 0 => Some(Animate),
            "addGroup" if g.inputs.len() < Group::LIMIT => Some(AddGroup),
            "removeGroup" if i < g.inputs.len() => Some(RemoveGroup(i)),
            "groupUp" if i > 0 && i < g.inputs.len() => Some(MoveGroup(i, i - 1)),
            "groupDown" if i < g.inputs.len().saturating_sub(1) => Some(MoveGroup(i, i + 1)),
            "moveGroup" if i < g.inputs.len() && g.can_move_group(cx) => {
                let to = a["toIndex"]
                    .as_u64()
                    .and_then(|v| usize::try_from(v).ok())
                    .filter(|&to| to < g.inputs.len() && to != i)
                    .ok_or(INVALID)?;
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
                let (edge, _, _) = g.connections()[i];
                let (a, b, _) = g.layout.edges[edge];
                g.focused = Some(if g.focused == Some(a) { b } else { a });
                g.link_offset = Some(0);
                g.hover = None;
                None
            }
            "openChoices" if ready && !playing => {
                nav.opening = connections::placement(a["editor"].as_str()).ok_or(INVALID)?;
                nav.choices = Some(g.choices_at(i).ok_or(INVALID)?);
                None
            }
            "openSource" if ready && !playing => {
                nav.opening = connections::placement(a["editor"].as_str()).ok_or(INVALID)?;
                nav.source = Some(g.source_at(i).ok_or(INVALID)?);
                None
            }
            "beginColor" => {
                let group = g.inputs.get(i).ok_or(INVALID)?.input.entity_id();
                if g.color_edit.is_some() {
                    return Err(STALE);
                }
                g.panel_open = true;
                g.sections[1] = true;
                self.pick_graph_color(group, w, cx);
                return Ok(json!({"operation":op,"index":i}));
            }
            "previewColor" | "applyColor" | "cancelColor" => {
                let group = g.inputs.get(i).ok_or(INVALID)?.input.entity_id();
                let edit = g
                    .color_edit
                    .as_ref()
                    .filter(|e| e.group == group)
                    .ok_or(STALE)?;
                let editor = edit.input.entity_id();
                if op == "previewColor" {
                    let color =
                        colors::parse_rgb(a["color"].as_str().ok_or(INVALID)?).ok_or(INVALID)?;
                    if !self.preview_graph_color(editor, color, w, cx) {
                        return Err(STALE);
                    }
                } else {
                    if op == "applyColor"
                        && colors::parse_rgb(&edit.input.read(cx).value()).is_none()
                    {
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
            "clearHover" => {
                g.hover = None;
                None
            }
            "prepareNote" | "moveNode" | "pin" | "focus" | "hover" | "open" | "toggleTag"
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
                    "hover" => g.hover = Some(i),
                    "focus" => {
                        g.link_offset = None;
                        g.focused = Some(i);
                        g.hover = None
                    }
                    _ => {
                        let node = &g.index.as_ref().ok_or(STALE)?.nodes[g.layout.nodes[i].id];
                        if op == "toggleTag" && node.kind != Kind::Tag
                            || node.kind == Kind::Missing
                            || matches!(node.kind, Kind::Canvas | Kind::Attachment)
                                && !nav.files.supports(&node.path, navigation::Destination::New)
                            || node.kind == Kind::Tag && !self.workspace.search_enabled
                        {
                            return Err(INVALID);
                        }
                        if node.kind == Kind::Note {
                            let destination = match a["editor"].as_str() {
                                None => nav.route.destination(),
                                Some("main") => navigation::Destination::Editor(0),
                                Some(key) => navigation::Destination::from_placement(key)
                                    .or_else(|| {
                                        key.strip_prefix("editor-")?
                                            .parse()
                                            .ok()
                                            .map(navigation::Destination::Editor)
                                    })
                                    .ok_or(INVALID)?,
                            };
                            nav.document = Some((node.path.clone(), destination));
                        } else if let Some(editor) = a.get("editor") {
                            let destination = editor
                                .as_str()
                                .and_then(navigation::Destination::from_placement)
                                .filter(|&dest| {
                                    matches!(node.kind, Kind::Canvas | Kind::Attachment)
                                        && nav.files.supports(&node.path, dest)
                                })
                                .ok_or(INVALID)?;
                            nav.document = Some((node.path.clone(), destination));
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
