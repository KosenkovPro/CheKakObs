use super::*;
mod property;
use sha2::{Digest, Sha256};

#[derive(Default)]
pub(super) struct Reviews {
    sequence: u64,
    pending: Option<Pending>,
    canvas_cut: Option<(String, String)>,
    fragment_list: Option<Arc<Vault>>,
    evaluation: Option<PreviewJob>,
}
enum PreviewJob {
    Fragment(Arc<Vault>),
    Table(Evaluation),
    Image(String, Vec<u8>),
}
impl PreviewJob {
    fn run(self, expired: Arc<AtomicBool>, deadline: Instant, change: &mut Change) -> Reply {
        match self {
            Self::Fragment(vault) => {
                let Change::Board(plan, _) = change else {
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
    change: Change,
}
enum Change {
    Property(Box<property::Plan>),
    Cell(Box<bases::CellPlan>),
    Board(vault::board::CardPlan, std::sync::Weak<()>),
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
        if offset != self.cursor || offset >= self.review.len() {
            return Err("Use nextOffset from the preceding review page or prepare a new plan");
        }
        let mut end = (offset + 16384).min(self.review.len());
        while !self.review.is_char_boundary(end) {
            end -= 1
        }
        self.cursor = end;
        let done = end == self.review.len();
        Ok(
            json!({"path":self.path,"plan":self.plan,"review":&self.review[offset..end],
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
impl Reviews {
    pub(super) async fn finish(
        &mut self,
        reply: Reply,
        req: &Request,
        executor: &BackgroundExecutor,
    ) -> Reply {
        if let Some(v) = self.fragment_list.take() {
            reply?;
            let a = req.args.clone();
            let expired = req.expired.clone();
            let deadline = req.deadline;
            return executor.spawn(async move{
                let file=a["fragmentsFor"].as_str().ok_or("Missing file")?;
                let blocks=a["blocks"]==true;
                let (rev,rows)=v.canvas_fragments(file,blocks).map_err(|_|"Expected an indexed Markdown note up to 256 KiB or a Bases definition")?;
                if expired.load(Ordering::Acquire)||Instant::now()>=deadline{return Err("Fragment list expired");}
                let offset=a["offset"].as_u64().unwrap_or_default() as usize;
                if (offset>0||a.get("itemOffset").is_some()||a.get("fragmentRevision").is_some()) && a["fragmentRevision"]!=rev{
                    return Err("File changed. Restart fragmentsFor at offset zero");
                }
                let limit=a["limit"].as_u64().unwrap_or(25) as usize;
                let total=rows.len();
                let records=rows.into_iter().skip(offset).take(limit).map(|(part,label)|json!({"subpath":part,"label":label}));
                let (items,next)=record_page(&a,offset,total,records)?;
                Ok(json!({"path":a["path"],"revision":a["revision"],"fragmentsFor":file,"fragmentRevision":rev,"collection":if blocks{"blocks"}else if v.is_base(file){"views"}else{"headings"},"items":items,"total":total,"nextOffset":next}))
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
        if name == "desktop_properties" {
            return property::read(d, views, a, cx);
        }
        let path = a["path"].as_str().ok_or("Missing path")?;
        if name == "desktop_canvas" {
            check_parameters(
                a,
                &[
                    "fragmentsFor",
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
                | "desktop_property_plan"
        ) {
            self.pending = None;
            if d.mcp_dialog_open() || d.jump_busy(cx) {
                return Err("Workspace busy");
            }
            let (change, review) = if name == "desktop_canvas_plan" {
                let clip = self
                    .canvas_cut
                    .as_ref()
                    .filter(|(token, _)| a["clipToken"] == *token)
                    .map(|(_, text)| text.as_str());
                let (plan, generation, sample) = d.mcp_plan_canvas(a, clip, cx)?;
                if plan.has_fragment() {
                    self.evaluation = Some(PreviewJob::Fragment(d.v.clone()));
                } else if let Some(bytes) = sample {
                    self.evaluation = Some(PreviewJob::Image(
                        a["value"].as_str().ok_or("Missing image path")?.to_owned(),
                        bytes,
                    ));
                }
                let targets = plan
                    .selection_targets()
                    .iter()
                    .map(|target| match target {
                        vault::CanvasMatch::Node(id) => json!({"node":id}),
                        vault::CanvasMatch::Edge(id) => json!({"edge":id}),
                    })
                    .collect::<Vec<_>>();
                let review = json!({"request":a,"preview":plan.token(),"targets":targets,"extraFields":plan.fields(),"removedFields":plan.removed_fields()});
                (Change::Board(plan, generation), review)
            } else if name == "desktop_property_plan" {
                let (plan, review) = property::prepare(d, views, a, cx)?;
                (Change::Property(Box::new(plan)), review)
            } else if name == "desktop_cell_plan" {
                let (plan, review) = d.mcp_plan_cell(a, cx)?;
                (Change::Cell(Box::new(plan)), review)
            } else {
                let (plan, generation, added) = d.mcp_plan_base(a)?;
                if matches!(
                    a["operation"].as_str(),
                    Some(
                        "filters"
                            | "summary"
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
                    let summary = (a["operation"] == "summary" && a.get("expression").is_some())
                        .then(|| a["name"].as_str().unwrap_or_default().to_owned());
                    self.evaluation = Some(PreviewJob::Table(Evaluation {
                        vault: d.v.clone(),
                        request,
                        previous,
                        formula,
                        summary,
                    }));
                }
                let review = json!({"request":a,"before":plan.before(),"after":plan.after(),"preview":plan.preview(),
                    "removedView":plan.removed_view(),"extraFields":plan.fields()});
                (Change::Base(plan, generation, added), review)
            };
            let review = review.to_string();
            self.sequence += 1;
            let plan = digest(&[&format!("{owner:?}/{}", self.sequence), &review]);
            let approval = digest(&[&review, &plan]);
            let mut pending = Pending {
                tree: Arc::downgrade(&d.v),
                owner,
                path: path.into(),
                plan,
                approval,
                change,
                review,
                cursor: 0,
            };
            let reply = if self.evaluation.is_some() {
                Value::Null
            } else {
                pending.page(0)?
            };
            self.pending = Some(pending);
            return Ok(reply);
        }
        let p = self
            .pending
            .as_mut()
            .filter(|p| p.owner == owner && p.path == path && a["plan"] == p.plan)
            .ok_or("Missing or superseded plan. Prepare again.")?;
        match name {
            "desktop_document_review" => {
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
                    Change::Cell(plan) => {
                        let note = d.mcp_commit_cell(path, *plan, w, cx)?;
                        d.view_focus.focus(w, cx);
                        cx.notify();
                        return Ok(
                            json!({"saved":true,"path":note,"base":path,"plan":pending.plan}),
                        );
                    }
                    Change::Board(plan, generation) => {
                        d.mcp_commit_canvas(path, &plan, &generation, cx)?;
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
