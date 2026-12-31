use super::*;
use crate::mcp_session::{check_parameters, digest_hex, record_page, references::Session};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Suggestions changed. Read desktop_suggestions again.";
const INVALID: &str = "Unavailable suggestion operation";

pub(crate) struct State<'a> {
    pub tab: &'a Tab,
    pub source: &'a Arc<()>,
    pub panel: Option<&'a Panel>,
    pub writable: bool,
    pub active: Option<EntityId>,
}
pub(crate) enum Request {
    Read(Value),
    Run(Cmd, bool),
}

impl Desk {
    pub(crate) fn suggestion_request(
        &self,
        session: &mut Session,
        state: State<'_>,
        name: &str,
        a: &Value,
    ) -> Result<Request, &'static str> {
        let State {
            tab,
            source,
            panel,
            writable,
            active,
        } = state;
        if tab.conflict.is_some() || panel.is_some_and(|p| !p.matches(self, tab)) {
            return Err(STALE);
        }
        let source_id = session.epoch(source);
        let stamp = panel.map(|p| session.epoch(&p.stamp));
        let result = panel.and_then(|p| p.result.as_ref());
        let batch = panel.and_then(|p| p.batch.as_ref());
        let phase = match (panel, result) {
            _ if batch.is_some() => "review",
            (None, _) => "closed",
            (_, None) => "loading",
            (_, Some(Ok(_))) => "ready",
            (_, Some(Err(_))) => "error",
        };
        let start = panel.map_or(0, |p| p.offset);
        let path = &tab.n.path;
        let revision = &tab.n.rev;
        let heading = crate::tree_style::Style::new(self).describe_heading();
        let folded = panel.is_some_and(|p| p.folded);
        let token = digest_hex(
            &json!([
                "suggestions",
                heading,
                folded,
                source_id,
                stamp,
                phase,
                start,
                path,
                revision,
                writable,
                self.workspace.links,
                self.workspace.search.excluded,
                active.map(|id| format!("{id:?}")),
                a["view"]
            ])
            .to_string(),
        );
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let reading = name == "desktop_suggestions";
        if (!reading || a.get("token").is_some() || offset != 0 || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err(STALE);
        }
        let preview = |hit: &vault::mentions::Mention| {
            self.v
                .mention_preview(&tab.n, hit, self.workspace.links)
                .ok()
        };
        if reading {
            let mut out = json!({"phase":phase,"folded":folded,"headingStyle":heading,"path":path,"revision":revision,"writable":writable,"token":token});
            out["restoringLayout"] = json!(panel.is_some_and(|p| p.restore.is_some()));
            out["restoringSelection"] = json!(panel.is_some_and(|p| p.restoring_selection));
            if let Some(Err(message)) = result {
                out["error"] = json!(message)
            }
            if let Some(Ok(hits)) = result {
                out["skipped"] = json!(hits.skipped);
                out["complete"] = json!(!hits.truncated && hits.skipped == 0);
                out["incompleteHeaders"] = json!(hits.incomplete_headers);
                out["firstIncompletePath"] = json!(hits.first_incomplete);
                out["truncated"] = json!(hits.truncated);
                if let Some(b) = batch {
                    let total = b.indices.len();
                    if offset > total {
                        return Err(STALE);
                    }
                    let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                    let rows = b.indices.iter().enumerate().skip(offset).take(limit).map(|(index, &i)| {
                        let hit = &hits.items[i].1;
                        let span = hit.source_span();
                        json!({"index":index,"page":index/PAGE,"included":b.included[index],"line":hit.row+1,
                            "startByte":span.start,"endByte":span.end,"before":hit.before,
                            "matched":hit.text,"matchedClipped":hit.clipped(),"after":hit.after,
                            "tableCell":hit.in_table(),"replacement":b.replacement(hit)})
                    });
                    let (items, next) = record_page(a, offset, total, rows)?;
                    out["target"] = json!(hits.items[b.index].0);
                    out["items"] = json!(items);
                    out["nextOffset"] = json!(next);
                    out["page"] = json!(b.page());
                    out["cursor"] = json!(b.cursor);
                    let (tables, selected_tables) = b.table_counts(hits);
                    out["tableCount"] = json!(tables);
                    out["selectedTableCount"] = json!(selected_tables);
                    out["outsideTableCount"] = json!(total - tables);
                    out["selectedOutsideTableCount"] = json!(b.selected() - selected_tables);
                    out["selectedCount"] = json!(b.selected());
                    out["pageSelectedCount"] =
                        json!(b.included[b.visible()].iter().filter(|&&v| v).count());
                    out["pages"] = json!(b.pages());
                    out["total"] = json!(total);
                    out["canApply"] =
                        json!(writable && b.format == self.workspace.links && b.selected() > 0);
                    return Ok(Request::Read(out));
                }
                let count = hits.items.len();
                let total = if folded {
                    0
                } else {
                    count.saturating_sub(start).min(PAGE)
                };
                if offset > total {
                    return Err(STALE);
                }
                let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                let rows = (offset..total.min(offset + limit)).map(|pos| {
                    let (target, hit) = &hits.items[start + pos];
                    let replacement = preview(hit);
                    let span = hit.source_span();
                    let choices = hits
                        .alternatives(start + pos)
                        .expect("row from this suggestion list");
                    json!({
                        "index":pos,"target":target,"line":hit.row+1,
                        "startByte":span.start,"endByte":span.end,
                        "alternative":start+pos-choices.start,"alternatives":choices.len(),
                        "firstPage":choices.start/PAGE,"lastPage":(choices.end-1)/PAGE,
                        "before":hit.before,"matched":hit.text,"matchedClipped":hit.clipped(),"tableCell":hit.in_table(),"after":hit.after,
                        "batchCount":hits.repeated(start+pos).map_or(0, |v| v.len()),
                        "canLink":writable&&replacement.is_some(),"replacement":replacement
                    })
                });
                let (items, next) = record_page(a, offset, total, rows)?;
                out["items"] = json!(items);
                out["nextOffset"] = json!(next);
                out["page"] = json!(start / PAGE);
                out["resumeIndex"] = json!(
                    panel
                        .filter(|p| !p.folded)
                        .and_then(|p| p.resume)
                        .map(|i| i - start)
                );
                out["selection"] = json!(panel.and_then(|p| p.selection).map(|i| i - start));
                out["pages"] = json!(count.div_ceil(PAGE));
                out["total"] = json!(total);
                out["matches"] = json!(count);
                out["occurrences"] = json!(hits.occurrences());
            } else if offset != 0 || a.get("itemOffset").is_some() {
                return Err(STALE);
            }
            return Ok(Request::Read(out));
        }
        if a["path"] != *path || a["revision"] != *revision {
            return Err(STALE);
        }
        let op = a["operation"].as_str().ok_or(INVALID)?;
        check_parameters(
            a,
            match op {
                "foldSection" => &["view", "enabled"],
                "page" => &["view", "page"],
                "navigate" => &["view", "direction"],
                "select" => &["view", "index", "target"],
                "go" | "duplicate" | "open" => &["view", "index", "target"],
                "applyBatch" => &["view", "target", "count"],
                "includeBatchItem" => &["view", "index", "enabled"],
                "includeBatchPage" | "includeBatchAll" => &["view", "enabled"],
                "previewBatch" => &["view", "index", "target"],
                "link" => &["view", "index", "target", "replacement"],
                _ => &["view"],
            },
        )?;
        if let (Some(b), Some(p), Some(Ok(hits))) = (batch, panel, result) {
            let cmd = match op {
                "page" => Op::Review(
                    Some(
                        a["page"]
                            .as_u64()
                            .filter(|n| *n < b.pages() as u64)
                            .ok_or(INVALID)? as usize,
                    ),
                    p.stamp(),
                ),
                "cancelBatch" => Op::Review(None, p.stamp()),
                "navigate" => Op::FocusBatch(
                    b.step(a["direction"].as_str().ok_or(INVALID)?)
                        .ok_or(INVALID)?,
                    p.stamp(),
                ),
                "selectBatchTables" => Op::ChooseBatch(BatchChoice::TablesOnly, p.stamp()),
                "selectBatchOutside" => Op::ChooseBatch(BatchChoice::OutsideOnly, p.stamp()),
                "invertBatch" => Op::ChooseBatch(BatchChoice::Invert, p.stamp()),
                "includeBatchItem" | "includeBatchPage" | "includeBatchAll" => {
                    let range = match op {
                        "includeBatchItem" => {
                            let index = a["index"]
                                .as_u64()
                                .filter(|n| *n < b.indices.len() as u64)
                                .ok_or(INVALID)? as usize;
                            index..index + 1
                        }
                        "includeBatchPage" => b.visible(),
                        _ => 0..b.indices.len(),
                    };
                    Op::IncludeBatch(range, a["enabled"].as_bool().ok_or(INVALID)?, p.stamp())
                }
                "applyBatch"
                    if writable
                        && b.format == self.workspace.links
                        && b.selected() > 0
                        && a["count"].as_u64() == Some(b.selected() as u64)
                        && a["target"] == hits.items[b.index].0 =>
                {
                    Op::Link(b.index, p.stamp(), true)
                }
                "close" => Op::Close,
                "search" => Op::Search,
                "foldSection" if a["enabled"] == true => Op::Fold(true),
                _ => return Err(INVALID),
            };
            return Ok(Request::Run(Cmd::Suggest(cmd), false));
        }
        let command = match op {
            "search" if phase != "loading" => Cmd::Suggest(Op::Search),
            "close" if panel.is_some() => Cmd::Suggest(Op::Close),
            "foldSection" if panel.is_some() => {
                Cmd::Suggest(Op::Fold(a["enabled"].as_bool().ok_or(INVALID)?))
            }
            "navigate" => {
                let next = panel
                    .and_then(|p| p.step(a["direction"].as_str()?))
                    .ok_or(INVALID)?;
                Cmd::Suggest(Op::Select(Some(next)))
            }
            "clearSelection" if panel.is_some() => Cmd::Suggest(Op::Select(None)),
            "page" if !folded => {
                let Some(Ok(hits)) = result else {
                    return Err(INVALID);
                };
                let page = a["page"].as_u64().ok_or(INVALID)? as usize;
                if page >= hits.items.len().div_ceil(PAGE) {
                    return Err(INVALID);
                }
                Cmd::Suggest(Op::Page(page * PAGE))
            }
            "select" | "go" | "duplicate" | "open" | "link" | "previewBatch" => {
                let p = panel.ok_or(STALE)?;
                let i = a["index"]
                    .as_u64()
                    .filter(|n| *n < PAGE as u64)
                    .ok_or(INVALID)? as usize
                    + start;
                let (target, hit) = p.pick(i, &p.stamp).ok_or(STALE)?;
                if a["target"] != target {
                    return Err(STALE);
                }
                match op {
                    "select" => Cmd::Suggest(Op::Select(Some(i))),
                    "go" | "duplicate" => Cmd::LinkSource(path.clone(), Arc::new(hit.navigation())),
                    "open" if self.v.contains_note(&target) => Cmd::Open(target),
                    "previewBatch" if writable => Cmd::Suggest(Op::Preview(i, p.stamp())),
                    "link" if writable && preview(&hit).is_some_and(|s| a["replacement"] == s) => {
                        Cmd::Suggest(Op::Link(i, p.stamp(), false))
                    }
                    _ => return Err(INVALID),
                }
            }
            _ => return Err(INVALID),
        };
        Ok(Request::Run(command, op == "duplicate"))
    }

    pub(crate) fn run_main_suggestion(
        &mut self,
        request: Request,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        match request {
            Request::Read(value) => Ok(value),
            Request::Run(cmd, duplicate) => {
                let writing = matches!(&cmd, Cmd::Suggest(Op::Link(..)));
                let result = match cmd {
                    Cmd::Suggest(op) => self.try_suggest(op, w, cx),
                    Cmd::LinkSource(path, hit) if duplicate => {
                        let t = self.link_tab().filter(|t| t.n.path == path).ok_or(STALE)?;
                        let range = hit.selection_in(&t.n.text).ok_or(STALE)?;
                        self.duplicate_range(
                            t.e.entity_id(),
                            t.e.read(cx).committed_text().clone(),
                            range,
                            w,
                            cx,
                        );
                        Ok(())
                    }
                    cmd => {
                        self.action(cmd, w, cx);
                        Ok(())
                    }
                };
                if let Err(message) = &result {
                    self.status = message.clone()
                }
                cx.notify();
                suggestion_reply(
                    result,
                    writing,
                    self.link_tab(),
                    self.sidebar.suggestions.is_some(),
                )
            }
        }
    }
}

pub(crate) fn suggestion_reply(
    result: vault::Result<()>,
    writing: bool,
    t: Option<&Tab>,
    refreshing: bool,
) -> Reply {
    Ok(match result {
        Err(message) => json!({"state":"error","error":message}),
        Ok(()) if writing => {
            json!({"state":"saved","refreshing":refreshing,"revision":t.map(|t|&t.n.rev),"path":t.map(|t|&t.n.path)})
        }
        Ok(()) => json!({"state":"dispatched"}),
    })
}
