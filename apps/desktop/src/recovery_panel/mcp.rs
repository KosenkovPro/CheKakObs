use super::*;
use crate::mcp_session::{digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

fn disk_state(state: &vault::DraftDiskState) -> &'static str {
    match state {
        vault::DraftDiskState::Same => "same",
        vault::DraftDiskState::Different => "different",
        vault::DraftDiskState::NotIndexed => "notIndexed",
        vault::DraftDiskState::Unavailable => "unavailable",
    }
}

const STALE: &str = "Recovery panel changed. Refresh desktop_recovery.";
const INVALID: &str = "Operation unavailable in this recovery phase";

#[derive(Default)]
pub(crate) struct RecoverySession {
    // Never hold a strong reference to a worker cancellation token.
    stamp: std::sync::Weak<()>,
    epoch: u64,
    writes: u64,
    reviewed_expiry: usize,
    reviewed_trash: usize,
    last_write: Option<(std::sync::Weak<()>, String, Receipt)>,
}

impl RecoverySession {
    pub(crate) fn snapshot(
        &mut self,
        stamp: &Arc<()>,
        state: Value,
        a: &Value,
    ) -> Result<String, &'static str> {
        let next = Arc::downgrade(stamp);
        if !self.stamp.ptr_eq(&next) {
            self.epoch += 1;
            self.reviewed_expiry = 0;
            self.reviewed_trash = 0;
            self.stamp = next;
        }
        let token = digest_hex(&json!([self.epoch, state]).to_string());
        if (a.get("operation").is_some()
            || a.get("token").is_some()
            || a["offset"].as_u64().unwrap_or(0) != 0
            || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err(STALE);
        }
        Ok(token)
    }

    pub(crate) fn expiry_reviewed(&self, plan: &vault::HistoryPlan) -> bool {
        !plan.entries().is_empty() && self.reviewed_expiry == plan.entries().len()
    }

    pub(crate) fn expiry_page(
        &mut self,
        plan: &vault::HistoryPlan,
        eligible: bool,
        token: &str,
        a: &Value,
    ) -> Reply {
        let path = plan.path();
        let entries = plan.entries();
        let total = entries.len();
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        if offset > self.reviewed_expiry || offset > total || a.get("itemOffset").is_some() {
            return Err("Read expiry pages in order using nextOffset");
        }
        let rows = entries.iter().enumerate().skip(offset).take(limit).map(|(index, entry)|
                        json!({"index":index,"modified":entry.local_time(),"bytes":entry.bytes}));
        let (rows, next) = record_page(a, offset, total, rows)?;
        self.reviewed_expiry = self.reviewed_expiry.max(offset + rows.len());
        Ok(
            json!({"panel":"history","phase":"expiry","token":token,"path":path,"revision":plan.revision(),
                        "retention":plan.retention(),"total":total,"bytes":plan.bytes(),"items":rows,
                        "nextOffset":next,"reviewed":self.reviewed_expiry,"permanent":true,
                        "canApply":eligible && self.reviewed_expiry == total}),
        )
    }

    pub(crate) fn handle(
        &mut self,
        d: &mut Desk,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        let poll = a.get("writeId");
        if let Some(id) = poll
            && (!matches!(name, "desktop_recovery" | "desktop_conflicts")
                || !a.as_object().is_some_and(|obj| obj.len() == 1)
                || !self.last_write.as_ref().is_some_and(|(owner, ticket, _)| {
                    owner.ptr_eq(&Arc::downgrade(&d.vault_session)) && id == ticket
                }))
        {
            return Err("Recovery result unavailable for this session");
        }
        let writing = name == "desktop_recovery_control"
            && matches!(
                a["operation"].as_str(),
                Some(
                    "restore"
                        | "restoreAs"
                        | "copy"
                        | "copyAs"
                        | "applyExpiry"
                        | "recoverExpiry"
                        | "confirmAttachmentCopy"
                        | "confirmAttachmentTrash"
                        | "confirmTreeCopy"
                        | "confirmNoteTrash"
                        | "confirmTreeTrash"
                        | "confirmFolderTrash"
                )
            )
            || name == "desktop_conflict_control"
                && matches!(a["operation"].as_str(), Some("keepBoth" | "merge"));
        // The panel may close when the newly-created file opens. Hold only the
        // result of this client's own operation and never expose another vault.
        let receipt = writing.then(|| Receipt {
            batch_media: a["operation"] == "confirmTreeTrash",
            batch_trash: matches!(
                a["operation"].as_str(),
                Some("confirmNoteTrash" | "confirmTreeTrash" | "confirmFolderTrash")
            ),
            archived: a["operation"] == "confirmAttachmentTrash",
            ..Default::default()
        });
        d.recovery_receipt = receipt.clone();
        let reply = if poll.is_some() {
            Ok(json!({}))
        } else if matches!(name, "desktop_conflicts" | "desktop_conflict_control") {
            d.mcp_conflicts(self, name, a, w, cx)
        } else {
            if a.get("view").is_some() {
                d.window_history_mcp(self, name, a, w, cx)
            } else {
                self.dispatch(d, name, a, w, cx)
            }
        };
        d.recovery_receipt = None;
        let mut reply = reply?;
        if let Some(receipt) = receipt {
            self.writes += 1;
            let ticket = digest_hex(
                &json!([self.writes, self.epoch, a["token"], a["operation"]]).to_string(),
            );
            self.last_write = Some((Arc::downgrade(&d.vault_session), ticket, receipt));
        }
        if let Some((owner, id, receipt)) = &self.last_write {
            if owner.ptr_eq(&Arc::downgrade(&d.vault_session)) {
                reply["lastWrite"] = match receipt.result.get() {
                    None => json!({"id":id,"state":"writing"}),
                    Some(Ok(count)) if receipt.batch_trash => {
                        json!({"id":id,"state":if receipt.batch_media {"archived"} else {"trashed"},"count":count.parse::<usize>().ok()})
                    }
                    Some(Ok(path)) if receipt.archived => {
                        json!({"id":id,"state":"archived","path":path})
                    }
                    Some(Ok(path)) => json!({"id":id,"state":"saved","path":path,
                        "trashRecordRemoved":receipt.trash_removed.get()}),
                    Some(Err(message)) => json!({"id":id,"state":"error","error":message}),
                };
            } else {
                self.last_write = None;
            }
        }
        Ok(reply)
    }
    pub(crate) fn archive_restore(
        &mut self,
        d: &mut Desk,
        preview: Arc<vault::RecoveryPreview>,
        target: ArchiveTarget,
        token: &str,
        cx: &mut Context<Desk>,
    ) -> Reply {
        d.check_recovery_write().map_err(|_| "Recovery busy")?;
        let receipt = Receipt::default();
        d.recovery_receipt = Some(receipt.clone());
        let job = d.start_recovery(move |v| target.restore(v, &preview), cx);
        d.recovery_receipt = None;
        job.map_err(|_| "Cannot start recovery")?.detach();
        self.writes += 1;
        let id = digest_hex(&format!("archive/{token}/{}", self.writes));
        self.last_write = Some((Arc::downgrade(&d.vault_session), id.clone(), receipt));
        Ok(json!({"lastWrite":{"id":id,"state":"writing"}}))
    }
    fn dispatch(
        &mut self,
        d: &mut Desk,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        let op = if name == "desktop_recovery" {
            ""
        } else {
            if d.mcp_background_busy()
                || d.rename.is_some()
                || d.q.read(cx).is_composing()
                || d.tabs.iter().any(|t| t.e.read(cx).is_composing())
                || cx.has_active_drag()
            {
                return Err("Finish current operation first");
            }
            let op = a["operation"].as_str().ok_or(INVALID)?;
            let extra = match op {
                "filter" | "findText" => Some("query"),
                "selectMatch" => Some("index"),
                "inspect" | "focus" | "compare" | "setBase" | "jumpDate" => Some("index"),
                "selectBlock" => Some("block"),
                "confirmNoteTrash" | "confirmTreeTrash" | "confirmFolderTrash" => {
                    Some("confirmCount")
                }
                "page" => Some("page"),
                "scroll" => Some("pixels"),
                "setDestination"
                | "copyAs"
                | "restoreAs"
                | "copyText"
                | "copy"
                | "restore"
                | "confirmDelete"
                | "confirmAttachmentCopy"
                | "confirmAttachmentTrash"
                | "attachmentUsage"
                | "selectAttachmentUsage"
                | "confirmTreeCopy"
                | "applyExpiry"
                | "recoverExpiry" => Some("path"),
                _ => None,
            };
            if !a.as_object().is_some_and(|obj| {
                obj.keys().all(|k| {
                    matches!(k.as_str(), "token" | "operation")
                        || Some(k.as_str()) == extra
                        || matches!(op, "setDestination" | "copyAs" | "restoreAs")
                            && k == "destination"
                        || op == "restoreAs" && k == "removeFromTrash"
                        || op == "copyText"
                            && matches!(k.as_str(), "textSource" | "block" | "overwriteClipboard")
                        || op == "compare" && k == "otherIndex"
                        || op == "selectAttachmentUsage" && k == "index"
                        || op == "scroll" && k == "axis"
                        || op == "applyExpiry" && k == "confirmCount"
                })
            }) {
                return Err("Unexpected recovery argument");
            }
            op
        };
        if matches!(op, "openDraftNotice" | "dismissDraftNotice") {
            let token = a["token"].as_str().ok_or(INVALID)?;
            if !d.handle_draft_notice(token, op == "openDraftNotice", w, cx) {
                return Err("Draft notice unavailable. Refresh desktop_state.");
            }
            return Ok(json!({"dispatched":true,"opened":op=="openDraftNotice"}));
        }
        if d.review.is_some() {
            return d.mcp_history_preview(self, op, a, w, cx);
        }
        if let Some(request) = &d.deleting {
            let (path, revision, stamp) = (&request.path, &request.revision, &request.stamp);
            if let Some(batch) = request.batch() {
                let (panel, confirm) = if batch.folder {
                    ("folderTrash", "confirmFolderTrash")
                } else if batch.mixed {
                    ("treeTrash", "confirmTreeTrash")
                } else {
                    ("noteTrash", "confirmNoteTrash")
                };
                let plan = batch.plan.as_ref().and_then(|p| p.as_ref().ok());
                let error = batch.plan.as_ref().and_then(|p| p.as_ref().err());
                let valid = request.current(d, cx);
                let phase = if error.is_some() {
                    "error"
                } else if plan.is_some() {
                    "confirm"
                } else {
                    "loading"
                };
                let total = plan.map_or(0, |p| p.entries().len());
                let token =
                    self.snapshot(stamp, json!([panel, revision, phase, total, valid]), a)?;
                return match op {
                    "" => {
                        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
                        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                        if offset > total
                            || offset > self.reviewed_trash
                            || a.get("itemOffset").is_some()
                        {
                            return Err("Read all selected files in order using nextOffset");
                        }
                        let rows = plan.into_iter().flat_map(|p|p.entries()).skip(offset).take(limit)
                            .map(|(path,rev,bytes,media)| json!({"path":path,"directory":path.ends_with('/'),"revision":rev,"bytes":bytes,"recovery":if batch.folder {"folderTrash"} else if media {"fileRecovery"} else {"trash"}}));
                        let (items, next) = record_page(a, offset, total, rows)?;
                        self.reviewed_trash = self.reviewed_trash.max(offset + items.len());
                        Ok(
                            json!({"panel":panel,"phase":phase,"token":token,"revision":revision,
                            "total":total,"items":items,"nextOffset":next,"error":error,"reviewed":self.reviewed_trash,
                            "confirm":(valid && self.reviewed_trash==total).then_some(confirm)}),
                        )
                    }
                    "close" => {
                        d.deleting = None;
                        d.focus_document(w, cx);
                        cx.notify();
                        Ok(json!({"dispatched":true}))
                    }
                    operation
                        if operation == confirm
                            && valid
                            && self.reviewed_trash == total
                            && a["confirmCount"] == total =>
                    {
                        if !d.confirm_note_trash(w, cx) {
                            return Err("Batch removal did not start");
                        }
                        Ok(json!({"dispatched":true}))
                    }
                    _ => Err(INVALID),
                };
            }
            if let Some(tree) = request.tree_copy() {
                let plan = tree.plan.as_ref().and_then(|p| p.as_ref().ok());
                let error = tree.plan.as_ref().and_then(|p| p.as_ref().err());
                let valid = request.current(d, cx);
                let phase = if tree.plan.is_none() {
                    "loading"
                } else if error.is_some() {
                    "error"
                } else {
                    "confirm"
                };
                let to = plan.map(|p| p.destination());
                let token =
                    self.snapshot(stamp, json!(["treeCopy", revision, phase, to, valid]), a)?;
                return match op {
                    "" => {
                        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
                        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                        let total = plan.map_or(0, |p| p.entries().len());
                        if offset > total {
                            return Err("Invalid copy offset");
                        }
                        let rows = plan.into_iter().flat_map(|p| p.entries()).skip(offset).take(limit)
                            .map(|(source, relative, hash)| json!({"source":source,"relative":relative,
                                "folder":hash.is_empty(),"blake3":(!hash.is_empty()).then_some(hash)}));
                        let (items, next) = record_page(a, offset, total, rows)?;
                        Ok(
                            json!({"panel":"treeCopy","phase":phase,"token":token,"path":to,
                            "revision":revision,"files":plan.map(|p|p.files()),"bytes":plan.map(|p|p.bytes()),
                            "sourceCount":plan.map(|p|p.sources().len()),"total":total,"items":items,"nextOffset":next,
                            "error":error,"confirm":valid.then_some("confirmTreeCopy")}),
                        )
                    }
                    "close" => {
                        d.deleting = None;
                        d.focus_document(w, cx);
                        cx.notify();
                        Ok(json!({"dispatched":true}))
                    }
                    "confirmTreeCopy" if valid && a["path"].as_str() == to => {
                        if !d.confirm_note_trash(w, cx) {
                            return Err("Tree copy did not start");
                        }
                        Ok(json!({"dispatched":true}))
                    }
                    _ => Err(INVALID),
                };
            }
            if let Some(media) = request.attachment() {
                let plan = media.plan.as_ref().and_then(|p| p.as_ref().ok());
                let error = media.plan.as_ref().and_then(|p| p.as_ref().err());
                let valid = request.current(d, cx);
                let phase = if media.scanning {
                    "scanning"
                } else if media.plan.is_none() {
                    "loading"
                } else if error.is_some() {
                    "error"
                } else {
                    "confirm"
                };
                let operation = if media.duplicate {
                    "confirmAttachmentCopy"
                } else {
                    "confirmAttachmentTrash"
                };
                let to = plan.and_then(|p| p.destination());
                let token = self.snapshot(
                    stamp,
                    json!(["attachment", path, revision, phase, operation, to, valid]),
                    a,
                )?;
                return match op {
                    "" => {
                        let usage = media.usage.as_deref();
                        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
                        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                        let total = usage.map_or(0, |u| u.rows.len());
                        if offset > total {
                            return Err("Invalid usage offset");
                        }
                        let rows = usage
                            .into_iter()
                            .flat_map(|u| &u.rows)
                            .skip(offset)
                            .take(limit)
                            .map(|row| json!(row));
                        let (items, next) = record_page(a, offset, total, rows)?;
                        Ok(
                            json!({"panel":"attachment","phase":phase,"token":token,"path":path,
                            "revision":plan.map(|p|p.revision()),"bytes":plan.map(|p|p.bytes()),"destination":to,
                            "error":error,"duplicate":media.duplicate,"confirm":valid.then_some(operation),
                            "canInspectUsage":valid && !media.duplicate,
                            "usage":usage.map(|u| json!({"scanned":u.scanned,"skipped":u.skipped,
                                "direct":u.direct,"ambiguous":u.ambiguous,"redirected":u.redirected,
                                "selected":(total > 0).then_some(media.selected)})),
                            "items":items,"total":total,"nextOffset":next}),
                        )
                    }
                    "attachmentUsage" | "selectAttachmentUsage"
                        if valid && !media.duplicate && a["path"] == *path =>
                    {
                        let index = if op == "selectAttachmentUsage" {
                            Some(a["index"].as_u64().ok_or(INVALID)? as usize)
                        } else {
                            None
                        };
                        if !d.attachment_usage_action(index, cx) {
                            return Err(STALE);
                        }
                        Ok(json!({"dispatched":true}))
                    }
                    "close" => {
                        d.deleting = None;
                        d.focus_document(w, cx);
                        cx.notify();
                        Ok(json!({"dispatched":true}))
                    }
                    _ if valid && op == operation && a["path"] == *path => {
                        if !d.confirm_note_trash(w, cx) {
                            return Err("Attachment write did not start");
                        }
                        Ok(json!({"dispatched":true}))
                    }
                    _ => Err(INVALID),
                };
            }
            let valid = request.current(d, cx) && !d.v.changed(path, revision);
            let detached = request.window.is_some();
            let token = self.snapshot(stamp, json!(["delete", path, revision, valid]), a)?;
            match op {
                "" => {
                    return Ok(
                        json!({"panel":"delete","phase":"confirm","path":path,"revision":revision,"token":token,"canDelete":valid,"detachedSource":detached}),
                    );
                }
                "close" => {
                    d.deleting = None;
                    if !detached {
                        d.focus_document(w, cx);
                    }
                    cx.notify();
                }
                "confirmDelete" if valid && a["path"] == *path => {
                    let target = path.clone();
                    let reviewed = revision.clone();
                    if !d.confirm_note_trash(w, cx) {
                        return Err("Delete did not complete. Inspect desktop_state");
                    }
                    return Ok(json!({"trashed":true,"path":target,"revision":reviewed,
                        "pathStillIndexed":d.v.contains_note(&target)}));
                }
                _ => return Err(INVALID),
            }
            return Ok(json!({"dispatched":true}));
        }
        if d.sidebar_visible() {
            if d.trash.is_some() {
                return self.list::<vault::Deleted>(d, op, a, w, cx);
            }
            if d.drafts.is_some() {
                return self.list::<Snapshot>(d, op, a, w, cx);
            }
            if d.history_visible() {
                let mut reply = self.history(d, op, a, w, cx)?;
                if op.is_empty() {
                    reply["companion"] = json!(d.sidebar.secondary_history);
                }
                return Ok(reply);
            }
        }
        if !op.is_empty()
            || a.get("token").is_some()
            || a["offset"].as_u64().unwrap_or_default() > 0
            || a.get("itemOffset").is_some()
        {
            return Err(STALE);
        }
        Ok(
            json!({"phase":if d.recovery_in_progress(){"writing"}else{"closed"},"status":d.status.chars().take(1024).collect::<String>()}),
        )
    }

    fn history(
        &mut self,
        d: &mut Desk,
        op: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        let items = d.history.as_ref().ok_or(STALE)?;
        let (id, path, revision) = d
            .sidebar
            .history_owner
            .as_ref()
            .ok_or("Select a note first")?;
        if !d
            .visible_note()
            .is_some_and(|t| t.e.entity_id() == *id && t.n.path == *path && t.n.rev == *revision)
        {
            return Err("Wait for History");
        }
        let pending = d.sidebar.history_request.is_some() || d.move_progress.is_some();
        let interrupted = d.sidebar.interrupted.as_ref() == Some(path);
        let local = d.selected_link(false).is_none();
        let cleanup_ready = d.history_cleanup_ready(cx);
        let preview = cleanup_ready
            && !pending
            && !interrupted
            && !items.is_empty()
            && d.workspace.retention != vault::Retention::Unlimited;
        let token = self.snapshot(
            &d.sidebar.history_stamp,
            json!([
                "history",
                d.sidebar.secondary_history,
                path,
                revision,
                pending,
                items.len(),
                d.sidebar.history_base,
                d.sidebar.history_dates.open,
                d.sidebar.history_error,
                d.workspace.retention,
                local,
                cleanup_ready,
                interrupted,
                d.sidebar.cleanup.is_some()
            ]),
            a,
        )?;
        if !pending
            && !d.sidebar.history_dates.open
            && (matches!(op, "inspect" | "compare" | "setBase" | "clearBase") || op == "focus")
        {
            if d.sidebar.cleanup.as_ref().is_some_and(|p| p.path() != path) {
                return Err(STALE);
            }
            let items = d.history_entries().ok_or(STALE)?;
            match op {
                "compare" => {
                    let left = a["index"].as_u64().ok_or("Specify index")? as usize;
                    let right = a["otherIndex"].as_u64().ok_or("Specify otherIndex")? as usize;
                    if !d.compare_history(left, right, w, cx) {
                        return Err("Choose two distinct available versions of the current note");
                    }
                }
                "setBase" => {
                    let index = a["index"].as_u64().ok_or("Specify index")? as usize;
                    if index >= items.len() {
                        return Err(INVALID);
                    }
                    d.sidebar.history_base = Some(index);
                }
                "clearBase" => d.sidebar.history_base = None,
                "inspect" | "focus" => {
                    let index = a["index"].as_u64().ok_or("Specify index")? as usize;
                    let entry = items.get(index).ok_or("Version unavailable")?.clone();
                    if entry.path != *path {
                        return Err(STALE);
                    }
                    if d.sidebar.cleanup.is_some() {
                        d.sidebar
                            .expiry_scroll
                            .scroll_to_item(index, ScrollStrategy::Nearest);
                    } else {
                        d.sidebar
                            .history_scroll
                            .scroll_to_item(index, ScrollStrategy::Nearest);
                    }
                    if op == "inspect" {
                        d.action(Cmd::Inspect(entry), w, cx);
                        if d.review.is_none() {
                            return Err("Could not open snapshot");
                        }
                    }
                }
                _ => return Err(INVALID),
            }
            cx.notify();
            return Ok(json!({"dispatched":true}));
        }
        if let Some(plan) = &d.sidebar.cleanup {
            if plan.path() != path || plan.revision() != revision || pending {
                return Err(STALE);
            }
            let entries = plan.entries();
            let total = entries.len();
            let eligible = cleanup_ready
                && !interrupted
                && total > 0
                && plan.retention() == d.workspace.retention;
            match op {
                "" => {
                    let mut out = self.expiry_page(plan, eligible, &token, a)?;
                    out["baseIndex"] = json!(d.sidebar.history_base);
                    return Ok(out);
                }
                "back" => d.action(Cmd::CancelExpiry, w, cx),
                "applyExpiry"
                    if eligible
                        && a["path"] == *path
                        && a["confirmCount"] == total
                        && self.reviewed_expiry == total =>
                {
                    d.action(Cmd::ApplyExpiry(plan.clone()), w, cx);
                    if d.recovery_receipt.is_some() {
                        return Err("Cleanup did not start");
                    }
                }
                _ => return Err(INVALID),
            }
            cx.notify();
            return Ok(json!({"dispatched":true}));
        }
        let dates = &d.sidebar.history_dates;
        if dates.open && op.is_empty() {
            let offset = a["offset"].as_u64().unwrap_or(0) as usize;
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            if offset > dates.rows.len() {
                return Err(INVALID);
            }
            let rows = dates.rows.iter().enumerate().skip(offset).take(limit).map(|(index,day)|
                json!({"index":index,"date":day.date,"count":day.count,"firstIndex":day.first}));
            let (rows, next) = record_page(a, offset, dates.rows.len(), rows)?;
            return Ok(
                json!({"panel":"history","phase":"dates","path":path,"revision":revision,"token":token,
                "total":dates.rows.len(),"items":rows,"baseIndex":d.sidebar.history_base,"nextOffset":next}),
            );
        }
        if dates.open && !matches!(op, "jumpDate" | "back" | "close") {
            return Err(INVALID);
        }
        if op.is_empty() {
            let offset = a["offset"].as_u64().unwrap_or(0) as usize;
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            if offset > items.len() {
                return Err("Offset exceeds version count");
            }
            let rows=items.iter().enumerate().skip(offset).take(limit).map(|(index,s)|json!({"index":index,"path":s.path,"draft":s.draft,"interrupted":s.interrupted(),"modified":s.local_time(),"bytes":s.bytes}));
            let (rows, next) = record_page(a, offset, items.len(), rows)?;
            return Ok(
                json!({"panel":"history","phase":if pending{"loading"}else{"list"},"path":path,"revision":revision,"token":token,
                "dateCount":dates.rows.len(),"total":items.len(),"items":rows,"baseIndex":d.sidebar.history_base,"nextOffset":next,"error":d.sidebar.history_error,"interrupted":interrupted,
                "retention":d.workspace.retention,"canOpenArchive":!pending,"canPreviewExpiry":preview,"canRecoverExpiry":local && interrupted && !pending}),
            );
        }
        match op {
            "archive" if !pending => d.history_archive(path.clone(), w, cx)?,
            "close" => d.dismiss_history(),
            "previewExpiry" if preview => {
                d.action(Cmd::PreviewExpiry, w, cx);
                if d.sidebar.history_request.is_none() {
                    return Err(INVALID);
                }
            }
            "recoverExpiry" if local && interrupted && !pending && a["path"] == *path => {
                d.action(Cmd::RecoverExpiry(path.clone()), w, cx);
                if d.recovery_receipt.is_some() {
                    return Err("Recovery did not start");
                }
            }
            "dates" if !dates.open && !pending => {
                if !d.history_day(None) {
                    return Err(INVALID);
                }
            }
            "back" if dates.open => {
                if !d.history_day(None) {
                    return Err(INVALID);
                }
            }
            "jumpDate" if dates.open => {
                let index = a["index"].as_u64().ok_or("Specify date index")? as usize;
                if !d.history_day(Some(index)) {
                    return Err(INVALID);
                }
            }
            "refresh" => d.action(Cmd::ReloadHistory, w, cx),
            _ => return Err(INVALID),
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
    fn list<T: Entry>(
        &mut self,
        d: &mut Desk,
        op: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        let vault = d.v.clone();
        let lang = d.appearance.language;
        let list = T::list(d).ok_or(STALE)?;
        let destination = list.destination.read(cx).value().to_string();
        let composing = list.destination.read(cx).is_composing() || list.finding_ime(cx);
        let find = list.find.as_ref().map(|f| f.describe(cx));
        let panel = if T::TRASH { "trash" } else { "drafts" };
        let scroll = if list.selected.is_some() {
            list.text_scroll.clone()
        } else {
            list.scroll.0.borrow().base_handle.clone()
        };
        let focus = if list
            .find
            .as_ref()
            .is_some_and(|f| f.input.read(cx).focus_handle(cx).is_focused(w))
        {
            Some("find")
        } else if list.destination.read(cx).focus_handle(cx).is_focused(w) {
            Some("destination")
        } else if list.input.read(cx).focus_handle(cx).is_focused(w) {
            Some("filter")
        } else if list.preview_focus.is_focused(w) {
            Some("preview")
        } else {
            None
        };
        let query = list.input.read(cx).value().to_string();
        let pending = list.loading.is_some() || list.filtering.is_some();
        let preview = list.loaded.as_ref().and_then(|v| v.as_ref().ok());
        let error = list
            .loaded
            .as_ref()
            .and_then(|v| v.as_ref().err())
            .or(list.error.as_ref());
        let phase = if list.writing {
            "writing"
        } else if list.saved.is_some() {
            "saved"
        } else if error.is_some() {
            "error"
        } else if pending || (list.selected.is_some() && preview.is_none()) {
            "loading"
        } else if list.selected.is_some() {
            "preview"
        } else {
            "list"
        };
        let path = list.selected.map(|i| list.items[i].path());
        let stamp = list.stamp.clone();
        let kind = list
            .replacement_dirs
            .get(list.replacement_index)
            .and_then(|path| vault::StagingKind::from_path(path));
        let replacements = (!T::TRASH && list.selected.is_none()).then(|| json!({
            "pending":list.replacement_scan.is_some(),"count":list.replacement_dirs.len(),
            "kind":kind,"preparedFileName":(kind == Some(vault::StagingKind::Replace)).then_some(".prepared"),
            "contentsVerified":false,
            "skipped":list.replacement_skipped,
            "index":list.replacement_dirs.get(list.replacement_index).map(|_|list.replacement_index),
            "folder":list.replacement_dirs.get(list.replacement_index)
        }));
        let token = self.snapshot(
            &stamp,
            json!([
                panel,
                phase,
                query,
                replacements,
                list.selected,
                list.page,
                list.matches.len(),
                list.review_only,
                find,
                destination,
                composing,
                preview.map(|p| p.trash_copy_required()),
                list.copy_error,
                list.saved
            ]),
            a,
        )?;
        let total = list.matches.len();
        let pages = preview.map_or(0, |p| p.text.len().div_ceil(PAGE_BYTES).max(1));
        if op.is_empty() {
            let mut out = json!({"panel":panel,"phase":phase,"token":token,"query":query,"path":path,"total":total,"skipped":list.skipped,"replacementFolders":replacements,
                "savedPath":list.saved,"trashRecordRemoved":list.trash_removed,"error":error,"cursor":(total>0).then_some(list.cursor),
                "focusedField":focus,"scrollY":-f32::from(scroll.offset().y),
                "maxScrollY":f32::from(scroll.max_offset().y)});
            if !T::TRASH {
                out["interrupted"] =
                    json!(list.selected.and_then(|i| list.items.get(i)).map(|item| {
                        Into::<vault::RecoveryVersion>::into(item.clone()).interrupted()
                    }));
                out["reviewOnly"] = json!(list.review_only);
                out["reviewCount"] = json!(list.review.len());
                out["allCount"] = json!(list.items.len());
                out["diskAtScan"] =
                    json!(list.selected.and_then(|i| list.disk.get(i)).map(disk_state));
            }
            if phase == "preview" {
                out["clipboardChoices"] = json!(list.clipboard_choices(cx).into_iter()
                    .map(|(target, text)| json!({"textSource":target.source(), "bytes":text.len()}))
                    .collect::<Vec<_>>());
            }
            let offset = a["offset"].as_u64().unwrap_or(0) as usize;
            if list.selected.is_none() {
                if offset > total {
                    return Err("Offset exceeds version count");
                }
                let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                let rows = list
                    .matches
                    .iter()
                    .enumerate()
                    .skip(offset)
                    .take(limit)
                    .map(|(index, &i)| {
                        let v: vault::RecoveryVersion = list.items[i].clone().into();
                        let mut row = json!({"index":index,"path":v.path(),"label":v.label(),"interrupted":v.interrupted()});
                        if let Some(state) = list.disk.get(i) {
                            row["diskAtScan"] = json!(disk_state(state));
                        }
                        row
                    });
                let (items, next) = record_page(a, offset, total, rows)?;
                out["items"] = json!(items);
                out["nextOffset"] = json!(next);
            } else if let Some(p) = preview {
                if offset != 0 || a.get("itemOffset").is_some() {
                    return Err("Use operation page for preview text");
                }
                let page = list.page.min(pages - 1);
                out["page"] = json!(page);
                out["pages"] = json!(pages);
                out["text"] = json!(preview_page(&p.text, page));
                out["pageStartByte"] = json!(p.text.floor_char_boundary(page * PAGE_BYTES));
                out["find"] = json!(find);
                if !T::TRASH {
                    out["diskAtPreview"] = json!(p.comparison);
                }
                out["directory"] = json!(p.directory());
                out["copyFolder"] = json!(p.folder());
                let ready = phase == "preview" && !composing;
                if T::TRASH && p.original_folder() {
                    out["restoreAsCopy"] = json!(p.trash_copy_required());
                }
                out["canRestore"] =
                    json!(ready && T::TRASH && p.original_folder() && destination.is_empty());
                out["destination"] = json!(destination);
                let custom = ready
                    && !destination.is_empty()
                    && preview
                        .is_some_and(|p| vault.validate_preview_copy(p, &destination).is_ok());
                out["canCopyAs"] = json!(custom);
                out["canRestoreAs"] = json!(custom && T::TRASH);
                out["copyError"] = json!(list.copy_error);
                out["canCopy"] = json!(ready && destination.is_empty());
            }
            return Ok(out);
        }
        if list.writing || composing || list.input.read(cx).is_composing() {
            return Err("Finish recovery or input first");
        }
        let action = match op {
            "close" => {
                d.action(Cmd::Cancel, w, cx);
                None
            }
            "refresh" => {
                d.action(if T::TRASH { Cmd::Trash } else { Cmd::Drafts }, w, cx);
                None
            }
            "reviewDrafts" | "allDrafts" if !T::TRASH && phase == "list" => {
                Some(Action::ReviewOnly(op == "reviewDrafts"))
            }
            "replacementFolder" | "revealReplacement" if !T::TRASH && list.selected.is_none() => {
                let index = a["index"]
                    .as_u64()
                    .map(|n| n as usize)
                    .filter(|&i| i < list.replacement_dirs.len())
                    .ok_or("Choose a backup directory index")?;
                if op == "revealReplacement" {
                    if index != list.replacement_index {
                        return Err("Review the selected directory first");
                    }
                    vault
                        .replacement_directory(&list.replacement_dirs[index])
                        .map_err(|_| "Refresh backup directories")?;
                    Some(Action::RevealReplacement(index))
                } else {
                    Some(Action::Replacement(index))
                }
            }
            "back" if list.selected.is_some() => Some(Action::Show(None)),
            "filter" if list.selected.is_none() && list.error.is_none() => {
                let query = a["query"]
                    .as_str()
                    .filter(|q| !q.chars().any(char::is_control))
                    .ok_or("Specify a single-line query")?;
                list.input
                    .update(cx, |field, cx| field.set_value(query.to_owned(), w, cx));
                list.filter(cx);
                None
            }
            "focus" | "inspect" if phase == "list" => {
                let index = a["index"].as_u64().ok_or("Specify index")? as usize;
                let i = *list.matches.get(index).ok_or("Entry unavailable")?;
                list.cursor = index;
                list.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
                (op == "inspect").then_some(Action::Show(Some(i)))
            }
            "firstDifference"
                if phase == "preview"
                    && !composing
                    && preview.is_some_and(|p| {
                        p.comparison.as_ref().and_then(|c| c.first_byte).is_some()
                    }) =>
            {
                Some(Action::FirstDifference)
            }
            "page" if phase == "preview" => {
                let page = a["page"]
                    .as_u64()
                    .filter(|p| *p < pages as u64)
                    .ok_or("Invalid page")?;
                Some(Action::Page(page as usize))
            }
            "scroll"
                if matches!(phase, "list" | "preview")
                    && a.get("axis").is_none_or(|axis| axis == "y") =>
            {
                let pixels = a["pixels"].as_u64().ok_or("Pass a vertical pixel offset")?;
                scroll.set_offset(point(px(0.), -px(pixels as f32).min(scroll.max_offset().y)));
                None
            }
            "focusFilter" if phase == "list" => {
                list.input.update(cx, |field, cx| field.focus(w, cx));
                None
            }
            "focusFind" if phase == "preview" => Some(Action::Find),
            "findText" if phase == "preview" => {
                let query = a["query"]
                    .as_str()
                    .filter(|s| s.chars().count() <= 512 && !s.chars().any(char::is_control))
                    .ok_or("Pass a single-line literal query")?;
                list.open_find(lang, w, cx);
                if let Some(f) = &list.find {
                    f.input
                        .update(cx, |field, cx| field.set_value(query.to_owned(), w, cx));
                }
                list.search_version(cx);
                None
            }
            "toggleMatchCase" if phase == "preview" && list.find.is_some() => Some(Action::Case),
            "closeFind" if phase == "preview" && list.find.is_some() => Some(Action::CloseFind),
            "nextMatch" | "previousMatch"
                if phase == "preview" && list.find.as_ref().is_some_and(|f| f.total() > 0) =>
            {
                Some(Action::Match(op == "previousMatch"))
            }
            "selectMatch" if phase == "preview" => {
                let i = a["index"]
                    .as_u64()
                    .filter(|&i| list.find.as_ref().is_some_and(|f| i < f.total() as u64))
                    .ok_or("Choose a zero-based match index after find.pending is false")?;
                list.select_match(i as usize);
                None
            }
            "focusPreview" if phase == "preview" => {
                list.preview_focus.focus(w, cx);
                None
            }
            "focusDestination" if phase == "preview" => {
                list.destination.update(cx, |field, cx| field.focus(w, cx));
                None
            }
            "copyText"
                if phase == "preview"
                    && a["path"].as_str() == path
                    && a["overwriteClipboard"] == true
                    && a.get("block").is_none() =>
            {
                let target = list
                    .clipboard_choices(cx)
                    .into_iter()
                    .find(|(target, _)| a["textSource"] == target.source())
                    .map(|(target, _)| target)
                    .ok_or("Refresh clipboardChoices")?;
                let bytes = list.copy_preview_text(target, cx).ok_or(STALE)?;
                d.status = d
                    .appearance
                    .language
                    .text("Текст скопирован", "Text copied")
                    .into();
                cx.notify();
                return Ok(json!({"copied":true,"textSource":target.source(),"bytes":bytes}));
            }
            "setDestination" if phase == "preview" && a["path"].as_str() == path => {
                let value = a["destination"]
                    .as_str()
                    .filter(|s| s.chars().count() <= 4096 && !s.chars().any(char::is_control))
                    .ok_or("Pass a single-line vault path or an empty string")?;
                list.destination.update(cx, |field, cx| {
                    field.set_value(value.to_owned(), w, cx);
                    field.focus(w, cx);
                });
                list.copy_error = None;
                None
            }
            "restoreAs"
                if T::TRASH
                    && phase == "preview"
                    && a["path"].as_str() == path
                    && a["removeFromTrash"] == true
                    && !destination.is_empty()
                    && a["destination"] == destination
                    && preview
                        .is_some_and(|p| vault.validate_preview_copy(p, &destination).is_ok()) =>
            {
                Some(Action::RestoreAs)
            }
            "copyAs"
                if phase == "preview"
                    && a["path"].as_str() == path
                    && a["destination"] == destination
                    && preview
                        .is_some_and(|p| vault.validate_preview_copy(p, &destination).is_ok()) =>
            {
                Some(Action::CopyAs)
            }
            "copy"
                if phase == "preview" && destination.is_empty() && a["path"].as_str() == path =>
            {
                Some(Action::Copy)
            }
            "restore"
                if T::TRASH
                    && phase == "preview"
                    && a["path"].as_str() == path
                    && destination.is_empty()
                    && preview.is_some_and(|p| p.original_folder()) =>
            {
                Some(Action::Restore)
            }
            "open" if phase == "saved" => {
                let saved = list.saved.clone().ok_or(STALE)?;
                if !d.v.contains_note(&saved) {
                    return Err("Recovered note unavailable");
                }
                d.action(Cmd::Open(saved), w, cx);
                None
            }
            _ => return Err(INVALID),
        };
        if let Some(action) = action {
            List::<T>::act(d, &stamp, action, w, cx);
            if action.writes() && !T::list(d).is_some_and(|l| l.writing) {
                return Err("Recovery did not start");
            }
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
