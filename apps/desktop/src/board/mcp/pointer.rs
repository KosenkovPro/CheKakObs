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

pub(super) fn curve(view: &View, index: usize) -> (Value, Value) {
    let edge = &view.data.edges[index];
    let screen = |id: &str| view.screen(&view.data.nodes[view.data.index[id]]);
    let points = edge_curve(screen(&edge.from_node), screen(&edge.to_node), edge);
    let label = if curve_visible(&points, view.bounds.get().size) {
        view.label_bounds(index, points).map(bounds_json)
    } else {
        None
    };
    (
        json!(points.map(|p| [f32::from(p.x), f32::from(p.y) - BAR])),
        label.unwrap_or(Value::Null),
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

pub(super) fn resize_handle(view: &View, node: &Node) -> Value {
    View::resize_handle(view.screen(node))
        .map(bounds_json)
        .unwrap_or(Value::Null)
}

pub(super) fn preview(v: &mut View, a: &Value, options: Options) -> Result<(), &'static str> {
    let bounds = v.bounds.get();
    let end = position(bounds, a, "endX", "endY")?;
    let op = a["operation"].as_str().ok_or("Missing operation")?;
    if op == "updateDrag" {
        mcp_session::check_parameters(a, &["endX", "endY"])?;
        v.adjust_drag(end, options)
    } else {
        mcp_session::check_parameters(a, &["node", "x", "y", "endX", "endY"])?;
        let start = position(bounds, a, "x", "y")?;
        let id = a["node"].as_str().ok_or("Specify the card ID")?;
        v.preview_drag(start, end, id, op, options)
    }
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
        json!({"dispatched":true,"selectedNodes":selected.len(),"node":node,"edge":edge,
        "center":[f32::from(center.x),f32::from(center.y)],"actualPercent":v.scale()*100.,
        "zoomPercent":v.zoom*100.,"stepToken":traversal_token(v)}),
    )
}
