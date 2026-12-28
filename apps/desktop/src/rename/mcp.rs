use super::*;
use crate::mcp_session::{digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Rename dialog changed. Refresh desktop_rename.";

impl Desk {
    pub(crate) fn mcp_rename(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let read = name == "desktop_rename";
        if read && a.get("resultToken").is_some() {
            return mcp_session::WriteReceipt::poll(self.rename_write.as_ref(), a);
        }
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let file = a["file"].as_u64().map(|n| n as usize);
        let continuation = file.is_some()
            || offset != 0
            || a.get("itemOffset").is_some()
            || a.get("token").is_some();
        let Some(r) = &self.rename else {
            if !read || continuation {
                return Err(STALE);
            }
            return Ok(
                json!({"phase":if self.move_progress.is_some(){"writing"}else{"closed"},
                "status":self.status.chars().take(1024).collect::<String>()}),
            );
        };
        let input = r.input.read(cx);
        let value = input.value().to_string();
        let phase = if r.plan.is_some() {
            "review"
        } else if matches!(r.rev, Revision::Planning) {
            "planning"
        } else {
            "input"
        };
        // Only preview_move installs a plan. Replanning the very same path
        // issues a fresh generation even when the displayed text is identical.
        let folders = r
            .plan
            .as_ref()
            .map(|plan| {
                self.workspace
                    .destination_changes(plan)
                    .into_iter()
                    .map(|(kind, from, to)| json!({"key":kind.key(),"from":from,"to":to}))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let rules = r
            .plan
            .iter()
            .flat_map(|plan| {
                self.workspace
                    .clip_rules
                    .iter()
                    .filter_map(move |(site, rule)| {
                        let target = rule.planned(plan)?;
                        Some(json!({"kind":"clipRule","site":site,"from":rule,"to":target}))
                    })
            })
            .collect::<Vec<_>>();
        let token = digest_hex(
            &json!([
                format!("{:?}", r.input.entity_id()),
                r.plan_generation,
                phase,
                r.source,
                folders,
                r.layouts.named, r.layouts.last, r.layouts.recent, r.layouts.warning,
                rules,
                value
            ])
            .to_string(),
        );
        if (!read || continuation) && a["token"] != token {
            return Err(STALE);
        }
        let busy = input.is_composing()
            || self.mcp_other_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag();
        if read {
            let group = r.group.as_ref();
            let selected = group.map_or(1, BTreeSet::len);
            let plan = r.plan.as_ref();
            if let Some(file) = file {
                if a.get("limit").is_some() || a.get("itemOffset").is_some() {
                    return Err("Supply only token, file and offset for exact revisions");
                }
                let pair = plan
                    .and_then(|p| review::pair(p, file))
                    .ok_or("Unknown rewrite file")?;
                let mut result = composer::versions(pair, file, offset)?;
                result["token"] = json!(token);
                result["phase"] = json!(phase);
                return Ok(result);
            }
            let changes = r
                .changes
                .as_ref()
                .zip(plan)
                .map(|(c, p)| c.snapshot(review::pair(p, c.file)));
            let warnings = plan.map_or(0, |p| p.warnings().len());
            let moves = plan.map_or(0, |p| p.batch_moves().len().max(1));
            let total = selected
                + warnings
                + moves
                + rules.len()
                + r.layouts.named.len()
                + plan.map_or(0, |p| p.details().len() + p.files().len());
            if offset > total {
                return Err("Offset exceeds review length");
            }
            let paths = group
                .into_iter()
                .flatten()
                .chain(group.is_none().then_some(&r.source))
                .map(|path| json!({"kind":"selected","path":path}));
            let rule_count = rules.len();
            let layouts = r.layouts.named.iter().map(|name| json!({"kind":"layout","name":name}));
            let records = paths.chain(rules).chain(layouts).chain(plan.into_iter().flat_map(|p| {
                let changes = p
                    .batch_moves()
                    .chain((p.batch_moves().len() == 0).then(|| (p.from(), p.to())));
                p.warnings()
                    .iter()
                    .map(|message| json!({"kind":"warning","message":message}))
                    .chain(changes.map(|(from, to)| json!({"kind":"move","from":from,"to":to})))
                    .chain(
                        p.details()
                            .iter()
                            .map(|text| json!({"kind":"link","detail":text})),
                    )
                    .chain(p.files().enumerate().map(|(file, (path, count))| {
                        json!({
                            "kind":"file","file":file,"path":path,"linkCount":count
                        })
                    }))
            }));
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let (items, next) = record_page(a, offset, total, records.skip(offset).take(limit))?;
            return Ok(
                json!({"phase":phase,"token":token,"busy":busy,"inline":r.inline.is_some(),"value":value,
                "layoutImpact":{"namedCount":r.layouts.named.len(),"last":r.layouts.last,"recent":r.layouts.recent,"warning":r.layouts.warning},
                "clipRuleCount":rule_count,"destinationChanges":folders,"selectedCount":selected,"moveCount":moves,"warningCount":warnings,"linkCount":plan.map(|p|p.count()),
                "comparison":r.versions.and_then(|(file,page)| {
                    let (_,a,b)=plan?.link_change(file)?;
                    Some(json!({"file":file,"page":page,"pages":a.len().max(b.len()).div_ceil(composer::PART).max(1)}))
                }),"changes":changes,"summaryPage":r.review_page,"summaryPages":plan.map(|p|review::total(p).div_ceil(PAGE).max(1)),
                "affectedFiles":plan.map(|p|p.files().len()),"items":items,"nextOffset":next,"total":total,
                "status":self.status.chars().take(1024).collect::<String>()}),
            );
        }
        if busy {
            return Err("Finish input or close the other dialog first");
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        let fields: &[&str] = match op {
            "plan" => &["destination"],
            "show" => &["file", "change", "page"],
            "versions" => &["file", "page"],
            "apply" => &["warningCount", "policy"],
            _ => &[],
        };
        if !a.as_object().is_some_and(|obj| {
            obj.keys().all(|k| {
                matches!(k.as_str(), "token" | "operation") || fields.contains(&k.as_str())
            })
        }) {
            return Err("Unexpected rename argument");
        }
        match op {
            "cancel" => {
                self.rename = None;
                self.focus_document(w, cx);
                self.status = "Переименование отменено".into();
            }
            "versions" if phase == "review" => {
                self.show_rename_versions(
                    file.ok_or("Specify file")?,
                    a["page"].as_u64().unwrap_or(0) as usize,
                    cx,
                )?;
            }
            "show" if phase == "review" => {
                if file.is_none() && a.get("change").is_some() {
                    return Err("Specify file for change navigation");
                }
                let page = a["page"]
                    .as_u64()
                    .map(|n| n as usize)
                    .unwrap_or(if file.is_some() { 0 } else { r.review_page });
                let change = a["change"].as_u64().unwrap_or(0) as usize;
                self.show_rename_change(file, change, page, cx)?;
            }
            "edit" if phase == "review" => self.edit_move(w, cx),
            "plan" if phase == "input" => {
                let dest = a["destination"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
                    .ok_or("Specify a single-line destination")?;
                let r = self.rename.as_mut().ok_or(STALE)?;
                r.review_destination = true;
                r.input
                    .update(cx, |field, cx| field.set_value(dest.to_owned(), w, cx));
                self.plan_move(w, cx);
            }
            "apply" if phase == "review" => {
                let plan = r.plan.as_ref().ok_or(STALE)?;
                if a["warningCount"].as_u64() != Some(plan.warnings().len() as u64) {
                    return Err("Review the current warnings before applying");
                }
                let policy = match a["policy"].as_str() {
                    Some("once") => LinkPolicy::Once,
                    Some("always") => LinkPolicy::Always,
                    Some("skip") => LinkPolicy::Skip,
                    _ => return Err("Specify link update policy"),
                };
                self.commit_move(policy, w, cx);
                if self.move_progress.is_none() {
                    return Err("Move did not start. Refresh desktop_rename");
                }
                self.rename_write = Some(mcp_session::WriteReceipt::start(&token));
                return Ok(json!({"dispatched":true,"resultToken":token}));
            }
            _ => return Err("Operation unavailable in this rename phase"),
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
