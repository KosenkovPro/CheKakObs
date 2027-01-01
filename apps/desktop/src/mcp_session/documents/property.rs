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
    pane: Option<PaneTarget>,
}

impl Owner {
    fn resolve(d: &Desk, views: &mut tab_search::Views, a: &Value) -> Result<Self, &'static str> {
        let hit = a.get("view").map(|_| views.resolve(d, a)).transpose()?;
        Self::from_hit(d, hit.as_ref())
    }

    fn from_hit(d: &Desk, hit: Option<&tab_search::Hit>) -> Result<Self, &'static str> {
        if hit.is_none() && d.selected_link(false).is_some() {
            return Err(UNAVAILABLE);
        }
        if let Some((window, id)) = hit.and_then(|h| h.popout_editor()) {
            return Ok(Self {
                id,
                window: Some(window),
                pane: None,
            });
        }
        if let Some(pane) = hit.and_then(|h| h.visible_split_note(d)) {
            let id = hit.and_then(|h| h.linked_panel_source()).ok_or(STALE)?;
            return Ok(Self {
                id,
                window: None,
                pane: Some(pane),
            });
        }
        let id = d.tabs.get(d.active).ok_or(UNAVAILABLE)?.e.entity_id();
        if hit.is_some_and(|h| !h.main_editor(id)) {
            return Err(UNAVAILABLE);
        }
        Ok(Self {
            id,
            window: None,
            pane: None,
        })
    }

    // A prepared edit belongs to one visible pane. Switching groups can
    // autosave or fail, so validate the writer again before dispatch.
    fn activate(
        self,
        d: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<Self, &'static str> {
        let Some(pane) = self.pane else {
            return Ok(self);
        };
        let before = self.current(d, cx)?;
        let path = before.tab.n.path.clone();
        let revision = before.tab.n.rev.clone();
        let text = before.text;
        let writable = before.writable;
        let reading = pane.pane(d).ok_or(STALE)?.state.reading;
        if d.v.changed(&path, &revision)
            || !pane.focus(d, w, cx)
            || d.selected_link(false).is_some()
            || d.preview() != reading
        {
            return Err(STALE);
        }
        let focused = Self { pane: None, ..self };
        let now = focused.current(d, cx)?;
        if now.tab.n.path != path
            || now.tab.n.rev != revision
            || now.text != text
            || now.writable != writable
            || now.tab.conflict.is_some()
            || d.v.changed(&path, &revision)
        {
            return Err(STALE);
        }
        Ok(focused)
    }

    fn current<'a>(&self, d: &'a Desk, cx: &mut App) -> Result<Snapshot<'a>, &'static str> {
        if !d.workspace.properties || d.mcp_dialog_open() || cx.has_active_drag() {
            return Err(UNAVAILABLE);
        }
        let split = self
            .pane
            .map(|target| {
                let (tab, pane) = d.split_note(target, cx)?;
                let row = if target == PaneTarget::Secondary {
                    &d.main_links[1]
                } else {
                    &pane.branch_links
                };
                if d.row_web(row).is_some() || d.row_graph(row).is_some() {
                    return Err(STALE);
                }
                Ok((tab, pane))
            })
            .transpose()?;
        let tab = match self.window {
            Some(h) => d.window_tab(h),
            None if split.is_some() => split.map(|(t, _)| t),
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
        } else if let Some((_, pane)) = split {
            !pane.state.reading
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
                "{:?}/{:?}/{:?}/{writable}",
                self.id,
                self.window.map(|h| h.window_id()),
                split.map(|(_, p)| p.mirror.entity_id())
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
fn destination(
    d: &Desk,
    path: &str,
    key: &str,
    value: &yaml::Value,
    a: &Value,
) -> Result<(crate::properties::mirror::Destination, Modifiers), &'static str> {
    use crate::properties::mirror::Destination;
    let mut m = Modifiers::default();
    let target = a["target"].as_str().ok_or("Expected exact target")?;
    if a["kind"] != "internal" && a.get("linkType").is_some() {
        return Err("linkType applies only to internal destinations");
    }
    let link = match a["kind"].as_str() {
        Some("internal") if a.get("toggle").is_none() => {
            let link =
                d.v.journal_property_link(&d.workspace.journal, path, value)
                    .ok_or(STALE)?;
            let expected = match link.kind {
                vault::FileKind::Note => "noteLink",
                vault::FileKind::MissingNote => "missingLink",
                _ => "attachmentLink",
            };
            if target != link.target || a["resolvedPath"] != link.path || a["linkType"] != expected
            {
                return Err(STALE);
            }
            match a.get("destination").map(Value::as_str) {
                None | Some(Some("current")) => (),
                Some(Some("tab")) if d.can_open_document_tab(&link.path) => m.control = true,
                Some(Some("below"))
                    if crate::navigation::LinkOpen::supports_split(link.kind)
                        && d.can_split_document(&link.path) =>
                {
                    return Ok((Destination::Below(link), m));
                }
                Some(Some("split")) if d.can_split_document(&link.path) => {
                    m = crate::navigation::LinkOpen::property_modifiers(link.kind, Some("split"))
                        .ok_or("Unsupported split destination")?;
                }
                Some(Some("window")) if d.can_window_document(link.kind, &link.path) => {
                    m = crate::navigation::LinkOpen::property_modifiers(link.kind, Some("window"))
                        .ok_or("Unsupported window destination")?;
                }
                _ => return Err("Unknown destination"),
            }
            Destination::Internal(link)
        }
        Some("tag") if a.get("destination").is_none() && a.get("resolvedPath").is_none() => {
            if vault::tags::property_tag(key, &value.text) != Some(target) {
                return Err(STALE);
            }
            m.shift = match a.get("toggle") {
                None => false,
                Some(v) => v.as_bool().ok_or("Expected toggle boolean")?,
            };
            Destination::Tag(target.to_owned())
        }
        Some("web")
            if a.get("destination").is_none()
                && a.get("toggle").is_none()
                && a.get("resolvedPath").is_none() =>
        {
            let url = value.web_link().filter(|url| url == target).ok_or(STALE)?;
            Destination::Web(url)
        }
        _ => return Err("Expected internal, tag or web with matching options"),
    };
    Ok((link, m))
}

pub(super) fn inspect(
    d: &mut Desk,
    views: &mut tab_search::Views,
    a: &Value,
    follow: bool,
    window_action: &mut Option<(AnyWindowHandle, crate::properties::mirror::Jump)>,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> Reply {
    let hit = a.get("view").map(|_| views.resolve(d, a)).transpose()?;
    let selected = hit.as_ref().and_then(|h| h.selected_link(d));
    let split = hit.as_ref().and_then(|h| h.visible_split_link(d));
    let mirror = match selected {
        Some((Some(handle), index, id)) => {
            if !handle
                .update(cx, |_, w, cx| popout::selected_link_editor(d, w, cx, index))
                .map_err(|_| STALE)?
            {
                return Err(UNAVAILABLE);
            }
            Some(
                d.window_rows
                    .get(&handle.window_id())
                    .and_then(|row| row.links.get(&index))
                    .filter(|link| link.source == id)
                    .ok_or(STALE)?,
            )
        }
        Some((None, _, _)) => Some(d.selected_link(false).ok_or(STALE)?),
        None if split.is_some() => Some(d.pane_link(split.ok_or(STALE)?).ok_or(STALE)?),
        None if hit.is_none() && d.graph.is_none() => d.selected_link(false),
        _ => None,
    };
    let snap = if let Some(link) = mirror {
        if !d.workspace.properties || d.mcp_dialog_open() || cx.has_active_drag() {
            return Err(UNAVAILABLE);
        }
        let (_, editor) = d.linked_input(link, cx).map_err(|_| UNAVAILABLE)?;
        let tab = d.link_source(link.source).ok_or(STALE)?;
        let text = editor.read(cx).value();
        let token = digest(&[
            &format!(
                "mirror/{:?}/{:?}/{}",
                link.source,
                editor.entity_id(),
                link.visit_id
            ),
            &tab.n.path,
            &tab.n.rev,
            &text,
        ]);
        let dirty = text.as_ref() != tab.n.text;
        Snapshot {
            tab,
            text,
            writable: false,
            token,
            dirty,
        }
    } else {
        Owner::from_hit(d, hit.as_ref())?.current(d, cx)?
    };
    let offset = a["offset"].as_u64().unwrap_or(0) as usize;
    let limit = a["limit"].as_u64().unwrap_or(25) as usize;
    if (follow || offset > 0 || a.get("itemOffset").is_some() || a.get("token").is_some())
        && a["token"] != snap.token
    {
        return Err(STALE);
    }
    let mut out = json!({"path":snap.tab.n.path,"revision":snap.tab.n.rev,"token":snap.token,
        "dirty":snap.dirty,"linked":mirror.is_some(),"searchEnabled":d.workspace.search_enabled,"writable":snap.writable,"encoding":snap.tab.n.format_label()});
    let fields = match parse_fields(snap.tab.e.read(cx).committed_text()) {
        Ok(fields) => fields,
        Err(_) if follow => return Err(INVALID),
        Err(message) => {
            out["writable"] = json!(false);
            out["error"] = json!(message);
            return Ok(out);
        }
    };
    let only = yaml::values_only(&fields);
    out["valuesOnly"] = json!(only);
    out["canAddProperty"] = json!(snap.writable || mirror.is_some());
    if follow {
        use crate::properties::mirror::Jump;
        if d.v.changed(&snap.tab.n.path, &snap.tab.n.rev) {
            return Err(STALE);
        }
        let kind = a["kind"].as_str().ok_or(INVALID)?;
        let index = a
            .get("item")
            .map(|v| {
                v.as_u64()
                    .and_then(|i| usize::try_from(i).ok())
                    .ok_or("Expected item")
            })
            .transpose()?;
        let edit = matches!(
            kind,
            "addHere" | "editHere" | "appendHere" | "convertHere" | "moveHere"
        );
        if kind != "moveHere" && a.get("to").is_some() {
            return Err(INVALID);
        }
        if edit
            && ((mirror.is_none() && !snap.writable)
                || [
                    "linkType",
                    "resolvedPath",
                    "toggle",
                    "destination",
                    "target",
                ]
                .iter()
                .any(|k| a.get(*k).is_some()))
        {
            return Err(UNAVAILABLE);
        }
        let (destination, modifiers) = if kind == "addHere" {
            if index.is_some() || a.get("property").is_some() {
                return Err(INVALID);
            }
            (
                crate::properties::mirror::Destination::Edit(
                    String::new(),
                    Action::Add(Format::Text),
                ),
                Modifiers::default(),
            )
        } else {
            let key = a["property"].as_str().ok_or("Expected property")?;
            let position = fields.iter().position(|f| f.key == key).ok_or(STALE)?;
            let property = &fields[position];
            if edit {
                if property.read_only {
                    return Err(UNAVAILABLE);
                }
                let op = match (kind, index) {
                    ("editHere", None) => Action::Rename,
                    ("editHere", Some(i)) if i < property.values.len() => Action::Value(i),
                    ("appendHere", None) if property.list || property.values.is_empty() => {
                        Action::Append
                    }
                    ("convertHere", None) => Action::Convert(
                        property
                            .conversion_target(&d.workspace)
                            .ok_or(UNAVAILABLE)?,
                    ),
                    ("moveHere", item) => {
                        let to = a["to"]
                            .as_u64()
                            .and_then(|v| usize::try_from(v).ok())
                            .ok_or(INVALID)?;
                        crate::properties::reorder::movement(&fields, position, item, to)
                            .ok_or(INVALID)?
                    }
                    _ => return Err(INVALID),
                };
                (
                    crate::properties::mirror::Destination::Edit(key.to_owned(), op),
                    Modifiers::default(),
                )
            } else if kind == "search" {
                if ["linkType", "resolvedPath", "toggle", "destination"]
                    .iter()
                    .any(|k| a.get(*k).is_some())
                {
                    return Err("Unexpected option for property search");
                }
                let query = property
                    .search_query(index)
                    .filter(|q| a["target"] == *q)
                    .ok_or(STALE)?;
                (
                    crate::properties::mirror::Destination::Search(query),
                    Modifiers::default(),
                )
            } else {
                let value = property
                    .values
                    .get(index.ok_or("Expected item")?)
                    .ok_or(STALE)?;
                destination(d, &snap.tab.n.path, key, value, a)?
            }
        };
        let field = match mirror {
            Some(link) => link.editor().ok_or(STALE)?,
            None => snap.tab.e.clone(),
        };
        let jump = Jump::new(
            snap.tab,
            field.entity_id(),
            field.read(cx).committed_text().clone(),
            destination,
            modifiers,
        );
        let cmd = jump.command(d, snap.tab, &field, cx).ok_or(UNAVAILABLE)?;
        let window = selected
            .and_then(|(window, _, _)| window)
            .or_else(|| hit.as_ref()?.popout_editor().map(|(h, _)| h));
        if let Some(handle) = window {
            jump.check_movement().map_err(|_| INVALID)?;
            // The popout reads Desk and can re-enter the main window. Release
            // both borrows before dispatch, but keep the MCP request open.
            *window_action = Some((handle, jump));
            return Ok(Value::Null);
        }
        if mirror.is_none() {
            jump.check_movement().map_err(|_| INVALID)?;
            let owner = Owner::from_hit(d, hit.as_ref())?;
            let active = owner.activate(d, w, cx)?.current(d, cx)?;
            let cmd = jump
                .command(d, active.tab, &active.tab.e, cx)
                .ok_or(STALE)?;
            if edit {
                if !d.open_writer_property(&jump, w, cx) {
                    return Err(STALE);
                }
            } else {
                d.action(cmd, w, cx);
            }
        } else if let Some(target) =
            split.or_else(|| (mirror.is_some() && edit).then_some(PaneTarget::Active))
        {
            if !d.follow_mirror_property(target, &jump, w, cx) {
                return Err(STALE);
            }
        } else {
            d.action(cmd, w, cx);
        }
        return Ok(json!({"state":"dispatched"}));
    }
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
            .map(|(i, v)| {
                let link = d.v.journal_property_link(&d.workspace.journal,&snap.tab.n.path, v);
                json!({"item":i,"value":v.text,"displayValue":reading::metadata::display_value(v),"kind":format!("{:?}",v.kind),
                    "searchQuery":field.search_query(Some(i)),
                    "tagName":vault::tags::property_tag(key, &v.text),
                    "webLink":v.web_link(),
                    "canOpenTab":link.as_ref().is_some_and(|l| d.can_open_document_tab(&l.path)),
                    "canOpenWindow":link.as_ref().is_some_and(|l| d.can_window_document(l.kind, &l.path)),
                    "canSplit":link.as_ref().is_some_and(|l| crate::navigation::LinkOpen::supports_split(l.kind)
                        && d.can_split_document(&l.path)),
                    "noteLink":link.as_ref().filter(|l| l.kind == vault::FileKind::Note),
                    "missingLink":link.as_ref().filter(|l| l.kind == vault::FileKind::MissingNote),
                    "attachmentLink":link.as_ref().filter(|l| !matches!(l.kind, vault::FileKind::Note | vault::FileKind::MissingNote))})
            });
        (n, record_page(a, offset, n, rows)?)
    } else {
        let rows=fields.iter().enumerate().skip(offset).take(limit).map(|(index,f)|{
            json!({"property":f.key,"index":index,"searchQuery":f.search_query(None),"line":f.row+1,"format":f.format(),"list":f.list,"readOnly":f.read_only,
                "count":f.values.len(),"canRemoveProperty":snap.writable && yaml::can_delete_field(&fields,&f.key),"canRenameHere":(mirror.is_some() || snap.writable) && !f.read_only,"canAppendHere":(mirror.is_some() || snap.writable) && !f.read_only && (f.list || f.values.is_empty()),
                "conversionTarget":f.conversion_target(&d.workspace),"suggestedFormat":d.workspace.property_type(&f.key),"typeMismatch":f.type_mismatch(&d.workspace).is_some()})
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
        let snap = if self.owner.pane.is_some() {
            self.owner.activate(d, w, cx)?.current(d, cx)?
        } else {
            snap
        };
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
