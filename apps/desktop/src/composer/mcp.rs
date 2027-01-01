use super::*;
use crate::mcp_session::{check_parameters, digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use vault::Replacement;

const STALE: &str = "Composer changed. Refresh desktop_composition.";

fn placement(a: &Value) -> Result<PlacementMode, &'static str> {
    match a["placement"].as_str() {
        Some("append") => Ok(PlacementMode::Append),
        Some("prepend") => Ok(PlacementMode::Prepend),
        Some("new") => Ok(PlacementMode::New),
        _ => Err("Expected placement append, prepend or new"),
    }
}

// Both sides use the same byte cursor. Boundaries may differ between versions,
// so each side rounds both endpoints down independently, as in the visual diff.
pub(crate) fn versions(
    (path, before, after): (&str, Option<&str>, Option<&str>),
    file: usize,
    offset: usize,
) -> Reply {
    let size = before
        .unwrap_or_default()
        .len()
        .max(after.unwrap_or_default().len());
    if offset > size {
        return Err("Offset exceeds both revisions");
    }
    let end = (offset + 16384).min(size);
    let slice = |text: Option<&str>| {
        text.map(|s| {
            let boundary = |n: usize| {
                let mut i = n.min(s.len());
                while !s.is_char_boundary(i) {
                    i -= 1
                }
                i
            };
            let start = boundary(offset);
            let stop = boundary(end);
            json!({"startByte":start,"endByte":stop,"bytes":s.len(),"text":&s[start..stop]})
        })
    };
    Ok(
        json!({"file":file,"path":path,"offset":offset,"nextOffset":(end<size).then_some(end),
        "before":slice(before),"after":slice(after)}),
    )
}

impl Desk {
    pub(crate) fn mcp_composition(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let read = name == "desktop_composition";
        if read && a.get("resultToken").is_some() {
            return mcp_session::WriteReceipt::poll(self.composition_write.as_ref(), a);
        }
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let file = a["file"].as_u64().map(|n| n as usize);
        let fresh = read
            && offset == 0
            && file.is_none()
            && a.get("token").is_none()
            && a.get("itemOffset").is_none();
        let Some(p) = self
            .picker
            .as_ref()
            .filter(|p| matches!(p.mode, picker::Mode::Compose(_)))
        else {
            if !fresh {
                return Err(STALE);
            }
            return Ok(
                json!({"phase":if self.composition_write.as_ref().is_some_and(|r|r.pending()){"writing"}else{"closed"},
                "status":self.status.chars().take(1024).collect::<String>()}),
            );
        };
        let picker::Mode::Compose(original) = &p.mode else {
            return Err(STALE);
        };
        let plan = p.review.as_ref();
        let req = plan.map_or(original, Composition::request);
        let input = p.input.read(cx);
        let phase = if p.pending
            || (plan.is_none() && !p.destination_query_matches(input.value().as_ref()))
        {
            "pending"
        } else if plan.is_some() {
            "review"
        } else {
            "input"
        };
        let source = self
            .tabs
            .iter()
            .find(|t| Some(t.e.entity_id()) == p.composition_editor);
        let current = source.is_some_and(|t| {
            let e = t.e.read(cx);
            !t.opening
                && t.conflict.is_none()
                && !e.is_composing()
                && t.n.path == req.from
                && t.n.rev == req.rev
                && e.value().as_ref() == t.n.text
                && req
                    .selection
                    .as_ref()
                    .is_none_or(|r| e.selection_summary().0 == 1 && e.selected_range() == *r)
        }) && plan.is_none_or(|p| p.link_format() == self.workspace.links);
        let busy = input.is_composing()
            || self.jump_busy(cx)
            || self.pending_save.is_some()
            || self.recovery_in_progress()
            || cx.has_active_drag()
            || self.rename.is_some()
            || self.deleting.is_some()
            || !self.workspace.composer;
        let warnings = plan.map_or(0, |p| p.warnings().len());
        let files = plan.map_or(0, |p| p.files().len());
        let details = plan.map_or(0, |p| p.details().len());
        let page = p.destination_page();
        let candidates = if phase == "input" {
            p.rows.as_slice()
        } else {
            &[]
        };
        let selected = candidates.get(p.index).and_then(|(_, cmd)| match cmd {
            Cmd::Open(path) => Some(path.as_str()),
            _ => None,
        });
        let page_offset = |forward: bool| {
            candidates.iter().find_map(|(_, cmd)| match cmd {
                Cmd::Page(to) if (*to / 200 + 1 > page) == forward => Some(*to),
                _ => None,
            })
        };
        let rows: Vec<_> = candidates
            .iter()
            .enumerate()
            .filter_map(|(index, (label, cmd))| {
                let Cmd::Open(path) = cmd else { return None };
                Some((index, label, path))
            })
            .collect();
        let total = warnings + files + details + rows.len();
        // A plan is immutable. Its generation changes even if the same
        // destination is planned again in the very same picker.
        let token = digest_hex(
            &json!([
                format!("{:?}", p.input.entity_id()),
                p.composition_generation,
                p.composition_suggestion,
                page,
                p.index,
                rows,
                page_offset(false),
                page_offset(true),
                phase,
                req,
                input.value().as_ref(),
                current,
                files,
                warnings,
                details
            ])
            .to_string(),
        );
        if !fresh && a["token"] != token {
            return Err(STALE);
        }
        if read {
            let mut out = json!({"phase":phase,"token":token,"busy":busy,"sourceCurrent":current,
                "source":req.from,"revision":req.rev,"selectionBytes":req.selection,"extract":req.selection.is_some(),
                "destination":plan.map(|_|&req.to),"placement":plan.map(|_|match req.mode {
                    _ if req.heading.is_some()=>"renameHeading",
                    PlacementMode::Append=>"append",PlacementMode::Prepend=>"prepend",PlacementMode::New=>"new"}),
                "replacement":req.selection.as_ref().map(|_|match req.replacement {
                    Replacement::Link=>"link",Replacement::Embed=>"embed",Replacement::Empty=>"empty"}),
                "templateAvailable":!original.template.is_empty(),"template":if req.mode==PlacementMode::New{&req.template}else{""},
                "headingLine":req.heading.as_ref().map(|(row,_)|row+1),
                "headingTitle":req.heading.as_ref().map(|(_,title)|title),
                "headingBookmarkCount":plan.and_then(Composition::heading_bookmark_count),
                "previousHeadingTitle":original.heading.as_ref().map(|(_,title)|title),
                "trashesSource":req.selection.is_none() && req.heading.is_none(),"query":input.value().as_ref(),
                "suggestedDestination":p.composition_suggestion,
                "fileCount":files,"warningCount":warnings,"detailCount":details,
                "changes":p.composition_changes.as_ref().zip(plan).map(|(changes,plan)|changes.snapshot(plan.change(changes.file))),
                "summaryPage":p.composition_page,"comparison":p.composition_diff.map(|(i,page)|json!({"file":i,"page":page})),
                "error":p.error,"status":self.status.chars().take(512).collect::<String>()});
            if phase == "input" && original.heading.is_none() {
                out["destinationPage"] = json!(page);
                out["hasPreviousPage"] = json!(page_offset(false).is_some());
                out["hasNextPage"] = json!(page_offset(true).is_some());
                out["selectedDestination"] = json!(selected);
                out["selectedIndex"] = json!(selected.map(|_| p.index));
            }
            if let Some(file) = file {
                if a.get("itemOffset").is_some() || a.get("limit").is_some() {
                    return Err("Use only file, token and offset for revisions");
                }
                let page = versions(
                    plan.and_then(|p| p.change(file))
                        .ok_or("Unknown file index")?,
                    file,
                    offset,
                )?;
                out.as_object_mut()
                    .unwrap()
                    .extend(page.as_object().unwrap().clone());
            } else {
                if offset > total {
                    return Err("Offset exceeds review length");
                }
                let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                let destinations = rows.iter().map(|(index, label, path)| {
                    let hit = p.destination_hit(path);
                    json!({
                        "kind":"destination","index":index,"label":label,"destination":path,
                        "selected":*index==p.index,"alias":hit.and_then(|h|h.alias.as_deref()),
                        "match":hit.and_then(|h|h.matched.as_ref()).map(|m|json!({
                            "field":m.field,"kind":m.kind,"byteSpans":m.spans
                        }))
                    })
                });
                let rows=destinations.chain(plan.into_iter().flat_map(|plan|{
                    plan.warnings().iter().map(|s|json!({"kind":"warning","message":s}))
                        .chain(plan.files().enumerate().map(|(i,path)|{
                            let (_,b,a)=plan.change(i).unwrap();
                            json!({"kind":"file","file":i,"path":path,"beforeBytes":b.map(str::len),"afterBytes":a.map(str::len)})
                        }))
                        .chain(plan.details().iter().map(|s|json!({"kind":"link","message":s})))
                }));
                let (items, next) = record_page(a, offset, total, rows.skip(offset).take(limit))?;
                out["items"] = json!(items);
                out["total"] = json!(total);
                out["nextOffset"] = json!(next);
            }
            return Ok(out);
        }
        let operation = a["operation"].as_str().ok_or("Missing operation")?;
        if operation == "cancel" {
            check_parameters(a, &[])?;
            if input.is_composing() {
                return Err("Finish composing first");
            }
            self.dismiss_picker(w, cx);
            return Ok(json!({"phase":"closed"}));
        }
        if phase == "pending" || busy {
            return Err("Wait for the current operation to finish");
        }
        if !current && !matches!(operation, "show" | "edit") {
            return Err("Source or selection changed. Reopen composer.");
        }
        if original.heading.is_some()
            && !matches!(
                operation,
                "search" | "planHeading" | "edit" | "show" | "apply"
            )
        {
            return Err(
                "Expected search, planHeading, edit, show, apply or cancel for heading rename",
            );
        }
        match operation {
            "planHeading" if plan.is_none() && original.heading.is_some() => {
                check_parameters(a, &[])?;
                self.plan_heading_rename(cx);
            }
            "search" if plan.is_none() => {
                check_parameters(a, &["query"])?;
                let query = a["query"].as_str().ok_or("Expected query")?;
                if query.contains(['\n', '\r', '\0']) || query.len() > 16384 {
                    return Err("Expected single-line query up to 16384 bytes");
                }
                p.input.update(cx, |field, cx| {
                    field.set_value(query.to_owned(), w, cx);
                    field.focus(w, cx);
                });
                self.filter_picker(query.to_owned(), 0, cx);
            }
            "refresh" if plan.is_none() => {
                check_parameters(a, &[])?;
                self.refresh_composition_destinations(cx);
            }
            "previousPage" | "nextPage" if plan.is_none() => {
                check_parameters(a, &[])?;
                let to = page_offset(operation == "nextPage").ok_or("No such destination page")?;
                self.filter_picker(input.value().to_string(), to, cx);
            }
            "select" if plan.is_none() => {
                check_parameters(a, &["index", "destination"])?;
                let index = a["index"].as_u64().ok_or("Expected row index")? as usize;
                if !matches!(candidates.get(index), Some((_, Cmd::Open(path))) if Some(path.as_str()) == a["destination"].as_str())
                {
                    return Err("Expected exact destination and index from the current page");
                }
                self.picker.as_mut().unwrap().highlight(index);
                cx.notify();
            }
            "useSuggestion" if plan.is_none() => {
                check_parameters(a, &[])?;
                self.use_composition_suggestion(w, cx)?;
            }
            "plan" | "planSelected" if plan.is_none() => {
                check_parameters(a, &["destination", "placement"])?;
                let dest = a["destination"].as_str().ok_or("Expected destination")?;
                let mode = placement(a)?;
                if operation == "planSelected"
                    && (selected != Some(dest) || mode == PlacementMode::New)
                {
                    return Err("Confirm selectedDestination with placement append or prepend");
                }
                if mode != PlacementMode::New && !self.v.contains_note(dest) {
                    return Err("Expected exact existing note path");
                }
                self.prepare_composition(dest.to_owned(), mode, cx);
                if !self.picker.as_ref().is_some_and(|p| p.pending) {
                    return Err("Planning did not start. Refresh desktop_composition.");
                }
            }
            "options" if plan.is_some() => {
                check_parameters(a, &["placement", "replacement", "template"])?;
                let mut next = req.clone();
                if a.get("placement").is_some() {
                    let mode = placement(a)?;
                    if req.mode == PlacementMode::New || mode == PlacementMode::New {
                        return Err("Return to input to change destination type");
                    }
                    next.mode = mode;
                }
                if let Some(value) = a["replacement"].as_str() {
                    if req.selection.is_none() {
                        return Err("Only extraction has a replacement");
                    }
                    next.replacement = match value {
                        "link" => Replacement::Link,
                        "embed" => Replacement::Embed,
                        "empty" => Replacement::Empty,
                        _ => return Err("Unknown replacement"),
                    };
                }
                if let Some(on) = a["template"].as_bool() {
                    if req.mode != PlacementMode::New || original.template.is_empty() {
                        return Err("No configured template for this destination");
                    }
                    next.template = if on {
                        original.template.clone()
                    } else {
                        String::new()
                    };
                }
                if &next == req {
                    return Err("No option changed");
                }
                self.plan_candidate(next, cx);
            }
            "edit" if plan.is_some() => {
                check_parameters(a, &[])?;
                self.back_to_destinations(cx);
            }
            "show" if plan.is_some() => {
                check_parameters(a, &["file", "page", "change"])?;
                let page = a["page"].as_u64().unwrap_or(0) as usize;
                if let Some(change) = a["change"].as_u64() {
                    let file = file.ok_or("Specify file for change navigation")?;
                    self.show_composition_change(file, change as usize, page, cx)?;
                    return Ok(json!({"dispatched":true,"file":file,"change":change,"page":page}));
                }
                let pages = if let Some(i) = file {
                    let (_, b, a) = plan.and_then(|p| p.change(i)).ok_or("Unknown file index")?;
                    b.unwrap_or_default()
                        .len()
                        .max(a.unwrap_or_default().len())
                        .div_ceil(PART)
                        .max(1)
                } else {
                    total.div_ceil(LIMIT).max(1)
                };
                if page >= pages {
                    return Err("Page outside preview");
                }
                let p = self.picker.as_mut().ok_or(STALE)?;
                p.composition_changes = None;
                p.composition_diff = file.map(|i| (i, page));
                p.composition_page = file.map_or(page, |i| (warnings + i) / LIMIT);
                cx.notify();
                return Ok(json!({"dispatched":true,"pages":pages,"page":page,"file":file}));
            }
            "apply" if plan.is_some() => {
                check_parameters(a, &["source", "destination", "fileCount", "warningCount"])?;
                if a["source"] != req.from
                    || a["destination"] != req.to
                    || a["fileCount"] != files
                    || a["warningCount"] != warnings
                {
                    return Err("Confirm exact source, destination, fileCount and warningCount");
                }
                self.confirm_composition(w, cx);
                if self.move_progress.is_none() {
                    return Err("Write did not start. Refresh desktop_composition.");
                }
                // The completion callback runs on this same UI entity after dispatch.
                self.composition_write = Some(mcp_session::WriteReceipt::start(&token));
                return Ok(json!({"dispatched":true,"resultToken":token}));
            }
            _ => return Err("Operation not available in this phase"),
        }
        Ok(json!({"dispatched":true}))
    }
}
