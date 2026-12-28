use super::*;
use crate::footnotes::rows::{Action as NoteAction, Entries};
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
}

pub(crate) enum Data<'a> {
    Notes(&'a Entries),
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
    Link(String, bool),
    Hit(vault::SearchHit, bool),
}

impl Session {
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
        lang: vault::UiLanguage,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<Effect, &'static str> {
        let input = p.input.read(cx);
        if input.is_composing() {
            return Err("Finish panel input first");
        }
        let raw = input.value();
        let query = raw.trim().to_lowercase();
        let epoch = self.epoch(p.source);
        let hits = match &p.data {
            Data::Notes(entries) if !query.is_empty() => Some(entries.results(&query)),
            _ => None,
        };
        let (kind, count) = match &p.data {
            Data::Notes(entries) => (
                "footnotes",
                hits.as_ref().map_or(entries.data.len(), |h| h.len()),
            ),
            Data::Properties(_, indices, _) => ("properties", indices.len()),
            Data::Links(_, _, indices, ..) => ("outgoing", indices.len()),
        };
        if a.get("panel").is_some_and(|requested| requested != kind) {
            return Err("Requested reference panel is not visible");
        }
        let (folded, heading) = match &p.data {
            Data::Links(_, _, _, folded, style) => (*folded, Some(style)),
            _ => (false, None),
        };
        let total = if folded { 0 } else { count.saturating_sub(p.start).min(p.limit) };
        let index = |i: usize| match &p.data {
            Data::Notes(_) => hits.as_ref().map_or(p.start + i, |h| h[p.start + i]),
            Data::Properties(_, indices, _) | Data::Links(_, _, indices, ..) => indices[p.start + i],
        };
        let selected = p.cursor.and_then(|c| c.selected);
        let token = digest_hex(
            &json!([
                epoch, folded, heading,
                matches!(p.data, Data::Properties(_, _, true)),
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
        if offset > total
            || ((name != "desktop_references"
                || a.get("token").is_some()
                || offset > 0
                || a.get("itemOffset").is_some())
                && a["token"] != token)
        {
            return Err(STALE);
        }
        let start_for = |i| p.expanded.filter(|&(k, _)| k == i).map(|(_, n)| n);
        if name == "desktop_references" {
            let rows = (offset..total.min(offset + limit)).map(|pos| {
                let i = index(pos);
                let start = start_for(i);
                match &p.data {
                    Data::Notes(entries) => {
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
                            "line": n.row + 1, "start": n.body.start, "end": n.body.end,
                            "count": n.uses.len(), "occurrencePage": first / USES, "uses": uses
                        })
                    }
                    Data::Properties(fields,_,writable)=>{
                        let f=&fields[i];
                        let first=start.unwrap_or(0);
                        let mut count=0;
                        let mut values=Vec::new();
                        for (j,item) in props::items(f,&query).enumerate(){
                            count+=1;
                            if (first..first+USES).contains(&j){
                                let v=&f.values[item];
                                values.push(json!({"occurrence":j,"item":item,"selected":selected==Some((i,Some(j))),"text":&v.text[..v.text.floor_char_boundary(512)],"truncated":v.text.len()>512,"kind":format!("{:?}",v.kind)}));
                            }
                        }
                        json!({"index":pos,"property":f.key,"line":f.row+1,"selected":selected==Some((i,None)),"list":f.list,"writable":writable,"count":count,"occurrencePage":first/USES,"values":values})
                    }
                    Data::Links(text, links, ..) => {
                        let link = &links[i];
                        let uses = start.map(|first| {
                            (first..(first + USES).min(link.count)).filter_map(|j| {
                                let hit = link.location(text, j)?;
                                Some(json!({
                                    "occurrence": j, "selected":selected==Some((i,Some(j))), "line": hit.row + 1, "before": hit.before,
                                    "matched": hit.matched, "after": hit.after
                                }))
                            }).collect::<Vec<_>>()
                        });
                        json!({
                            "index": pos, "label": link.label, "target": link.target,
                            "canFollow": can_follow(&link.target),"selected":selected==Some((i,None)),
                            "count": link.count, "occurrencePage": start.map(|n| n / USES), "uses": uses
                        })
                    }
                }
            });
            let (items, next) = record_page(a, offset, total, rows)?;
            return Ok(Effect::Done(json!({
                "kind": kind, "token": token, "path": p.path, "pinned": p.pinned,
                "folded":heading.map(|_|folded), "headingStyle":heading,
                "canAddProperty":matches!(p.data,Data::Properties(_,_,true)),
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
                "collapse" | "renameProperty" | "convertProperty" | "appendValue" => {
                    &["view", "panel", "index"]
                }
                "follow" => &["view", "panel", "index", "target", "beside"],
                "select" | "go" | "duplicate" | "editUse" => {
                    &["view", "panel", "index", "occurrence"]
                }
                _ => &["view", "panel"],
            },
        )?;
        let num = |key: &str| a[key].as_u64().map(|n| n as usize).ok_or(INVALID);
        match op {
            "addProperty" if matches!(p.data, Data::Properties(_, _, true)) => {
                return Ok(Effect::Property(props::Event::Edit(
                    String::new(),
                    vault::properties::Action::Add(vault::properties::Format::Text),
                )));
            }
            "openYaml" if matches!(p.data, Data::Properties(..)) => {
                return Ok(Effect::Property(props::Event::Source(0, false)));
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
                    Data::Notes(entries) => entries.step(
                        &query, cursor, p.start, p.limit, p.expanded, p.scroll, direction,
                    ),
                    Data::Properties(fields, _, _) => props::step(
                        fields, &query, cursor, p.start, p.limit, p.expanded, p.scroll, direction,
                    ),
                    Data::Links(_, rows, indices, ..) => cursor.step(
                        rows, indices, p.start, p.limit, p.expanded, p.scroll, direction,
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
            Data::Notes(entries) => {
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
                    "go" | "editUse" => {
                        let (row, range) =
                            n.uses.get(occurrence(start.unwrap_or(0))?).ok_or(INVALID)?;
                        NoteAction::Jump(*row, range.clone(), op == "editUse")
                    }
                    _ => return Err(INVALID),
                }))
            }
            Data::Properties(fields, _, writable) => {
                let f = &fields[i];
                let count = props::items(f, &query).count();
                use vault::properties::Action as Op;
                match op {
                    "renameProperty" if *writable => Ok(Effect::Property(props::Event::Edit(
                        f.key.clone(),
                        Op::Rename,
                    ))),
                    "convertProperty" if *writable => Ok(Effect::Property(props::Event::Edit(
                        f.key.clone(),
                        Op::Convert(f.format().ok_or(INVALID)?),
                    ))),
                    "appendValue" if *writable && (f.list || f.values.is_empty()) => Ok(
                        Effect::Property(props::Event::Edit(f.key.clone(), Op::Append)),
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
                    "go" | "duplicate" if a.get("occurrence").is_none() => Ok(Effect::Property(
                        props::Event::Source(f.row, op == "duplicate"),
                    )),
                    "editUse" if *writable => {
                        let j = occurrence(start.unwrap_or(0))?;
                        let item = props::items(f, &query).nth(j).ok_or(INVALID)?;
                        Ok(Effect::Property(props::Event::Edit(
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
                    "go" | "duplicate" => Ok(Effect::Hit(
                        row.location(text, occurrence(start.ok_or(INVALID)?)?)
                            .ok_or(INVALID)?,
                        op == "duplicate",
                    )),
                    "follow" if a["target"] == row.target && can_follow(&row.target) => {
                        Ok(Effect::Link(row.target.clone(), a["beside"] == true))
                    }
                    _ => Err(INVALID),
                }
            }
        }
    }
}
pub(crate) fn dispatched() -> Value {
    json!({"dispatched":true})
}

fn can_follow(target: &str) -> bool {
    !target.is_empty()
        && target.chars().count() <= 32000
        && !vault::launch::is_uri(target)
        && vault::web::address(target).is_err()
}
