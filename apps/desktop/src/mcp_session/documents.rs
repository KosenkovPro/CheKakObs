use super::*;
mod canvas_history;
mod history;
mod property;
use sha2::{Digest, Sha256};

#[derive(Default)]
pub(super) struct Reviews {
    sequence: u64,
    pub(super) property_window: Option<(AnyWindowHandle, crate::properties::mirror::Jump)>,
    pending: Option<Pending>,
    canvas_cut: Option<(String, String)>,
    fragment_list: Option<Arc<Vault>>,
    history: Option<history::Job>,
    canvas_history: Option<canvas_history::Job>,
    evaluation: Option<PreviewJob>,
}
enum PreviewJob {
    Fragment(Arc<Vault>),
    BaseLinks(Arc<Vault>, vault::bases::BaseLinkCheck),
    Table(Evaluation),
    EmbeddedDefinition(Arc<Vault>, &'static str),
    Image(String, Vec<u8>),
}
impl PreviewJob {
    fn run(self, expired: Arc<AtomicBool>, deadline: Instant, change: &mut Change) -> Reply {
        match self {
            Self::BaseLinks(vault, check) => {
                let cancelled = || expired.load(Ordering::Acquire) || Instant::now() >= deadline;
                let links = check
                    .scan(&vault, cancelled)
                    .map_err(|_| "Base changed or link scan expired. Prepare again.")?;
                Ok(json!({"viewLinks":links}))
            }
            Self::Fragment(vault) => {
                let Change::Board(plan, ..) = change else {
                    return Err("Missing canvas plan");
                };
                let cancelled = || expired.load(Ordering::Acquire) || Instant::now() >= deadline;
                if cancelled() {
                    return Err("Preview expired");
                }
                plan.inspect_fragment(&vault, |bytes| crate::pdf::count_pages(bytes, cancelled));
                if cancelled() {
                    return Err("Preview expired");
                }
                plan.fragment_review()
                    .cloned()
                    .ok_or("Missing fragment review")
            }
            Self::EmbeddedDefinition(vault, field) => {
                let Change::Embedded(plan) = change else {
                    return Err("Missing embedded definition plan");
                };
                let cancelled = || expired.load(Ordering::Acquire) || Instant::now() >= deadline;
                let (report,_,links)=plan.inspected_job()(&vault,&cancelled)
                    .map_err(|_|"Embedded definition evaluation failed or expired. Check affected views and refresh the block.")?;
                let mut evaluation = json!({(field):report});
                if let Some(links) = links {
                    evaluation["viewLinks"] = json!(links);
                }
                Ok(evaluation)
            }
            Self::Table(job) => job.run(expired, deadline),
            Self::Image(path, bytes) => {
                if expired.load(Ordering::Acquire) || Instant::now() >= deadline {
                    return Err("Preview expired");
                }
                let (_, [width, height]) = pictures::group_image(&path, &bytes)
                    .map_err(|_| "Cannot decode background image")?;
                let sha256 = Sha256::digest(&bytes)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>();
                Ok(
                    json!({"image":path,"width":width,"height":height,"bytes":bytes.len(),"sha256":sha256}),
                )
            }
        }
    }
}
struct Evaluation {
    vault: Arc<Vault>,
    request: vault::bases::FilterPreview,
    formula: Option<String>,
    summary: Option<String>,
    previous: Vec<String>,
}
struct Pending {
    tree: std::sync::Weak<Vault>,
    owner: EntityId,
    path: String,
    plan: String,
    approval: String,
    review: String,
    cursor: usize,
    pages: Vec<usize>,
    change: Change,
}
enum Change {
    Property(Box<property::Plan>),
    Cell(Box<bases::CellPlan>),
    Card(Box<bases::CardPlan>),
    Range(Box<bases::PastePlan>),
    Embedded(Box<bases::DefinitionPlan>),
    CanvasHistory(board::CanvasHistoryScope, vault::board::CanvasRestore),
    LiveBoard(board::LiveReview),
    Board(
        vault::board::CardPlan,
        std::sync::Weak<()>,
        Vec<vault::CanvasMatch>,
    ),
    Base(vault::bases::RenamePlan, std::sync::Weak<()>, Option<usize>),
}

fn digest(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part.len().to_le_bytes());
        hash.update(part.as_bytes());
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

impl Pending {
    fn page(&mut self, offset: usize) -> Reply {
        if offset >= self.review.len()
            || (offset != self.cursor && self.pages.binary_search(&offset).is_err())
        {
            return Err("Use nextOffset from the preceding page or repeat an issued offset");
        }
        let mut end = (offset + 16384).min(self.review.len());
        while !self.review.is_char_boundary(end) {
            end -= 1
        }
        // Retrying an issued page must never rewind or skip the review frontier.
        if offset == self.cursor {
            self.pages.push(offset);
            self.cursor = end;
        }
        let done = end == self.review.len();
        Ok(
            json!({"path":self.path,"plan":self.plan,"review":&self.review[offset..end],
            "offset":offset,"totalBytes":self.review.len(),"reviewedBytes":self.cursor,
            "nextOffset":(!done).then_some(end),"approval":done.then_some(&self.approval)}),
        )
    }
}
impl Evaluation {
    fn run(self, expired: Arc<AtomicBool>, deadline: Instant) -> Reply {
        let cancelled = || expired.load(Ordering::Acquire) || Instant::now() >= deadline;
        let other = if let Some(name) = self.summary {
            self.request
                .check_summary_views(&self.vault, &name, cancelled)
                .map_err(|_| "Summary failed in another view")?
        } else {
            String::new()
        };
        let table = self
            .request
            .evaluate_with_formula(&self.vault, self.formula.as_deref(), cancelled)
            .map_err(
                |_| "Cannot evaluate the proposed view. Check expressions and refresh the base.",
            )?;
        let original: std::collections::HashSet<_> =
            self.previous.iter().map(String::as_str).collect();
        let current: std::collections::HashSet<_> =
            table.rows.iter().map(|r| r.path.as_str()).collect();
        let formula = self
            .formula
            .as_ref()
            .map(|key| {
                (0..table.headers.len())
                    .find(|i| table.column_key(*i) == Some(key.as_str()))
                    .ok_or("Missing formula output")
            })
            .transpose()?;
        let sample=table.rows.iter().take(20).map(|row|{
            json!({"path":row.path,"group":row.group,"formula":formula.and_then(|i|row.cells.get(i)).map(|s|s.chars().take(512).collect::<String>())})
        }).collect::<Vec<_>>();
        let added = table
            .rows
            .iter()
            .filter(|row| !original.contains(row.path.as_str()))
            .map(|r| &r.path);
        let removed = self
            .previous
            .iter()
            .filter(|path| !current.contains(path.as_str()));
        if cancelled() {
            return Err("Preview expired");
        }
        Ok(
            json!({"beforeRows":self.previous.len(),"afterRows":table.rows.len(),"sample":sample,
            "addedCount":added.clone().count(),"removedCount":removed.clone().count(),
            "addedSample":added.take(20).collect::<Vec<_>>(),"removedSample":removed.take(20).collect::<Vec<_>>(),
            "skipped":table.skipped,"incompleteYaml":table.incomplete_yaml,"incompleteBacklinks":table.incomplete_backlinks,
            "otherViews":other,"summarySample":table.summaries.iter().take(10).collect::<Vec<_>>() }),
        )
    }
}
fn base_review(a: &Value, plan: &vault::bases::RenamePlan) -> Value {
    json!({"request":a,"before":plan.before(),"after":plan.after(),"preview":plan.preview(),
                    "removedView":plan.removed_view(),"extraFields":plan.fields(),"replacedSource":plan.restored_source()})
}

impl Reviews {
    pub(super) fn clear_pending_plan(&mut self) {
        self.pending = None;
    }

    fn prepare(
        &mut self,
        vault: &Arc<Vault>,
        owner: EntityId,
        path: &str,
        change: Change,
        review: Value,
    ) -> Reply {
        let review = review.to_string();
        self.sequence += 1;
        let plan = digest(&[&format!("{owner:?}/{}", self.sequence), &review]);
        let approval = digest(&[&review, &plan]);
        let mut pending = Pending {
            tree: Arc::downgrade(vault),
            owner,
            path: path.into(),
            plan,
            approval,
            change,
            review,
            cursor: 0,
            pages: Vec::new(),
        };
        let reply = if self.evaluation.is_some() {
            Value::Null
        } else {
            pending.page(0)?
        };
        self.pending = Some(pending);
        Ok(reply)
    }

    pub(super) async fn finish(
        &mut self,
        reply: Reply,
        req: &Request,
        executor: &BackgroundExecutor,
    ) -> Reply {
        if let Some(job) = self.canvas_history.take() {
            reply?;
            return self.finish_canvas_history(job, req, executor).await;
        }
        if let Some(job) = self.history.take() {
            reply?;
            return self.finish_history(job, req, executor).await;
        }
        if let Some(v) = self.fragment_list.take() {
            reply?;
            let a = req.args.clone();
            let expired = req.expired.clone();
            let deadline = req.deadline;
            return executor.spawn(async move{
                let file=a["fragmentsFor"].as_str().ok_or("Missing file")?;
                let blocks=a["blocks"]==true;
                let query=a["fragmentQuery"].as_str().unwrap_or("");
                let (rev,index)=v.canvas_fragment_index(file,blocks).map_err(|_|"Expected an indexed Markdown note up to 256 KiB or a Bases definition")?;
                if expired.load(Ordering::Acquire)||Instant::now()>=deadline{return Err("Fragment list expired");}
                let offset=a["offset"].as_u64().unwrap_or_default() as usize;
                if (offset>0||a.get("itemOffset").is_some()||a.get("fragmentRevision").is_some()) && a["fragmentRevision"]!=rev{
                    return Err("File changed. Restart fragmentsFor at offset zero");
                }
                let limit=a["limit"].as_u64().unwrap_or(25) as usize;
                let rows=index.filter(query);
                let total=rows.len();
                if offset>total{return Err("Offset exceeds fragment count");}
                let records=rows.into_iter().skip(offset).take(limit).map(|row|{
                    let marks=row.mark.into_iter().map(|r|[r.start,r.end]).collect::<Vec<_>>();
                    json!({"subpath":row.subpath,"label":row.label,"labelRanges":marks,
                        "firstLine":row.lines.as_ref().map(|r|r.start+1),"lastLine":row.lines.map(|r|r.end)})
                });
                let (items,next)=record_page(&a,offset,total,records)?;
                Ok(json!({"path":a["path"],"revision":a["revision"],"fragmentsFor":file,"fragmentQuery":query,"fragmentRevision":rev,"collection":if blocks{"blocks"}else if v.is_base(file){"views"}else{"headings"},"items":items,"total":total,"nextOffset":next}))
            }).await;
        }
        let Some(job) = self.evaluation.take() else {
            return reply;
        };
        let mut pending = self.pending.take().ok_or("Preview missing")?;
        let expired = req.expired.clone();
        let deadline = req.deadline;
        let (mut pending, result) = executor
            .spawn(async move {
                let result = job.run(expired, deadline, &mut pending.change);
                (pending, result)
            })
            .await;
        let result = result?;
        let mut review: Value =
            serde_json::from_str(&pending.review).map_err(|_| "Invalid review")?;
        review["evaluation"] = result;
        pending.review = review.to_string();
        pending.approval = digest(&[&pending.review, &pending.plan]);
        let page = pending.page(0)?;
        self.pending = Some(pending);
        Ok(page)
    }

    pub(super) fn handle(
        &mut self,
        d: &mut Desk,
        views: &mut tab_search::Views,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        if matches!(name, "desktop_properties" | "desktop_follow_property") {
            return property::inspect(
                d,
                views,
                a,
                name == "desktop_follow_property",
                &mut self.property_window,
                w,
                cx,
            );
        }
        let path = a["path"].as_str().ok_or("Missing path")?;
        if name == "desktop_base" {
            self.history = Some(history::Job::list(d, a)?);
            return Ok(Value::Null);
        }
        if name == "desktop_canvas" && a.get("section").is_some() {
            self.canvas_history = Some(canvas_history::Job::new(d, a, None)?);
            return Ok(Value::Null);
        }
        if name == "desktop_canvas" {
            check_parameters(
                a,
                &[
                    "fragmentsFor",
                    "fragmentQuery",
                    "fragmentRevision",
                    "blocks",
                    "itemOffset",
                    "offset",
                    "limit",
                ],
            )?;
            if a.get("token").is_some()
                || !d.workspace.canvas
                || !d
                    .board
                    .as_ref()
                    .is_some_and(|v| v.ready_for_fragments(path, &a["revision"]))
            {
                return Err("Focus the Canvas and supply its current revision");
            }
            self.fragment_list = Some(d.v.clone());
            return Ok(Value::Null);
        }
        let owner = cx.entity_id();
        if matches!(
            name,
            "desktop_canvas_plan"
                | "desktop_base_plan"
                | "desktop_cell_plan"
                | "desktop_range_plan"
                | "desktop_range_recovery_plan"
                | "desktop_property_plan"
        ) {
            self.pending = None;
            if d.mcp_dialog_open() || d.jump_busy(cx) {
                return Err("Workspace busy");
            }
            if name == "desktop_canvas_plan" && a["operation"] == "draftPreview" {
                let (guard, review) = d.prepare_live_canvas(a, w, cx)?;
                return self.prepare(&d.v, owner, path, Change::LiveBoard(guard), review);
            }
            if name == "desktop_canvas_plan"
                && matches!(a["operation"].as_str(), Some("restore" | "undo" | "redo"))
            {
                self.canvas_history = Some(canvas_history::Job::new(d, a, Some(owner))?);
                return Ok(Value::Null);
            }
            if name == "desktop_base_plan"
                && matches!(a["operation"].as_str(), Some("restore" | "previousName"))
            {
                self.history = Some(history::Job::plan(d, a, owner)?);
                return Ok(Value::Null);
            }
            let (change, review) = if name == "desktop_canvas_plan" {
                let clip = self
                    .canvas_cut
                    .as_ref()
                    .filter(|(token, _)| a["clipToken"] == *token)
                    .map(|(_, text)| text.as_str());
                let selected = d.canvas_geometry_selection(a);
                let (plan, generation, sample) = d.mcp_plan_canvas(a, clip, cx)?;
                if plan.has_fragment() {
                    self.evaluation = Some(PreviewJob::Fragment(d.v.clone()));
                } else if let Some(bytes) = sample {
                    self.evaluation = Some(PreviewJob::Image(
                        a["value"].as_str().ok_or("Missing image path")?.to_owned(),
                        bytes,
                    ));
                }
                let focus = if plan.selection_targets().is_empty() {
                    selected
                        .iter()
                        .map(|id| {
                            vault::CanvasMatch::Node(plan.duplicate_id(id).unwrap_or(id).to_owned())
                        })
                        .collect()
                } else {
                    plan.selection_targets().to_vec()
                };
                let targets = focus
                    .iter()
                    .enumerate()
                    .map(|(i, target)| board::target_detail(&plan, i, target))
                    .collect::<Vec<_>>();
                let review = json!({"request":a,"preview":plan.token(),"clipboardReferenceCount":plan.clipboard_reference_count(),"arrangementImpact":plan.arrangement_impact(),"targets":targets,"extraFields":plan.fields(),"removedFields":plan.removed_fields(),"copiedFields":plan.copied_fields(),"preservedFields":plan.preserved_fields()});
                (Change::Board(plan, generation, focus), review)
            } else if name == "desktop_property_plan" {
                let (plan, review) = property::prepare(d, views, a, cx)?;
                (Change::Property(Box::new(plan)), review)
            } else if name == "desktop_range_recovery_plan" {
                let (plan, review) = d.mcp_plan_range_recovery(a, cx)?;
                (Change::Range(Box::new(plan)), review)
            } else if name == "desktop_range_plan"
                && matches!(
                    a["mode"].as_str(),
                    Some(
                        "editFormula"
                            | "createFormula"
                            | "renameFormula"
                            | "removeFormula"
                            | "setSummary"
                            | "renameSummary"
                            | "removeSummary"
                            | "moveColumn"
                            | "setColumns"
                            | "setSort"
                            | "setGrouping"
                            | "setFilters"
                            | "setAppearance"
                            | "setWidth"
                            | "addView"
                            | "duplicateView"
                            | "renameView"
                            | "moveView"
                            | "removeView"
                    )
                )
            {
                let (plan, review) = d.mcp_embedded_edit(a, cx)?;
                let field = match a["mode"].as_str() {
                    Some("setSummary" | "renameSummary" | "removeSummary") => "summaryViews",
                    Some(
                        "moveColumn" | "setColumns" | "setSort" | "setGrouping" | "setFilters"
                        | "setAppearance" | "setWidth" | "addView" | "duplicateView" | "renameView"
                        | "moveView" | "removeView",
                    ) => "tablePreview",
                    _ => "formulaViews",
                };
                self.evaluation = Some(PreviewJob::EmbeddedDefinition(d.v.clone(), field));
                (Change::Embedded(Box::new(plan)), review)
            } else if name == "desktop_range_plan" {
                let (plan, review) = d.mcp_plan_paste(a, cx)?;
                (Change::Range(Box::new(plan)), review)
            } else if name == "desktop_cell_plan"
                && (a.get("embedRow").is_some()
                    || (a["operation"] == "moveCard" && d.mcp_list_move(a)?))
            {
                let (plan, review) = d.mcp_range_cell_plan(a, cx)?;
                (Change::Range(Box::new(plan)), review)
            } else if name == "desktop_cell_plan" {
                let (plan, review) = d.mcp_plan_cell(a, cx)?;
                (Change::Cell(Box::new(plan)), review)
            } else if name == "desktop_base_plan"
                && matches!(a["operation"].as_str(), Some("createCard" | "createItem"))
            {
                let (plan, review) = d.mcp_plan_card(a, cx)?;
                (Change::Card(Box::new(plan)), review)
            } else {
                let (plan, generation, added) = d.mcp_plan_base(a)?;
                if let Some(check) = plan.link_check() {
                    self.evaluation = Some(PreviewJob::BaseLinks(d.v.clone(), check));
                }
                if matches!(
                    a["operation"].as_str(),
                    Some(
                        "filters"
                            | "summary"
                            | "renameSummary"
                            | "removeSummary"
                            | "formula"
                            | "removeFormula"
                            | "renameFormula"
                            | "grouping"
                            | "appearance"
                            | "sort"
                            | "columns"
                    )
                ) {
                    let (doc, _) = d.mcp_base_context(a)?;
                    let request = plan
                        .filter_preview(doc, None)
                        .map_err(|_| "Cannot prepare view preview")?;
                    let previous = doc
                        .table
                        .as_ref()
                        .map_err(|_| "Missing current view")?
                        .rows
                        .iter()
                        .map(|r| r.path.clone())
                        .collect();
                    let formula = (a["operation"] == "formula")
                        .then(|| format!("formula.{}", a["name"].as_str().unwrap_or_default()));
                    let summary = match a["operation"].as_str() {
                        Some("summary") if a.get("expression").is_some() => a["name"].as_str(),
                        Some("renameSummary") => a["newName"].as_str(),
                        _ => None,
                    }
                    .map(str::to_owned);
                    self.evaluation = Some(PreviewJob::Table(Evaluation {
                        vault: d.v.clone(),
                        request,
                        previous,
                        formula,
                        summary,
                    }));
                }
                let review = base_review(a, &plan);
                (Change::Base(plan, generation, added), review)
            };
            return self.prepare(&d.v, owner, path, change, review);
        }
        let p = self
            .pending
            .as_mut()
            .filter(|p| p.owner == owner && p.path == path && a["plan"] == p.plan)
            .ok_or("Missing or superseded plan. Prepare again.")?;
        match name {
            "desktop_document_review" => {
                if !p.tree.ptr_eq(&Arc::downgrade(&d.v)) {
                    return Err("Vault changed. Prepare again.");
                }
                p.page(a["offset"].as_u64().ok_or("Missing offset")? as usize)
            }
            "desktop_document_discard" => {
                self.pending = None;
                Ok(json!({"discarded":true}))
            }
            "desktop_document_apply" => {
                if !p.tree.ptr_eq(&Arc::downgrade(&d.v)) {
                    return Err("Vault changed. Prepare again.");
                }
                if p.cursor != p.review.len()
                    || a["reviewed"] != true
                    || a["approval"] != p.approval
                {
                    return Err(
                        "Read the entire review, inspect additional fields and confirm the exact plan",
                    );
                }
                if d.mcp_dialog_open() || d.jump_busy(cx) {
                    return Err("Workspace busy");
                }
                let pending = self.pending.take().ok_or("No pending plan")?;
                match pending.change {
                    Change::Property(plan) => return plan.apply(d, path, w, cx),
                    Change::Embedded(plan) => {
                        let target = d.apply_embedded_edit(&plan, cx).map_err(|e| {
                            d.status = e;
                            cx.notify();
                            "Embedded Base write unconfirmed. Refresh the block and review again"
                        })?;
                        return Ok(
                            json!({"saved":true,"path":target,"note":path,"plan":pending.plan}),
                        );
                    }
                    Change::Range(plan) => {
                        let outcome=d.apply_paste(&plan,w,cx).map_err(|e|{
                            d.status=e;
                            cx.notify();
                            "Range write failed. Inspect desktop status and affected notes before retrying"
                        })?;
                        return Ok(
                            json!({"saved":outcome.changed>0,"base":path,"notes":outcome.changed,
                            "archived":outcome.archived,"recoveryPending":!outcome.unresolved.is_empty(),
                            "unresolved":outcome.unresolved,"plan":pending.plan}),
                        );
                    }
                    Change::Card(plan) => {
                        let note = d.mcp_commit_card(path, *plan, cx)?;
                        cx.notify();
                        return Ok(
                            json!({"saved":true,"created":true,"path":note,"base":path,"plan":pending.plan}),
                        );
                    }
                    Change::Cell(plan) => {
                        let note = d.mcp_commit_cell(path, *plan, w, cx)?;
                        d.view_focus.focus(w, cx);
                        cx.notify();
                        return Ok(
                            json!({"saved":true,"path":note,"base":path,"plan":pending.plan}),
                        );
                    }
                    Change::LiveBoard(guard) => {
                        if let Some(clip) = d.commit_live_canvas(path, guard, w, cx)? {
                            self.canvas_cut = Some((pending.plan.clone(), clip));
                            d.view_focus.focus(w, cx);
                            cx.notify();
                            return Ok(json!({"saved":true,"path":path,"plan":pending.plan,
                                "clipToken":pending.plan,"systemClipboard":true}));
                        }
                    }
                    Change::CanvasHistory(scope, plan) => {
                        d.commit_canvas_history(path, scope, &plan, cx)?;
                    }
                    Change::Board(plan, generation, focus) => {
                        d.mcp_commit_canvas(path, &plan, focus, &generation, cx)?;
                        if let Some(clip) = plan.cut_fragment() {
                            self.canvas_cut = Some((pending.plan.clone(), clip.to_owned()));
                            d.view_focus.focus(w, cx);
                            cx.notify();
                            return Ok(
                                json!({"saved":true,"path":path,"plan":pending.plan,"clipToken":pending.plan}),
                            );
                        }
                    }
                    Change::Base(plan, generation, added) => {
                        d.mcp_commit_base(path, &plan, &generation, added, cx)?
                    }
                }
                d.view_focus.focus(w, cx);
                cx.notify();
                Ok(json!({"saved":true,"path":path,"plan":pending.plan}))
            }
            _ => Err("Unknown document request"),
        }
    }
}
