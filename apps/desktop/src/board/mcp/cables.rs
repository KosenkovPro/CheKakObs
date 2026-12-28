use super::super::wire::{Source, WireDrop};
use super::*;

fn coords(p: Point<Pixels>) -> [f32; 2] {
    [f32::from(p.x), f32::from(p.y) - pointer::BAR]
}

/// Candidate hover ports, excluding terminals occupied by the selected edge.
/// The hit test at the requested point still resolves overlapping cards.
pub(super) fn ports(v: &View, i: usize) -> Value {
    let r = v.screen(&v.data.nodes[i]);
    if v.read_only || r.size.width < px(30.) || r.size.height < px(30.) {
        return json!([]);
    }
    Value::Array(
        v.ports(Some(i))
            .into_iter()
            .filter_map(|(p, source)| {
                let Source::New(_, side) = source else {
                    return None;
                };
                Some(json!({"side":side,"point":coords(p)}))
            })
            .collect(),
    )
}

pub(super) fn probe(
    v: &View,
    a: &Value,
    options: Options,
) -> Result<(Value, WireDrop), &'static str> {
    let bounds = v.bounds.get();
    let start = pointer::position(bounds, a, "x", "y")?;
    let end = pointer::position(bounds, a, "endX", "endY")?;
    if v.marked_label_at(start).is_some() {
        return Err("A search label covers the starting point");
    }
    let body = a["fromBody"] == true;
    if body && !options.ctrl_drag {
        return Err("Ctrl-drag is disabled");
    }
    let mut wire = v
        .wire_at(start, body)
        .ok_or("Start at a port or selected edge endpoint")?;
    if body != wire.from_body {
        return Err("A connector occupies the requested card body point");
    }
    v.track_wire(&mut wire, end);
    let drop = v
        .wire_drop(&wire, options)
        .ok_or("No wire action at these points")?
        .map_err(|_| "Invalid connection, geometry or Canvas limit")?;
    let (curve, from_end, to_end, _) = v.wire_curve(&wire).ok_or("Missing wire preview")?;
    let source = match wire.source {
        Source::New(i, side) => json!({"node":v.data.nodes[i].id,"side":side}),
        Source::Existing(i, source) => json!({"edge":v.data.edges[i].id,"source":source}),
    };
    let target = v
        .destination(end)
        .map(|(i, side, p)| json!({"node":v.data.nodes[i].id,"side":side,"point":coords(p)}));
    let (action, id, card) = match &drop {
        WireDrop::Connection(c) => (
            if matches!(wire.source, Source::Existing(..)) {
                "redirect"
            } else {
                "connect"
            },
            c.id(),
            Value::Null,
        ),
        WireDrop::Remove(d) => ("remove", d.id(), Value::Null),
        WireDrop::Card(d) => {
            let (g, from, to) = d.connected_geometry().ok_or("Missing card placement")?;
            (
                "createConnected",
                d.id(),
                json!({"x":g.x,"y":g.y,"width":g.width,"height":g.height,"fromSide":from,"toSide":to,"viewportRect":pointer::bounds_json(v.projected_card(g))}),
            )
        }
    };
    let mut report = json!({"path":v.path,"revision":v.data.file_revision(),"wireAction":action,"id":id,
        "source":source,"target":target,"card":card,"fromBody":body,"start":coords(start),"end":coords(end),
        "viewportCurve":curve.map(coords),"fromArrow":from_end==End::Arrow,"toArrow":to_end==End::Arrow});
    let token =
        mcp_session::digest_hex(&json!([movement(v, options)["token"], report]).to_string());
    report["token"] = json!(token);
    Ok((report, drop))
}

pub(super) fn plan(
    vault: &Vault,
    view: &View,
    a: &Value,
    options: Options,
) -> Result<vault::Result<CardPlan>, &'static str> {
    let (report, drop) = probe(view, a, options)?;
    if a["token"] != report["token"] || a["wireAction"] != report["wireAction"] {
        return Err("Wire action or viewport changed. Repeat desktop_canvas_wire");
    }
    let mut keys = vec!["x", "y", "endX", "endY", "fromBody", "wireAction"];
    if matches!(drop, WireDrop::Card(_)) {
        keys.extend(["kind", "value", "subpath"]);
    }
    mcp_session::check_parameters(a, &keys)?;
    match drop {
        WireDrop::Connection(c) => Ok(vault.plan_connection(&c)),
        WireDrop::Remove(d) => Ok(vault.plan_remove_object(&d)),
        WireDrop::Card(d) => new_card_plan(vault, &d, a),
    }
}
