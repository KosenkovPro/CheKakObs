use super::*;

pub(super) struct Job {
    vault: Arc<Vault>,
    lang: vault::UiLanguage,
    scope: board::CanvasHistoryScope,
    owner: Option<EntityId>,
}

impl Job {
    pub(super) fn new(d: &Desk, a: &Value, owner: Option<EntityId>) -> Result<Self, &'static str> {
        let path = a["path"].as_str().ok_or("Missing path")?;
        let revision = a["revision"]
            .as_str()
            .ok_or("Supply the current Canvas revision")?;
        if a.get("token").is_some() {
            return Err("Unexpected movement token");
        }
        let direction = if owner.is_none() {
            if a["section"] != "history" || a.get("operation").is_some() {
                return Err("Expected section=history");
            }
            check_parameters(
                a,
                &[
                    "section",
                    "filter",
                    "snapshot",
                    "offset",
                    "itemOffset",
                    "limit",
                ],
            )?;
            None
        } else if a["operation"] == "restore" {
            check_parameters(a, &["snapshotId"])?;
            a["snapshotId"].as_str().ok_or("Missing snapshotId")?;
            None
        } else {
            check_parameters(a, &[])?;
            Some(match a["operation"].as_str() {
                Some("undo") => false,
                Some("redo") => true,
                _ => return Err("Invalid Canvas history operation"),
            })
        };
        let scope = d.canvas_history_scope(path, revision, direction, owner.is_none())?;
        Ok(Self {
            vault: d.v.clone(),
            lang: d.appearance.language,
            scope,
            owner,
        })
    }
}

impl Reviews {
    pub(super) async fn finish_canvas_history(
        &mut self,
        job: Job,
        req: &Request,
        executor: &BackgroundExecutor,
    ) -> Reply {
        let Job {
            vault,
            lang,
            scope,
            owner,
        } = job;
        let expired = req.expired.clone();
        let deadline = req.deadline;
        let a = req.args.clone();
        let cancelled = move || expired.load(Ordering::Acquire) || Instant::now() >= deadline;
        let Some(owner) = owner else {
            return executor
                .spawn(async move {
                    let stop = || cancelled() || scope.expired();
                    let rows = vault
                        .canvas_history_until(&scope.key, stop)
                        .map_err(|_| "History unavailable. Refresh the Canvas revision.")?;
                    let path = a["path"].as_str().ok_or("Missing path")?;
                    let revision = a["revision"].as_str().ok_or("Missing revision")?;
                    let page = history::snapshot_page(
                        path,
                        revision,
                        None,
                        &a,
                        rows.iter().map(|s| (s.id(), s.label_in(lang), s.origin())),
                        stop,
                    )?;
                    if stop() {
                        return Err("History expired");
                    }
                    Ok(page)
                })
                .await;
        };
        let v = vault.clone();
        let (scope, plan, review) = executor
            .spawn(async move {
                let stop = || cancelled() || scope.expired();
                if stop() {
                    return Err("Canvas history expired");
                }
                let plan = if let Some(step) = scope.step() {
                    v.plan_canvas_step_in(step, lang)
                } else {
                    let rows = v
                        .canvas_history_until(&scope.key, stop)
                        .map_err(|_| "History unavailable")?;
                    let selected = rows
                        .iter()
                        .find(|row| a["snapshotId"] == row.id())
                        .ok_or("Snapshot unavailable")?;
                    v.plan_canvas_restore_in(selected, lang)
                }
                .map_err(|_| "Cannot prepare this version. Refresh the Canvas and history.")?;
                if stop() {
                    return Err("Canvas history expired");
                }
                let review = json!({"request":a,"impact":plan.impact(),"summary":plan.summary(),"reportLanguage":lang.key(),"report":plan.report()});
                Ok((scope, plan, review))
            })
            .await?;
        if scope.expired() || req.expired.load(Ordering::Acquire) || Instant::now() >= deadline {
            return Err("Canvas history expired");
        }
        let path = req.args["path"].as_str().ok_or("Missing path")?;
        self.prepare(
            &vault,
            owner,
            path,
            Change::CanvasHistory(scope, plan),
            review,
        )
    }
}
