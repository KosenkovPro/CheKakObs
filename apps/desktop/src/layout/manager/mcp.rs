use super::*;
use crate::mcp_session::{check_parameters, digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Workspace list, form or current layout changed. Refresh desktop_layouts.";
const INVALID: &str = "Unavailable workspace operation or arguments";

impl Operation {
    fn id(self) -> &'static str {
        match self {
            Self::Rename => "rename",
            Self::Copy => "copy",
            Self::Replace => "replace",
            Self::Delete => "delete",
        }
    }
}

fn snapshot_id(layout: &Layout) -> Result<String, &'static str> {
    serde_json::to_string(layout)
        .map(|s| digest_hex(&s))
        .map_err(|_| INVALID)
}

impl Desk {
    fn layout_token(&self, cx: &App) -> Result<String, &'static str> {
        let form = self.manager.as_ref().map(|m| {
            json!([
                format!("{:?}", m.name.entity_id()),
                m.name.read(cx).value().as_ref(),
                m.filter.read(cx).value().as_ref(),
                m.expanded,
                m.editing.as_ref().map(|e| (e.op.id(), &e.source)),
                m.message
            ])
        });
        let data = serde_json::to_string(&(
            &self.layouts.named,
            &self.layouts.shortcuts,
            &self.layouts.command_ids,
            form,
        ))
        .map_err(|_| INVALID)?;
        Ok(digest_hex(&data))
    }

    fn read_layouts(
        &mut self,
        a: &Value,
        token: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let continuing = offset > 0 || a.get("itemOffset").is_some();
        if (continuing || a.get("token").is_some()) && a["token"] != token {
            return Err(STALE);
        }
        let mut out = json!({"token":token,"manager":self.manager.is_some(),"windowsPending":self.layout_ready().is_err(),
            "savedCount":self.layouts.named.len()});
        let mut q = String::new();
        if let Some(m) = &self.manager {
            q = m.query(cx);
            let name = m.name.read(cx).value();
            let filter = m.filter.read(cx).value();
            out["form"] = json!({"input":(name.len()<=4096).then_some(name.as_ref()),"query":(filter.len()<=16384).then_some(filter.as_ref()),
                "composing":m.composing(cx),"expanded":m.expanded,"message":m.message,
                "mode":m.editing.as_ref().map_or("create",|e|e.op.id()),"source":m.editing.as_ref().map(|e|&e.source)});
        }
        let current = a["current"] == true;
        let name = a["name"].as_str();
        if current && name.is_some() || a["changes"] == true && !current {
            return Err(INVALID);
        }
        let live = if current {
            Some(self.snapshot(w, cx))
        } else {
            None
        };
        let data = if let Some(name) = name {
            Some(self.layouts.named.get(name).ok_or(INVALID)?)
        } else {
            live.as_ref()
        };
        let (total, (items, next)) = if let Some(data) = data {
            let snapshot = snapshot_id(data)?;
            if (continuing || a.get("snapshot").is_some()) && a["snapshot"] != snapshot {
                return Err(STALE);
            }
            let docs = self.layout_documents(data);
            let n = docs.len();
            out["snapshot"] = json!(snapshot);
            out["name"] = json!(name);
            out["current"] = json!(current);
            let panes = preview::panes(data);
            out["panes"] = Value::Array(
                panes
                    .iter()
                    .map(|p| json!({"group":p.group,"rect":p.rect,"selected":p.selected}))
                    .collect(),
            );
            out["summary"] = json!(summary(data));
            out["missingFromIndex"] = json!(docs.iter().filter(|d| !d.indexed).count());
            out["display"] = json!({"left":data.left,"right":data.right,"rightTab":data.right_tab,"bookmarks":data.bookmarks,
                "stacked":data.stacked,"graph":data.graph.is_some(),"search":data.shows_search(),
                "query":(data.query.len()<=16384).then_some(&data.query),"caseSensitive":data.case_sensitive,
                "groupCount":1+preview::groups(data).count()});
            let changes = self
                .manager
                .as_ref()
                .and_then(|m| m.editing.as_ref())
                .filter(|e| current && e.op == Operation::Replace)
                .map(|edit| {
                    let changes = preview::changes(&edit.before, data);
                    out["reviewCurrent"] = json!(edit.changes == changes);
                    out["changeCount"] = json!(changes.len());
                    changes
                });
            if a["changes"] == true {
                let changes = changes.ok_or(INVALID)?;
                let n = changes.len();
                let rows = changes.iter().skip(offset).take(limit).map(
                    |(added, path)| json!({"change":if *added{"added"}else{"removed"},"path":path}),
                );
                (n, record_page(a, offset, n, rows)?)
            } else {
                let rows=docs.iter().skip(offset).take(limit).map(|d|json!({"kind":d.kind,"path":d.path,"groups":d.groups,"indexed":d.indexed,"detached":d.detached,"detail":d.detail}));
                (n, record_page(a, offset, n, rows)?)
            }
        } else {
            if a.get("snapshot").is_some() {
                return Err(INVALID);
            }
            let matches = self
                .layouts
                .named
                .iter()
                .filter(|(name, data)| preview::matches(name, data, &q))
                .collect::<Vec<_>>();
            let n = matches.len();
            let rows=matches.into_iter().skip(offset).take(limit).map(|(name,data)|json!({
                "name":name,"summary":summary(data),"shortcuts":self.layouts.shortcuts.get(name),
                "commandId":self.layouts.command_ids.get(name),"canLoad":self.can_switch_layout(name) && self.layout_ready().is_ok() && self.manager.as_ref().is_none_or(|m|m.editing.is_none())}));
            (n, record_page(a, offset, n, rows)?)
        };
        if offset > total {
            return Err(INVALID);
        }
        out["items"] = json!(items);
        out["nextOffset"] = json!(next);
        out["total"] = json!(total);
        Ok(out)
    }

    pub(crate) fn mcp_layouts(
        &mut self,
        tool: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if !self.workspace.workspaces || self.v.name().is_none() {
            return Err("Enable workspaces in an open vault");
        }
        let token = self.layout_token(cx)?;
        if tool == "desktop_layouts" {
            return self.read_layouts(a, &token, w, cx);
        }
        if a["token"] != token {
            return Err(STALE);
        }
        let op = a["operation"].as_str().ok_or(INVALID)?;
        let allowed: &[&str] = match op {
            "show" | "close" | "cancel" | "collapse" => &[],
            "filter" => &["query"],
            "set" => &["value"],
            "expand" | "rename" | "copy" | "replace" | "delete" => &["name"],
            "load" => &["name", "reviewed"],
            "apply" => &["name", "snapshot", "reviewed"],
            _ => return Err(INVALID),
        };
        check_parameters(a, allowed)?;
        if self.manager.as_ref().is_some_and(|m| m.composing(cx)) || cx.has_active_drag() {
            return Err("Finish manager input first");
        }
        if matches!(op, "close" | "cancel") {
            let m = self.manager.as_ref().ok_or(INVALID)?;
            if op == "cancel" && m.editing.is_some() {
                self.cancel_named(w, cx)
            } else if op == "close" && m.editing.is_none() {
                self.manage(Cmd::DismissLayouts, w, cx)
            } else {
                return Err(INVALID);
            }
            return Ok(json!({"state":if op=="close"{"closed"}else{"cancelled"}}));
        }
        if self.jump_busy(cx)
            || self.rename.is_some()
            || self.deleting.is_some()
            || self.mark_edit.is_some()
            || self.mcp_background_except_forms()
            || self.trash.is_some()
            || self.drafts.is_some()
            || self.file_host.is_some()
        {
            return Err("Finish the current operation first");
        }
        if op == "show" {
            self.show_manager(w, cx);
            if self.manager.is_none() {
                return Err(INVALID);
            }
            return Ok(json!({"state":"open"}));
        }
        let m = self
            .manager
            .as_mut()
            .ok_or("Open the workspace manager first")?;
        if m.editing.is_some() && !matches!(op, "set" | "apply") {
            return Err("Finish or cancel the pending workspace edit");
        }
        let name = || a["name"].as_str().ok_or(INVALID);
        match op {
            "filter" | "set" => {
                let filtering = op == "filter";
                if m.editing.as_ref().is_some_and(|e| !e.op.needs_name()) {
                    return Err(INVALID);
                }
                let text = a[if filtering { "query" } else { "value" }]
                    .as_str()
                    .filter(|s| !s.chars().any(char::is_control))
                    .ok_or(INVALID)?;
                let input = if filtering { &m.filter } else { &m.name };
                input.update(cx, |v, cx| {
                    v.set_value(text.to_owned(), w, cx);
                    v.focus(w, cx)
                });
                if filtering {
                    m.reset_filter()
                } else {
                    m.cursor = None
                }
                m.message.clear();
            }
            "collapse" => m.expanded = None,
            "expand" | "rename" | "copy" | "replace" | "delete" | "load" => {
                let name = name()?;
                let data = self.layouts.named.get(name).ok_or(INVALID)?;
                if !preview::matches(name, data, &m.query(cx)) {
                    return Err("Clear the filter or choose a visible workspace");
                }
                if op == "load" {
                    if a["reviewed"] != true {
                        return Err("Review the saved layout before loading");
                    }
                    let result = self.switch_layout(name, w, cx);
                    cx.notify();
                    return Ok(match result {
                        Ok(missing) => {
                            json!({"state":"loaded","missing":missing,"windowsPending":self.layout_ready().is_err()})
                        }
                        Err(error) => json!({"state":"rejected","error":error}),
                    });
                }
                m.expanded = Some(name.to_owned());
                if op != "expand" {
                    let action = match op {
                        "rename" => Operation::Rename,
                        "copy" => Operation::Copy,
                        "replace" => Operation::Replace,
                        "delete" => Operation::Delete,
                        _ => return Err(INVALID),
                    };
                    self.edit_named(name, action, w, cx);
                }
            }
            "apply" => {
                if a["reviewed"] != true
                    || m.editing.as_ref().map(|e| e.source.as_str()) != a["name"].as_str()
                {
                    return Err("Review the current form and supply the exact source name");
                }
                if m.editing
                    .as_ref()
                    .is_none_or(|e| e.op == Operation::Replace)
                {
                    if a["snapshot"] != snapshot_id(&self.snapshot(w, cx))? {
                        return Err(STALE);
                    }
                } else if a.get("snapshot").is_some() {
                    return Err(INVALID);
                }
                return Ok(match self.submit_layout(w, cx) {
                    Ok(message) => json!({"state":"saved","message":message}),
                    Err(error) => json!({"state":"rejected","error":error}),
                });
            }
            _ => return Err(INVALID),
        }
        cx.notify();
        Ok(json!({"state":"updated"}))
    }
}
