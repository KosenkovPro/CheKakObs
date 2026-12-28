use super::*;
use crate::mcp_session::{WriteReceipt, check_parameters, digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

impl Desk {
    pub(crate) fn mcp_undo_log(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let read = name == "desktop_undo_log";
        if read && a.get("resultToken").is_some() {
            return WriteReceipt::poll(self.undo_write.as_ref(), a);
        }
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let file = a["file"].as_u64().map(|n| n as usize);
        let fresh = read
            && file.is_none()
            && offset == 0
            && a.get("itemOffset").is_none()
            && a.get("token").is_none();
        let stale = "Journal changed. Refresh desktop_undo_log.";
        let Some(log) = &self.move_log else {
            if !fresh {
                return Err(stale);
            }
            return Ok(
                json!({"phase":if self.undo_write.as_ref().is_some_and(WriteReceipt::pending){"writing"}else{"closed"}}),
            );
        };
        let kind = log.kind;
        let plan = log.plan();
        let state = match &log.result {
            None => "loading",
            Some(Err(_)) => "error",
            Some(Ok(p)) => match p.state {
                UndoState::Complete => "complete",
                UndoState::Interrupted => "interrupted",
                UndoState::Undone => "undone",
            },
        };
        let token =
            digest_hex(&json!([log.id, kind.id(), state, plan.map(|p| &p.revision)]).to_string());
        if !fresh && a["token"] != token {
            return Err(stale);
        }
        let busy = self.mcp_dialog_open()
            || self.jump_busy(cx)
            || self.pending_save.is_some()
            || cx.has_active_drag();
        let can_undo = !busy
            && (kind == Kind::Rename || self.workspace.composer)
            && plan.is_some_and(|p| p.state != UndoState::Undone)
            && !self.tabs.iter().any(|t| t.opening || t.conflict.is_some());
        if read {
            let Some(p) = plan else {
                if file.is_some() || offset != 0 || a.get("itemOffset").is_some() {
                    return Err(stale);
                }
                return Ok(
                    json!({"token":token,"phase":state,"kind":kind.id(),"error":log.result.as_ref().and_then(|r|r.as_ref().err())}),
                );
            };
            if let Some(i) = file {
                if a.get("itemOffset").is_some() || a.get("limit").is_some() {
                    return Err("Use file, token and byte offset only");
                }
                let mut out = composer::versions(p.change(i).ok_or("Unknown file")?, i, offset)?;
                out["token"] = json!(token);
                return Ok(out);
            }
            if offset > total(p) {
                return Err("Offset exceeds journal");
            }
            let records=(offset..total(p)).take(a["limit"].as_u64().unwrap_or(25) as usize).map(|n|{
                if let Some(message)=p.warnings.get(n){return json!({"kind":"warning","message":message})}
                if let Some((from,to))=p.moves.get(n-p.warnings.len()){return json!({"kind":"move","from":from,"to":to})}
                let i=n-file_start(p);
                if let Some(f)=p.files.get(i){
                    return json!({"kind":"file","file":i,"path":f.path,"beforeBytes":f.published.as_ref().map(String::len),
                        "afterBytes":f.original.as_ref().map(String::len)})
                }
                json!({"kind":"originalLinkEdit","detail":p.details[i-p.files.len()]})
            });
            let (items, next) = record_page(a, offset, total(p), records)?;
            return Ok(
                json!({"token":token,"phase":state,"kind":kind.id(),"busy":busy,"canUndo":can_undo,
                "source":p.source,"destination":p.destination,"skippedLinks":p.skipped_links,
                "fileCount":p.files.len(),"moveCount":p.moves.len(),"warningCount":p.warnings.len(),
                "items":items,"total":total(p),"nextOffset":next,"summaryPage":log.page,
                "summaryPages":total(p).div_ceil(PAGE).max(1),
                "changes":log.changes.as_ref().map(|c|c.snapshot(p.change(c.file))),
                "comparison":log.versions.map(|(i,page)|json!({"file":i,"page":page}))}),
            );
        }
        let page = a["page"].as_u64().map(|n| n as usize);
        match a["operation"].as_str() {
            Some("close") => {
                check_parameters(a, &[])?;
                self.move_log = None;
            }
            Some("show") if plan.is_some() => {
                check_parameters(a, &["file", "change", "page"])?;
                if let Some(i) = file {
                    self.show_undo(
                        ReviewAction::Region(
                            i,
                            a["change"].as_u64().unwrap_or(0) as usize,
                            page.unwrap_or(0),
                        ),
                        cx,
                    )?;
                } else {
                    if a.get("change").is_some() {
                        return Err("Specify file");
                    }
                    let n = page.unwrap_or(log.page);
                    if n >= total(plan.unwrap()).div_ceil(PAGE).max(1) {
                        return Err("Unknown summary page");
                    }
                    self.show_undo(ReviewAction::Summary, cx)?;
                    self.move_log.as_mut().ok_or(stale)?.page = n;
                }
            }
            Some("versions") if plan.is_some() => {
                check_parameters(a, &["file", "page"])?;
                self.show_undo(
                    ReviewAction::Part(file.ok_or("Specify file")?, page.unwrap_or(0)),
                    cx,
                )?;
            }
            Some("undo") if can_undo => {
                check_parameters(
                    a,
                    &["kind", "fileCount", "moveCount", "warningCount", "phase"],
                )?;
                let p = plan.ok_or(stale)?;
                if a["kind"] != kind.id()
                    || a["phase"] != state
                    || a["fileCount"] != p.files.len()
                    || a["moveCount"] != p.moves.len()
                    || a["warningCount"] != p.warnings.len()
                {
                    return Err("Confirm exact kind, phase, fileCount, moveCount and warningCount");
                }
                self.undo_from_log(kind, w, cx);
                if self.move_progress.is_none() {
                    return Err("Undo did not start. Refresh desktop_undo_log.");
                }
                self.undo_write = Some(WriteReceipt::start(&token));
                return Ok(json!({"dispatched":true,"resultToken":token}));
            }
            _ => return Err("Action unavailable. Refresh desktop_undo_log."),
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
