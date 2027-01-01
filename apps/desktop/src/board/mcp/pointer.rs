use super::*;

// Match the viewport size reported by desktop_canvas. The 48 px toolbar is
// outside the coordinate system agents use for points and rectangles.
pub(super) const BAR: f32 = 48.;

pub(super) fn rectangle(view: &View, node: &Node) -> Value {
    bounds_json(view.screen(node))
}
pub(super) fn bounds_json(r: Bounds<Pixels>) -> Value {
    json!({"x":f32::from(r.left()),"y":f32::from(r.top())-BAR,
        "width":f32::from(r.size.width),"height":f32::from(r.size.height)})
}

pub(super) fn curve(view: &View, index: usize) -> (Value, Value, Side, Side) {
    let edge = &view.data.edges[index];
    let screen = |id: &str| view.screen(&view.data.nodes[view.data.index[id]]);
    let (a, b) = (screen(&edge.from_node), screen(&edge.to_node));
    let (from, to) = resolved_sides(
        a,
        b,
        edge.from_side,
        edge.to_side,
        edge.from_node == edge.to_node,
    );
    let points = edge_curve(a, b, edge);
    let label = if curve_visible(&points, view.bounds.get().size) {
        view.label_bounds(index, points).map(bounds_json)
    } else {
        None
    };
    (
        json!(points.map(|p| [f32::from(p.x), f32::from(p.y) - BAR])),
        label.unwrap_or(Value::Null),
        from,
        to,
    )
}

pub(super) fn position(
    bounds: Bounds<Pixels>,
    a: &Value,
    x: &str,
    y: &str,
) -> Result<Point<Pixels>, &'static str> {
    let x = a[x].as_u64().ok_or("Expected a viewport x coordinate")? as f32;
    let y = a[y].as_u64().ok_or("Expected a viewport y coordinate")? as f32;
    if x >= f32::from(bounds.size.width) || y >= f32::from(bounds.size.height) - BAR {
        return Err("Point outside visible Canvas");
    }
    Ok(point(px(x), px(y + BAR)))
}

pub(super) fn resize_handles(view: &View, node: &Node) -> Value {
    Value::Object(
        View::resize_handles(view.screen(node))
            .map(|(grip, bounds)| (grip.name().to_owned(), bounds_json(bounds)))
            .collect(),
    )
}

pub(super) fn preview(v: &mut View, a: &Value, options: Options) -> Result<(), &'static str> {
    let bounds = v.bounds.get();
    let end = position(bounds, a, "endX", "endY")?;
    let op = a["operation"].as_str().ok_or("Missing operation")?;
    let flag = |key: &str| {
        a.get(key)
            .map(|v| v.as_bool().ok_or("Expected boolean modifier"))
            .transpose()
            .map(|b| b.unwrap_or(false))
    };
    let modifiers = geometry::Modifiers {
        constrain: flag("constrain")?,
        free: flag("disableSnap")?,
    };
    if op == "updateDrag" {
        mcp_session::check_parameters(a, &["endX", "endY", "constrain", "disableSnap"])?;
        v.adjust_drag(end, options, modifiers)
    } else {
        mcp_session::check_parameters(
            a,
            &["node", "x", "y", "endX", "endY", "constrain", "disableSnap"],
        )?;
        let start = position(bounds, a, "x", "y")?;
        let id = a["node"].as_str().ok_or("Specify the card ID")?;
        v.preview_drag(start, end, id, op, options, modifiers)
    }
}

pub(super) fn layers(v: &View, a: &Value, offset: usize, lang: vault::UiLanguage) -> Reply {
    mcp_session::check_parameters(
        a,
        &[
            "layerX",
            "layerY",
            "stepToken",
            "offset",
            "limit",
            "itemOffset",
        ],
    )?;
    if !v.mcp_idle()
        || a["revision"] != v.data.file_revision()
        || a["stepToken"] != traversal_token(v)
    {
        return Err("Refresh desktop_canvas before inspecting layers");
    }
    let p = position(v.bounds.get(), a, "layerX", "layerY")?;
    let hits = v.layers_at(p).collect::<Vec<_>>();
    if offset > hits.len() {
        return Err("Invalid layer offset");
    }
    let limit = a["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
    let records = hits.iter().skip(offset).take(limit).map(|&i| {
        json!({"layer":i+1, "id":v.data.nodes[i].id, "label":v.layer_label(i, lang),
            "selected":v.selected_node == Some(i) || v.multi.contains(&i),
            "viewportRect":rectangle(v, &v.data.nodes[i])})
    });
    let (items, next) = mcp_session::record_page(a, offset, hits.len(), records)?;
    Ok(
        json!({"path":v.path,"revision":v.data.file_revision(),"stepToken":a["stepToken"],
        "collection":"layers","activeLayer":v.chosen_layer().map(|i|i+1),"total":hits.len(),"items":items,"nextOffset":next}),
    )
}

pub(super) fn apply(v: &mut View, a: &Value) -> Reply {
    if a["stepToken"] != traversal_token(v) {
        return Err("Selection or viewport changed. Refresh desktop_canvas");
    }
    let gesture = a["gesture"].as_str().ok_or("Missing gesture")?;
    let fields: &[&str] = match gesture {
        "selectAll" => &[],
        "pick" => &["x", "y", "extend"],
        "cycle" => &["x", "y"],
        "pickLayer" => &["x", "y", "layer"],
        "marquee" => &["x", "y", "endX", "endY", "extend"],
        "pan" => &["x", "y", "endX", "endY"],
        "zoom" => &["x", "y", "actualPercent", "zoomPercent"],
        _ => return Err("Unknown Canvas gesture"),
    };
    if !a.as_object().is_some_and(|obj| {
        obj.keys().all(|key| {
            matches!(key.as_str(), "gesture" | "stepToken" | "path" | "revision")
                || fields.contains(&key.as_str())
        })
    }) {
        return Err("Unexpected parameter for Canvas gesture");
    }
    let bounds = v.bounds.get();
    let position = |x, y| position(bounds, a, x, y);
    if gesture == "selectAll" {
        v.select_all_nodes();
    } else {
        let start = position("x", "y")?;
        match gesture {
            "pickLayer" => {
                let i = a["layer"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .and_then(|n| n.checked_sub(1))
                    .ok_or("Supply a one-based layer")?;
                if !v.pick_layer(start, i) {
                    return Err("Layer not under this point");
                }
            }
            "pick" | "cycle" => {
                let cycle = gesture == "cycle";
                if !v.pick_marked_label(start, cycle) {
                    v.pick_at(start, a["extend"] == true, cycle);
                }
            }
            "marquee" => {
                let end = position("endX", "endY")?;
                v.draw_marquee(bounds.origin + start, bounds.origin + end);
                v.finish_marquee(a["extend"] == true);
            }
            "pan" => {
                let end = position("endX", "endY")?;
                v.marked = None;
                v.pan += end - start;
            }
            "zoom" => {
                let ratio = match (a["actualPercent"].as_u64(), a["zoomPercent"].as_u64()) {
                    (Some(actual), None) => actual as f32 / 100. / v.scale(),
                    (None, Some(fit)) => fit as f32 / 100. / v.zoom,
                    _ => return Err("Specify exactly one of actualPercent or zoomPercent"),
                };
                v.magnify(ratio, start - middle(v));
            }
            _ => return Err("Unknown Canvas gesture"),
        }
    }
    if v.marked.is_none() {
        v.excerpt = None;
    }
    let selected = v.selection();
    let node = if selected.len() == 1 {
        v.selected_node.map(|i| &v.data.nodes[i].id)
    } else {
        None
    };
    let edge = v.selected_edge.map(|i| &v.data.edges[i].id);
    let center = v.center - v.pan * (1. / v.scale());
    Ok(
        json!({"dispatched":true,"selectedNodes":selected.len(),"activeLayer":v.chosen_layer().map(|i|i+1),"node":node,"edge":edge,
        "center":[f32::from(center.x),f32::from(center.y)],"actualPercent":v.scale()*100.,
        "zoomPercent":v.zoom*100.,"stepToken":traversal_token(v)}),
    )
}
