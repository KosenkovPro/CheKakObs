use super::*;

enum Action {
    List(String),
    Plan(
        EntityId,
        std::sync::Weak<()>,
        Option<vault::bases::PreviousName>,
    ),
}

pub(super) struct Job {
    vault: Arc<Vault>,
    path: String,
    revision: String,
    action: Action,
}

impl Job {
    pub(super) fn list(d: &Desk, a: &Value) -> Result<Self, &'static str> {
        if !d.workspace.bases || !d.workspace.recovery_enabled {
            return Err("Base history disabled");
        }
        if ["formulaName", "issuesOnly"]
            .iter()
            .any(|k| a.get(*k).is_some())
        {
            return Err("Formula parameters are unavailable in history");
        }
        let v = d
            .base
            .as_ref()
            .filter(|v| a["path"] == v.path)
            .ok_or("Focus the requested base first")?;
        let revision = v
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.file_revision())
            .ok_or("Standalone base required")?;
        let token = v.mcp_token(revision);
        if (a["offset"].as_u64().unwrap_or(0) > 0
            || a.get("itemOffset").is_some()
            || a.get("token").is_some())
            && a["token"] != token
        {
            return Err("Base changed. Restart desktop_base at offset zero");
        }
        Ok(Self {
            vault: d.v.clone(),
            path: v.path.clone(),
            revision: revision.into(),
            action: Action::List(token),
        })
    }

    pub(super) fn plan(d: &Desk, a: &Value, owner: EntityId) -> Result<Self, &'static str> {
        if !d.workspace.recovery_enabled {
            return Err("Base history disabled");
        }
        let (doc, generation) = d.mcp_base_context(a)?;
        let previous = if a["operation"] == "previousName" {
            check_parameters(a, &[])?;
            Some(
                doc.previous_name_request()
                    .ok_or("Select a supported view")?,
            )
        } else {
            check_parameters(a, &["snapshotId"])?;
            a["snapshotId"].as_str().ok_or("Missing snapshotId")?;
            None
        };
        Ok(Self {
            vault: d.v.clone(),
            path: a["path"].as_str().ok_or("Missing path")?.into(),
            revision: doc
                .file_revision()
                .ok_or("Standalone base required")?
                .into(),
            action: Action::Plan(owner, generation, previous),
        })
    }
}

fn list_page(
    v: &Vault,
    path: &str,
    revision: &str,
    token: &str,
    a: &Value,
    cancelled: impl Fn() -> bool,
) -> Reply {
    let rows = v
        .base_history(path, revision, &cancelled)
        .map_err(|_| "Base history unavailable. Check revision and snapshot settings.")?;
    snapshot_page(
        path,
        revision,
        Some(token),
        a,
        rows.iter().map(|row| (row.id(), row.label(), row.origin())),
        cancelled,
    )
}

pub(super) fn snapshot_page<'a>(
    path: &str,
    revision: &str,
    token: Option<&str>,
    a: &Value,
    rows: impl Iterator<Item = (&'a str, String, &'a str)>,
    cancelled: impl Fn() -> bool,
) -> Reply {
    let query = a["filter"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let mut entries = Vec::new();
    for (id, label, origin) in rows {
        if cancelled() {
            return Err("History expired");
        }
        if id.contains(&query) || label.to_ascii_lowercase().contains(&query) {
            entries.push((id, label, origin));
        }
    }
    let snapshot = digest_hex(&json!([path, revision, token, query, entries]).to_string());
    let offset = a["offset"].as_u64().unwrap_or(0) as usize;
    if (offset > 0 || a.get("itemOffset").is_some() || a.get("snapshot").is_some())
        && a["snapshot"] != snapshot
    {
        return Err("History changed. Reload at offset zero.");
    }
    if offset > entries.len() {
        return Err("Invalid history offset");
    }
    let limit = a["limit"].as_u64().unwrap_or(25) as usize;
    let records = entries
        .iter()
        .skip(offset)
        .take(limit)
        .map(|(id, label, origin)| json!({"snapshotId":id,"label":label,"originPath":origin}));
    let (items, next) = record_page(a, offset, entries.len(), records)?;
    let mut result = json!({"path":path,"revision":revision,"section":"history",
        "snapshot":snapshot,"total":entries.len(),"items":items,"nextOffset":next});
    if let Some(token) = token {
        result["token"] = json!(token);
    }
    Ok(result)
}

impl Reviews {
    pub(super) async fn finish_history(
        &mut self,
        job: Job,
        req: &Request,
        executor: &BackgroundExecutor,
    ) -> Reply {
        let Job {
            vault,
            path,
            revision,
            action,
        } = job;
        let a = req.args.clone();
        let expired = req.expired.clone();
        let deadline = req.deadline;
        let cancelled = move || expired.load(Ordering::Acquire) || Instant::now() >= deadline;
        match action {
            Action::List(token) => {
                executor
                    .spawn(
                        async move { list_page(&vault, &path, &revision, &token, &a, cancelled) },
                    )
                    .await
            }
            Action::Plan(owner, generation, previous) => {
                let v = vault.clone();
                let file = path.clone();
                let active = generation.clone();
                let cancelled = move || active.strong_count() == 0 || cancelled();
                let (plan, review) = executor
                    .spawn(async move {
                        if cancelled() {
                            return Err("History expired");
                        }
                        let plan = if let Some(source) = previous {
                            source
                                .plan(&v, &file, &cancelled)
                                .map_err(|_| "No matching earlier name for this view")?
                        } else {
                            let entries = v
                                .base_history(&file, &revision, &cancelled)
                                .map_err(|_| "History unavailable")?;
                            let snapshot = entries
                                .iter()
                                .find(|s| a["snapshotId"] == s.id())
                                .ok_or("Snapshot unavailable")?;
                            v.plan_base_restore(&file, &revision, snapshot)
                                .map_err(|_| "Cannot restore this snapshot")?
                        };
                        let check = plan.link_check().ok_or("Missing link check")?;
                        let links = check
                            .scan(&v, &cancelled)
                            .map_err(|_| "Base changed or link scan expired. Prepare again.")?;
                        let mut review = base_review(&a, &plan);
                        review["evaluation"] = json!({"viewLinks":links});
                        Ok((plan, review))
                    })
                    .await?;
                if generation.strong_count() == 0 {
                    return Err("Base changed. Prepare again.");
                }
                self.prepare(
                    &vault,
                    owner,
                    &path,
                    Change::Base(plan, generation, None),
                    review,
                )
            }
        }
    }
}
