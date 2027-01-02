use super::*;
use crate::footnotes::rows::{Action as NoteAction, Entries};
use gpui_component::input::Rope;
use std::sync::Weak;

const STALE: &str = "Reference panel changed. Refresh desktop_references.";
const INVALID: &str = "Unavailable reference operation or item";
use crate::properties::rows as props;
use crate::sidebar::link_cursor;
const USES: usize = link_cursor::EXCERPTS;
pub(crate) const WAIT: &str = "Wait for the requested reference panel to refresh";

#[derive(Default)]
pub(crate) struct Session {
    next: u64,
    sources: Vec<(Weak<()>, u64)>,
    navigation_index: Option<(Weak<Vault>, vault::Journal, u64)>,
}

pub(crate) enum Data<'a> {
    Notes(&'a Entries, &'a Rope),
    Properties(&'a [vault::properties::Field], &'a [usize], bool),
    Links(&'a str, &'a [vault::Outgoing], &'a [usize], bool, Value),
}
pub(crate) struct Panel<'a> {
    pub path: &'a str,
    pub source: &'a Arc<()>,
    pub input: &'a Entity<InputState>,
    pub scroll: &'a ScrollHandle,
    pub pinned: bool,
    pub active: Option<EntityId>,
    pub start: usize,
    pub limit: usize,
    pub paged: bool,
    pub expanded: Option<(usize, usize)>,
    pub cursor: Option<&'a link_cursor::Cursor>,
    pub data: Data<'a>,
}
pub(crate) enum Effect {
    Done(Value),
    More,
    Navigate(link_cursor::Step),
    Page(usize),
    Pin(bool),
    Fold(bool),
    Details(usize, Option<usize>),
    Note(NoteAction),
    Property(props::Event),
    Link(String, crate::navigation::LinkOpen),
    Web(String, crate::search_panel::SearchOpen),
    Hit(vault::SearchHit, crate::search_panel::SearchOpen),
}

impl Session {
    // The same editor text can resolve to a different file after an index
    // refresh or a change to the daily-note folder and date format.
    fn navigation_epoch(&mut self, vault: &Arc<Vault>, journal: &vault::Journal) -> u64 {
        let current = Arc::downgrade(vault);
        if let Some((index, prior, epoch)) = &self.navigation_index
            && index.ptr_eq(&current)
            && prior == journal
        {
            return *epoch;
        }
        self.next += 1;
        self.navigation_index = Some((current, journal.clone(), self.next));
        self.next
    }

    pub(crate) fn epoch(&mut self, source: &Arc<()>) -> u64 {
        let stamp = Arc::downgrade(source);
        self.sources.retain(|(s, _)| s.strong_count() > 0);
        if let Some((_, n)) = self.sources.iter().find(|(s, _)| s.ptr_eq(&stamp)) {
            *n
        } else {
            self.next += 1;
            self.sources.push((stamp, self.next));
            self.next
        }
    }

    pub(crate) fn dispatch(
        &mut self,
        p: Panel<'_>,
        desk: &Desk,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<Effect, &'static str> {
        let lang = desk.appearance.language;
        let workspace = &desk.workspace;
        let input = p.input.read(cx);
        if input.is_composing() {
            return Err("Finish panel input first");
        }
        let raw = input.value();
        let query = raw.trim().to_lowercase();
        let epoch = self.epoch(p.source);
        let hits = match &p.data {
            Data::Notes(entries, _) if !query.is_empty() => Some(entries.results(&query)),
            _ => None,
        };
        let (kind, count) = match &p.data {
            Data::Notes(entries, _) => (
                "footnotes",
                hits.as_ref().map_or(entries.data.len(), |h| h.len()),
            ),
            Data::Properties(_, indices, ..) => ("properties", indices.len()),
            Data::Links(_, _, indices, ..) => ("outgoing", indices.len()),
        };
        if a.get("panel").is_some_and(|requested| requested != kind) {
            return Err("Requested reference panel is not visible");
        }
        let (folded, heading) = match &p.data {
            Data::Links(_, _, _, folded, style) => (*folded, Some(style)),
            _ => (false, None),
        };
        let total = if folded {
            0
        } else {
            count.saturating_sub(p.start).min(p.limit)
        };
        let index = |i: usize| match &p.data {
            Data::Notes(_, _) => hits.as_ref().map_or(p.start + i, |h| h[p.start + i]),
            Data::Properties(_, indices, ..) | Data::Links(_, _, indices, ..) => {
                indices[p.start + i]
            }
        };
        let selected = p.cursor.and_then(|c| c.selected);
        let token = digest_hex(
            &json!([
                epoch,
                folded,
                heading,
                lang,
                matches!(p.data, Data::Properties(_, _, true)),
                matches!(p.data, Data::Links(..) | Data::Properties(..))
                    .then(|| self.navigation_epoch(&desk.v, &workspace.journal)),
                matches!(p.data, Data::Links(..))
                    .then_some((workspace.web, &workspace.web_domains)),
                match &p.data {
                    Data::Properties(fields, _, _) => Some((
                        workspace.search_enabled,
                        workspace.web,
                        (0..total)
                            .map(|pos| fields[index(pos)].conversion_target(workspace))
                            .collect::<Vec<_>>(),
                    )),
                    _ => None,
                },
                kind,
                p.path,
                raw.as_ref(),
                p.pinned,
                p.active.map(|id| format!("{id:?}")),
                p.start,
                p.limit,
                p.expanded,
                selected,
                a["view"]
            ])
            .to_string(),
        );
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let start_for = |i| p.expanded.filter(|&(k, _)| k == i).map(|(_, n)| n);
        if name == "desktop_references" && a.get("part").is_some() {
            if a["token"] != token {
                return Err(STALE);
            }
            let pos = a["index"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n < total)
                .ok_or(INVALID)?;
            let i = index(pos);
            if a["part"] == "menu" {
                check_parameters(a, &["view", "panel", "index", "occurrence", "part"])?;
                let occurrence = a
                    .get("occurrence")
                    .map(|value| {
                        let first = match &p.data {
                            Data::Notes(..) => start_for(i).unwrap_or(0),
                            Data::Links(..) => start_for(i).ok_or(INVALID)?,
                            _ => return Err(INVALID),
                        };
                        value
                            .as_u64()
                            .and_then(|n| usize::try_from(n).ok())
                            .filter(|&j| (first..first + USES).contains(&j))
                            .ok_or(INVALID)
                    })
                    .transpose()?;
                let items = match &p.data {
                    Data::Notes(entries, _) => {
                        let note = &entries.data[i].note;
                        if occurrence.is_some_and(|j| j >= note.uses.len()) {
                            return Err(INVALID);
                        }
                        crate::footnotes::rows::describe_menu(note, pos, occurrence, lang)
                    }
                    Data::Links(text, links, ..) => {
                        let link = &links[i];
                        if occurrence
                            .is_some_and(|j| j >= link.count || link.location(text, j).is_none())
                        {
                            return Err(INVALID);
                        }
                        outgoing_menu(desk, p.path, link, pos, occurrence)
                    }
                    _ => return Err(INVALID),
                };
                return Ok(Effect::Done(json!({
                    "kind":kind,"part":"menu","index":pos,"occurrence":occurrence,
                    "token":token,"path":p.path,"items":items
                })));
            }
            let mut page = p.data.read_part(i, start_for(i), &query, a)?;
            page["kind"] = json!(kind);
            page["index"] = json!(pos);
            page["part"] = a["part"].clone();
            if let Some(j) = a.get("occurrence") {
                page["occurrence"] = j.clone();
            }
            return Ok(Effect::Done(page));
        }
        if name == "desktop_references"
            && ["index", "occurrence", "chunkBytes"]
                .iter()
                .any(|k| a.get(*k).is_some())
        {
            return Err("Supply part and index to read a reference");
        }
        if offset > total
            || ((name != "desktop_references"
                || a.get("token").is_some()
                || offset > 0
                || a.get("itemOffset").is_some())
                && a["token"] != token)
        {
            return Err(STALE);
        }
        if name == "desktop_references" {
            let rows = (offset..total.min(offset + limit)).map(|pos| {
                let i = index(pos);
                let start = start_for(i);
                match &p.data {
                    Data::Notes(entries, _) => {
                        let entry = &entries.data[i];
                        let n = &entry.note;
                        let first = start.unwrap_or(0);
                        let uses = n.uses.iter().enumerate().skip(first).take(USES)
                            .map(|(j, (row, span))| json!({
                                "occurrence": j,"selected":selected==Some((i,Some(j))), "line": row + 1,
                                "start": span.start, "end": span.end
                            })).collect::<Vec<_>>();
                        json!({
                            "index": pos,"selected":selected==Some((i,None)), "title": entry.title(i, lang), "inline": n.inline,
                            "label": n.label.as_ref().map(|_| entry.label.as_str()),
                            "labelStart": n.label.as_ref().map(|r| r.start),
                            "labelEnd": n.label.as_ref().map(|r| r.end),
                            "duplicateDefinition": n.duplicate_definition,
                            "missingDefinition": n.missing_definition,
                            "target": if n.missing_definition { "firstReference" } else { "body" },
                            "line": n.row + 1, "start": n.body.start, "end": n.body.end,
                            "count": n.uses.len(), "occurrencePage": first / USES, "uses": uses
                        })
                    }
                    Data::Properties(fields,_,writable)=>{
                        let only = vault::properties::values_only(fields);
                        let search = &workspace.search_enabled;
                        let f=&fields[i];
                        let first=start.unwrap_or(0);
                        let mut count=0;
                        let mut values=Vec::new();
                        for (j,item) in props::items(f,&query).enumerate(){
                            count+=1;
                            if (first..first+USES).contains(&j){
                                let v=&f.values[item];
                                let link = desk.v.journal_property_link(&workspace.journal, p.path, v);
                                let tag = vault::tags::property_tag(&f.key, &v.text);
                                values.push(json!({"occurrence":j,"item":item,"tagName":tag,"propertyLink":link,
                                    "canOpenTab":link.as_ref().is_some_and(|l| desk.can_open_document_tab(&l.path)),
                                    "canOpenWindow":link.as_ref().is_some_and(|l| desk.can_window_document(l.kind, &l.path)),
                                    "canSplit":link.as_ref().is_some_and(|l| crate::navigation::LinkOpen::supports_split(l.kind)
                                        && desk.can_split_document(&l.path)),
                                    "webLink":workspace.web.then(||v.web_link()).flatten(),"checked":props::checked(v),"selected":selected==Some((i,Some(j))),"text":&v.text[..v.text.floor_char_boundary(512)],"truncated":v.text.len()>512,"kind":format!("{:?}",v.kind),"canSearch":*search && vault::properties::searchable(&f.key,Some(&v.text))}));
                            }
                        }
                        json!({"index":pos,"field":i,"fieldCount":fields.len(),"itemCount":f.values.len(),
                            "valuesOnly":only,"canRemoveProperty":*writable&&vault::properties::can_delete_field(fields,&f.key),"canMoveProperty":*writable&&crate::properties::reorder::has_neighbor(fields,i),"canRename":*writable&&!f.read_only,"canAppend":*writable && (f.list || f.values.is_empty()),"canRemoveItem":*writable && f.list && !f.values.is_empty(),"conversionTarget":f.conversion_target(workspace),"property":f.key,"canSearch":*search && vault::properties::searchable(&f.key,None),"line":f.row+1,"selected":selected==Some((i,None)),"list":f.list,"writable":writable,"count":count,"occurrencePage":first/USES,"values":values})
                    }
                    Data::Links(text, links, ..) => {
                        let link = &links[i];
                        let context = vault::OutgoingFilter::new(&query).context_hit(link, text);
                        let uses = start.map(|first| {
                            (first..(first + USES).min(link.count)).filter_map(|j| {
                                let hit = link.location(text, j)?;
                                Some(json!({
                                    "occurrence": j, "embedded":link.embedded(j), "selected":selected==Some((i,Some(j))), "line": hit.row + 1, "before": hit.before,
                                    "matched": hit.matched, "after": hit.after, "matchBytes":hit.match_bytes()
                                }))
                            }).collect::<Vec<_>>()
                        });
                        json!({
                            "index": pos, "label": link.label, "target": link.target,
                            "destination":start.map(|_|desk.outgoing_destination(p.path,&link.target)),
                            "canOpenWeb":desk.outgoing_web_allowed(&link.target),
                            "canFollow": can_follow(&link.target),"selected":selected==Some((i,None)),
                            "contextOccurrence":context,"contextPage":context.map(|j| j / USES),
                            "count": link.count, "embedCount": link.embed_count, "occurrencePage": start.map(|n| n / USES), "uses": uses
                        })
                    }
                }
            });
            let (items, next) = record_page(a, offset, total, rows)?;
            return Ok(Effect::Done(json!({
                "kind": kind, "token": token, "path": p.path, "pinned": p.pinned,
                "folded":heading.map(|_|folded), "headingStyle":heading,
                "sourceOperations": ["go","duplicate","sourceRight","sourceDown","sourceWindow"],
                "sourceOccurrence": match &p.data {
                    Data::Notes(..) => "optional",
                    Data::Properties(..) => "forbidden",
                    Data::Links(..) => "required",
                },
                "canAddProperty":matches!(p.data,Data::Properties(_,_,true)),
                "missingDefinitionCount": match &p.data { Data::Notes(e, _) => Some(e.missing), _ => None },
                "duplicateDefinitionCount": match &p.data { Data::Notes(e, _) => Some(e.duplicates), _ => None },
                "unusedDefinitionCount": match &p.data { Data::Notes(e, _) => Some(e.unused), _ => None },
                "query": (raw.len() <= 8192).then_some(raw.as_ref()),
                "total": total, "matches": count, "page": p.paged.then_some(p.start / p.limit),
                "pages": p.paged.then_some(count.div_ceil(p.limit)), "more": !folded && !p.paged && count > p.start+total,
                "displayStart":p.start,"displayLimit":p.limit,
                "linkScrollY":heading.and_then(|_|p.cursor.map(|c|c.saved_scroll(p.scroll))),
                "selection":selected.and_then(|(id,occurrence)|
                    (0..total).find(|&pos|index(pos)==id).map(|pos|json!({"index":pos,"occurrence":occurrence}))),
                "items": items, "nextOffset": next, "scrollY": -f32::from(p.scroll.offset().y),
                "maxScrollY": f32::from(p.scroll.max_offset().y)
            })));
        }
        if a["path"] != p.path {
            return Err(STALE);
        }
        let op = a["operation"].as_str().ok_or(INVALID)?;
        check_parameters(
            a,
            match op {
                "filter" => &["view", "panel", "query"],
                "navigate" => &["view", "panel", "direction"],
                "pin" | "foldSection" => &["view", "panel", "enabled"],
                "scroll" => &["view", "panel", "pixels"],
                "page" => &["view", "panel", "page"],
                "details" => &["view", "panel", "index", "page"],
                "moveProperty" => &["view", "panel", "index", "to"],
                "moveItem" => &["view", "panel", "index", "occurrence", "to"],
                "removeItem" => &["view", "panel", "index", "occurrence"],
                "collapse" | "renameProperty" | "convertProperty" | "appendValue"
                | "removeProperty" => &["view", "panel", "index"],
                "openWeb" => &[
                    "view",
                    "panel",
                    "index",
                    "target",
                    "reviewedWeb",
                    "paneType",
                ],
                "follow" => &["view", "panel", "index", "target", "beside"],
                "followSplit" | "followBelow" | "followWindow" => {
                    &["view", "panel", "index", "target"]
                }
                "copyResult" => &["view", "panel", "index", "part", "occurrence"],
                "searchProperty" => &["view", "panel", "index", "occurrence"],
                "setChecked" => &["view", "panel", "index", "occurrence", "enabled"],
                "searchTag" => &[
                    "view",
                    "panel",
                    "index",
                    "occurrence",
                    "tagName",
                    "toggle",
                    "exact",
                ],
                "followValue" | "prepareNote" => &[
                    "view",
                    "panel",
                    "index",
                    "occurrence",
                    "destination",
                    "paneType",
                ],
                "select" | "go" | "duplicate" | "editUse" | "sourceRight" | "sourceDown"
                | "sourceWindow" => &["view", "panel", "index", "occurrence"],
                _ => &["view", "panel"],
            },
        )?;
        let num = |key: &str| a[key].as_u64().map(|n| n as usize).ok_or(INVALID);
        match op {
            "addProperty" if matches!(p.data, Data::Properties(_, _, true)) => {
                return Ok(Effect::Property(props::Event::edit(
                    String::new(),
                    vault::properties::Action::Add(vault::properties::Format::Text),
                )));
            }
            "openYaml" if matches!(p.data, Data::Properties(..)) => {
                return Ok(Effect::Property(props::Event::Source(
                    0,
                    crate::search_panel::SearchOpen::Current,
                )));
            }
            "filter" => {
                let query = a["query"]
                    .as_str()
                    .filter(|s| vault::WindowPanel::filter_valid(s))
                    .ok_or(INVALID)?;
                p.input
                    .update(cx, |field, cx| field.set_value(query.to_owned(), w, cx));
                cx.notify();
                return Ok(Effect::Done(dispatched()));
            }
            "scroll" => {
                p.scroll.set_offset(point(
                    px(0.),
                    -px(num("pixels")? as f32).min(p.scroll.max_offset().y),
                ));
                cx.notify();
                return Ok(Effect::Done(dispatched()));
            }
            "pin" => {
                let enabled = a["enabled"].as_bool().ok_or(INVALID)?;
                return Ok(if p.pinned == enabled {
                    Effect::Done(dispatched())
                } else {
                    Effect::Pin(enabled)
                });
            }
            "foldSection" if heading.is_some() => {
                let enabled = a["enabled"].as_bool().ok_or(INVALID)?;
                return Ok(if enabled == folded {
                    Effect::Done(dispatched())
                } else {
                    Effect::Fold(enabled)
                });
            }
            _ if folded => return Err("Expand the outgoing section before using its rows"),
            "navigate" | "clearSelection" => {
                let direction = if op == "clearSelection" {
                    "clear"
                } else {
                    a["direction"].as_str().ok_or(INVALID)?
                };
                let cursor = p.cursor.ok_or(INVALID)?;
                let step = match &p.data {
                    Data::Notes(entries, _) => entries.step(
                        &query, cursor, p.start, p.limit, p.expanded, p.scroll, direction,
                    ),
                    Data::Properties(fields, ..) => props::step(
                        fields, &query, cursor, p.start, p.limit, p.expanded, p.scroll, direction,
                    ),
                    Data::Links(text, rows, indices, ..) => cursor.step(
                        rows, text, &query, indices, p.start, p.limit, p.expanded, p.scroll,
                        direction,
                    ),
                }
                .ok_or(INVALID)?;
                return Ok(Effect::Navigate(step));
            }
            "previous" if p.cursor.is_some() && !p.paged && p.start > 0 => {
                return Ok(Effect::Navigate(link_cursor::Step {
                    start: p.start.saturating_sub(p.limit),
                    expanded: None,
                    selected: None,
                }));
            }
            "more" if !p.paged && count > p.start + total => return Ok(Effect::More),
            "page" if p.paged => {
                let page = num("page")?;
                if page < count.div_ceil(p.limit) {
                    return Ok(Effect::Page(page * p.limit));
                }
                return Err(INVALID);
            }
            _ => {}
        }
        let pos = num("index")?;
        if pos >= total {
            return Err(STALE);
        }
        let i = index(pos);
        let start = start_for(i);
        let page_start = |count: usize| {
            num("page")?
                .checked_mul(USES)
                .filter(|n| *n < count)
                .ok_or(INVALID)
        };
        let occurrence = |first: usize| {
            let j = num("occurrence")?;
            if (first..first + USES).contains(&j) {
                Ok(j)
            } else {
                Err(INVALID)
            }
        };
        match &p.data {
            Data::Notes(entries, _) => {
                let n = &entries.data[i].note;
                if op == "select" {
                    let occurrence = if a.get("occurrence").is_some() {
                        let j = num("occurrence")?;
                        if j >= n.uses.len() {
                            return Err(INVALID);
                        }
                        Some(j)
                    } else {
                        None
                    };
                    return Ok(Effect::Navigate(link_cursor::Step {
                        start: p.start,
                        selected: Some((i, occurrence)),
                        expanded: occurrence.map(|j| (i, j / USES * USES)).or(p.expanded),
                    }));
                }
                Ok(Effect::Note(match op {
                    "details" => NoteAction::Page(i, page_start(n.uses.len())?),
                    "go" if a.get("occurrence").is_none() => {
                        NoteAction::Jump(n.row, n.body.clone(), true)
                    }
                    "duplicate" if a.get("occurrence").is_none() => {
                        NoteAction::Duplicate(n.row, n.body.clone())
                    }
                    "sourceRight" | "sourceDown" | "sourceWindow" => {
                        let place = crate::sidebar::link_menu::source_place(op).ok_or(INVALID)?;
                        let (row, range) = if a.get("occurrence").is_some() {
                            n.uses
                                .get(occurrence(start.unwrap_or(0))?)
                                .ok_or(INVALID)?
                                .clone()
                        } else {
                            (n.row, n.body.clone())
                        };
                        NoteAction::Place(row, range, place)
                    }
                    "copyResult" => {
                        let part = a["part"].as_str().ok_or(INVALID)?;
                        let at = a
                            .get("occurrence")
                            .map(|_| occurrence(start.unwrap_or(0)))
                            .transpose()?;
                        NoteAction::Copy(
                            crate::footnotes::rows::part_range(n, part, at).ok_or(INVALID)?,
                        )
                    }
                    "go" | "editUse" | "duplicate" => {
                        let (row, range) =
                            n.uses.get(occurrence(start.unwrap_or(0))?).ok_or(INVALID)?;
                        if op == "duplicate" {
                            NoteAction::Duplicate(*row, range.clone())
                        } else {
                            NoteAction::Jump(*row, range.clone(), op == "editUse")
                        }
                    }
                    _ => return Err(INVALID),
                }))
            }
            Data::Properties(fields, _, writable) => {
                if op == "removeProperty"
                    && !vault::properties::can_delete_field(fields, &fields[i].key)
                {
                    return Err(INVALID);
                }
                let f = &fields[i];
                let count = props::items(f, &query).count();
                use vault::properties::Action as Op;
                match op {
                    "setChecked" if *writable => {
                        let j = occurrence(start.unwrap_or(0))?;
                        let item = props::items(f, &query).nth(j).ok_or(INVALID)?;
                        let desired = a["enabled"].as_bool().ok_or(INVALID)?;
                        let current = props::checked(&f.values[item]).ok_or(INVALID)?;
                        if current == desired {
                            return Err("Флажок уже в указанном состоянии");
                        }
                        Ok(Effect::Property(props::value_action(f, item)))
                    }
                    "searchTag" | "followValue" | "prepareNote" => {
                        let j = occurrence(start.unwrap_or(0))?;
                        let item = props::items(f, &query).nth(j).ok_or(INVALID)?;
                        let value = &f.values[item];
                        let route = if op == "searchTag" {
                            let name = vault::tags::property_tag(&f.key, &value.text)
                                .filter(|name| {
                                    workspace.search_enabled && a["tagName"].as_str() == Some(*name)
                                })
                                .ok_or(INVALID)?;
                            props::Navigation::Tag {
                                name: name.to_owned(),
                                toggle: a["toggle"] == true,
                                exact: a["exact"] == true,
                            }
                        } else {
                            let link = desk
                                .v
                                .journal_property_link(&workspace.journal, p.path, value)
                                .filter(|l| {
                                    a["destination"] == l.path
                                        && (op == "prepareNote")
                                            == (l.kind == vault::FileKind::MissingNote)
                                })
                                .ok_or(STALE)?;
                            let below = a["paneType"] == "down";
                            let modifiers = crate::navigation::LinkOpen::property_modifiers(
                                link.kind,
                                if below {
                                    Some("split")
                                } else {
                                    a["paneType"].as_str()
                                },
                            )
                            .ok_or(INVALID)?;
                            if ((below || a["paneType"] == "split")
                                && !desk.can_split_document(&link.path))
                                || (a["paneType"] == "window"
                                    && !desk.can_window_document(link.kind, &link.path))
                            {
                                return Err(INVALID);
                            }
                            if op == "prepareNote" {
                                desk.v
                                    .check_missing_property(&workspace.journal, p.path, &link)?;
                            }
                            if below {
                                props::Navigation::Below(link)
                            } else {
                                props::Navigation::Link(link, modifiers)
                            }
                        };
                        Ok(Effect::Property(props::Event::Navigate(route)))
                    }
                    "searchProperty" | "copyResult" => {
                        let item = if a.get("occurrence").is_some() {
                            let j = occurrence(start.unwrap_or(0))?;
                            Some(props::items(f, &query).nth(j).ok_or(INVALID)?)
                        } else {
                            None
                        };
                        let request = if op == "searchProperty" {
                            props::Inspect::Search(i, item)
                        } else if a["part"] == (if item.is_some() { "value" } else { "key" }) {
                            props::Inspect::Copy(i, item)
                        } else {
                            return Err(INVALID);
                        };
                        Ok(Effect::Property(props::Event::Inspect(request)))
                    }
                    "moveProperty" | "moveItem" | "removeProperty" | "removeItem" if *writable => {
                        let item = if matches!(op, "moveItem" | "removeItem") {
                            if !f.list {
                                return Err(INVALID);
                            }
                            let j = occurrence(start.unwrap_or(0))?;
                            Some(props::items(f, &query).nth(j).ok_or(INVALID)?)
                        } else {
                            None
                        };
                        let action = match op {
                            "removeItem" => Op::RemoveItem(item.ok_or(INVALID)?),
                            "removeProperty" => Op::Delete,
                            _ => crate::properties::reorder::movement(fields, i, item, num("to")?)
                                .ok_or(INVALID)?,
                        };
                        Ok(Effect::Property(props::Event::edit(f.key.clone(), action)))
                    }
                    "renameProperty" if *writable => Ok(Effect::Property(props::Event::edit(
                        f.key.clone(),
                        Op::Rename,
                    ))),
                    "convertProperty" if *writable => Ok(Effect::Property(props::Event::edit(
                        f.key.clone(),
                        Op::Convert(f.conversion_target(workspace).ok_or(INVALID)?),
                    ))),
                    "appendValue" if *writable && (f.list || f.values.is_empty()) => Ok(
                        Effect::Property(props::Event::edit(f.key.clone(), Op::Append)),
                    ),
                    "select" => {
                        let occ = if a.get("occurrence").is_some() {
                            let j = num("occurrence")?;
                            if j >= count {
                                return Err(INVALID);
                            }
                            Some(j)
                        } else {
                            None
                        };
                        Ok(Effect::Navigate(link_cursor::Step {
                            start: p.start,
                            selected: Some((i, occ)),
                            expanded: occ.map(|j| (i, j / USES * USES)).or(p.expanded),
                        }))
                    }
                    "details" => Ok(Effect::Property(props::Event::Page(i, page_start(count)?))),
                    "go" | "duplicate" | "sourceRight" | "sourceDown" | "sourceWindow"
                        if a.get("occurrence").is_none() =>
                    {
                        Ok(Effect::Property(props::Event::Source(
                            f.row,
                            source_opening(op)?,
                        )))
                    }
                    "editUse" if *writable => {
                        let j = occurrence(start.unwrap_or(0))?;
                        let item = props::items(f, &query).nth(j).ok_or(INVALID)?;
                        Ok(Effect::Property(props::Event::edit(
                            f.key.clone(),
                            vault::properties::Action::Value(item),
                        )))
                    }
                    _ => Err(INVALID),
                }
            }
            Data::Links(text, rows, ..) => {
                let row = &rows[i];
                match op {
                    "select" => {
                        let occurrence = if a.get("occurrence").is_some() {
                            let j = num("occurrence")?;
                            if j >= row.count {
                                return Err(INVALID);
                            }
                            Some(j)
                        } else {
                            None
                        };
                        Ok(Effect::Navigate(link_cursor::Step {
                            start: p.start,
                            expanded: occurrence.map(|j| (i, j / USES * USES)).or(p.expanded),
                            selected: Some((i, occurrence)),
                        }))
                    }
                    "details" => Ok(Effect::Details(i, Some(page_start(row.count)?))),
                    "collapse" if start.is_some() => Ok(Effect::Details(i, None)),
                    "go" | "duplicate" | "sourceRight" | "sourceDown" | "sourceWindow" => {
                        let opening = source_opening(op)?;
                        Ok(Effect::Hit(
                            row.location(text, occurrence(start.ok_or(INVALID)?)?)
                                .ok_or(INVALID)?,
                            opening,
                        ))
                    }
                    "copyResult" => {
                        let part = a["part"].as_str().ok_or(INVALID)?;
                        let at = if part == "fullMatch" {
                            Some(occurrence(start.ok_or(INVALID)?)?)
                        } else if a.get("occurrence").is_some() {
                            return Err(INVALID);
                        } else {
                            None
                        };
                        crate::sidebar::link_menu::copy(row, text, at, part, cx).ok_or(INVALID)?;
                        Ok(Effect::Done(json!({"state":"copied","part":part})))
                    }
                    "openWeb"
                        if a["target"] == row.target
                            && a["reviewedWeb"] == true
                            && desk.outgoing_web_allowed(&row.target) =>
                    {
                        use crate::search_panel::SearchOpen;
                        let opening = match a["paneType"].as_str() {
                            Some("tab") => SearchOpen::Duplicate,
                            Some("split") => SearchOpen::split(false),
                            Some("down") => SearchOpen::split(true),
                            Some("window") => SearchOpen::WINDOW,
                            _ => return Err(INVALID),
                        };
                        Ok(Effect::Web(row.target.clone(), opening))
                    }
                    "follow" | "followSplit" | "followBelow" | "followWindow"
                        if a["target"] == row.target && can_follow(&row.target) =>
                    {
                        use crate::navigation::LinkOpen;
                        let opening = if op == "followSplit" {
                            LinkOpen::Split
                        } else if op == "followBelow" {
                            LinkOpen::Below
                        } else if op == "followWindow" {
                            LinkOpen::Window
                        } else if a["beside"] == true {
                            LinkOpen::Beside
                        } else {
                            LinkOpen::Current
                        };
                        if opening != LinkOpen::Current
                            && !desk.link_places(p.path, &row.target).allows(opening)
                        {
                            return Err(INVALID);
                        }
                        Ok(Effect::Link(row.target.clone(), opening))
                    }
                    _ => Err(INVALID),
                }
            }
        }
    }
}
mod parts;

pub(crate) fn dispatched() -> Value {
    json!({"dispatched":true})
}

pub(crate) fn source_opening(op: &str) -> Result<crate::search_panel::SearchOpen, &'static str> {
    use crate::search_panel::SearchOpen;
    Ok(match op {
        "go" => SearchOpen::Current,
        "duplicate" => SearchOpen::Duplicate,
        _ => SearchOpen::Place(crate::sidebar::link_menu::source_place(op).ok_or(INVALID)?),
    })
}

fn outgoing_menu(
    desk: &Desk,
    path: &str,
    link: &vault::Outgoing,
    index: usize,
    occurrence: Option<usize>,
) -> Vec<Value> {
    use crate::{
        navigation::LinkOpen,
        sidebar::link_menu::{self, Action},
    };
    let internal = link_menu::internal_target(&link.target);
    let follow = can_follow(&link.target);
    let places = desk.link_places(path, &link.target);
    link_menu::items(desk.appearance.language, internal, desk.outgoing_web_allowed(&link.target), occurrence.is_some())
        .into_iter()
        .map(|entry| {
            let Some((label, action)) = entry else {
                return json!({"kind":"separator"});
            };
            let mut control = json!({"panel":"outgoing", "index":index});
            let mut needs_target = false;
            let available = match action {
                Action::Source(opening) => {
                    use crate::search_panel::SearchOpen;
                    control["operation"] = json!(match opening {
                        SearchOpen::Current => "go",
                        SearchOpen::Duplicate => "duplicate",
                        SearchOpen::Place(place) => link_menu::source_operation(place),
                    });
                    control["occurrence"] = json!(occurrence);
                    true
                }
                Action::Copy(part) => {
                    control["operation"] = json!("copyResult");
                    control["part"] = json!(part);
                    if part == "fullMatch" {
                        control["occurrence"] = json!(occurrence);
                    }
                    match part {
                        "label" => !link.label.is_empty() && !link.label.contains('\0'),
                        "target" => !link.target.is_empty() && !link.target.contains('\0'),
                        _ => true,
                    }
                }
                Action::Web(opening) => {
                    use crate::search_panel::{SearchOpen, SearchPlace};
                    needs_target = true;
                    control["operation"] = json!("openWeb");
                    control["paneType"] = json!(match opening {
                        SearchOpen::Place(SearchPlace::Split { down: true }) => "down",
                        SearchOpen::Place(SearchPlace::Split { down: false }) => "split",
                        SearchOpen::WINDOW => "window",
                        _ => "tab",
                    });
                    true
                }
                Action::Follow(mode) => {
                    // Require the client to review the exact target separately.
                    needs_target = true;
                    control["operation"] = json!(match mode {
                        LinkOpen::Current | LinkOpen::Beside => "follow",
                        LinkOpen::Split => "followSplit",
                        LinkOpen::Below => "followBelow",
                        LinkOpen::Window => "followWindow",
                    });
                    if matches!(mode, LinkOpen::Beside) {
                        control["beside"] = json!(true);
                    }
                    follow && places.allows(mode)
                }
            };
            json!({"kind":"item","label":label,"control":control,
                "requiresTarget":needs_target,"requiresWebReview":matches!(action, Action::Web(_)),"available":available})
        })
        .collect()
}

fn can_follow(target: &str) -> bool {
    !target.is_empty()
        && target.chars().count() <= 32000
        && crate::sidebar::link_menu::internal_target(target)
}

#[cfg(test)]
mod property_index_tests {
    use super::*;

    #[test]
    fn property_report_tracks_index_and_journal_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let original = Arc::new(Vault::open(tmp.path()).unwrap());
        let mut session = Session::default();
        let mut journal = vault::Journal::default();
        let before = session.navigation_epoch(&original, &journal);
        assert_eq!(
            before,
            session.navigation_epoch(&original.clone(), &journal)
        );
        journal.folder = "Дневник".into();
        let moved = session.navigation_epoch(&original, &journal);
        assert_ne!(before, moved);
        std::fs::write(tmp.path().join("Цель.md"), "текст").unwrap();
        let updated = Arc::new(Vault::open(tmp.path()).unwrap());
        assert_ne!(moved, session.navigation_epoch(&updated, &journal));
    }
}
