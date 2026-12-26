use super::*;
use crate::mcp_session::{check_parameters, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Conflict changed. Refresh desktop_conflicts.";
const INVALID: &str = "Operation unavailable in this conflict phase";

impl Desk {
    pub(crate) fn mcp_conflicts(
        &mut self,
        session: &mut recovery_panel::RecoverySession,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let op = if name == "desktop_conflicts" {
            ""
        } else {
            if self.mcp_background_busy()
                || self.rename.is_some()
                || self.deleting.is_some()
                || self.history.is_some()
                || self.drafts.is_some()
                || self.trash.is_some()
                || self.q.read(cx).is_composing()
                || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
                || cx.has_active_drag()
                || self
                    .review
                    .as_ref()
                    .is_some_and(|r| r.saving || r.history.is_some())
            {
                return Err("Finish current operation first");
            }
            let op = a["operation"].as_str().ok_or(INVALID)?;
            check_parameters(
                a,
                match op {
                    "compare" => &["mode"],
                    "page" => &["page"],
                    "choose" => &["block", "side"],
                    _ => &[],
                },
            )?;
            op
        };
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(80) as usize;
        if op == "inspect" || op.is_empty() && (a["list"] == true || self.review.is_none()) {
            let rows:Vec<_>=self.tabs.iter().filter(|t|t.conflict.is_some()).map(|t|json!({
 "path":t.n.path,"revision":t.n.rev,"owner":format!("{:?}",t.e.entity_id()),"detached":t.popout.is_some(),"conflict":t.conflict
 })).collect();
            let stamp = self
                .review
                .as_ref()
                .map_or(&self.vault_session, |r| &r.request);
            let token = session
                .snapshot(stamp, json!(["conflictList", rows]), a)
                .map_err(|_| STALE)?;
            if op == "inspect" {
                let tab = self
                    .tabs
                    .iter()
                    .find(|t| t.conflict.is_some() && !t.opening && a["path"] == t.n.path)
                    .ok_or(STALE)?;
                let id = tab.e.entity_id();
                self.review_action(Action::Show(id), w, cx);
                if !self.review.as_ref().is_some_and(|r| r.id == id) {
                    return Err(STALE);
                }
                return Ok(json!({"operation":op,"path":a["path"]}));
            }
            let total = rows.len();
            if offset > total {
                return Err("Invalid conflict offset");
            }
            let (items, next) =
                record_page(a, offset, total, rows.into_iter().skip(offset).take(limit))?;
            return Ok(
                json!({"phase":"list","token":token,"items":items,"total":total,"nextOffset":next}),
            );
        }
        let r = self.review.as_ref().ok_or(STALE)?;
        if r.history.is_some() {
            return Err("Use desktop_recovery for archive reviews");
        }
        let tab = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == r.id)
            .ok_or(STALE)?;
        let path = &tab.n.path;
        let current = tab.conflict.is_some()
            && !tab.opening
            && r.data.as_ref().is_some_and(|d| {
                d.base.path == *path
                    && d.base.rev == tab.n.rev
                    && tab.e.read(cx).value().as_ref() == d.local.as_ref()
            });
        let mode = match r.mode {
            Mode::DiskLocal => "diskLocal",
            Mode::ThreeWay => "threeWay",
            Mode::BaseDisk => "baseDisk",
            Mode::BaseLocal => "baseLocal",
        };
        let phase = if r.saving {
            "writing"
        } else if r.written {
            "written"
        } else if r.preparing {
            "preparing"
        } else if r.preview.is_some() {
            "preview"
        } else if r.data.is_some() {
            "compare"
        } else {
            "loading"
        };
        let token = session
            .snapshot(
                &r.request,
                json!(["conflict", path, phase, mode, r.page, r.notice, current]),
                a,
            )
            .map_err(|_| STALE)?;
        let pages = if r.preview.is_some() {
            r.preview_pages.len()
        } else {
            r.data.as_ref().map_or(0, |d| d.pages.len())
        };
        let selectable = matches!(r.mode, Mode::DiskLocal | Mode::ThreeWay);
        if op.is_empty() {
            let mut out = json!({"phase":phase,"token":token,"path":path,"mode":mode,"page":r.page,"pages":pages,"localCurrent":current,"notice":r.notice});
            if let Some(d) = &r.data {
                out["comparison"] = json!({"baseRevision":d.base.rev,"diskRevision":d.disk.as_ref().ok(),"diskFormat":d.disk_format.as_ref().ok(),"diskError":d.disk_format.as_ref().err().map(ToString::to_string),"added":d.diff.added,"removed":d.diff.removed,"remaining":d.diff.remaining(),"selectedDisk":d.diff.chosen()});
                if let Some(text) = &r.preview {
                    let from = r.preview_pages[r.page].byte;
                    let to = r
                        .preview_pages
                        .get(r.page + 1)
                        .map_or(text.len(), |s| s.byte);
                    out["text"] = json!(&text[from..to]);
                } else {
                    let total = fragments(&d.diff, &d.pages, r.page).count();
                    if offset > total {
                        return Err("Invalid fragment offset");
                    }
                    let rows=fragments(&d.diff,&d.pages,r.page).skip(offset).take(limit).map(|(line,from,to)|{
 let block=line.block.filter(|_|selectable);
 json!({"left":line.left,"right":line.right,"text":&line.text[from..to],"continued":from>0,"more":to<line.text.len(),"block":block.map(|i|i+1),"side":block.map(|i|if d.diff.pending(i){"pending"}else if d.diff.from_disk(i){"disk"}else{"local"})})
 });
                    let (items, next) = record_page(a, offset, total, rows)?;
                    out["items"] = json!(items);
                    out["total"] = json!(total);
                    out["nextOffset"] = json!(next);
                }
            }
            return Ok(out);
        }
        if a["path"] != *path {
            return Err(STALE);
        }
        let action = match op {
            "close" => Action::Close,
            "refresh" if tab.conflict.is_some() => Action::Refresh,
            _ if !current => return Err(STALE),
            "page" if matches!(phase, "compare" | "preview") => Action::Page(
                a["page"]
                    .as_u64()
                    .map(|n| n as usize)
                    .filter(|n| *n < pages)
                    .ok_or(INVALID)?,
            ),
            "back" if matches!(phase, "preview" | "preparing") => Action::Back,
            "merge" if phase == "preview" => Action::Merge,
            _ if phase == "compare" => {
                let d = r.data.as_ref().ok_or(STALE)?;
                match op {
                    "compare" => Action::Compare(match a["mode"].as_str() {
                        Some("baseLocal") => Mode::BaseLocal,
                        Some("baseDisk") if d.disk_format.is_ok() => Mode::BaseDisk,
                        Some("diskLocal") if d.disk_format.is_ok() => Mode::DiskLocal,
                        Some("threeWay") if d.disk_format.is_ok() => Mode::ThreeWay,
                        _ => return Err(INVALID),
                    }),
                    "choose" if selectable && d.disk_format.is_ok() => {
                        let i = a["block"]
                            .as_u64()
                            .and_then(|n| n.checked_sub(1))
                            .ok_or(INVALID)? as usize;
                        if !fragments(&d.diff, &d.pages, r.page)
                            .any(|(line, _, _)| line.block == Some(i))
                        {
                            return Err(INVALID);
                        }
                        match a["side"].as_str() {
                            Some("local") => Action::KeepLocal(i),
                            Some("disk") if d.diff.from_disk(i) => {
                                return Ok(json!({"operation":op,"changed":false}));
                            }
                            Some("disk") => Action::Toggle(i),
                            _ => return Err(INVALID),
                        }
                    }
                    "nextConflict" if d.diff.remaining() > 0 => Action::NextConflict,
                    "preview"
                        if selectable
                            && d.disk.is_ok()
                            && d.diff.chosen() > 0
                            && d.diff.remaining() == 0 =>
                    {
                        Action::Preview
                    }
                    "keepBoth" if d.diff.chosen() == 0 && d.diff.remaining() == 0 => {
                        self.keep_both(w, cx);
                        return self.conflict_write_reply(op);
                    }
                    _ => return Err(INVALID),
                }
            }
            _ => return Err(INVALID),
        };
        self.review_action(action, w, cx);
        if op == "merge" {
            return self.conflict_write_reply(op);
        }
        Ok(json!({"operation":op}))
    }
    fn conflict_write_reply(&self, op: &str) -> Reply {
        if !self.review.as_ref().is_some_and(|r| r.saving) {
            return Err("Copy not started. Refresh desktop_conflicts.");
        }
        Ok(json!({"operation":op,"phase":"writing"}))
    }
}
