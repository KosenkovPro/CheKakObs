use super::*;
use crate::mcp_session::record_page;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const FILTERS: [&str; 6] = [
    "all",
    "conflicts",
    "attachments",
    "issues",
    "selected",
    "interrupted",
];
const CHUNK: usize = 16384;
fn chunk(s: &str, page: usize) -> &str {
    &s[s.floor_char_boundary(page * CHUNK)..s.floor_char_boundary((page + 1) * CHUNK)]
}
fn row_actions(r: &vault::pair::Row, review: bool) -> Vec<&'static str> {
    let mut ops = vec![];
    if r.merged().is_some() {
        ops.push("result")
    }
    if !review && r.issue().is_none() {
        ops.extend(["compare", "skip"]);
        for (i, size) in r.sizes().iter().enumerate() {
            if r.available(i) {
                ops.push(if size.is_some() {
                    ["local", "peer"][i]
                } else {
                    ["deletePeer", "deleteLocal"][i]
                })
            }
        }
        if r.conflict() && r.sizes().iter().all(Option::is_some) {
            ops.push("both")
        }
    }
    ops
}
impl Panel {
    // Scan contents are immutable within a generation. Include choices outside the displayed page.
    fn agent_token(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut state = Sha256::new();
        state.update(
            json!([
                std::process::id(),
                self.generation.0,
                self.peer.as_ref().map(|p| p.to_string_lossy()),
                self.busy,
                self.choosing,
                self.writing,
                self.attachments,
                self.filter,
                self.offset,
                self.page,
                self.review,
                self.history_page,
                self.clearing,
                self.message,
                self.log_warning,
                self.detail.as_ref().map(|d| &d.0),
                self.section,
                self.result.is_some(),
                self.merge.is_some(),
                self.history.as_ref().map(|h| h.batches.len())
            ])
            .to_string(),
        );
        if let Some(plan) = &self.plan {
            for row in plan.rows() {
                state.update([
                    row.source().map_or(2, |i| i as u8),
                    row.kept().is_some() as u8,
                    row.merged().is_some() as u8,
                ]);
                if let Some(copy) = row.kept() {
                    state.update(Sha256::digest(copy.as_bytes()))
                }
                if let Some(text) = row.merged() {
                    state.update(Sha256::digest(text.as_bytes()))
                }
            }
        }
        if let Some(m) = self
            .merge
            .as_ref()
            .or_else(|| self.prepared.as_ref()?.as_ref().ok())
        {
            for i in 0..m.sections() {
                state.update([m.chosen(i) as u8])
            }
        }
        use std::fmt::Write;
        let mut token = String::with_capacity(64);
        for b in state.finalize() {
            write!(token, "{b:02x}").unwrap();
        }
        token
    }
}
impl Desk {
    pub(crate) fn mcp_pair(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let p = self
            .pairing
            .as_ref()
            .ok_or("Open pair via desktop_execute")?;
        let write = name == "desktop_pair_control";
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let token = p.agent_token();
        if (write || a.get("token").is_some() || offset > 0 || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err("Refresh desktop_pair before continuing");
        }
        let plan = p.plan.as_ref();
        let rows = plan.map(|v| v.rows()).unwrap_or_default();
        let selected = rows.iter().filter(|r| r.selected()).count();
        let deletions = rows.iter().filter(|r| r.deleting()).count();
        let mut actions = vec![];
        let mut records = vec![];
        let mut data = json!({"token":token,"busy":p.busy,"writing":p.writing,"message":p.message,"warning":p.log_warning,"attachments":p.attachments,"folder":p.peer.as_ref().and_then(|v|v.file_name()).and_then(|v|v.to_str())});
        let mut page = 0;
        let mut pages = 1;
        let mut target = None;
        if !p.writing && !(p.busy && p.history_page.is_some()) {
            actions.push("back")
        }
        let mode = if p.busy {
            if let Some(job) = &p.progress {
                let s = job.status();
                let phase = match s.phase {
                    Phase::Opening => "opening",
                    Phase::Comparing => "comparing",
                    Phase::Preparing => "preparing",
                    Phase::Writing => "writing",
                    Phase::Finishing => "finishing",
                };
                if s.phase != Phase::Finishing && !job.stopping() {
                    actions.push("stop")
                }
                data["progress"] = json!({"phase":phase,"done":s.done,"total":s.total,"path":s.path,"stopping":job.stopping(),"committed":s.committed});
                "progress"
            } else if p.choosing {
                "picker"
            } else if p.history_page.is_some() {
                "clearing"
            } else {
                "comparing"
            }
        } else if let (Some(i), Some(h)) = (p.history_page, p.history.as_ref()) {
            page = i;
            pages = h.batches.len().max(1);
            if let Some(b) = h.batches.get(i) {
                data["batch"] = json!({"time":b.time(),"outcome":b.outcome(),"planned":b.planned,"done":b.done,"bytes":b.bytes,"interrupted":b.interrupted_path});
                if !write {
                    records.extend(
                        b.entries
                            .iter()
                            .rev()
                            .map(|e| json!({"path":e.path,"action":h.label(e)})),
                    )
                }
                actions.push(if p.clearing {
                    "confirmClear"
                } else {
                    "clearHistory"
                });
            }
            "history"
        } else if let Some((path, copies)) = &p.detail {
            data["path"] = json!(path);
            page = p.page;
            if let Some(text) = &p.result {
                pages = text.len().div_ceil(CHUNK).max(1);
                records.push(json!({"text":chunk(text,page)}));
                if p.merge.is_some() {
                    actions.push("stage")
                }
                "result"
            } else if let Some(m) = &p.merge {
                let lines = m.section_lines(p.section);
                pages = lines.len().div_ceil(80).max(1);
                data["merge"] =
                    json!({"blocks":m.sections(),"section":p.section,"fromPeer":m.chosen_count()});
                if m.sections() > 0 {
                    actions.extend(["section", "blockLocal", "blockPeer"])
                }
                if p.section.is_some() {
                    actions.push("allLines")
                }
                actions.push("preview");
                if !write {
                    records.extend(lines.iter().skip(page*80).take(80).map(|l|json!({"text":l.text,"local":l.right,"peer":l.left,"block":l.block,"fromPeer":l.block.map(|i|m.chosen(i))})))
                }
                "merge"
            } else {
                pages = copies
                    .iter()
                    .flatten()
                    .map(|s| s.len().div_ceil(CHUNK))
                    .max()
                    .unwrap_or(1)
                    .max(1);
                for (i, t) in copies.iter().enumerate() {
                    records.push(json!({"side":i,"text":t.as_ref().map(|s|chunk(s,page))}))
                }
                match &p.prepared {
                    Some(Ok(_)) => actions.push("merge"),
                    Some(Err(e)) => data["mergeError"] = json!(e),
                    None => {}
                }
                "comparison"
            }
        } else {
            if !p.review {
                actions.extend(["chooseFolder", "attachments"]);
                if p.peer.is_some() {
                    actions.push("refresh")
                }
                if p.history.is_some() {
                    actions.push("history")
                }
            }
            if let Some(plan) = plan {
                let visible = p.visible_rows(plan);
                pages = visible.len().div_ceil(60).max(1);
                page = (p.offset / 60).min(pages - 1);
                if plan.can_apply() {
                    actions.push(if p.review { "apply" } else { "review" })
                }
                if !p.review {
                    actions.push("filter");
                    if rows
                        .iter()
                        .any(|r| r.resume_from().is_some() && !r.selected())
                    {
                        actions.push("retries")
                    }
                }
                data["plan"] = json!({"selected":selected,"deletions":deletions,"total":rows.len(),"shown":visible.len(),"filter":if p.review{"selected"}else{FILTERS[p.filter]},"equal":plan.equal(),"excluded":plan.excluded(),"excludedFolders":plan.excluded_folders(),"reconciled":plan.reconciled(),"deferred":plan.deferred(),"transferBytes":rows.iter().map(|r|r.transfer_bytes()).sum::<u64>()});
                for &(i, r) in visible.iter().skip(page * 60).take(60) {
                    if write {
                        if a["path"] == r.path() {
                            target = Some(i)
                        }
                    } else {
                        records.push(json!({"path":r.path(),"attachment":r.attachment(),"sizes":r.sizes(),"conflict":r.conflict(),"issue":r.issue(),"interrupted":r.interrupted(),"resumeFrom":r.resume_from(),"selected":r.selected(),"source":r.source(),"deleting":r.deleting(),"kept":r.kept(),"merged":r.merged().is_some(),"action":r.action(),"actions":row_actions(r,p.review)}))
                    }
                }
            }
            if p.review { "review" } else { "plan" }
        };
        if !p.clearing {
            if page > 0 {
                actions.push("previousPage")
            }
            if page + 1 < pages {
                actions.push("nextPage")
            }
        }
        if !write {
            let total = records.len();
            let (items, next) = record_page(
                a,
                offset,
                total,
                records.into_iter().skip(offset).take(limit),
            )?;
            data.as_object_mut().unwrap().extend(json!({"mode":mode,"page":page+1,"pages":pages,"actions":actions,"items":items,"nextOffset":next}).as_object().unwrap().clone());
            return Ok(data);
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        let row = target.filter(|&i| row_actions(&rows[i], p.review).contains(&op));
        if !actions.contains(&op) && row.is_none() {
            return Err("Use an available action and exact displayed path for row actions");
        }
        let required: &[&str] = match op {
            "apply" => &["selected", "deletions"],
            "section" | "blockLocal" | "blockPeer" => &["block"],
            "attachments" => &["enabled"],
            "filter" => &["filter"],
            _ if row.is_some() => &["path"],
            _ => &[],
        };
        for field in [
            "path",
            "enabled",
            "filter",
            "selected",
            "deletions",
            "block",
        ] {
            if a.get(field).is_some() != required.contains(&field) {
                return Err("Missing or unrelated operation arguments");
            }
        }
        let p = self.pairing.as_mut().unwrap();
        match op {
            "back" => self.close_pair(w, cx),
            "stop" => p.progress.as_ref().unwrap().stop(),
            "chooseFolder" => self.prompt_pair(cx),
            "refresh" | "attachments" => {
                if op == "attachments" {
                    let enabled = a["enabled"].as_bool().ok_or("Expected enabled")?;
                    if enabled == p.attachments {
                        return Err("Attachment setting unchanged");
                    }
                    p.attachments = enabled;
                }
                if let Some(peer) = p.peer.clone() {
                    self.scan_pair(peer, cx)
                }
            }
            "filter" => {
                p.filter = FILTERS
                    .iter()
                    .position(|v| a["filter"] == *v)
                    .ok_or("Invalid filter")?;
                p.offset = 0;
            }
            "retries" => {
                let added = p.plan.as_mut().unwrap().select_retries();
                p.filter = 5;
                p.offset = 0;
                p.message = format!("Добавлено повторов · {added}");
            }
            "previousPage" | "nextPage" => {
                let next = if op == "nextPage" { page + 1 } else { page - 1 };
                if p.history_page.is_some() {
                    p.history_page = Some(next)
                } else if p.detail.is_some() {
                    p.page = next
                } else {
                    p.offset = next * 60
                }
            }
            "compare" => self.compare_pair(row.unwrap(), cx),
            "skip" | "local" | "peer" | "deleteLocal" | "deletePeer" | "both" => {
                let pick = match op {
                    "both" => Pick::Both,
                    "skip" => Pick::Side(None),
                    "local" | "deletePeer" => Pick::Side(Some(0)),
                    _ => Pick::Side(Some(1)),
                };
                self.pick_pair(row.unwrap(), pick, cx)
            }
            "result" => {
                p.index = row.unwrap();
                let r = &p.plan.as_ref().unwrap().rows()[p.index];
                p.page = 0;
                p.detail = Some((r.path().to_owned(), [None, None]));
                p.result = r.merged().map(str::to_owned);
            }
            "merge" => {
                p.merge = p.prepared.take().unwrap().ok();
                p.page = p.merge_page;
            }
            "allLines" => {
                p.page = p
                    .merge
                    .as_ref()
                    .unwrap()
                    .section_start(p.section.take().unwrap())
                    / 80;
            }
            "section" | "blockLocal" | "blockPeer" => {
                let m = p.merge.as_mut().unwrap();
                let block = a["block"].as_u64().ok_or("Expected block")? as usize;
                if block >= m.sections() {
                    return Err("Unknown block");
                }
                if op == "section" {
                    p.section = Some(block);
                    p.page = 0
                } else if m.chosen(block) != (op == "blockPeer") {
                    m.toggle(block)
                }
                p.message.clear();
            }
            "preview" => p.preview(),
            "stage" => p.stage(),
            "review" | "apply" => {
                if op == "apply" && (a["selected"] != selected || a["deletions"] != deletions) {
                    return Err("Check all reviewed counts before applying");
                }
                self.confirm_pair(w, cx)
            }
            "history" => p.history_page = Some(0),
            "clearHistory" | "confirmClear" => self.clear_pair_history(cx),
            _ => return Err("Unknown pair operation"),
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
