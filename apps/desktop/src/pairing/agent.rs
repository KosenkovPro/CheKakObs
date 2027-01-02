use super::*;
use crate::mcp_session::record_page;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn pending_info(
    m: &vault::pair::Merge,
    data: &mut Value,
    actions: &mut Vec<&'static str>,
) -> usize {
    let summary = m.pending_summary();
    data["pending"] = json!({
        "hasAncestor":m.has_ancestor(), "localOnly":summary.local_only,
        "peerOnly":summary.peer_only, "uncertain":summary.uncertain,
        "omissions":summary.omissions, "total":summary.total()
    });
    if summary.total() > 0 {
        actions.push("nextPending");
        actions.extend(
            pending_navigation(&summary, m.has_ancestor(), vault::UiLanguage::En)
                .map(|(_, op, _)| op),
        );
    }
    summary.total()
}

const FILTERS: [&str; 11] = [
    "all",
    "conflicts",
    "attachments",
    "issues",
    "selected",
    "interrupted",
    "recheck",
    "manual",
    "paused",
    "moves",
    "undecided",
];
const CHUNK: usize = 16384;
fn chunk(s: &str, page: usize) -> &str {
    &s[s.floor_char_boundary(page * CHUNK)..s.floor_char_boundary((page + 1) * CHUNK)]
}
fn row_actions(r: &vault::pair::Row, review: bool) -> Vec<&'static str> {
    let mut ops = vec![];
    if r.selected_pending_merge() {
        ops.push("reviewPending");
    }
    if r.movement().is_some() {
        ops.push("moveLinks");
    }
    if r.merged().is_some() {
        ops.push("result")
    }
    if !review && r.issue().is_none() {
        ops.extend(["compare", "skip"]);
        if r.can_retry_row() {
            ops.push("retryRow");
        }
        if r.movement().is_some() {
            ops.push("stageMove");
        }
        if r.paused() {
            ops.push("resumeRow");
        } else if r.selected() {
            ops.push("pauseRow");
        }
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
    fn agent_token(
        &self,
        query: &str,
        history_root: Option<&str>,
        composing: bool,
        changes: u8,
        background: bool,
        sync: Option<vault::pair::SyncState>,
    ) -> String {
        let mut state = Sha256::new();
        state.update(
            json!([
                std::process::id(),
                self.generation.0,
                sync,
                background,
                self.monitor.is_some(),
                changes,
                query,
                history_root,
                composing,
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
                self.move_links.is_some(),
                self.merge.is_some(),
                self.history.as_ref().map(|h| h.batches.len())
            ])
            .to_string(),
        );
        // Minimized plans are frozen until restored with a new generation.
        // Status polling should not hash every staged file in the vault.
        if !background && let Some(plan) = &self.plan {
            for row in plan.rows() {
                state.update([
                    row.source().map_or(2, |i| i as u8),
                    row.kept().is_some() as u8,
                    row.merged().is_some() as u8,
                    row.manual() as u8,
                    row.paused() as u8,
                    row.staged_move() as u8,
                    row.retained() as u8,
                    row.needs_recheck() as u8,
                ]);
                if let Some(staged) = row.staged_token() {
                    state.update(staged);
                }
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
            state.update(m.layout());
            state.update(m.revision().to_le_bytes());
            for i in 0..m.sections() {
                state.update([m.choice_code(i)])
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
            .or_else(|| self.background_pair())
            .ok_or("Open pair via desktop_execute")?;
        let write = name == "desktop_pair_control";
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let raw = p.path_query(cx);
        let query = PathQuery::new(&raw);
        let composing = p
            .path_input()
            .is_some_and(|field| field.read(cx).is_composing())
            || p.remote.as_ref().is_some_and(|r| r.composing(cx));
        let changes = p.changes();
        let background = self.pairing.is_none();
        let sync = self.v.sync_state().ok();
        let history_root = p.remote.as_ref().and_then(|r| r.history_root(cx));
        let mut token = p.agent_token(
            &raw,
            history_root.as_deref(),
            composing,
            changes,
            background,
            sync,
        );
        if let Some(remote) = &p.remote {
            token =
                crate::mcp_session::digest_hex(&format!("{token}:{}", remote.form_revision(cx)));
        }
        if (write || a.get("token").is_some() || offset > 0 || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err("Refresh desktop_pair before continuing");
        }
        if write && composing {
            return Err("Finish composing the search first");
        }
        if background && (write || offset > 0 || a.get("itemOffset").is_some()) {
            return Err("Restore with desktop_execute pair and read desktop_pair again");
        }
        let mut actions = vec![];
        let mut records = vec![];
        let mut data = json!({"token":token,"busy":p.busy,"writing":p.writing,"message":p.message,"warning":p.log_warning,"attachments":p.attachments,"folder":p.peer.as_ref().and_then(|v|v.file_name()).and_then(|v|v.to_str())});
        data["transferState"] = json!(sync);
        data["transport"] = json!("localFolders");
        data["gitInstalled"] = json!(vault::pair::webdav::Git::installed());
        data["monitoring"] = json!(p.monitor.is_some() && !p.writing);
        data["refreshRequired"] = json!(changes != 0 && !p.writing);
        data["changedSides"] = json!({
            "local":changes & 1 != 0, "peer":changes & 2 != 0, "uncertain":changes & 4 != 0,
        });
        if background {
            data["mode"] = json!("background");
            data["actions"] = json!([]);
            data["restoreCommand"] = json!("pair");
            return Ok(data);
        }
        let plan = p.plan.as_ref();
        let rows = plan.map(|v| v.rows()).unwrap_or_default();
        let selected = rows.iter().filter(|r| r.selected()).count();
        let deletions = rows.iter().filter(|r| r.deleting()).count();
        if p.can_minimize(cx) {
            actions.push("minimize");
        }
        let mut page = 0;
        let mut pages = 1;
        let mut target = None;
        let mut remote_row = false;
        if p.path_input().is_some() {
            data["query"] = json!(raw);
            data["composing"] = json!(composing);
            actions.push("search");
        }
        if !p.writing && !(p.busy && p.history_page.is_some()) {
            actions.push("back")
        }
        let mode = if let Some(remote) = &p.remote {
            data["transport"] = json!(if remote.hosted {
                "hosted"
            } else if remote.branch.is_some() {
                "git"
            } else if remote.is_s3() {
                "s3"
            } else {
                "webdav"
            });
            if let Some(commit) = remote
                .inventory
                .as_ref()
                .and_then(|i| i.git_commit.as_ref())
            {
                data["commit"] = json!(commit);
            }
            data["marked"] = json!(remote.marked.len());
            let bytes = remote.marked_bytes();
            data["markedBytes"] = json!(bytes);
            data["queueCapacity"] = json!({
                "remainingFiles": vault::pair::webdav::MAX_BATCH.saturating_sub(remote.marked.len()),
                "remainingBytes": vault::pair::webdav::MAX_BYTES.saturating_sub(bytes)
            });
            data["manualCredentials"] = json!(true);
            data["readOnly"] = json!(p.busy || composing);
            if !p.busy && !composing {
                if let Some(t) = &remote.selected {
                    let moving = matches!(t.as_slice(), [_, old] if old.resolution()==Some(vault::pair::webdav::Resolution::Remove));
                    if moving && remote.move_report().is_none() {
                        actions.push("remotePreviewMove");
                    } else if sync.is_some_and(|s| !s.paused)
                        && self.pair_state.is_some_and(|s| !s.paused)
                    {
                        actions.push("remoteConfirm");
                        if moving
                            && remote
                                .inventory
                                .as_ref()
                                .is_some_and(|inv| inv.link_edit_paths().len() > 0)
                        {
                            actions.push("remoteConfirmWithLinks");
                        }
                    }
                } else if let Some(inv) = &remote.inventory {
                    if inv.compared && remote.marked.is_empty() {
                        actions.push("remoteCompare");
                    }
                } else {
                    actions.extend(["remoteList", "remoteCompare"]);
                }
            }
            if p.busy || remote.inventory.is_some() {
                data["contentEncrypted"] = json!(remote.key_id.is_some());
            }
            if p.writing {
                if let Some(job) = &p.progress {
                    let status = job.status();
                    data["progress"] = json!({"done":status.done,"total":status.total,"path":status.path,"stopping":job.stopping()});
                }
                "transferring"
            } else if let Some(t) = &remote.selected {
                use vault::pair::webdav::Resolution;
                if let [item] = t.as_slice() {
                    data["path"] = json!(item.path);
                    if item.resolution() == Some(Resolution::Restore)
                        && let Some(file) = remote
                            .inventory
                            .as_ref()
                            .and_then(|i| i.files.get(&item.path))
                    {
                        data["restoreDirection"] = json!(file.restore_direction());
                        data["comparison"] = json!(file.comparison);
                    }
                }
                data["operation"] = json!(match t.last().and_then(|r| r.resolution()) {
                    Some(Resolution::Remove) if t.len() == 2 => "move",
                    Some(Resolution::Remove) => "remove",
                    Some(Resolution::Restore) => "restore",
                    None => "transfer",
                });
                data["count"] = json!(t.len());
                data["bytes"] = json!(t.iter().map(|item| item.bytes()).sum::<u64>());
                if let [new, old] = t.as_slice()
                    && old.resolution() == Some(Resolution::Remove)
                {
                    data["from"] = json!(old.path);
                    data["to"] = json!(new.path);
                    data["moveCopyVerified"] = json!(new.verified_copy());
                    data["requiresPreview"] = json!(remote.move_report().is_none());
                    if let Some(report) = remote.move_report() {
                        page = p.page;
                        pages = report.entries.len().div_ceil(LINK_ROWS).max(1);
                        data["moveLinks"] = json!({"plannedMoves":report.planned_moves,
                            "scanned":report.scanned,"skipped":report.skipped,"changes":report.changes,
                            "warnings":report.warnings,"omitted":report.omitted,"shown":report.entries.len()});
                        data["eligibleNotes"] = json!(
                            remote
                                .inventory
                                .as_ref()
                                .map(|inv| inv.link_edit_paths().len())
                        );
                        records.extend(
                            report
                                .entries
                                .iter()
                                .skip(page * LINK_ROWS)
                                .take(LINK_ROWS)
                                .map(|row| {
                                    let mut value = json!(row);
                                    let name = if row.moved_note { &new.path } else { &row.path };
                                    value["eligible"] = json!(
                                        remote
                                            .inventory
                                            .as_ref()
                                            .is_some_and(|inv| inv.will_edit(name))
                                    );
                                    value
                                }),
                        );
                    }
                }
                if remote.move_report().is_none() {
                    records.extend(t.iter().map(|item| {
                        let file = remote
                            .inventory
                            .as_ref()
                            .and_then(|inv| inv.files.get(&item.path));
                        let action = match item.resolution() {
                            Some(Resolution::Restore) => "restore",
                            Some(Resolution::Remove) => "remove",
                            None if item.verified_copy() => "verifiedCopy",
                            None if file.is_some_and(|f| f.preserve_as.is_some()) => "preserve",
                            None => "transfer",
                        };
                        json!({"path":item.path,"action":action,"bytes":item.bytes(),
                            "direction":file.and_then(|f| f.direction()),
                            "restoreDirection":file.and_then(|f| f.restore_direction()),
                            "preserveAs":file.and_then(|f| f.preserve_as.as_deref())})
                    }));
                }
                "confirmation"
            } else if let Some(inv) = &remote.inventory {
                page = p.offset / 60;
                pages = inv.files.len().div_ceil(60).max(1);
                data["inventory"] = json!({"compared":inv.compared,"deletedBoth":inv.deleted_both,"rows":inv.files.len(),"folders":inv.folders,"skipped":inv.skipped});
                if history_root.is_some() && !p.busy && !composing {
                    actions.push("remoteDeleted");
                }
                let ready = inv.compared && !p.busy && !composing;
                data["queueEditable"] = json!(ready);
                if ready {
                    if inv
                        .files
                        .values()
                        .any(|f| f.interrupted && f.direction().is_some())
                    {
                        actions.push("remotePending");
                    }
                    if !remote.marked.is_empty() {
                        actions.extend(["remoteClear", "remoteReview"]);
                    }
                }
                let mut can_mark = false;
                for (path, file) in inv.files.iter().skip(p.offset).take(60) {
                    use vault::pair::webdav::Resolution;
                    let restore = inv.resolve_missing(path, Resolution::Restore).is_some();
                    let remove = inv.resolve_missing(path, Resolution::Remove).is_some();
                    let marked = remote.marked.contains(path);
                    let mut ops = Vec::new();
                    if history_root.is_some()
                        && !p.busy
                        && !composing
                        && path.to_ascii_lowercase().ends_with(".md")
                    {
                        ops.push("remoteHistory");
                    }
                    if ready {
                        if file.direction().is_some() {
                            ops.push("remoteTransfer");
                            can_mark |= !marked;
                            ops.push(if marked { "remoteUnmark" } else { "remoteMark" });
                        }
                        if inv.moves.contains_key(path) {
                            ops.push("remoteMove");
                        }
                        if file.preserve_as.is_some() {
                            ops.push("remotePreserve");
                        }
                        if restore {
                            ops.push("remoteRestore");
                        }
                        if remove {
                            ops.push("remoteRemove");
                        }
                    }
                    if write {
                        if a["path"] == path.as_str() && ops.iter().any(|op| a["operation"] == *op)
                        {
                            remote_row = true;
                        }
                    } else {
                        records.push(json!({"path":path,"size":file.size,"localSize":file.local_size,
                            "comparison":file.comparison,"pending":file.interrupted,"marked":marked,
                            "preserveAs":file.preserve_as,"moveTo":inv.moves.get(path),
                            "moveRemovalBlocked":inv.move_removal_blocked(path),
                            "moveCopyVerified":inv.move_copied(path),"restoreDirection":file.restore_direction(),
                            "canRestore":restore,"canRemove":remove,"manualTransfer":file.direction(),
                            "strongValidator":file.etag.is_some(),"actions":ops}));
                    }
                }
                if can_mark {
                    actions.push("remotePage");
                }
                "inventory"
            } else if p.busy {
                "scanning"
            } else {
                "connection"
            }
        } else if p.busy {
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
            let batches = query.batches(h);
            pages = batches.len().max(1);
            data["historyTotal"] = json!(h.batches.len());
            data["historyShown"] = json!(batches.len());
            if let Some(&(index, b)) = batches.get(i) {
                let interrupted = b.interrupted_path.as_deref().filter(|s| query.matches(s));
                data["batch"] = json!({"index":index,"time":b.time(),"outcome":b.outcome(),
                    "planned":b.planned,"done":b.done,"bytes":b.bytes,"interrupted":interrupted,
                    "recorded":b.entries.len()});
                if !write {
                    records.extend(
                        b.entries
                            .iter()
                            .rev()
                            .filter(|e| query.matches(&e.path))
                            .map(|e| json!({"path":e.path,"action":h.label(e)})),
                    )
                }
                if query.empty() {
                    actions.push(if p.clearing {
                        "confirmClear"
                    } else {
                        "clearHistory"
                    });
                }
            }
            "history"
        } else if let Some((path, copies)) = &p.detail {
            data["path"] = json!(path);
            page = p.page;
            if let Some(report) = &p.move_links {
                pages = report.entries.len().div_ceil(LINK_ROWS).max(1);
                let single = report.planned_moves == [0, 0];
                if single {
                    data["moveHint"] = json!(rows[p.index].movement());
                } else {
                    data.as_object_mut().unwrap().remove("path");
                }
                data["links"] = json!({
                    "scanned":report.scanned, "skipped":report.skipped, "changes":report.changes,
                    "warnings":report.warnings, "omitted":report.omitted, "shown":report.entries.len(),
                    "singleMove":single, "plannedMoves":report.planned_moves, "automaticRewrites":false
                });
                records.extend(
                    report
                        .entries
                        .iter()
                        .skip(page * LINK_ROWS)
                        .take(LINK_ROWS)
                        .map(|row| json!(row)),
                );
                if single { "moveLinks" } else { "planLinks" }
            } else if let Some(text) = &p.result {
                pages = text.len().div_ceil(CHUNK).max(1);
                records.push(json!({"text":chunk(text,page)}));
                if let Some(m) = &p.merge {
                    let remaining = pending_info(m, &mut data, &mut actions);
                    data["defaultLocal"] = json!(remaining);
                    actions.push("stage")
                }
                "result"
            } else if let Some(m) = &p.merge {
                let lines = m.section_lines(p.section);
                pages = lines.len().div_ceil(80).max(1);
                let remaining = pending_info(m, &mut data, &mut actions);
                data["merge"] = json!({"blocks":m.sections(),"section":p.section,"fromPeer":m.chosen_count(),
                        "remaining":remaining,"reviewed":p.section.map(|i|m.reviewed(i)),
                        "hasAncestor":m.has_ancestor(),"autoCount":m.auto_count(),
                        "restored":m.restored(),"differsFromPlan":m.differs_from_plan()});
                if m.auto_count() > 0 {
                    actions.push("autoMerge");
                }
                if m.differs_from_plan() {
                    actions.push("restorePlan");
                }
                if m.sections() > 0 {
                    actions.extend(["section", "blockLocal", "blockPeer", "resetBlock"]);
                    if (0..m.sections()).any(|i| m.can_merge_line(i)) {
                        actions.push("blockMergeLine");
                    }
                    if (0..m.sections()).any(|i| m.can_combine(i)) {
                        actions.extend(["blockLocalThenPeer", "blockPeerThenLocal"]);
                    }
                }
                if remaining > 0 {
                    actions.extend(["remainingLocal", "remainingPeer"]);
                }
                if m.can_undo() {
                    actions.push("undoChoice");
                }
                if m.can_redo() {
                    actions.push("redoChoice");
                }
                if p.section.is_some() {
                    actions.push("allLines")
                }
                actions.push("preview");
                if !write {
                    let mut previous = None;
                    records.extend(lines.iter().skip(page * 80).take(80).map(|l| {
                        let proposal = l.block.filter(|_| l.block != previous).and_then(|i|m.inline_preview(i));
                        previous = l.block;
                        json!({
                            "text":l.text, "local":l.right, "peer":l.left, "block":l.block,
                            "fromPeer":l.block.map(|i|m.chosen(i)),
                            "canMergeLine":l.block.map(|i|m.can_merge_line(i)), "mergeLineText":proposal,
                            "canCombine":l.block.map(|i|m.can_combine(i)),
                            "choice":l.block.and_then(|i|m.choice(i)).map(|choice| match choice {
                                BlockChoice::Local => "local",
                                BlockChoice::Disk => "peer",
                                BlockChoice::LocalThenDisk => "localThenPeer",
                                BlockChoice::DiskThenLocal => "peerThenLocal",
                                BlockChoice::Inline => "mergeLine",
                            }),
                            "suggestedPeer":l.block.and_then(|i|m.suggested_peer(i)),
                            "reviewed":l.block.map(|i|m.reviewed(i)),
                            "emptyLocal":l.block.map(|i|m.empty_side(i,false)),
                            "emptyPeer":l.block.map(|i|m.empty_side(i,true))
                        })
                    }));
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
                    Some(Ok(m)) => {
                        data["restored"] = json!(m.restored());
                        actions.push("merge");
                    }
                    Some(Err(e)) => data["mergeError"] = json!(e),
                    None => {}
                }
                "comparison"
            }
        } else {
            if !p.review {
                actions.extend(["chooseFolder", "attachments"]);
                if p.peer.is_none() && !p.choosing {
                    actions.extend(["webdav", "s3", "hosted", "git"]);
                }
                if p.peer.is_some() {
                    actions.push("refresh")
                }
                if p.history.is_some() {
                    actions.push("history")
                }
            }
            if let Some(plan) = plan {
                let visible = p.visible_rows(plan, &query);
                pages = visible.len().div_ceil(60).max(1);
                page = (p.offset / 60).min(pages - 1);
                let matching_selected = visible.iter().filter(|(_, r)| r.selected()).count();
                let matching_paused = visible.iter().filter(|(_, r)| r.paused()).count();
                if plan.has_planned_moves() {
                    actions.push("planLinks");
                }
                if p.review && changes != 0 {
                    actions.push("refresh");
                }
                if plan.can_apply()
                    && changes == 0
                    && (!p.review || sync.is_some_and(|s| !s.paused))
                {
                    actions.push(if p.review { "apply" } else { "review" })
                }
                if !p.review {
                    actions.push("filter");
                    if matching_selected > 0 {
                        actions.push("pauseMatches");
                    }
                    if matching_paused > 0 {
                        actions.push("resumeMatches");
                    }
                    if rows.iter().any(|r| r.retry_candidate()) {
                        actions.push("retries")
                    }
                    if visible.iter().any(|(_, r)| r.retry_candidate()) {
                        actions.push("retryMatches")
                    }
                }
                let pending = plan.selected_pending();
                if pending.total() > 0 {
                    actions.push("showUndecided");
                }
                data["plan"] = json!({"selectedPending":pending,"retries":rows.iter().filter(|r|r.retry_candidate()).count(),
                    "moveCandidates":plan.move_candidates(),
                    "moveBlocked":plan.move_blocked(),
                    "matchingRetries":visible.iter().filter(|(_,r)|r.retry_candidate()).count(),
                    "paused":rows.iter().filter(|r| r.paused()).count(),
                    "matchingSelected":matching_selected,"matchingPaused":matching_paused,
                    "matchingPausedDeletions":visible.iter().filter(|(_,r)| r.paused() && r.would_delete()).count(),
                    "hiddenDeletions":deletions - visible.iter().filter(|(_,r)| r.deleting()).count(),
                    "hiddenSelected":selected - matching_selected,"retained":rows.iter().filter(|r|r.retained()).count(),
                    "recheck":rows.iter().filter(|r|r.needs_recheck()).count(),"absentChoices":p.absent_choices,"selected":selected,"deletions":deletions,"attachmentDeletions":rows.iter().filter(|r|r.attachment() && r.deleting()).count(),"total":rows.len(),"shown":visible.len(),"filter":if p.review{"selected"}else{FILTERS[p.filter]},"equal":plan.equal(),"excluded":plan.excluded(),"excludedFolders":plan.excluded_folders(),"excludedFiles":plan.excluded_files(),"disabledMedia":plan.disabled_media(),"reconciled":plan.reconciled(),"deferred":plan.deferred(),"transferBytes":rows.iter().map(|r|r.transfer_bytes()).sum::<u64>()});
                for &(i, r) in visible.iter().skip(page * 60).take(60) {
                    if write {
                        if a["path"] == r.path() {
                            target = Some(i)
                        }
                    } else {
                        records.push(json!({"path":r.path(),"manual":r.manual(),"retained":r.retained(),
                            "recheck":r.needs_recheck(),"attachment":r.attachment(),"sizes":r.sizes(),"conflict":r.conflict(),"issue":r.issue(),"interrupted":r.interrupted(),"interruptedMerge":r.interrupted_merge(),"resumeFrom":r.resume_from(),"canRetryRow":r.can_retry_row(),"retryCandidate":r.retry_candidate(),"selected":r.selected(),"moveHint":r.movement(),"moveRemovalBlocked":r.move_removal_blocked(),"stagedMove":r.staged_move(),"paused":r.paused(),"pausedDeletion":r.paused() && r.would_delete(),"source":r.source(),"deleting":r.deleting(),"kept":r.kept(),"merged":r.merged().is_some(),"stagedMerge":r.staged_counts().map(|(blocks,remaining)|json!({"blocks":blocks,"remaining":remaining,"pending":r.staged_pending()})),"action":r.action(),"actions":row_actions(r,p.review)}))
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
        if let Some(state) = sync {
            actions.push(if state.paused {
                "resumeTransfers"
            } else {
                "pauseTransfers"
            });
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
        if !actions.contains(&op) && row.is_none() && !remote_row {
            return Err("Use an available action and exact displayed path for row actions");
        }
        let required: &[&str] = match op {
            "remoteList"
            | "remoteCompare"
            | "remotePreviewMove"
            | "remoteConfirm"
            | "remoteConfirmWithLinks" => &["reviewed"],
            "apply" => &["selected", "deletions"],
            "section" | "blockLocal" | "blockPeer" | "blockLocalThenPeer"
            | "blockPeerThenLocal" | "blockMergeLine" | "resetBlock" => &["block"],
            "attachments" => &["enabled"],
            "filter" => &["filter"],
            "search" => &["query"],
            _ if row.is_some() || remote_row => &["path"],
            _ => &[],
        };
        for field in [
            "path",
            "enabled",
            "filter",
            "query",
            "selected",
            "deletions",
            "reviewed",
            "block",
        ] {
            if a.get(field).is_some() != required.contains(&field) {
                return Err("Missing or unrelated operation arguments");
            }
        }
        let p = self.pairing.as_mut().unwrap();
        match op {
            "remoteList"
            | "remoteCompare"
            | "remotePreviewMove"
            | "remoteConfirm"
            | "remoteConfirmWithLinks" => {
                if a["reviewed"] != true {
                    return Err("Review the current remote operation first");
                }
                use super::webdav::Operation;
                let operation = match op {
                    "remoteList" => Operation::List,
                    "remoteCompare" => Operation::Compare,
                    "remotePreviewMove" => Operation::PreviewMove,
                    "remoteConfirmWithLinks" => Operation::ConfirmWithLinks,
                    _ => Operation::Confirm,
                };
                self.scan_webdav(operation, w, cx);
            }
            "pauseTransfers" | "resumeTransfers" => {
                let state = sync
                    .filter(|s| s.paused == (op == "resumeTransfers"))
                    .ok_or("Refresh transfer state")?;
                self.set_pair_pause(state, cx)
                    .map_err(|_| "Refresh transfer state")?;
            }
            "minimize" => self.minimize_pair(w, cx),
            "back" => self.close_pair(w, cx),
            "stop" => p.progress.as_ref().unwrap().stop(),
            "search" => {
                let value = a["query"]
                    .as_str()
                    .filter(|s| s.chars().count() <= 512 && !s.chars().any(char::is_control))
                    .ok_or("Supply a single-line query up to 512 characters")?;
                let field = p.path_input().ok_or("Search unavailable")?;
                field.update(cx, |f, cx| f.set_value(value.to_owned(), w, cx));
                p.offset = 0;
                if p.history_page.is_some() {
                    p.history_page = Some(0);
                }
            }
            "remoteDeleted" => {
                let root = history_root.ok_or("Refresh CheKak Sync inventory")?;
                self.launch_sync_history(root, String::new(), w, cx)
                    .map_err(|_| "Cannot open CheKak Sync deleted notes")?;
            }
            "remoteHistory" => {
                let path = a["path"].as_str().ok_or("Missing path")?;
                let root = history_root.ok_or("Refresh CheKak Sync inventory")?;
                self.launch_sync_history(root, path.to_owned(), w, cx)
                    .map_err(|_| "Cannot open CheKak Sync history")?;
            }
            "remotePage" | "remotePending" | "remoteClear" | "remoteReview" | "remoteMark"
            | "remoteUnmark" | "remoteMove" | "remoteRestore" | "remotePreserve"
            | "remoteRemove" | "remoteTransfer" => {
                self.prepare_remote_review(op, a["path"].as_str(), w, cx)?;
            }
            "webdav" => self.open_webdav(w, cx),
            "git" => self.open_git(w, cx),
            "s3" => self.open_s3(w, cx),
            "hosted" => self.open_hosted(w, cx),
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
            "pauseMatches" | "resumeMatches" => p.pause_matches(op == "pauseMatches", cx),
            "pauseRow" | "resumeRow" => {
                self.pick_pair(row.unwrap(), Pick::Pause(op == "pauseRow"), cx)
            }
            "retries" | "retryMatches" => p.add_retries(op == "retryMatches", cx),
            "previousPage" | "nextPage" => {
                let next = if op == "nextPage" { page + 1 } else { page - 1 };
                if p.history_page.is_some() {
                    p.history_page = Some(next)
                } else if p.detail.is_some()
                    || p.remote.as_ref().and_then(|r| r.move_report()).is_some()
                {
                    p.page = next
                } else {
                    p.offset = next * 60
                }
            }
            "moveLinks" => self.inspect_pair_move(row, cx),
            "planLinks" => self.inspect_pair_move(None, cx),
            "retryRow" => self.pick_pair(row.unwrap(), Pick::Retry, cx),
            "stageMove" => self.pick_pair(row.unwrap(), Pick::Move, cx),
            "showUndecided" => p.show_undecided(w, cx),
            "reviewPending" => self.open_pair_comparison(row.unwrap(), true, cx),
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
            "autoMerge" | "nextPending" | "nextPeerEdit" | "nextUncertain" | "nextOmission"
            | "remainingLocal" | "remainingPeer" | "undoChoice" | "redoChoice" | "restorePlan" => {
                p.merge_action(op);
            }
            "section" | "blockLocal" | "blockPeer" | "blockLocalThenPeer"
            | "blockPeerThenLocal" | "blockMergeLine" | "resetBlock" => {
                let m = p.merge.as_mut().unwrap();
                let block = a["block"].as_u64().ok_or("Expected block")? as usize;
                if block >= m.sections() {
                    return Err("Unknown block");
                }
                if op == "section" {
                    p.section = Some(block);
                    p.page = 0
                } else {
                    let choice = match op {
                        "blockLocal" => Some(BlockChoice::Local),
                        "blockPeer" => Some(BlockChoice::Disk),
                        "blockLocalThenPeer" => Some(BlockChoice::LocalThenDisk),
                        "blockPeerThenLocal" => Some(BlockChoice::DiskThenLocal),
                        "blockMergeLine" => Some(BlockChoice::Inline),
                        "resetBlock" => None,
                        _ => return Err("Unknown block operation"),
                    };
                    if !m.select(block, choice) {
                        return Err("This merge choice is unavailable for the selected block");
                    }
                }
                p.message.clear();
            }
            "preview" => p.preview(),
            "stage" => p.stage(),
            "review" | "apply" => {
                if p.changes() != 0 {
                    return Err("Folders changed. Refresh the pair before continuing");
                }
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
