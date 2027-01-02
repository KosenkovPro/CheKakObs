//! Only live archive windows owned by this vault. Never accept a server path
//! or credentials, or return the absolute archive path and raw I/O errors.
use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

impl Desk {
    pub(crate) fn mcp_sync_history(
        &mut self,
        name: &str,
        a: &Value,
        cx: &mut Context<Self>,
    ) -> Reply {
        if !self.workspace.pairing {
            return Err("Sync disabled");
        }
        let current = Arc::downgrade(&self.vault_session);
        self.sync_archives.retain(|entry| {
            entry.upgrade().is_some_and(|entity| {
                let b = entity.read(cx);
                !b.closing && b.session.ptr_eq(&current)
            })
        });
        let control = name == "desktop_sync_history_control";
        let Some(window) = a["historyWindow"].as_str() else {
            if control || a.get("token").is_some() || a.get("includeText").is_some() {
                return Err("Specify historyWindow");
            }
            let start = a["offset"].as_u64().unwrap_or(0) as usize;
            let limit = a["limit"].as_u64().unwrap_or(10).min(10) as usize;
            let windows: Vec<_> = self
                .sync_archives
                .iter()
                .skip(start)
                .take(limit)
                .filter_map(WeakEntity::upgrade)
                .map(|entity| {
                    let b = entity.read(cx);
                    json!({"historyWindow":format!("{:?}",entity.entity_id()),"path":b.path,
                        "loading":b.loading,"locked":b.snapshot.locked || b.needs_login(),"loginRequired":b.needs_login()})
                })
                .collect();
            let next = start.saturating_add(windows.len());
            return Ok(
                json!({"windows":windows,"nextOffset":(next<self.sync_archives.len()).then_some(next)}),
            );
        };
        if a.get("offset").is_some() || a.get("limit").is_some() {
            return Err("Use offset and limit only for listing history windows");
        }
        let entity = self
            .sync_archives
            .iter()
            .filter_map(WeakEntity::upgrade)
            .find(|e| format!("{:?}", e.entity_id()) == window)
            .ok_or("Archive window closed")?;
        entity.update(cx, |browser, cx| {
            let token = browser.token(window);
            if (control || a.get("token").is_some() || a["includeText"] == true)
                && a["token"] != token
            {
                return Err("Refresh desktop_sync_history for this window");
            }
            if control {
                browser.control(a, &self.v, cx)
            } else {
                browser.describe(window, token, a["includeText"] == true, cx)
            }
        })
    }
}

impl Browser {
    fn token(&self, window: &str) -> String {
        let state = json!([
            window,
            self.path,
            self.generation,
            self.loading,
            self.page,
            self.chunk,
            self.snapshot.selected,
            self.snapshot.locked,
            self.needs_login(),
            self.share_text,
            self.review,
            self.snapshot
                .restore
                .as_ref()
                .map(|plan| (plan.current, plan.source, plan.deleted)),
            self.restored,
            self.snapshot.diff
        ]);
        crate::sync_archive::digest(state.to_string().as_bytes())
    }

    fn describe(&self, window: &str, token: String, include: bool, cx: &App) -> Reply {
        let s = &self.snapshot;
        let versions: Vec<_> = s
            .versions
            .iter()
            .skip(self.page * PAGE)
            .take(PAGE)
            .map(|(id, time)| json!({"version":id.to_string(),"unixSeconds":time}))
            .collect();
        let selected = s.selected.map(|i| s.versions[i].0.to_string());
        let previous = s
            .selected
            .and_then(|i| s.versions.get(i + 1))
            .map(|v| v.0.to_string());
        let chunks = s.offsets.len().saturating_sub(1);
        let readable = self.share_text
            && !s.locked
            && !self.loading
            && self.error.is_none()
            && s.read_error.is_none()
            && selected.is_some();
        let mut reply = json!({"historyWindow":window,"token":token,"path":self.path,
            "loading":self.loading,"locked":s.locked || self.needs_login(),"canLock":(self.key.is_some() || self.remote.is_some()) && !self.loading,
            "remote":self.root.starts_with("https://"),"loginRequired":self.needs_login(),
            "failed":self.error.is_some() || s.read_error.is_some(),
            "total":s.versions.len(),"page":self.page,"pages":s.versions.len().div_ceil(PAGE),
            "versions":versions,"selected":selected,"previous":previous,
            "difference":s.diff.map(|(added,removed)|json!({"added":added,"removed":removed})),
            "chunk":self.chunk,"chunks":chunks,"shareText":self.share_text,"canReadText":readable,
            "restoreReview":self.review.is_some(),"restoredVersion":self.restored.map(|v|v.to_string()),
            "controlsAvailable":self.ready(cx)});
        if let Some(plan) = &s.restore
            && readable
            && self.remote.is_some()
        {
            reply["restore"] = json!({"source":plan.source.to_string(),"current":plan.current.to_string(),
            "deleted":plan.deleted,"canReview":self.ready(cx),"canConfirm":self.review.is_some() && self.inputs_ready(cx)});
        }
        reply["deletedBrowser"] = json!(self.path.is_empty());
        reply["canReturnToDeleted"] = json!(self.from_deleted);
        if let Some(page) = &s.deleted {
            reply["deletedMore"] = json!(page.more);
            reply["deletedNotes"]=json!(page.entries.iter().map(|row|json!({
                "path":row.path,"deletion":row.deletion.to_string(),"version":row.version.to_string(),
                "deletedUnixSeconds":row.time
            })).collect::<Vec<_>>());
        }
        if include {
            if !readable {
                return Err(
                    "Text unavailable. Check the local archive window and its sharing setting",
                );
            }
            reply["text"] = json!(if chunks == 0 {
                ""
            } else {
                &s.text[s.offsets[self.chunk]..s.offsets[self.chunk + 1]]
            });
        }
        Ok(reply)
    }

    fn ready(&self, cx: &App) -> bool {
        self.review.is_none() && self.inputs_ready(cx)
    }

    fn inputs_ready(&self, cx: &App) -> bool {
        !self.closing
            && !self.loading
            && !self.password.read(cx).is_composing()
            && self.password.read(cx).value().is_empty()
            && !self.secret.read(cx).is_composing()
            && self.secret.read(cx).value().is_empty()
    }

    fn control(&mut self, a: &Value, vault: &Arc<Vault>, cx: &mut Context<Self>) -> Reply {
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        let confirm = op == "confirmRestore";
        if !self.inputs_ready(cx) || self.review.is_some() != (confirm || op == "cancelRestore") {
            return Err("History window busy or review changed");
        }
        if confirm != a.get("reviewed").is_some() || (confirm && a["reviewed"] != true) {
            return Err("Only confirmRestore requires reviewed=true");
        }
        if self.needs_login() && op != "close" {
            return Err("Connect locally in the archive window first");
        }
        if matches!(
            op,
            "select" | "deletedOpen" | "reviewRestore" | "confirmRestore"
        ) != a.get("version").is_some()
            || matches!(op, "page" | "chunk") != a.get("index").is_some()
        {
            return Err("Missing or unrelated arguments");
        }
        let index = a["index"].as_u64().unwrap_or(0) as usize;
        let s = &self.snapshot;
        match op {
            "deletedFirst" | "deletedNext" | "deletedOpen" | "deletedBack" => {
                if !self.browse_deleted(op, a["version"].as_str(), cx) {
                    return Err("Use a displayed deletion and available page");
                }
            }
            "page" if index < s.versions.len().div_ceil(PAGE) => self.page = index,
            "chunk" if index < s.offsets.len().saturating_sub(1) => {
                self.chunk = index;
                self.scroll = ScrollHandle::new();
            }
            "select" => {
                let id = s
                    .versions
                    .iter()
                    .skip(self.page * PAGE)
                    .take(PAGE)
                    .find(|v| a["version"].as_str() == Some(v.0.to_string().as_str()))
                    .ok_or("Choose a displayed version")?
                    .0;
                self.load(Some(id), false, cx);
            }
            "compare" | "text" if !s.locked => {
                let i = s.selected.ok_or("Select a version")?;
                if op == "compare" && i + 1 >= s.versions.len() {
                    return Err("No previous version");
                }
                self.load(Some(s.versions[i].0), op == "compare", cx);
            }
            "cancelRestore" => {
                self.review = None;
                self.generation = self.generation.wrapping_add(1);
            }
            "reviewRestore" | "confirmRestore" => {
                let plan = s
                    .restore
                    .as_ref()
                    .ok_or("No remote version ready for restoration")?;
                if !self.share_text
                    || s.locked
                    || s.read_error.is_some()
                    || self.error.is_some()
                    || s.selected.and_then(|i| s.versions.get(i)).map(|v| v.0) != Some(plan.source)
                    || a["version"].as_str() != Some(plan.source.to_string().as_str())
                {
                    return Err("Review the shared source version in this window first");
                }
                self.restore_for_vault(self.generation, confirm, vault.clone(), cx);
                if (confirm && !self.loading) || (!confirm && self.review.is_none()) {
                    return Err("Restore not started. Refresh the archive and sync state");
                }
            }
            "refresh" => self.load(None, false, cx),
            "lock" if self.key.is_some() || self.remote.is_some() => self.lock_archive(cx),
            "close" => {
                self.closing = true;
                let handle = self.handle;
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, w, _| w.remove_window());
                });
            }
            _ => return Err("Action unavailable in this archive window"),
        }
        cx.notify();
        Ok(json!({"dispatched":true,"loading":self.loading}))
    }
}
