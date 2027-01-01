use super::*;
use crate::mcp_session::{digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Rename dialog changed. Refresh desktop_rename.";

impl Rename {
    // All changes must use the window which owns the field's focus and IME.
    fn with_input<T>(
        &self,
        w: &mut Window,
        cx: &mut App,
        edit: impl FnOnce(&Entity<InputState>, &mut Window, &mut App) -> Result<T, &'static str>,
    ) -> Result<T, &'static str> {
        if let Some((child, _, input)) = self.window_title() {
            child
                .update(cx, |_, win, cx| edit(input, win, cx))
                .map_err(|_| STALE)?
        } else {
            edit(&self.input, w, cx)
        }
    }

    fn edit_input(&self, op: &str, a: &Value, w: &mut Window, cx: &mut App) -> Reply {
        self.with_input(w, cx, |input, win, cx| {
            let field = input.read(cx);
            if !field.is_editable() || field.is_composing() {
                return Err("Finish composition before editing the name");
            }
            let before = field.value().to_string();
            match op {
                "focus" => {
                    crate::mcp_find::focus_field(input, a, win, cx)?;
                }
                "replaceSelection" => {
                    let text = a["text"]
                        .as_str()
                        .filter(|s| !s.chars().any(char::is_control))
                        .ok_or("Supply single-line text, or an empty string to delete")?;
                    let range = field.selected_range();
                    let mut expected = before.clone();
                    expected.replace_range(range.clone(), text);
                    if expected.chars().count() > 4096 {
                        return Err("The resulting name exceeds 4096 characters");
                    }
                    input.update(cx, |q, cx| {
                        q.focus(win, cx);
                        if q.selected_range() != range {
                            return Err(STALE);
                        }
                        if before != expected {
                            q.replace(text.to_owned(), win, cx);
                        }
                        if q.value().as_ref() != expected {
                            return Err("The field adjusted the input. Refresh desktop_rename");
                        }
                        Ok(())
                    })?;
                }
                "undoInput" | "redoInput" => {
                    input.update(cx, |q, cx| {
                        if !q.replay_field_step(op == "undoInput", win, cx) {
                            return Err("No local rename history step available");
                        }
                        q.focus(win, cx);
                        Ok(())
                    })?;
                }
                _ => return Err("Unknown field operation"),
            }
            let field = input.read(cx);
            let value = field.value().to_string();
            let (undo, redo) = field.field_history_steps();
            Ok(
                json!({"dispatched":true,"planned":false,"textChanged":before != value,
                "value":value,"fieldSelection":crate::mcp_find::field_selection(field),
                "undo":undo,"redo":redo}),
            )
        })
    }
}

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
        let input = r.active_input().read(cx);
        let value = input.value().to_string();
        let phase = if r.plan.is_some() {
            "review"
        } else if matches!(r.rev, Revision::Planning) {
            "planning"
        } else {
            "input"
        };
        let selection = (phase == "input").then(|| crate::mcp_find::field_selection(input));
        let history = (phase == "input").then(|| input.editor_history());
        let (undo, redo) = history.map_or((0, 0), |(_, u, r)| (u, r));
        // Each planning attempt invalidates prior receipts even if the same
        // destination fails twice with the same number of conflicts.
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
        let bookmark_count = r
            .plan
            .as_ref()
            .map_or(0, |p| self.workspace.planned_bookmarks(p));
        let journal_fields = r
            .plan
            .as_ref()
            .map(|p| self.workspace.journal.planned_fields(p))
            .unwrap_or_default();
        let conflicts = r.move_conflicts(cx);
        let token = digest_hex(
            &json!([
                format!("{:?}", r.active_input().entity_id()),
                r.plan_generation,
                selection,
                history,
                conflicts.len(),
                phase,
                r.source,
                folders,
                bookmark_count,
                r.layouts.bookmark_warning,
                (bookmark_count > 0).then_some((
                    &self.workspace.bookmarks,
                    &self.workspace.targets,
                    &self.workspace.mark_order
                )),
                journal_fields,
                (!journal_fields.is_empty()).then_some(&self.workspace.journal),
                r.layouts.named,
                r.layouts.last,
                r.layouts.recent,
                r.layouts.warning,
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
            let omitted_count: usize = r.omitted.values().map(Vec::len).sum();
            let total = selected
                + omitted_count
                + conflicts.len()
                + warnings
                + moves
                + rules.len()
                + r.layouts.named.len()
                + plan.map_or(0, |p| {
                    p.details().len()
                        + p.files().len()
                        + p.document_links().len()
                        + p.name_matches().len()
                });
            if offset > total {
                return Err("Offset exceeds review length");
            }
            let all = r.exclusions(conflicts::Filter::All, cx);
            let here = r.exclusions(conflicts::Filter::AlreadyHere, cx);
            let summary = |batch: Option<&conflicts::Exclusions>| {
                batch.map(|b| {
                    json!({
                        "roots":b.roots(), "count":b.count, "remaining":selected-b.count
                    })
                })
            };
            let paths = group
                .into_iter()
                .flatten()
                .chain(group.is_none().then_some(&r.source))
                .map(|path| {
                    let count = r.roots.get(path);
                    let can_exclude = phase == "input" && r.roots.len() > 1 && count.is_some();
                    json!({"kind":"selected","path":path,"rootCount":count,
                        "conflictRoot":all.is_some_and(|b| b.contains(path)),
                        "alreadyHereRoot":here.is_some_and(|b| b.contains(path)),
                        "excludeRoot":can_exclude.then_some(path),
                        "excludeCount":count.filter(|_| can_exclude)})
                });
            let rule_count = rules.len();
            let layouts = r
                .layouts
                .named
                .iter()
                .map(|name| json!({"kind":"layout","name":name}));
            let problems = conflicts.iter().enumerate().map(|(index, conflict)| {
                let exclusion = r.exclusion(&conflict.from);
                let alternate = r.duplicate_exclusion(conflict);
                json!({"kind":"conflict","index":index,"page":index/conflicts::CONFLICT_PAGE,
                    "excludeRoot":exclusion.map(|(root,_)|root),"excludeCount":exclusion.map(|(_,count)|count),
                    "otherExcludeRoot":alternate.map(|(root,_)|root),"otherExcludeCount":alternate.map(|(_,count)|count),
                    "problem":conflict,"description":conflict.message(self.appearance.language)})
            });
            let omitted = r.omitted.iter().flat_map(|(root, group)| {
                group.iter().map(move |path| {
                json!({"kind":"excluded","path":path,"restoreRoot":root,"restoreCount":group.len()})
            })
            });
            let records = problems.chain(omitted).chain(paths).chain(rules).chain(layouts).chain(plan.into_iter().flat_map(|p| {
                let changes = p
                    .batch_moves()
                    .chain((p.batch_moves().len() == 0).then(|| (p.from(), p.to())));
                p.warnings()
                    .iter()
                    .map(|message| json!({"kind":"warning","message":message}))
                    .chain(p.document_links().iter().enumerate().map(|(index, link)| {
                        json!({"kind":"documentLink","link":link,
                            "manual":link.target.is_empty() || link.alternative_before.is_some() || link.alternative_after.is_some(),
                            "ambiguous":link.alternative_before.is_some() || link.alternative_after.is_some(),
                            "summaryPage":(p.warnings().len()+index)/PAGE})
                    }))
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
                    .chain(p.name_matches().iter().enumerate().map(|(index, (path, before, after))| {
                        json!({"kind":"nameMatch","path":path,"fileKind":vault::RenamePlan::match_kind(path),"before":before,"after":after,
                            "name":path.rsplit('/').next().unwrap_or(path),
                            "summaryPage":(review::total(p)-p.name_matches().len()+index)/PAGE})
                    }))
            }));
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let (items, next) = record_page(a, offset, total, records.skip(offset).take(limit))?;
            let mut answer = json!({"phase":phase,"token":token,"busy":busy,"inline":r.inline.is_some(),"detachedInput":r.window_title().is_some(),"value":value,
                "fieldSelection":selection,"undo":undo,"redo":redo,
                "selectedRoots":r.roots.len(),
                "selectionPages":r.roots.len().div_ceil(conflicts::ROOTS_PER_PAGE),
                "selectionPage":if group.is_some() && phase == "input" {r.selection_page} else {None},
                "excludedCount":omitted_count,"excludedRoots":r.omitted.len(),
                "excludeConflicts":summary(all),"excludeAlreadyHere":summary(here),
                "conflictCount":conflicts.len(),"conflictPages":conflicts.len().div_ceil(conflicts::CONFLICT_PAGE),
                "conflictPage":(!conflicts.is_empty()).then_some(r.review_page),
                "rejectedWrite":r.rejected_write,
                "canChooseFolder":phase == "input" && r.inline.is_none() && !busy});
            let mut review_fields = json!({"bookmarkCount":bookmark_count,"bookmarkWarning":r.layouts.bookmark_warning,"journalFields":journal_fields,
                "layoutImpact":{"namedCount":r.layouts.named.len(),"last":r.layouts.last,"recent":r.layouts.recent,"warning":r.layouts.warning},
                "clipRuleCount":rule_count,"destinationChanges":folders,"selectedCount":selected,"moveCount":moves,"warningCount":warnings,"nameMatchCount":plan.map_or(0, |p| p.name_matches().len()),"documentLinkCount":plan.map_or(0, |p| p.document_links().len()),"linkCount":plan.map(|p|p.count()),
                "comparison":r.versions.and_then(|(file,page)| {
                    let (_,a,b)=plan?.link_change(file)?;
                    Some(json!({"file":file,"page":page,"pages":a.len().max(b.len()).div_ceil(composer::PART).max(1)}))
                }),"changes":changes,"summaryPage":r.review_page,"summaryPages":plan.map(|p|review::total(p).div_ceil(PAGE).max(1)),
                "affectedFiles":plan.map(|p|p.files().len()),"items":items,"nextOffset":next,"total":total,
                "status":self.status.chars().take(1024).collect::<String>()});
            answer
                .as_object_mut()
                .unwrap()
                .append(review_fields.as_object_mut().unwrap());
            return Ok(answer);
        }
        if busy {
            return Err("Finish input or close the other dialog first");
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        let fields: &[&str] = match op {
            "plan" | "set" => &["destination"],
            "focus" => &["anchor", "head"],
            "replaceSelection" => &["text"],
            "exclude" | "restore" => &["path"],
            "selection" => &["page"],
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
            "focus" | "replaceSelection" | "undoInput" | "redoInput" if phase == "input" => {
                let response = r.edit_input(op, a, w, cx)?;
                if op != "focus" {
                    self.rename.as_mut().ok_or(STALE)?.review_destination = true;
                }
                cx.notify();
                return Ok(response);
            }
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
            "selection" if phase == "input" => {
                let page = a
                    .get("page")
                    .map(|v| v.as_u64().ok_or("Specify a selection page"))
                    .transpose()?
                    .map(|n| n as usize);
                self.show_move_roots(page, cx)?;
            }
            "show" if phase == "input" && !conflicts.is_empty() => {
                if file.is_some() || a.get("change").is_some() {
                    return Err("Supply only the conflict page");
                }
                let page = a["page"].as_u64().ok_or("Specify a conflict page")? as usize;
                self.move_conflict_page(page, cx)?;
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
            "refresh" if phase == "review" => self.refresh_move(w, cx),
            "edit" if phase == "review" => self.edit_move(w, cx),
            "exclude" | "excludeConflicts" | "excludeAlreadyHere" | "restore" | "restoreAll"
                if phase == "input" =>
            {
                use conflicts::SelectionChange;
                let action = match op {
                    "excludeConflicts" => SelectionChange::ExcludeBatch(conflicts::Filter::All),
                    "excludeAlreadyHere" => {
                        SelectionChange::ExcludeBatch(conflicts::Filter::AlreadyHere)
                    }
                    "restoreAll" => SelectionChange::RestoreAll,
                    "restore" => {
                        SelectionChange::Restore(a["path"].as_str().ok_or("Pass restoreRoot")?)
                    }
                    _ => SelectionChange::Exclude(a["path"].as_str().ok_or("Pass excludeRoot")?),
                };
                let count = self.change_move_selection(action, cx)?;
                return Ok(
                    json!({"dispatched":true,"selectedCount":count,"planned":false,"moved":false}),
                );
            }
            "browse" if phase == "input" && r.inline.is_none() => {
                self.browse_destination(w, cx);
                if !self
                    .picker
                    .as_ref()
                    .is_some_and(|p| matches!(p.mode, picker::Mode::Destination { .. }))
                {
                    return Err("Cannot open the destination picker");
                }
                return Ok(json!({"dispatched":true,"folderPicker":true,"forCreation":false}));
            }
            "plan" | "set" if phase == "input" => {
                let dest = a["destination"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
                    .ok_or("Specify a single-line destination")?;
                let r = self.rename.as_mut().ok_or(STALE)?;
                r.review_destination = true;
                r.with_input(w, cx, |field, win, cx| {
                    field.update(cx, |field, cx| {
                        if field.value().as_ref() != dest {
                            field.replace_all(dest.to_owned(), win, cx);
                        }
                        if field.value().as_ref() != dest {
                            return Err(
                                "Destination adjusted. Refresh desktop_rename before planning",
                            );
                        }
                        Ok(())
                    })
                })?;
                if op == "plan" {
                    self.plan_move(w, cx);
                } else {
                    cx.notify();
                    return Ok(json!({"dispatched":true,"value":dest,"planned":false}));
                }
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
