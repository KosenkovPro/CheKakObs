use super::*;
use crate::mcp_session::{check_parameters, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Conflict changed. Refresh desktop_conflicts.";
const INVALID: &str = "Operation unavailable in this conflict phase";

impl Desk {
    pub(crate) fn mcp_conflicts(
        &mut self,
        session: &mut recovery_panel::RecoverySession,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let op = if name == "desktop_conflicts" {
            ""
        } else {
            if self.mcp_background_busy()
                || self.rename.is_some()
                || self.deleting.is_some()
                || self.history_blocks_dialogs()
                || self.drafts.is_some()
                || self.trash.is_some()
                || self.q.read(cx).is_composing()
                || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
                || cx.has_active_drag()
                || self
                    .review
                    .as_ref()
                    .is_some_and(|r| r.saving || r.history.is_some())
            {
                return Err("Finish current operation first");
            }
            let op = a["operation"].as_str().ok_or(INVALID)?;
            check_parameters(
                a,
                match op {
                    "compare" => &["mode"],
                    "filterAlternate" => &["query"],
                    "chooseAlternate" | "selectAlternate" => &["destination"],
                    "selectDestination" => &["destination", "destinationRevision"],
                    "setDestinationLayouts" => &["updateLayouts"],
                    "reconnect" => &[
                        "destination",
                        "destinationRevision",
                        "resumeAutosave",
                        "updateLayouts",
                    ],
                    "page" => &["page"],
                    "choose" => &["block", "side"],
                    "resetBlock" => &["block"],
                    _ => &[],
                },
            )?;
            op
        };
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(80) as usize;
        if matches!(op, "inspect" | "switchConflict" | "recoverLinked")
            || op.is_empty() && (a["list"] == true || self.review.is_none())
        {
            let rows: Vec<_> = self.save_owners()
                .filter(|(t, _)| t.conflict.is_some())
                .map(|(t, closed)| {
                    // The editor's base revision stays fixed across repeated external edits.
                    // Bind the list token to the current bytes even before opening a review.
                    let disk = self.v.review_revision(&t.n.path).ok();
                    let state = if disk.is_some() {
                        "present"
                    } else if self.v.note_absent(&t.n.path) {
                        "missing"
                    } else {
                        "unavailable"
                    };
                    json!({
                        "path":t.n.path, "revision":t.n.rev, "owner":format!("{:?}",t.e.entity_id()),
                        "diskState":state, "diskRevision":disk,
                        "detached":t.popout.is_some(), "sourceClosed":closed,
                        "window":t.popout.map(|h|format!("{:?}",h.window_id())),
                        "opening":t.opening,
                        "openOperation":if closed {"recoverLinked"} else {"inspect"},
                        "manualChoices":self.review.as_ref().map_or(0,|r|r.choice_count(Some(t.e.entity_id()))),
                        "save":self.save_snapshot(t,cx), "conflict":t.conflict
                    })
                }).collect();
            let stamp = self
                .review
                .as_ref()
                .map_or(&self.vault_session, |r| &r.request);
            let token = session
                .snapshot(stamp, json!(["conflictList", rows]), a)
                .map_err(|_| STALE)?;
            if op == "recoverLinked" {
                if self.review.is_some() {
                    return Err("Close the current comparison first");
                }
                let mut candidates = self
                    .linked_sources
                    .values()
                    .filter(|t| t.conflict.is_some() && !t.opening && a["path"] == t.n.path);
                let target = self.conflict_target(candidates.next().ok_or(STALE)?);
                if candidates.next().is_some() || !self.inspect_conflict(&target, w, cx) {
                    return Err(STALE);
                }
                return Ok(json!({"operation":op,"path":a["path"],"editorRestored":true}));
            }
            if matches!(op, "inspect" | "switchConflict") {
                if rows
                    .iter()
                    .any(|r| r["path"] == a["path"] && r["sourceClosed"] == true)
                {
                    return Err(
                        "Use recoverLinked with a fresh conflict list token to restore the editor and compare.",
                    );
                }
                let mut candidates = self
                    .tabs
                    .iter()
                    .filter(|t| t.conflict.is_some() && a["path"] == t.n.path);
                let tab = candidates.next().ok_or(STALE)?;
                if tab.opening || candidates.next().is_some() {
                    return Err(STALE);
                }
                if op == "switchConflict" {
                    let id = tab.e.entity_id();
                    if self.review.as_ref().is_none_or(|r| {
                        r.id == id
                            || r.picker
                                .as_ref()
                                .is_some_and(|p| p.input.read(cx).is_composing())
                    }) {
                        return Err(INVALID);
                    }
                    self.review_action(Action::Switch(id), w, cx);
                    if !self.review.as_ref().is_some_and(|r| r.id == id) {
                        return Err(STALE);
                    }
                    return Ok(json!({"operation":op,"path":a["path"]}));
                }
                if self.review.is_some() {
                    return Err("Use switchConflict to change the open comparison");
                }
                let target = self.conflict_target(tab);
                if !self.inspect_conflict(&target, w, cx) {
                    return Err(STALE);
                }
                return Ok(json!({"operation":op,"path":a["path"]}));
            }
            let total = rows.len();
            if offset > total {
                return Err("Invalid conflict offset");
            }
            let (items, next) =
                record_page(a, offset, total, rows.into_iter().skip(offset).take(limit))?;
            return Ok(
                json!({"phase":"list","token":token,"items":items,"total":total,"nextOffset":next,"reviewOpen":self.review.is_some(),"reviewOwner":self.review.as_ref().map(|r|format!("{:?}",r.id))}),
            );
        }
        let r = self.review.as_ref().ok_or(STALE)?;
        if r.history.is_some() {
            return Err("Use desktop_recovery for archive reviews");
        }
        let tab = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == r.id)
            .ok_or(STALE)?;
        let path = &tab.n.path;
        let disk_current = r.data.as_ref().map(|d| {
            (d.disk.is_ok() || d.original_absent)
                && self
                    .v
                    .review_is_current(&d.base.path, r.alternate.as_deref(), &d.disk)
                && (r.alternate.is_some()
                    || d.disk.is_ok()
                    || d.copy_in_root == self.v.missing_copy_folder(&d.base.path))
        });
        let destination_current = r.data.as_ref().and_then(|d| {
            let (target, revision) = d.candidates.get(d.reconnect_choice?)?;
            if r.alternate.as_ref() == Some(target) && d.disk.as_ref().ok() == Some(revision) {
                return disk_current;
            }
            Some(
                self.v
                    .review_is_current(&d.base.path, Some(target), &Ok(revision.clone())),
            )
        });
        let current = tab.conflict.is_some()
            && !tab.e.read(cx).is_composing()
            && !tab.opening
            && r.data.as_ref().is_some_and(|d| {
                d.base.path == *path
                    && d.base.rev == tab.n.rev
                    && tab.e.read(cx).value().as_ref() == d.local.as_ref()
            });
        let mode = match r.mode {
            Mode::DiskLocal => "diskLocal",
            Mode::ThreeWay => "threeWay",
            Mode::BaseDisk => "baseDisk",
            Mode::BaseLocal => "baseLocal",
        };
        let picker = r.picker.as_ref().map(|p| json!({
            "query":p.input.read(cx).value().to_string(), "paths":p.paths,"selected":p.paths.get(p.selected),
            "composing":p.input.read(cx).is_composing()
        }));
        let phase = if picker.is_some() {
            "pickAlternate"
        } else if r.saving {
            "writing"
        } else if r.written {
            "written"
        } else if r.preparing {
            "preparing"
        } else if r.preview.is_some() {
            "preview"
        } else if r.data.is_some() {
            "compare"
        } else {
            "loading"
        };
        let case_path = r
            .data
            .as_ref()
            .filter(|d| {
                phase == "compare"
                    && r.alternate.is_none()
                    && d.disk.is_err()
                    && !d.original_absent
                    && r.picker.is_none()
            })
            .and_then(|_| self.v.case_replacement_hint(path));
        let links_current = r
            .data
            .as_ref()
            .and_then(|d| d.links.as_ref())
            .map(|(index, _)| index.ptr_eq(&Arc::downgrade(&self.v)));
        // An identical path and text can refer to a different editing context
        // after a window transfer, a draft replacement or an autosave.
        let owner = format!("{:?}", tab.e.entity_id());
        let window = tab.popout.map(|h| format!("{:?}", h.window_id()));
        let save = self.save_snapshot(tab, cx);
        let token = session
            .snapshot(
                &r.request,
                json!([
                    "conflict",
                    owner,
                    window,
                    save,
                    tab.opening,
                    path,
                    phase,
                    mode,
                    r.page,
                    r.selected_block,
                    r.notice,
                    r.draft_at_open,
                    current,
                    disk_current,
                    destination_current,
                    picker,
                    r.alternate,
                    self.v.contains_note(path),
                    links_current,
                    case_path,
                    r.data.as_ref().map(|d| (
                        d.reconnect_generation,
                        d.layouts_current(&self.layouts),
                        d.searching.is_some(),
                        d.candidate_start,
                        d.has_next_candidates(),
                        d.visible_candidates(),
                        d.reconnect_choice,
                        d.reconnect_choice.map(|_| (
                            &d.layout_impact.named,
                            d.layout_impact.last,
                            d.layout_impact.recent,
                            &d.layout_impact.warning,
                            d.update_layouts
                        ))
                    ))
                ]),
                a,
            )
            .map_err(|_| STALE)?;
        let pages = if r.preview.is_some() {
            r.preview_pages.len()
        } else {
            r.data.as_ref().map_or(0, |d| d.pages.len())
        };
        let selectable = matches!(r.mode, Mode::DiskLocal | Mode::ThreeWay);
        if op.is_empty() {
            let mut out = json!({"phase":phase,"token":token,"path":path,"mode":mode,"page":r.page,"pages":pages,"localCurrent":current,"diskCurrent":disk_current,"notice":r.notice,"draftVerifiedAtOpen":r.draft_at_open});
            out["owner"] = json!(owner);
            out["window"] = json!(window);
            out["detached"] = json!(tab.popout.is_some());
            out["opening"] = json!(tab.opening);
            out["save"] = save;
            out["totalManualChoices"] = json!(r.choice_count(None));
            out["alternate"] = json!(r.alternate);
            if let Some(picker) = picker {
                out["picker"] = picker;
                return Ok(out);
            }
            if let Some(d) = &r.data {
                let ready = current && disk_current == Some(true);
                out["manualChoices"] = json!(d.decisions.len());
                out["canUndoChoice"] = json!(ready && r.can_replay(false));
                out["canRedoChoice"] = json!(ready && r.can_replay(true));
                out["copyInRoot"] = json!(d.copy_in_root);
                out["diskStateAtOpen"] = json!(d.disk_state());
                out["casePathHint"] = json!(case_path);
                out["canKeepBoth"] = json!(
                    ready
                        && phase == "compare"
                        && d.copy_allowed(r.alternate.is_some())
                        && d.diff.chosen() == 0
                        && d.diff.remaining() == 0
                );
                out["canPickAlternate"] = json!(
                    ready
                        && phase == "compare"
                        && !self.v.contains_note(path)
                        && (r.alternate.is_some() || d.disk.is_err())
                );
                if d.original_absent && phase == "compare" {
                    out["searchingForMatches"] = json!(d.searching.is_some());
                }
                if d.searching.is_none() && !d.candidates.is_empty() && phase == "compare" {
                    out["reconnect"] = json!({
                        "dirty": d.local.as_ref() != d.base.text,
                        "layoutImpact": d.reconnect_choice.map(|_| json!({"named":d.layout_impact.named,"last":d.layout_impact.last,"recent":d.layout_impact.recent,"warning":d.layout_impact.warning,"checked":d.update_layouts,"canUpdate":d.layouts_current(&self.layouts)})),
                        "destinationCurrent": destination_current,
                        "confirmingDestination": d.reconnect_choice.and_then(|i| d.candidates.get(i)).map(|(p, _)| p),
                        "offset": d.candidate_start,
                        "hasPrevious": d.candidate_start > 0,
                        "hasNext": d.has_next_candidates(),
                        "truncated": d.candidate_start > 0 || d.has_next_candidates(),
                        "candidates": d.visible_candidates().iter().map(|(p,rev)| json!({
                            "destination": p, "destinationRevision": rev
                        })).collect::<Vec<_>>()
                    });
                }
                out["comparison"] = json!({"baseRevision":d.base.rev,"diskRevision":d.disk.as_ref().ok(),"diskFormat":d.disk_format.as_ref().ok(),"diskError":d.disk_format.as_ref().err().map(ToString::to_string),"added":d.diff.added,"removed":d.diff.removed,"remaining":d.diff.remaining(),"selectedDisk":d.diff.chosen()});
                out["canPreviewLinks"] = json!(
                    ready
                        && phase == "compare"
                        && selectable
                        && r.alternate.is_some()
                        && d.disk_format.is_ok()
                        && d.diff.remaining() == 0
                );
                if let Some(text) = &r.preview {
                    out["canMerge"] =
                        json!(ready && phase == "preview" && d.writable_preview(&self.v));
                    if let Some((_, report)) = &d.links {
                        let total = report.changes.len() + report.warnings.len();
                        if offset > total {
                            return Err("Invalid link report offset");
                        }
                        let entries = report
                            .warnings
                            .iter()
                            .map(|message| json!({"warning":message}))
                            .chain(
                                report
                                    .changes
                                    .iter()
                                    .map(|message| json!({"change":message})),
                            );
                        let (items, next) =
                            record_page(a, offset, total, entries.skip(offset).take(limit))?;
                        out["linkReport"] = json!({"current":links_current,"changes":report.changes.len(),
                            "warnings":report.warnings.len(),"items":items,"nextOffset":next});
                    }
                    let from = r.preview_pages[r.page].byte;
                    let to = r
                        .preview_pages
                        .get(r.page + 1)
                        .map_or(text.len(), |s| s.byte);
                    out["text"] = json!(&text[from..to]);
                } else {
                    if selectable {
                        let selected = r.selected_block;
                        out["blockCount"] = json!(d.anchors.len());
                        out["selectedBlock"] = json!(selected.map(|i| i + 1));
                        out["selectedOffset"] = json!(
                            selected
                                .and_then(|i| d.block_position(r.page, i))
                                .map(|(offset, _)| offset)
                        );
                    }
                    let total = fragments(&d.diff, &d.pages, r.page).count();
                    if offset > total {
                        return Err("Invalid fragment offset");
                    }
                    // Determine first visible rows before applying the MCP offset, so
                    // fragmented records keep the same bytes across requests.
                    let rows = fragments(&d.diff, &d.pages, r.page)
                        .scan(None, |previous, (line, from, to)| {
                            let block = line.block.filter(|_| selectable);
                            let proposal = block.filter(|_| block != *previous).and_then(|i| d.diff.inline_preview(i));
                            *previous = block;
                            Some((line, from, to, block, proposal))
                        })
                        .skip(offset).take(limit)
                        .map(|(line, from, to, block, proposal)| {
                            json!({
                                "left":line.left, "right":line.right, "text":&line.text[from..to],
                                "continued":from>0, "more":to<line.text.len(), "block":block.map(|i|i+1),
                                "manual":block.is_some_and(|i|d.decisions.contains_key(&i)),
                                "canMergeLine":block.is_some_and(|i|d.diff.can_merge_line(i)),
                                "mergeLineText":proposal,
                                "canCombine":block.is_some_and(|i|d.diff.can_combine(i)),
                                "side":block.map(|i|match d.diff.choice(i){
                                    None=>"pending", Some(BlockChoice::Local)=>"local",
                                    Some(BlockChoice::Disk)=>"disk", Some(BlockChoice::LocalThenDisk)=>"localThenDisk",
                                    Some(BlockChoice::DiskThenLocal)=>"diskThenLocal", Some(BlockChoice::Inline)=>"mergeLine"
                                })
                            })
                        });
                    let (items, next) = record_page(a, offset, total, rows)?;
                    out["items"] = json!(items);
                    out["total"] = json!(total);
                    out["nextOffset"] = json!(next);
                }
            }
            return Ok(out);
        }
        if a["path"] != *path {
            return Err(STALE);
        }
        // A fresh token can still describe a stale comparison. Only allow
        // navigation out of it until the reviewed inputs have been reloaded.
        if (!current || disk_current != Some(true))
            && !matches!(
                op,
                "refresh" | "close" | "cancelAlternate" | "original" | "back" | "compareCasePath"
            )
        {
            return Err(STALE);
        }
        if let Some(p) = &r.picker {
            if p.input.read(cx).is_composing() {
                return Err("Finish composing the path first");
            }
            let input = p.input.clone();
            match op {
                "filterAlternate" => {
                    let query = a["query"]
                        .as_str()
                        .filter(|q| !q.contains(['\n', '\r', '\0']))
                        .ok_or(INVALID)?;
                    input.update(cx, |field, cx| field.set_value(query.to_owned(), w, cx));
                    self.update_alternates(&input, cx);
                    return Ok(json!({"operation":op}));
                }
                "selectAlternate" => {
                    let index = p
                        .paths
                        .iter()
                        .position(|path| a["destination"] == *path)
                        .ok_or(INVALID)?;
                    let p = self
                        .review
                        .as_mut()
                        .and_then(|r| r.picker.as_mut())
                        .ok_or(STALE)?;
                    p.selected = index;
                    p.scroll.scroll_to_item(index);
                    cx.notify();
                    return Ok(json!({"operation":op}));
                }
                "chooseAlternate" => {
                    let destination = a["destination"].as_str().ok_or(INVALID)?;
                    if !current || !self.choose_alternate(&input, destination, w, cx) {
                        return Err(STALE);
                    }
                    return Ok(json!({"operation":op,"alternate":destination}));
                }
                "cancelAlternate" | "close" | "refresh" => {}
                _ => return Err(INVALID),
            }
        }
        let action = match op {
            "cancelAlternate" if r.picker.is_some() => Action::CancelAlternate,
            "close" => Action::Close,
            "refresh" if tab.conflict.is_some() => Action::Refresh,
            _ if !current => return Err(STALE),
            "page" if matches!(phase, "compare" | "preview") => Action::Page(
                a["page"]
                    .as_u64()
                    .map(|n| n as usize)
                    .filter(|n| *n < pages)
                    .ok_or(INVALID)?,
            ),
            "back" if matches!(phase, "preview" | "preparing") => Action::Back,
            "merge"
                if phase == "preview"
                    && r.data.as_ref().is_some_and(|d| d.writable_preview(&self.v)) =>
            {
                Action::Merge
            }
            _ if phase == "compare" => {
                let d = r.data.as_ref().ok_or(STALE)?;
                match op {
                    "compareCasePath"
                        if case_path.as_ref().is_some_and(|p| a["destination"] == *p) =>
                    {
                        Action::CompareCasePath
                    }
                    "pickAlternate"
                        if !self.v.contains_note(path)
                            && (r.alternate.is_some() || d.disk.is_err()) =>
                    {
                        Action::PickAlternate
                    }
                    "original" if r.alternate.is_some() => Action::Show(r.id),
                    "nextDestinations" | "previousDestinations" => {
                        if !self.page_candidates(op == "nextDestinations", cx) {
                            return Err(INVALID);
                        }
                        return Ok(json!({"operation":op}));
                    }
                    "setDestinationLayouts" => {
                        let checked = a["updateLayouts"].as_bool().ok_or(INVALID)?;
                        if destination_current != Some(true)
                            || d.searching.is_some()
                            || d.reconnect_choice.is_none()
                            || d.reviewed_layouts.is_none()
                            || checked && !d.layouts_current(&self.layouts)
                        {
                            return Err(STALE);
                        }
                        let d = self
                            .review
                            .as_mut()
                            .and_then(|r| r.data.as_mut())
                            .ok_or(STALE)?;
                        if d.update_layouts != checked {
                            d.advance_selection();
                            d.update_layouts = checked;
                            cx.notify();
                        }
                        return Ok(json!({"operation":op,"checked":checked}));
                    }
                    "selectDestination" | "cancelDestination" => {
                        if d.searching.is_some() {
                            return Err(STALE);
                        }
                        let selection = if op == "cancelDestination" {
                            d.reconnect_choice.ok_or(INVALID)?;
                            None
                        } else {
                            if d.reconnect_choice.is_some() {
                                return Err(INVALID);
                            }
                            Some(
                                d.candidate_start
                                    + d.visible_candidates()
                                        .iter()
                                        .position(|(p, rev)| {
                                            a["destination"] == *p
                                                && a["destinationRevision"] == *rev
                                        })
                                        .ok_or(STALE)?,
                            )
                        };
                        if !self.select_reconnect(selection) {
                            return Err(STALE);
                        }
                        cx.notify();
                        return Ok(json!({"operation":op}));
                    }
                    "reconnect" => {
                        if destination_current == Some(false) {
                            return Err(STALE);
                        }
                        let destination = a["destination"].as_str().ok_or(INVALID)?;
                        let revision = a["destinationRevision"].as_str().ok_or(INVALID)?;
                        let dirty = a["resumeAutosave"].as_bool().ok_or(INVALID)?;
                        let update = match a.get("updateLayouts") {
                            Some(value) => value.as_bool().ok_or(INVALID)?,
                            None => false,
                        };
                        if (dirty || update)
                            && d.reconnect_choice
                                .and_then(|i| d.candidates.get(i))
                                .is_none_or(|(p, _)| p != destination)
                        {
                            return Err(STALE);
                        }
                        self.reconnect_editor(destination, revision, dirty, update, w, cx)
                            .map_err(|_| "Cannot reconnect. Refresh comparison, check both paths, open tabs, layouts and draft storage.")?;
                        return Ok(
                            json!({"operation":op,"destination":destination,"dirty":dirty,"layoutsUpdated":update}),
                        );
                    }
                    "compare" => Action::Compare(match a["mode"].as_str() {
                        Some("baseLocal") => Mode::BaseLocal,
                        Some("baseDisk") if d.disk_format.is_ok() => Mode::BaseDisk,
                        Some("diskLocal") if d.disk_format.is_ok() => Mode::DiskLocal,
                        Some("threeWay") if d.disk_format.is_ok() => Mode::ThreeWay,
                        _ => return Err(INVALID),
                    }),
                    "choose" | "resetBlock" if selectable && d.disk_format.is_ok() => {
                        let i = a["block"]
                            .as_u64()
                            .and_then(|n| n.checked_sub(1))
                            .ok_or(INVALID)? as usize;
                        if !fragments(&d.diff, &d.pages, r.page)
                            .any(|(line, _, _)| line.block == Some(i))
                        {
                            return Err(INVALID);
                        }
                        match a["side"].as_str() {
                            _ if op == "resetBlock" && d.decisions.contains_key(&i) => {
                                Action::ResetBlock(i)
                            }
                            _ if op == "resetBlock" => return Err(INVALID),
                            Some("local") => Action::Choose(i, BlockChoice::Local),
                            Some("mergeLine") if d.diff.can_merge_line(i) => {
                                Action::Choose(i, BlockChoice::Inline)
                            }
                            Some("localThenDisk") if d.diff.can_combine(i) => {
                                Action::Choose(i, BlockChoice::LocalThenDisk)
                            }
                            Some("diskThenLocal") if d.diff.can_combine(i) => {
                                Action::Choose(i, BlockChoice::DiskThenLocal)
                            }
                            Some("disk") if d.diff.choice(i) == Some(BlockChoice::Disk) => {
                                return Ok(json!({"operation":op,"changed":false}));
                            }
                            Some("disk") => Action::Choose(i, BlockChoice::Disk),
                            _ => return Err(INVALID),
                        }
                    }
                    "resetChoices" if selectable && !d.decisions.is_empty() => Action::ResetChoices,
                    "undoChoice" if r.can_replay(false) => Action::ReplayChoice(false),
                    "redoChoice" if r.can_replay(true) => Action::ReplayChoice(true),
                    "nextConflict" if selectable && d.diff.remaining() > 0 => Action::NextConflict,
                    "previousConflict" if selectable && d.diff.remaining() > 0 => {
                        Action::PreviousConflict
                    }
                    "nextBlock" if !d.anchors.is_empty() => Action::NextBlock,
                    "previousBlock" if !d.anchors.is_empty() => Action::PreviousBlock,
                    "previewLinks"
                        if selectable
                            && r.alternate.is_some()
                            && d.disk_format.is_ok()
                            && d.diff.remaining() == 0 =>
                    {
                        Action::PreviewLinks
                    }
                    "preview"
                        if selectable
                            && d.disk.is_ok()
                            && d.diff.chosen() > 0
                            && d.diff.remaining() == 0 =>
                    {
                        Action::Preview
                    }
                    "keepBoth"
                        if d.copy_allowed(r.alternate.is_some())
                            && d.diff.chosen() == 0
                            && d.diff.remaining() == 0 =>
                    {
                        self.keep_both(w, cx);
                        return self.conflict_write_reply(op);
                    }
                    _ => return Err(INVALID),
                }
            }
            _ => return Err(INVALID),
        };
        self.review_action(action, w, cx);
        if op == "merge" {
            return self.conflict_write_reply(op);
        }
        Ok(json!({"operation":op}))
    }
    fn conflict_write_reply(&self, op: &str) -> Reply {
        if !self.review.as_ref().is_some_and(|r| r.saving) {
            return Err("Copy not started. Refresh desktop_conflicts.");
        }
        Ok(json!({"operation":op,"phase":"writing"}))
    }
}
