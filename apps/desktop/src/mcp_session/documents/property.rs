use super::*;
use crate::properties::{parse_fields, preview_yaml, replace_property_token};
use vault::properties::{self as yaml, Action, Format};

const STALE: &str = "Note, editor or revision changed. Refresh desktop_properties.";
const UNAVAILABLE: &str = "Focus the Markdown editor, enable Properties and finish input first";
const INVALID: &str = "Unsupported property change, value or YAML structure";

#[derive(Clone, Copy)]
struct Owner {
    id: EntityId,
    window: Option<AnyWindowHandle>,
}

impl Owner {
    fn resolve(d: &Desk, views: &mut tab_search::Views, a: &Value) -> Result<Self, &'static str> {
        let hit = a.get("view").map(|_| views.resolve(d, a)).transpose()?;
        if let Some((window, id)) = hit.as_ref().and_then(|h| h.popout_editor()) {
            return Ok(Self {
                id,
                window: Some(window),
            });
        }
        let id = d.tabs.get(d.active).ok_or(UNAVAILABLE)?.e.entity_id();
        if hit.is_some_and(|h| !h.main_editor(id)) {
            return Err(UNAVAILABLE);
        }
        Ok(Self { id, window: None })
    }

    fn current<'a>(&self, d: &'a Desk, cx: &mut App) -> Result<Snapshot<'a>, &'static str> {
        if !d.workspace.properties || d.mcp_dialog_open() || cx.has_active_drag() {
            return Err(UNAVAILABLE);
        }
        let tab = match self.window {
            Some(h) => d.window_tab(h),
            None if !d.special_view() && d.graph.is_none() => d.tabs.get(d.active),
            _ => None,
        }
        .filter(|t| !t.opening && t.popout == self.window && t.e.entity_id() == self.id)
        .ok_or(STALE)?;
        let editing = if let Some(h) = self.window {
            h.update(cx, |_, other, cx| {
                let pop = Root::read(other, cx)
                    .view()
                    .clone()
                    .downcast::<popout::Popout>()
                    .map_err(|_| STALE)?;
                d.validate_reference_window(self.id, pop.read(cx), other, cx)?;
                Ok::<_, &'static str>(popout::selected_editor(d, other, cx, self.id))
            })
            .map_err(|_| STALE)??
        } else {
            !d.preview()
        };
        let e = tab.e.read(cx);
        if e.is_composing() {
            return Err(UNAVAILABLE);
        }
        let text = e.value();
        let writable = editing && tab.conflict.is_none() && e.is_editable();
        let token = digest(&[
            &format!(
                "{:?}/{:?}/{writable}",
                self.id,
                self.window.map(|h| h.window_id())
            ),
            &tab.n.path,
            &tab.n.rev,
            &text,
        ]);
        let dirty = text.as_ref() != tab.n.text;
        Ok(Snapshot {
            tab,
            text,
            writable,
            token,
            dirty,
        })
    }
}

struct Snapshot<'a> {
    tab: &'a Tab,
    text: SharedString,
    writable: bool,
    token: String,
    dirty: bool,
}
impl Snapshot<'_> {
    fn verify(
        &self,
        d: &Desk,
        token: &str,
        path: &str,
        revision: &str,
    ) -> Result<(), &'static str> {
        if !self.writable {
            return Err(UNAVAILABLE);
        }
        if self.token != token
            || self.tab.n.path != path
            || self.tab.n.rev != revision
            || d.v.changed(path, revision)
        {
            return Err(STALE);
        }
        Ok(())
    }
}
pub(super) fn read(
    d: &Desk,
    views: &mut tab_search::Views,
    a: &Value,
    cx: &mut Context<Desk>,
) -> Reply {
    let snap = Owner::resolve(d, views, a)?.current(d, cx)?;
    let offset = a["offset"].as_u64().unwrap_or(0) as usize;
    let limit = a["limit"].as_u64().unwrap_or(25) as usize;
    if (offset > 0 || a.get("itemOffset").is_some() || a.get("token").is_some())
        && a["token"] != snap.token
    {
        return Err(STALE);
    }
    let mut out = json!({"path":snap.tab.n.path,"revision":snap.tab.n.rev,"token":snap.token,
        "dirty":snap.dirty,"writable":snap.writable,"encoding":snap.tab.n.format_label()});
    let fields = match parse_fields(snap.tab.e.read(cx).committed_text()) {
        Ok(fields) => fields,
        Err(message) => {
            out["writable"] = json!(false);
            out["error"] = json!(message);
            return Ok(out);
        }
    };
    let (total, (items, next)) = if let Some(key) = a["property"].as_str() {
        let field = fields
            .iter()
            .find(|f| f.key == key)
            .ok_or("Unknown property name")?;
        let n = field.values.len();
        out["property"] = json!(key);
        let rows = field
            .values
            .iter()
            .enumerate()
            .skip(offset)
            .take(limit)
            .map(|(i, v)| json!({"item":i,"value":v.text,"kind":format!("{:?}",v.kind)}));
        (n, record_page(a, offset, n, rows)?)
    } else {
        let rows=fields.iter().enumerate().skip(offset).take(limit).map(|(index,f)|{
            json!({"property":f.key,"index":index,"line":f.row+1,"format":f.format(),"list":f.list,"readOnly":f.read_only,
                "count":f.values.len(),"suggestedFormat":d.workspace.property_type(&f.key)})
        });
        (fields.len(), record_page(a, offset, fields.len(), rows)?)
    };
    if offset > total {
        return Err("Invalid property offset");
    }
    out["total"] = json!(total);
    out["items"] = json!(items);
    out["nextOffset"] = json!(next);
    Ok(out)
}

pub(super) struct Plan {
    owner: Owner,
    token: String,
    revision: String,
    span: std::ops::Range<usize>,
    replacement: String,
}

pub(super) fn prepare(
    d: &Desk,
    views: &mut tab_search::Views,
    a: &Value,
    cx: &mut Context<Desk>,
) -> Result<(Plan, Value), &'static str> {
    let owner = Owner::resolve(d, views, a)?;
    let snap = owner.current(d, cx)?;
    let field = |k: &str| a[k].as_str().ok_or(INVALID);
    snap.verify(d, field("token")?, field("path")?, field("revision")?)?;
    let key = field("property")?;
    let op = field("operation")?;
    let args: &[&str] = match op {
        "add" | "fill" => &["format", "value"],
        "set" => &["item", "value"],
        "append" => &["value"],
        "moveItem" => &["item", "to"],
        "moveProperty" => &["to"],
        "removeItem" => &["item"],
        "rename" => &["newName"],
        "convert" => &["format"],
        "removeProperty" => &[],
        _ => return Err(INVALID),
    };
    let mut allowed = vec!["view", "property"];
    allowed.extend_from_slice(args);
    check_parameters(a, &allowed)?;
    let src = snap.text.as_ref();
    let index = |name: &str| {
        a[name]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or(INVALID)
    };
    let format = || serde_json::from_value::<Format>(a["format"].clone()).map_err(|_| INVALID);
    let (span, replacement) = match op {
        "add" => yaml::change(src, Action::Add(format()?), key, field("value")?),
        "fill" => yaml::fill_blank(src, key, format()?, field("value")?),
        "set" => yaml::change(src, Action::Value(index("item")?), key, field("value")?),
        "append" => yaml::change(src, Action::Append, key, field("value")?),
        "rename" => yaml::change(src, Action::Rename, key, field("newName")?),
        "convert" => yaml::change(src, Action::Convert(format()?), key, ""),
        "moveItem" => yaml::change(
            src,
            Action::MoveItem {
                from: index("item")?,
                to: index("to")?,
            },
            key,
            "",
        ),
        "moveProperty" => yaml::change(src, Action::MoveProperty(index("to")?), key, ""),
        "removeItem" => yaml::change(src, Action::RemoveItem(index("item")?), key, ""),
        "removeProperty" => yaml::change(src, Action::Delete, key, ""),
        _ => return Err(INVALID),
    }
    .map_err(|_| INVALID)?;
    if src[span.clone()] == replacement {
        return Err("No property change");
    }
    let (before, after) = preview_yaml(src, span.clone(), &replacement);
    let review = json!({"request":a,"dirty":snap.dirty,"persistence":if snap.dirty{"checkpoint"}else{"save"},
        "encoding":snap.tab.n.format_label(),"before":before,"after":after,"start":span.start,"end":span.end,
        "removed":&src[span.clone()],"replacement":replacement});
    Ok((
        Plan {
            owner,
            token: snap.token,
            revision: snap.tab.n.rev.clone(),
            span,
            replacement,
        },
        review,
    ))
}

impl Plan {
    pub(super) fn apply(
        self,
        d: &mut Desk,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        if !d.finish_periodic(cx) {
            return Err("Resolve the pending save first");
        }
        let snap = self.owner.current(d, cx)?;
        snap.verify(d, &self.token, path, &self.revision)?;
        let dirty = snap.dirty;
        d.in_note_window(snap.tab, w, cx, |other, cx| {
            replace_property_token(&snap.tab.e, self.span, self.replacement, other, cx)
        })
        .map_err(|_| "Editor rejected the YAML replacement")?;
        let result = d.persist_property(self.owner.id, dirty, w, cx);
        let tab = d
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == self.owner.id)
            .ok_or(STALE)?;
        let saved = tab.e.read(cx).value().as_ref() == tab.n.text
            && tab.conflict.is_none()
            && result.is_ok();
        Ok(
            json!({"applied":true,"saved":saved,"checkpointed":dirty&&result.is_ok(),
            "path":path,"revision":tab.n.rev,"error":result.err()}),
        )
    }
}
