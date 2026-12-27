use super::*;
use crate::mcp_session::{digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

pub(crate) enum QueryAction {
    Read(Value),
    Reveal(usize),
    Scroll(ScrollHandle, Pixels),
    Page(usize, usize),
    Preview(String, Option<u32>, Weak<()>),
    Open {
        path: String,
        hit: Option<vault::SearchHit>,
        separate: bool,
        version: Weak<()>,
    },
}

impl Desk {
    pub(crate) fn apply_query_action(
        &mut self,
        host: Host,
        action: QueryAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        match action {
            QueryAction::Read(value) => return Ok(value),
            QueryAction::Reveal(_) => return Err("Reveal requires a note"),
            QueryAction::Scroll(scroll, y) => {
                scroll.set_offset(point(px(0.), -y.min(scroll.max_offset().y)))
            }
            QueryAction::Page(id, offset) => self
                .host_queries(host)
                .ok_or("Query closed")?
                .page(id, offset),
            QueryAction::Preview(path, row, version) => {
                let window = matches!(host, Host::Window(_)).then(|| w.window_handle());
                return self.agent_search_preview(
                    path,
                    row,
                    preview::SearchSource::Results(version, window),
                    w,
                    cx,
                );
            }
            QueryAction::Open {
                path,
                hit,
                separate,
                version,
            } => self.query_target(
                host,
                path,
                hit.as_ref().map(|h| h.row),
                separate,
                hit.as_ref(),
                version,
                w,
                cx,
            ),
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}

impl Blocks {
    pub(crate) fn query_request(
        &self,
        desk: &Desk,
        t: &Tab,
        reader: Option<(&[ReadingLine], &Arc<vault::ReadingSources>)>,
        name: &str,
        a: &Value,
        cx: &App,
    ) -> Result<QueryAction, &'static str> {
        let read = name == "desktop_query_blocks";
        let mode = if reader.is_some() { "reading" } else { "live" };
        if reader.is_none() {
            if !desk.workspace.live {
                return Err("Use Reading or Live Preview");
            }
            let (queries, mask) = t.current_queries(cx)?;
            if mask != 0
                && !self
                    .live
                    .as_ref()
                    .is_some_and(|(stamp, m)| stamp.ptr_eq(&Arc::downgrade(&queries)) && mask == *m)
            {
                return Err("Wait for query blocks to refresh");
            }
            if mask == 0 && !self.rows.is_empty() {
                return Err("Wait for query blocks to refresh");
            }
        } else if self.live.is_some() {
            return Err("Wait for reader refresh");
        }
        if !self.rows.is_empty()
            && (self.owner != t.n.path
                || !self.source.ptr_eq(&Arc::downgrade(&desk.v))
                || self.excluded != desk.workspace.search.excluded)
        {
            return Err("Wait for search settings to refresh");
        }
        let mut blocks = Vec::new();
        for (&row, id) in self.rows.iter().take(16) {
            let from = reader
                .and_then(|(rows, _)| rows.get(row)?.origin.as_ref())
                .map_or(t.n.path.as_str(), |origin| origin.path.as_str());
            let slot = match id {
                Err(error) => {
                    blocks.push(json!({"row":row,"from":from,"error":error}));
                    continue;
                }
                Ok(i) => &self.slots[*i],
            };
            if let Some((rows, _)) = reader
                && rows
                    .get(row)
                    .and_then(|line| line.code.as_ref()?.header.as_ref()?.query()?.ok())
                    != Some(slot.query.as_str())
            {
                return Err("Reader query changed");
            }
            let r = slot.result.as_ref();
            let scroll = self.scrolls.get(&row);
            blocks.push(json!({"y":scroll.map(|s|-f32::from(s.offset().y)),"maxY":scroll.map(|s|f32::from(s.max_offset().y)),"row":row,"from":from,"slot":id.as_ref().ok(),"query":slot.query.chars().take(256).collect::<String>(),
                "queryTruncated":slot.query.chars().nth(256).is_some(),"pending":r.is_none(),"error":r.and_then(|r|r.error),
                "files":r.map(|r|r.files),"matches":r.map(|r|r.total),"fileOffset":slot.offset,
                "previous":slot.offset>=SIZE,"next":r.is_some_and(|r|slot.offset+SIZE<r.files)}));
        }
        // Bind commands to this render, including hit revisions and Canvas identities.
        let versions = self
            .slots
            .iter()
            .map(|s| {
                digest_hex(&format!(
                    "{:p}/{}/{:?}",
                    Arc::as_ptr(&s.version),
                    s.query,
                    s.result.as_ref().map(|r| &r.groups)
                ))
            })
            .collect::<Vec<_>>();
        let token = digest_hex(&format!(
            "{:?}/{mode}/{:?}/{:p}/{}/{versions:?}/{}",
            t.e.entity_id(),
            reader.map(|(_, sources)| Arc::as_ptr(sources)),
            Arc::as_ptr(&self.generation),
            digest_hex(&t.e.read(cx).value()),
            json!(blocks)
        ));
        if a.get("token").is_some() && a["token"] != token {
            return Err("Search changed. Refresh desktop_query_blocks");
        }
        if read && a.get("row").is_none() {
            if ["offset", "limit", "itemOffset"]
                .iter()
                .any(|k| a.get(*k).is_some())
            {
                return Err("Choose a query row first");
            }
            return Ok(QueryAction::Read(
                json!({"note":t.n.path,"mode":mode,"token":token,"blocks":blocks,"truncated":self.rows.len()>16,"queryLimit":LIMIT,"pageSize":SIZE}),
            ));
        }
        if a["token"] != token {
            return Err("Supply token from desktop_query_blocks");
        }
        let row = a["row"].as_u64().ok_or("Missing row")? as usize;
        let block = blocks
            .into_iter()
            .find(|b| b["row"] == row)
            .ok_or("Query unavailable")?;
        if let Some((_, sources)) = reader
            && !desk.current_link_origin(
                &t.n.path,
                block["from"].as_str().ok_or("Missing origin")?,
                sources,
                cx,
            )
        {
            return Err("Embedded note changed");
        }
        let op = a["operation"].as_str().unwrap_or_default();
        if op != "open" && a.get("separate").is_some() {
            return Err("Only open accepts separate");
        }
        if !matches!(op, "open" | "preview")
            && ["path", "group", "hit"].iter().any(|k| a.get(*k).is_some())
        {
            return Err("Target requires open or preview");
        }
        if op != "scroll" && a.get("y").is_some() {
            return Err("Only scroll accepts y");
        }
        if !read && op == "reveal" {
            return Ok(QueryAction::Reveal(row));
        }
        let id = *self.rows[&row]
            .as_ref()
            .map_err(|_| "Invalid query block")?;
        let slot = &self.slots[id];
        let r = slot.result.as_ref().ok_or("Wait for results")?;
        if read {
            let offset = a["offset"].as_u64().unwrap_or(0) as usize;
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let groups=r.groups.iter().enumerate().skip(offset).take(limit).map(|(i,g)|{
                let hits=g.lines.iter().enumerate().map(|(k,h)|{
                    let canvas=match &h.canvas{
                        Some(vault::CanvasMatch::Node(id))=>json!({"node":id}),
                        Some(vault::CanvasMatch::Edge(id))=>json!({"edge":id}),
                        None=>Value::Null
                    };
                    json!({"hit":k,"row":h.row,"before":h.before,"matched":h.matched,"after":h.after,"canvas":canvas})
                }).collect::<Vec<_>>();
                json!({"group":i,"path":g.path,"canPreview":desk.workspace.page_preview && desk.v.can_preview(&g.path),"count":g.count,"moreLines":g.more_lines,"hits":hits})
            });
            let (items, next) = record_page(a, offset, r.groups.len(), groups)?;
            return Ok(QueryAction::Read(
                json!({"token":token,"block":block,"query":slot.query,"items":items,"nextOffset":next,"total":r.groups.len()}),
            ));
        }
        match op {
            "scroll" => {
                let scroll = self
                    .scrolls
                    .get(&row)
                    .ok_or("Scroll requires Live Preview")?;
                let y = a["y"].as_u64().ok_or("Missing y")?;
                Ok(QueryAction::Scroll(scroll.clone(), px(y as f32)))
            }
            "refresh" => Ok(QueryAction::Page(id, slot.offset)),
            "previous" if slot.offset >= SIZE => Ok(QueryAction::Page(id, slot.offset - SIZE)),
            "next" if slot.offset + SIZE < r.files => Ok(QueryAction::Page(id, slot.offset + SIZE)),
            "open" | "preview" => {
                let i = a["group"].as_u64().ok_or("Missing group")? as usize;
                let group = r
                    .groups
                    .get(i)
                    .filter(|g| a["path"] == g.path)
                    .ok_or("Check group and path")?;
                let hit = match a["hit"].as_u64() {
                    Some(k) => Some(group.lines.get(k as usize).ok_or("Unknown hit")?.clone()),
                    None => None,
                };
                if op == "preview" {
                    return Ok(QueryAction::Preview(
                        group.path.clone(),
                        hit.map(|h| h.row),
                        Arc::downgrade(&slot.version),
                    ));
                }
                Ok(QueryAction::Open {
                    path: group.path.clone(),
                    hit,
                    separate: a["separate"] == true,
                    version: Arc::downgrade(&slot.version),
                })
            }
            _ => Err("Query action unavailable"),
        }
    }
}
