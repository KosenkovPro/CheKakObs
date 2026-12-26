use super::*;
use crate::footnotes::rows::{Action as NoteAction, Entries};
use std::sync::Weak;

const STALE: &str = "Reference panel changed. Refresh desktop_references.";
const INVALID: &str = "Unavailable reference operation or item";
const USES: usize = 12;
pub(crate) const WAIT: &str = "Wait for the requested reference panel to refresh";

#[derive(Default)]
pub(crate) struct Session {
    next: u64,
    sources: Vec<(Weak<()>, u64)>,
}

pub(crate) enum Data<'a> {
    Notes(&'a Entries),
    Links(&'a str, &'a [vault::Outgoing], &'a [usize]),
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
    pub data: Data<'a>,
}
pub(crate) enum Effect {
    Done(Value),
    More,
    Page(usize),
    Pin(bool),
    Details(usize, Option<usize>),
    Note(NoteAction),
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
            Data::Links(_, _, indices) => ("outgoing", indices.len()),
        };
        let total = count.saturating_sub(p.start).min(p.limit);
        let index = |i: usize| match &p.data {
            Data::Notes(_) => hits.as_ref().map_or(i, |h| h[i]),
            Data::Links(_, _, indices) => indices[p.start + i],
        };
        let token = digest_hex(
            &json!([
                epoch,
                kind,
                p.path,
                raw.as_ref(),
                p.pinned,
                p.active.map(|id| format!("{id:?}")),
                p.start,
                p.limit,
                p.expanded,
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
                                "occurrence": j, "line": row + 1,
                                "start": span.start, "end": span.end
                            })).collect::<Vec<_>>();
                        json!({
                            "index": pos, "title": entry.title, "inline": n.inline,
                            "line": n.row + 1, "start": n.body.start, "end": n.body.end,
                            "count": n.uses.len(), "occurrencePage": first / USES, "uses": uses
                        })
                    }
                    Data::Links(text, links, _) => {
                        let link = &links[i];
                        let uses = start.map(|first| {
                            (first..(first + USES).min(link.count)).filter_map(|j| {
                                let hit = link.location(text, j)?;
                                Some(json!({
                                    "occurrence": j, "line": hit.row + 1, "before": hit.before,
                                    "matched": hit.matched, "after": hit.after
                                }))
                            }).collect::<Vec<_>>()
                        });
                        json!({
                            "index": pos, "label": link.label, "target": link.target,
                            "canFollow": can_follow(&link.target),
                            "count": link.count, "occurrencePage": start.map(|n| n / USES), "uses": uses
                        })
                    }
                }
            });
            let (items, next) = record_page(a, offset, total, rows)?;
            return Ok(Effect::Done(json!({
                "kind": kind, "token": token, "path": p.path, "pinned": p.pinned,
                "query": (raw.len() <= 8192).then_some(raw.as_ref()),
                "total": total, "matches": count, "page": p.paged.then_some(p.start / p.limit),
                "pages": p.paged.then_some(count.div_ceil(p.limit)), "more": !p.paged && count > total,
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
                "filter" => &["view", "query"],
                "pin" => &["view", "enabled"],
                "scroll" => &["view", "pixels"],
                "page" => &["view", "page"],
                "details" => &["view", "index", "page"],
                "collapse" => &["view", "index"],
                "follow" => &["view", "index", "target", "beside"],
                "go" | "duplicate" | "editUse" => &["view", "index", "occurrence"],
                _ => &["view"],
            },
        )?;
        let num = |key: &str| a[key].as_u64().map(|n| n as usize).ok_or(INVALID);
        match op {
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
            "more" if !p.paged && count > total => return Ok(Effect::More),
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
            Data::Links(text, rows, _) => {
                let row = &rows[i];
                match op {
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
