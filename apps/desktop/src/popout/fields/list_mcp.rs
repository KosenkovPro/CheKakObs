use super::*;
use crate::mcp_session::{check_parameters, digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "List or editor changed. Refresh desktop_property_list.";
const INVALID: &str = "Unavailable property list operation or index";

fn index(a: &Value, key: &str) -> Result<usize, &'static str> {
    a[key]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or(INVALID)
}

fn selection(
    workspace: &vault::Workspace,
    fields: &[yaml::Field],
    op: &str,
    a: &Value,
) -> Result<Pick, &'static str> {
    let only = yaml::values_only(fields);
    if op == "add" {
        return Ok(Pick::Edit(String::new(), Op::Add(Format::Text)));
    }
    let i = index(a, "field")?;
    let field = fields.get(i).filter(|f| !f.read_only).ok_or(INVALID)?;
    let action = match op {
        "rename" => Op::Rename,
        "removeProperty" if yaml::can_delete_field(fields, &field.key) => Op::Delete,
        "convert" => Op::Convert(field.conversion_target(workspace).ok_or(INVALID)?),
        "append" if field.list || field.values.is_empty() => Op::Append,
        "moveProperty" => {
            let to = index(a, "to")?;
            reorder::movement(fields, i, None, to).ok_or(INVALID)?
        }
        "editValue" | "removeItem" | "moveItem" => {
            let item = index(a, "item")?;
            if item >= field.values.len() {
                return Err(INVALID);
            }
            match op {
                "editValue" => Op::Value(item),
                "removeItem" if field.list => Op::RemoveItem(item),
                "moveItem" if field.list => {
                    let to = index(a, "to")?;
                    reorder::movement(fields, i, Some(item), to).ok_or(INVALID)?
                }
                _ => return Err(INVALID),
            }
        }
        _ => return Err(INVALID),
    };
    if only && !field.allows_nested_edit(action) {
        return Err(INVALID);
    }
    Ok(Pick::Edit(field.key.clone(), action))
}

impl Popout {
    pub(crate) fn property_list_mcp(
        &mut self,
        id: EntityId,
        tool: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if self.id != Some(id)
            || !w.is_window_active()
            || self.blank.active.is_some()
            || self.blank.quick.is_some()
            || self.palette.is_some()
            || self.link_choice.is_some()
            || self.picture.is_some()
            || self.search.input.read(cx).is_composing()
            || cx.has_active_drag()
        {
            return Err("Focus the detached Markdown editor and finish input first");
        }
        let desk = self.desk.upgrade().ok_or(STALE)?;
        let d = desk.read(cx);
        let h = w.window_handle();
        if d.jump_busy(cx)
            || d.picker.is_some()
            || d.rename.is_some()
            || d.deleting.is_some()
            || d.window_slides.contains_key(&h.window_id())
        {
            return Err("Finish current operation first");
        }
        let t = d
            .window_tab(h)
            .filter(|t| t.e.entity_id() == id && !t.opening && !t.e.read(cx).is_composing())
            .ok_or(STALE)?;
        let (src, serial) = match &self.field_sheet {
            Some(sheet) if sheet.edit.is_some() => {
                return Err("Use desktop_property_form for the open editor");
            }
            Some(sheet) if sheet.source.id == id => (sheet.source.clone(), sheet.serial),
            Some(_) => return Err(STALE),
            None if d.workspace.properties => (self.field_snapshot(t, cx), 0),
            None => return Err("Enable Properties first"),
        };
        let current = d.workspace.properties
            && src.reading == self.readers.contains_key(&id)
            && src.current(t, cx)
            && src.valid_origin(d, h, cx);
        let writable = current && t.conflict.is_none() && t.e.read(cx).is_editable();
        let revision = if current { &t.n.rev } else { &src.revision };
        match list_request(
            tool,
            a,
            &src,
            self.field_sheet.as_ref(),
            serial,
            current,
            writable,
            revision,
            h,
            d,
            t.conflict.is_none(),
            (d.workspace.search_enabled && !self.search.input.read(cx).is_composing())
                .then(|| self.search.input.read(cx).value().to_string()),
        )? {
            ListAction::Read(value) => Ok(value),
            ListAction::Close => {
                self.dismiss_fields(cx);
                Ok(json!({"state":"closed"}))
            }
            ListAction::Navigate(key) => {
                self.navigate_fields(&key, w, cx);
                Ok(json!({"state":"list","cursor":self.field_sheet.as_ref().and_then(|s|s.cursor)}))
            }
            ListAction::Pick(pick, state) => {
                self.pick_field(src, pick, w, cx);
                if state == "search" && (self.field_sheet.is_some() || !self.search.visible) {
                    return Err("Tag search unavailable. Inspect desktop_property_list again.");
                }
                Ok(json!({"state":state,"saved":false}))
            }
        }
    }
}

enum ListAction {
    Read(Value),
    Close,
    Navigate(String),
    Pick(Pick, &'static str),
}

#[expect(
    clippy::too_many_arguments,
    reason = "GPUI window and entity contexts are passed separately from view state"
)]
fn list_request(
    tool: &str,
    a: &Value,
    src: &Snapshot,
    sheet: Option<&Sheet>,
    serial: u64,
    current: bool,
    writable: bool,
    revision: &str,
    h: AnyWindowHandle,
    desk: &Desk,
    can_follow: bool,
    search: Option<String>,
) -> Result<ListAction, &'static str> {
    let vault = &desk.v;
    let workspace = &desk.workspace;
    let id = src.id;
    let open = serial != 0;
    let cursor = sheet.and_then(|s| s.cursor);
    let journal = &workspace.journal;
    let preferred = src.fields.as_ref().ok().map(|fields| {
        fields
            .iter()
            .map(|f| workspace.property_type(&f.key))
            .collect::<Vec<_>>()
    });
    let token = digest_hex(
        &json!([
            a["view"],
            format!("{id:?}/{:?}", h.window_id()),
            serial,
            cursor,
            src.path,
            revision,
            current,
            writable,
            src.identity,
            src.reading,
            search,
            can_follow,
            desk.document_pane_signature(),
            journal,
            preferred
        ])
        .to_string(),
    );
    if tool == "desktop_property_list" {
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        if (offset > 0
            || a.get("itemOffset").is_some()
            || a.get("token").is_some()
            || a.get("field").is_some())
            && a["token"] != token
        {
            return Err(STALE);
        }
        let mut out = json!({"view":a["view"],"path":src.path,"revision":revision,"token":token,"open":open,"reading":src.reading,"current":current,
                "cursor":cursor,"editable":writable&&src.fields.is_ok(),"error":src.fields.as_ref().err(),"offset":offset});
        out["canSearchTags"] = json!(current && can_follow && search.is_some());
        out["canSearchProperties"] = json!(current && can_follow && search.is_some());
        let Ok(fields) = &src.fields else {
            return Ok(ListAction::Read(out));
        };
        let only = yaml::values_only(fields);
        out["valuesOnly"] = json!(only);
        out["canAddProperty"] = json!(writable);
        let (total, (items, next)) = if a.get("field").is_some() {
            let i = index(a, "field")?;
            let f = fields.get(i).ok_or(INVALID)?;
            out["field"] = json!(i);
            let items = f
                .values
                .iter()
                .enumerate()
                .skip(offset)
                .take(limit)
                .map(|(item, v)| {
                    let link = if current && can_follow {
                        vault.journal_property_link(journal,&src.path, v)
                    } else {
                        None
                    };
                    json!({
                        "item":item,"value":v.text,"kind":format!("{:?}",v.kind),
                        "searchQuery":f.search_query(Some(item)),
                        "tagName":vault::tags::property_tag(&f.key, &v.text),
                        "webLink":(current && can_follow && workspace.web).then(||v.web_link()).flatten(),
                        "canOpenTab":can_follow && link.as_ref().is_some_and(|l| desk.can_open_document_tab(&l.path)),
                        "canOpenWindow":can_follow && link.as_ref().is_some_and(|l|
                            desk.can_window_document(l.kind, &l.path)),
                        "canSplit":can_follow && link.as_ref().is_some_and(|l|
                            crate::navigation::LinkOpen::supports_split(l.kind) && desk.can_split_document(&l.path)),
                        "noteLink":link.as_ref().filter(|l| l.kind == vault::FileKind::Note),
                        "missingLink":link.as_ref().filter(|l| l.kind == vault::FileKind::MissingNote),
                        "attachmentLink":link.as_ref().filter(|l| !matches!(l.kind, vault::FileKind::Note | vault::FileKind::MissingNote))
                    })
                });
            (
                f.values.len(),
                record_page(a, offset, f.values.len(), items)?,
            )
        } else {
            let items=fields.iter().enumerate().skip(offset).take(limit).map(|(i,f)|json!({
                    "field":i,"name":f.key,"conversionTarget":f.conversion_target(workspace),"searchQuery":f.search_query(None),"format":f.format(),"suggestedFormat":workspace.property_type(&f.key),"typeMismatch":f.type_mismatch(workspace).is_some(),"list":f.list,"readOnly":f.read_only,
                    "values":f.values.len(),"canRemoveProperty":writable&&yaml::can_delete_field(fields,&f.key),"canRename":writable&&!f.read_only,"canAppend":writable&&!f.read_only&&(f.list||f.values.is_empty()),
                    "canRemoveItem":writable&&!f.read_only&&f.list&&!f.values.is_empty(),
                    "canMoveProperty":writable&&reorder::has_neighbor(fields,i),"canMoveItem":writable&&!f.read_only&&f.list&&f.values.len()>1
                }));
            (fields.len(), record_page(a, offset, fields.len(), items)?)
        };
        out["total"] = json!(total);
        out["items"] = json!(items);
        out["nextOffset"] = json!(next);
        return Ok(ListAction::Read(out));
    }
    if a["token"] != token || a["path"] != src.path || a["revision"] != revision {
        return Err(STALE);
    }
    let op = a["operation"].as_str().ok_or(INVALID)?;
    check_parameters(
        a,
        match op {
            "close" | "open" | "source" | "add" | "activate" => &["view"],
            "navigate" => &["view", "direction"],
            "follow" => &["view", "field", "item", "destination", "paneType"],
            "searchProperty" => &["view", "field", "item", "query"],
            "searchTag" => &["view", "field", "item", "tagName", "toggle"],
            "prepareNote" => &["view", "field", "item", "destination"],
            "rename" | "convert" | "append" | "removeProperty" => &["view", "field"],
            "moveProperty" => &["view", "field", "to"],
            "editValue" | "removeItem" => &["view", "field", "item"],
            "moveItem" => &["view", "field", "item", "to"],
            _ => return Err(INVALID),
        },
    )?;
    if op == "close" && open {
        return Ok(ListAction::Close);
    }
    if !current {
        return Err(STALE);
    }
    if op == "navigate" && open {
        let key = a["direction"]
            .as_str()
            .filter(|v| matches!(*v, "up" | "down" | "left" | "right" | "home" | "end"))
            .ok_or(INVALID)?;
        return Ok(ListAction::Navigate(key.to_owned()));
    }
    let (pick, state) = match op {
        "searchProperty" if open && can_follow && search.is_some() => {
            let field = src
                .fields
                .as_ref()
                .map_err(|_| INVALID)?
                .get(index(a, "field")?)
                .ok_or(INVALID)?;
            let item = a.get("item").map(|_| index(a, "item")).transpose()?;
            let query = field
                .search_query(item)
                .filter(|q| a["query"].as_str() == Some(q.as_str()))
                .ok_or(STALE)?;
            (Pick::SearchProperty(query), "search")
        }
        "searchTag" if open && can_follow && search.is_some() => {
            let field = src
                .fields
                .as_ref()
                .map_err(|_| INVALID)?
                .get(index(a, "field")?)
                .ok_or(INVALID)?;
            let value = field.values.get(index(a, "item")?).ok_or(INVALID)?;
            let name = vault::tags::property_tag(&field.key, &value.text)
                .filter(|name| a["tagName"].as_str() == Some(*name))
                .ok_or(STALE)?;
            (
                Pick::SearchTag(name.to_owned(), a["toggle"] == true),
                "search",
            )
        }
        "follow" | "prepareNote" if open && can_follow => {
            let value = src
                .fields
                .as_ref()
                .map_err(|_| INVALID)?
                .get(index(a, "field")?)
                .ok_or(INVALID)?
                .values
                .get(index(a, "item")?)
                .ok_or(INVALID)?;
            let link = vault
                .journal_property_link(journal, &src.path, value)
                .filter(|link| {
                    a["destination"] == link.path
                        && (op == "prepareNote") == (link.kind == vault::FileKind::MissingNote)
                })
                .ok_or(STALE)?;
            if op == "prepareNote" {
                vault.check_missing_property(journal, &src.path, &link)?;
            }
            if (a["paneType"] == "split" && !desk.can_split_document(&link.path))
                || (a["paneType"] == "window" && !desk.can_window_document(link.kind, &link.path))
            {
                return Err(INVALID);
            }
            let m =
                crate::navigation::LinkOpen::property_modifiers(link.kind, a["paneType"].as_str())
                    .ok_or(INVALID)?;
            (Pick::Follow(link, m), "dispatched")
        }
        "open" if !open => (Pick::List, "list"),
        "source" if open => (Pick::Source, "source"),
        "activate" if open => match sheet.and_then(|s| s.selected_pick(workspace)) {
            Some(Pick::Source) => (Pick::Source, "source"),
            Some(pick @ Pick::SearchProperty(_)) if can_follow && search.is_some() => {
                (pick, "search")
            }
            Some(pick @ Pick::Edit(..)) if writable => (pick, "form"),
            _ => return Err(INVALID),
        },
        _ if open && writable => (
            selection(workspace, src.fields.as_ref().map_err(|_| INVALID)?, op, a)?,
            "form",
        ),
        _ => return Err(INVALID),
    };
    Ok(ListAction::Pick(pick, state))
}

impl Desk {
    pub(crate) fn main_property_list_mcp(
        &mut self,
        tool: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        use crate::picker::Mode;
        if !w.is_window_active()
            || self.mcp_dialog_except_picker()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.special_view()
            || self.graph.is_some()
        {
            return Err("Focus the main Markdown editor and finish input first");
        }
        let t = self
            .tabs
            .get(self.active)
            .filter(|t| !t.opening && t.popout.is_none())
            .ok_or(STALE)?;
        let sheet = match self.picker.as_ref().map(|p| &p.mode) {
            Some(Mode::PropertyList(sheet)) => Some(sheet.as_ref()),
            None if self.workspace.properties => None,
            _ => return Err("Enable Properties and close other dialogs first"),
        };
        let src = if let Some(sheet) = sheet {
            sheet.source.clone()
        } else {
            let cache = &mut self.sidebar.properties.list_source;
            if !cache
                .as_ref()
                .is_some_and(|s| s.reading == t.reading && s.current(t, cx))
            {
                *cache = Some(Snapshot::capture(t, cx));
            }
            cache.clone().ok_or(STALE)?
        };
        let current = self.workspace.properties && src.reading == t.reading && src.current(t, cx);
        let writable = current && t.conflict.is_none() && t.e.read(cx).is_editable();
        let revision = if current { &t.n.rev } else { &src.revision };
        match list_request(
            tool,
            a,
            &src,
            sheet,
            sheet.map_or(0, |s| s.serial),
            current,
            writable,
            revision,
            w.window_handle(),
            self,
            t.conflict.is_none(),
            (self.workspace.search_enabled && !self.q.read(cx).is_composing())
                .then(|| self.q.read(cx).value().to_string()),
        )? {
            ListAction::Read(value) => Ok(value),
            ListAction::Close => {
                self.dismiss_picker(w, cx);
                Ok(json!({"state":"closed"}))
            }
            ListAction::Navigate(key) => {
                let Some(Mode::PropertyList(sheet)) = self.picker.as_mut().map(|p| &mut p.mode)
                else {
                    return Err(STALE);
                };
                sheet.move_cursor(&key);
                cx.notify();
                Ok(json!({"state":"list","cursor":sheet.cursor}))
            }
            ListAction::Pick(pick, state) => {
                if matches!(pick, Pick::List) {
                    self.install_list(src, w, cx);
                } else {
                    self.choose_list_field(src, pick, w, cx)
                        .map_err(|_| "Cannot open property action. Check the current document.")?;
                }
                Ok(json!({"state":state,"saved":false}))
            }
        }
    }
}
