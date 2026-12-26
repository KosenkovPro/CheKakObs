use super::*;
use crate::mcp_session::{check_parameters, digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Property catalog changed. Refresh desktop_property_catalog.";
const INVALID: &str = "Unavailable property catalog operation or arguments";

pub(super) struct Review {
    pub(super) token: String,
    next: Option<(usize, usize)>,
    approval: Option<String>,
    archive_approval: Option<String>,
}
impl Default for Review {
    fn default() -> Self {
        Self {
            token: digest_hex(&format!("property-batch-{}", next_epoch())),
            next: Some((0, 0)),
            approval: None,
            archive_approval: None,
        }
    }
}
fn number(a: &Value, key: &str, default: usize) -> usize {
    a[key].as_u64().map_or(default, |v| v as usize)
}
fn validate_cursor(a: &Value, token: &str) -> Result<(), &'static str> {
    if (number(a, "offset", 0) > 0 || a.get("itemOffset").is_some() || a.get("token").is_some())
        && a["token"] != token
    {
        return Err(STALE);
    }
    Ok(())
}
impl Batch {
    fn read_batch(&mut self, a: &Value, cx: &App) -> Reply {
        check_parameters(a, &["offset", "itemOffset", "limit"])?;
        validate_cursor(a, &self.review.token)?;
        let mut out = json!({"token":self.review.token,"mode":if self.index.is_none(){"restore"}else{"rename"},
            "state":if self.writing{"writing"}else if self.preparing{"preparing"}else if self.error.is_some(){"error"}else if self.plan.is_some(){"review"}else{"editing"},
            "error":self.error,"property":self.index.map(|i|&self.source.keys[i].name),
            "skipped":self.source.skipped,"dependenciesOmitted":self.usage.omitted});
        if self.index.is_some() {
            let value = self.input.read(cx).value();
            out["newName"] = json!((value.len() <= 16384).then_some(value.as_ref()));
        }
        let Some(plan) = &self.plan else {
            return Ok(out);
        };
        if self.writing || self.input.read(cx).is_composing() {
            return Ok(out);
        }
        if self.index.is_some() && self.input.read(cx).value().as_ref() != plan.target() {
            return Err(STALE);
        }
        let offset = number(a, "offset", 0);
        let cursor = (offset, number(a, "itemOffset", 0));
        if cursor != (0, 0) && self.review.next != Some(cursor) {
            return Err("Read batch pages in sequence starting at offset 0");
        }
        let total = plan.files().len()
            + self.usage.matches.len()
            + self.usage.searches.len()
            + self.usage.incomplete.len();
        let undo = self.index.is_none();
        let files = plan.files().map(|(path, key, row)| {
            let (from, to) = if undo {
                (plan.target(), key)
            } else {
                (key, plan.target())
            };
            json!({"kind":"note","path":path,"line":row+1,"from":from,"to":to})
        });
        let deps = dependency_lines(&self.usage)
            .map(|detail| json!({"kind":"dependency","detail":detail}));
        let (items, next) = record_page(
            a,
            offset,
            total,
            files.chain(deps).skip(offset).take(number(a, "limit", 25)),
        )?;
        self.review.next = next.map(|n| {
            (
                n,
                items
                    .last()
                    .and_then(|v| v["nextItemOffset"].as_u64())
                    .unwrap_or_default() as usize,
            )
        });
        self.review.approval = next
            .is_none()
            .then(|| digest_hex(&format!("reviewed:{}:{}", self.review.token, next_epoch())));
        self.review.archive_approval = (undo && next.is_none())
            .then(|| digest_hex(&format!("archive:{}:{}", self.review.token, next_epoch())));
        if undo {
            out["archiveApproval"] = json!(self.review.archive_approval);
        }
        out["files"] = json!(plan.files().len());
        out["setting"] = json!(plan.setting().map(|(old, kind)| {
            let (from, to) = if undo {
                (plan.target(), old)
            } else {
                (old, plan.target())
            };
            json!({"from":from,"to":to,"format":kind})
        }));
        out["total"] = json!(total);
        out["items"] = json!(items);
        out["nextOffset"] = json!(next);
        out["approval"] = json!(self.review.approval);
        Ok(out)
    }
}

impl CatalogPanel {
    fn catalog_token(&self, workspace: &vault::Workspace, cx: &App) -> String {
        let q = self.input.as_ref().map(|q| q.read(cx).value().to_string());
        digest_hex(
            &json!([
                "properties",
                self.epoch,
                q,
                self.by_count,
                self.expanded,
                workspace.property_types
            ])
            .to_string(),
        )
    }
    fn read_catalog(
        &self,
        data: &Catalog,
        workspace: &vault::Workspace,
        a: &Value,
        token: &str,
        cx: &App,
    ) -> Reply {
        validate_cursor(a, token)?;
        let offset = number(a, "offset", 0);
        let limit = number(a, "limit", 25);
        let (total, (items, next)) = if let Some(name) = a["property"].as_str() {
            if a.get("unused").is_some() {
                return Err(INVALID);
            }
            let key = self
                .indices
                .iter()
                .map(|&i| &data.keys[i])
                .find(|k| k.name == name)
                .ok_or(INVALID)?;
            let n = key.files.len();
            let rows = key
                .files
                .iter()
                .skip(offset)
                .take(limit)
                .map(|path| json!({"path":path.as_ref()}));
            (n, record_page(a, offset, n, rows)?)
        } else if a["unused"] == true {
            let n = self.unused.len();
            let rows = self.unused.iter().skip(offset).take(limit).map(|key| {
                let Some((name, kind)) = workspace.property_types.get(key) else {
                    return json!({"stale":true});
                };
                json!({"property":name,"format":kind})
            });
            (n, record_page(a, offset, n, rows)?)
        } else {
            let n = self.indices.len();
            let rows=self.indices.iter().skip(offset).take(limit).map(|&i|{
                let k=&data.keys[i];
                json!({"property":k.name,"types":k.types,"files":k.files.len(),"format":workspace.property_type(&k.name),
                    "expandedOffset":self.expanded.filter(|(idx,_)|*idx==i).map(|(_,start)|start)})
            });
            (n, record_page(a, offset, n, rows)?)
        };
        if offset > total {
            return Err(INVALID);
        }
        let query = self.input.as_ref().map(|q| q.read(cx).value().to_string());
        Ok(
            json!({"state":"ready","token":token,"scanned":data.scanned,"skipped":data.skipped,"recovery":data.recovery.is_some(),
            "query":query,"order":if self.by_count{"count"}else{"name"},"unusedCount":self.unused.len(),
            "items":items,"nextOffset":next,"total":total}),
        )
    }
}

impl Desk {
    pub(crate) fn mcp_property_catalog(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let read = name == "desktop_property_catalog";
        if read && let Some(job) = a["job"].as_str() {
            if a.as_object().is_none_or(|o| o.len() != 1) {
                return Err(INVALID);
            }
            let (_, result) = self
                .sidebar
                .catalog
                .outcome
                .as_ref()
                .filter(|(id, _)| id == job)
                .ok_or("Unknown or expired batch job")?;
            return Ok(match result {
                None => json!({"state":"writing","job":job}),
                Some(Ok(())) => json!({"state":"completed","job":job}),
                Some(Err(message)) => json!({"state":"error","job":job,"error":message}),
            });
        }
        if !self.workspace.properties
            || !self.sidebar.catalog.active
            || !self.sidebar_visible()
            || self.right_tab() != RightTab::Properties
        {
            return Err("Open All Properties via desktop_execute all-properties");
        }
        if !read
            && (self.mcp_dialog_open()
                || self.jump_busy(cx)
                || cx.has_active_drag()
                || self.sidebar.catalog.writing())
        {
            return Err("Finish current operation first");
        }
        let op = a["operation"].as_str().unwrap_or_default();
        if !read && op != "open" && a.get("path").is_some() {
            return Err(INVALID);
        }
        let p = &mut self.sidebar.catalog;
        if p.writing() {
            return Ok(json!({"state":"writing","job":p.outcome.as_ref().map(|(id,_)|id)}));
        }
        if let Some(b) = &mut p.batch {
            if read {
                return b.read_batch(a, cx);
            }
            if a["token"] != b.review.token || b.writing || b.input.read(cx).is_composing() {
                return Err(STALE);
            }
            if op == "preview" && b.index.is_some() && !b.preparing {
                check_parameters(a, &[])?;
                self.preview_batch(cx);
                return Ok(json!({"state":"preparing"}));
            }
            if op == "cancel" {
                check_parameters(a, &[])?;
                p.batch = None;
                self.focus_document(w, cx);
                cx.notify();
                return Ok(json!({"state":"cancelled"}));
            }
            check_parameters(a, &["approval", "reviewed"])?;
            let archive = op == "archive";
            let approval = if archive {
                &b.review.archive_approval
            } else {
                &b.review.approval
            };
            if !matches!(op, "apply" | "archive")
                || archive && b.index.is_some()
                || a["reviewed"] != true
                || approval
                    .as_ref()
                    .is_none_or(|s| a["approval"] != s.as_str())
            {
                return Err("Read the entire batch and confirm the reviewed operation");
            }
            let plan = b.plan.clone().ok_or(STALE)?;
            let job = b.review.token.clone();
            b.review.approval = None;
            b.review.archive_approval = None;
            b.confirm_archive = archive;
            self.commit_batch(plan, archive, cx);
            let b = self.sidebar.catalog.batch.as_mut().ok_or(STALE)?;
            if !b.writing {
                b.confirm_archive = false;
                return Ok(json!({"state":"rejected","error":b.error}));
            }
            return Ok(json!({"state":"writing","job":job}));
        }
        if !read && op == "refresh" {
            check_parameters(a, &[])?;
            if a["token"] != p.catalog_token(&self.workspace, cx) {
                return Err(STALE);
            }
            p.force = true;
            p.invalidate();
            cx.notify();
            return Ok(json!({"state":"loading"}));
        }
        let data = match &p.data {
            Some(Ok(data)) if p.watch.is_some() && p.token.is_some() => data.clone(),
            Some(Err(e)) if read && p.token.is_some() => {
                return Ok(
                    json!({"state":"error","error":e,"token":p.catalog_token(&self.workspace,cx)}),
                );
            }
            _ if read => return Ok(json!({"state":"loading"})),
            _ => return Err(STALE),
        };
        let token = p.catalog_token(&self.workspace, cx);
        if read {
            return p.read_catalog(&data, &self.workspace, a, &token, cx);
        }
        if a["token"] != token || p.input.as_ref().is_some_and(|q| q.read(cx).is_composing()) {
            return Err(STALE);
        }
        let allowed: &[&str] = match op {
            "filter" => &["query"],
            "sort" => &["order"],
            "expand" => &["property", "offset"],
            "open" | "collapse" | "search" | "resetType" => &["property"],
            "setType" => &["property", "format"],
            "rename" => &["property", "newName"],
            "recover" => &[],
            _ => return Err(INVALID),
        };
        check_parameters(a, allowed)?;
        match op {
            "filter" => {
                let text = a["query"]
                    .as_str()
                    .filter(|s| !s.chars().any(char::is_control))
                    .ok_or(INVALID)?;
                p.input
                    .as_ref()
                    .ok_or(STALE)?
                    .update(cx, |v, cx| v.set_value(text.to_owned(), w, cx));
                p.filter(&self.workspace, cx);
            }
            "sort" => {
                p.by_count = match a["order"].as_str() {
                    Some("count") => true,
                    Some("name") => false,
                    _ => return Err(INVALID),
                };
                p.filter(&self.workspace, cx);
            }
            "recover" if data.recovery.is_some() => self.begin_batch(None, None, w, cx),
            _ => {
                let key = a["property"].as_str().ok_or(INVALID)?;
                let position = p.indices.iter().position(|&i| data.keys[i].name == key);
                if op == "resetType" || op == "setType" {
                    let unused = p.unused.iter().any(|k| {
                        self.workspace
                            .property_types
                            .get(k)
                            .is_some_and(|(n, _)| n == key)
                    });
                    if position.is_none() && !(unused && op == "resetType") {
                        return Err(INVALID);
                    }
                    let kind = if op == "resetType" {
                        None
                    } else {
                        if key.trim() != key || key.chars().any(char::is_control) {
                            return Err(INVALID);
                        }
                        Some(
                            serde_json::from_value::<Format>(a["format"].clone())
                                .map_err(|_| INVALID)?,
                        )
                    };
                    self.set_property_type(key, kind, cx);
                    if self.workspace.property_type(key) != kind {
                        return Ok(json!({"state":"error","error":self.status}));
                    }
                    return Ok(json!({"state":"saved","format":kind,"notesModified":false}));
                }
                let rank = position.ok_or(INVALID)?;
                let i = p.indices[rank];
                let k = &data.keys[i];
                match op {
                    "expand" => {
                        let start = number(a, "offset", 0);
                        if start >= k.files.len() {
                            return Err(INVALID);
                        }
                        p.page = rank / PAGE * PAGE;
                        p.expanded = Some((i, start / FILES * FILES));
                        p.scroll = ScrollHandle::new();
                    }
                    "collapse" if p.expanded.is_some_and(|(index, _)| index == i) => {
                        p.expanded = None
                    }
                    "search"
                        if self.workspace.search_enabled && !key.chars().any(char::is_control) =>
                    {
                        self.find_catalog_key(key, w, cx)
                    }
                    "open" => {
                        let path = a["path"].as_str().ok_or(INVALID)?;
                        if k.files.binary_search_by(|s| s.as_ref().cmp(path)).is_err()
                            || !self.v.contains_note(path)
                        {
                            return Err(INVALID);
                        }
                        self.action(Cmd::Open(path.to_owned()), w, cx);
                    }
                    "rename" if data.recovery.is_none() => {
                        let target = a["newName"]
                            .as_str()
                            .filter(|s| s.trim() == *s && !s.chars().any(char::is_control))
                            .ok_or(INVALID)?;
                        self.begin_batch(Some(i), Some(target.to_owned()), w, cx);
                        self.preview_batch(cx);
                    }
                    _ => return Err(INVALID),
                }
            }
        }
        cx.notify();
        Ok(json!({"state":"dispatched"}))
    }
}
