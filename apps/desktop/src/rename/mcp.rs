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
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let continuation = offset != 0 || a.get("itemOffset").is_some() || a.get("token").is_some();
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
            let warnings = plan.map_or(0, |p| p.warnings().len());
            let moves = plan.map_or(0, |p| p.batch_moves().len().max(1));
            let total =
                selected + warnings + moves + rules.len() + plan.map_or(0, |p| p.details().len());
            if offset > total {
                return Err("Offset exceeds review length");
            }
            let paths = group
                .into_iter()
                .flatten()
                .chain(group.is_none().then_some(&r.source))
                .map(|path| json!({"kind":"selected","path":path}));
            let rule_count = rules.len();
            let records = paths.chain(rules).chain(plan.into_iter().flat_map(|p| {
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
            }));
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let (items, next) = record_page(a, offset, total, records.skip(offset).take(limit))?;
            return Ok(
                json!({"phase":phase,"token":token,"busy":busy,"inline":r.inline.is_some(),"value":value,
                "clipRuleCount":rule_count,"destinationChanges":folders,"selectedCount":selected,"moveCount":moves,"warningCount":warnings,"linkCount":plan.map(|p|p.count()),
                "affectedFiles":plan.map(|p|p.files().count()),"items":items,"nextOffset":next,"total":total,
                "status":self.status.chars().take(1024).collect::<String>()}),
            );
        }
        if busy {
            return Err("Finish input or close the other dialog first");
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        let fields: &[&str] = match op {
            "plan" => &["destination"],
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
            }
            _ => return Err("Operation unavailable in this rename phase"),
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
