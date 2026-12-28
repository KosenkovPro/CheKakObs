use super::*;
use crate::mcp_session::{digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Recovery panel changed. Refresh desktop_recovery.";
const INVALID: &str = "Operation unavailable in this recovery phase";

#[derive(Default)]
pub(crate) struct RecoverySession {
    // Never hold a strong reference to a worker cancellation token.
    stamp: std::sync::Weak<()>,
    epoch: u64,
    writes: u64,
    reviewed_expiry: usize,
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
        return Ok(
            json!({"panel":"history","phase":"expiry","token":token,"path":path,
                        "retention":plan.retention(),"total":total,"bytes":plan.bytes(),"items":rows,
                        "nextOffset":next,"reviewed":self.reviewed_expiry,"permanent":true,
                        "canApply":eligible && self.reviewed_expiry == total}),
        );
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
        if let Some(id) = poll {
            if !matches!(name, "desktop_recovery" | "desktop_conflicts")
                || !a.as_object().is_some_and(|obj| obj.len() == 1)
                || !self.last_write.as_ref().is_some_and(|(owner, ticket, _)| {
                    owner.ptr_eq(&Arc::downgrade(&d.vault_session)) && id == ticket
                })
            {
                return Err("Recovery result unavailable for this session");
            }
        }
        let writing = name == "desktop_recovery_control"
            && matches!(
                a["operation"].as_str(),
                Some("restore" | "copy" | "applyExpiry" | "recoverExpiry")
            )
            || name == "desktop_conflict_control"
                && matches!(a["operation"].as_str(), Some("keepBoth" | "merge"));
        // The panel may close when the newly-created file opens. Hold only the
        // result of this client's own operation and never expose another vault.
        let receipt = writing.then(Receipt::default);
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
                reply["lastWrite"] = match receipt.get() {
                    None => json!({"id":id,"state":"writing"}),
                    Some(Ok(path)) => json!({"id":id,"state":"saved","path":path}),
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
        token: &str,
        cx: &mut Context<Desk>,
    ) -> Reply {
        d.check_recovery_write().map_err(|_| "Recovery busy")?;
        let receipt = Receipt::default();
        d.recovery_receipt = Some(receipt.clone());
        let job = d.start_recovery(
            move |v| v.recover_preview_copy(&preview).map(|name| (name, None)),
            cx,
        );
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
                "filter" => Some("query"),
                "inspect" | "focus" | "compare" | "setBase" | "jumpDate" => Some("index"),
                "page" => Some("page"),
                "copy" | "restore" | "confirmDelete" | "applyExpiry" | "recoverExpiry" => {
                    Some("path")
                }
                _ => None,
            };
            if !a.as_object().is_some_and(|obj| {
                obj.keys().all(|k| {
                    matches!(k.as_str(), "token" | "operation")
                        || Some(k.as_str()) == extra
                        || op == "compare" && k == "otherIndex"
                        || op == "applyExpiry" && k == "confirmCount"
                })
            }) {
                return Err("Unexpected recovery argument");
            }
            op
        };
        if d.review.is_some() {
            return d.mcp_history_preview(self, op, a, w, cx);
        }
        if let Some((path, revision, stamp)) = &d.deleting {
            let valid = d.tabs.get(d.active).is_some_and(|t| {
                !t.opening
                    && t.conflict.is_none()
                    && t.popout.is_none()
                    && t.n.path == *path
                    && t.n.rev == *revision
                    && !t.e.read(cx).is_composing()
                    && t.e.read(cx).committed_text() == t.n.text.as_str()
            }) && !d.special_view()
                && d.graph.is_none();
            let token = self.snapshot(stamp, json!(["delete", path, revision, valid]), a)?;
            match op {
                "" => {
                    return Ok(
                        json!({"panel":"delete","phase":"confirm","path":path,"revision":revision,"token":token,"canDelete":valid}),
                    );
                }
                "close" => {
                    d.deleting = None;
                    d.focus_document(w, cx);
                    cx.notify();
                }
                "confirmDelete" if valid && a["path"] == *path && !d.v.changed(path, revision) => {
                    let target = path.clone();
                    d.action(Cmd::ConfirmDelete, w, cx);
                    if d.v.contains_note(&target) {
                        return Err("Delete did not complete. Inspect desktop_state");
                    }
                    return Ok(json!({"trashed":true,"path":target}));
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
        let (id, path) = d
            .sidebar
            .history_owner
            .as_ref()
            .ok_or("Select a note first")?;
        if !d
            .visible_note()
            .is_some_and(|t| t.e.entity_id() == *id && t.n.path == *path)
        {
            return Err("Wait for History");
        }
        let pending = d.sidebar.history_request.is_some() || d.move_progress.is_some();
        let interrupted = d.sidebar.interrupted.as_ref() == Some(path);
        let local = d.selected_link(false).is_none();
        let preview = local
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
                pending,
                items.len(),
                d.sidebar.history_base,
                d.sidebar.history_dates.open,
                d.sidebar.history_error,
                d.workspace.retention,
                local,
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
            if plan.path() != path || pending {
                return Err(STALE);
            }
            let entries = plan.entries();
            let total = entries.len();
            let eligible =
                local && !interrupted && total > 0 && plan.retention() == d.workspace.retention;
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
                json!({"panel":"history","phase":"dates","path":path,"token":token,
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
            let rows=items.iter().enumerate().skip(offset).take(limit).map(|(index,s)|json!({"index":index,"path":s.path,"draft":s.draft,"modified":s.local_time(),"bytes":s.bytes}));
            let (rows, next) = record_page(a, offset, items.len(), rows)?;
            return Ok(
                json!({"panel":"history","phase":if pending{"loading"}else{"list"},"path":path,"token":token,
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
        let list = T::list(d).ok_or(STALE)?;
        let panel = if T::TRASH { "trash" } else { "drafts" };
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
        let token = self.snapshot(
            &stamp,
            json!([
                panel,
                phase,
                query,
                list.selected,
                list.page,
                list.matches.len(),
                list.saved
            ]),
            a,
        )?;
        let total = list.matches.len();
        let pages = preview.map_or(0, |p| p.text.len().div_ceil(PAGE_BYTES).max(1));
        if op.is_empty() {
            let mut out = json!({"panel":panel,"phase":phase,"token":token,"query":query,"path":path,"total":total,"skipped":list.skipped,
                "savedPath":list.saved,"error":error,"cursor":(total>0).then_some(list.cursor)});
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
                        json!({"index":index,"path":v.path(),"label":v.label()})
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
                out["copyFolder"] = json!(p.folder());
                out["canRestore"] = json!(T::TRASH && p.original_folder() && phase == "preview");
            }
            return Ok(out);
        }
        if list.writing || list.input.read(cx).is_composing() {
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
            "page" if phase == "preview" => {
                let page = a["page"]
                    .as_u64()
                    .filter(|p| *p < pages as u64)
                    .ok_or("Invalid page")?;
                Some(Action::Page(page as usize))
            }
            "copy" if phase == "preview" && a["path"].as_str() == path => Some(Action::Copy),
            "restore"
                if T::TRASH
                    && phase == "preview"
                    && a["path"].as_str() == path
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
            if matches!(action, Action::Copy | Action::Restore)
                && !T::list(d).is_some_and(|l| l.writing)
            {
                return Err("Recovery did not start");
            }
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
