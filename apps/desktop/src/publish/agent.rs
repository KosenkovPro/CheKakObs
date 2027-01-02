use super::*;
use crate::mcp_session::{digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const FILTERS: [(&str, Filter); 8] = [
    ("all", Filter::All),
    ("new", Filter::New),
    ("changed", Filter::Changed),
    ("unchanged", Filter::Unchanged),
    ("removed", Filter::Removed),
    ("selected", Filter::Selected),
    ("linked", Filter::Linked),
    ("blocked", Filter::Blocked),
];

impl Desk {
    pub(crate) fn mcp_publish(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let p = self
            .publish
            .as_ref()
            .ok_or("Open publish or export-note with desktop_execute")?;
        let write = name == "desktop_publish_control";
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let query = p.input.read(cx).value().to_string();
        let composing = p.input.read(cx).is_composing()
            || p.network.as_ref().is_some_and(|f| f.composing(cx))
            || p.site
                .as_ref()
                .is_some_and(|s| s.title.read(cx).is_composing());
        let filter = FILTERS.iter().find(|(_, v)| *v == p.filter).unwrap().0;
        let plan = p.plan.as_deref();
        let edition = p.edition.as_deref();
        let options = if let Some(form) = &p.site {
            let mut opts = form.options.clone();
            opts.name = form.title.read(cx).value().to_string();
            Some(opts)
        } else {
            plan.map(|v| v.site().clone())
        };
        let (visual, printable) = (
            p.visual.is_some(),
            p.visual.as_ref().is_some_and(|v| v.printable()),
        );
        let mode = if p.busy {
            "pending"
        } else if p.network.is_some() {
            "network"
        } else if p.proof.is_some() {
            "pdfPreview"
        } else if edition.is_some() {
            "review"
        } else if plan.is_none() {
            "error"
        } else if p.site.is_some() {
            "site"
        } else if p.note.is_some() {
            "export"
        } else if p.exceptions {
            "exceptions"
        } else if p.folders {
            "folders"
        } else {
            "files"
        };
        let mut rows = Vec::new();
        let mut sources = Sources::new();
        let mut pending = 0;
        let mut selected_count = 0;
        let mut actions = if p.busy && p.network.is_some() {
            Vec::new()
        } else {
            vec!["close"]
        };
        let mut text = None;
        let mut summary = Value::Null;
        let part = a["part"].as_str().unwrap_or("state");
        if part != "state" && mode != "review" {
            return Err("Preview not ready");
        }
        let mut selection = String::new();
        if let Some(plan) = plan.filter(|_| !p.busy) {
            if let (Some(form), Some(e)) = (&p.network, edition) {
                rows = e
                    .sources()
                    .map(|path| {
                        (
                            path,
                            if path.to_ascii_lowercase().ends_with(".md") {
                                "note"
                            } else {
                                "image"
                            },
                            Some(true),
                        )
                    })
                    .collect();
                summary = form.mcp_state(
                    cx,
                    e,
                    e.strict_line_breaks() == self.workspace.strict_line_breaks,
                    &mut actions,
                );
            } else if let (Some(proof), Some(e)) = (&p.proof, edition) {
                let current = e.strict_line_breaks() == self.workspace.strict_line_breaks;
                summary = json!({"pdf":p.pdf.describe(), "pdfPage":proof.page,
                    "actualSheetMm":proof.actual_sheet_mm, "sheetMatches":proof.sheet_matches(),
                    "pdfPages":proof.count, "bytes":proof.data.len(), "htmlBlake3":e.html_digest(),
                    "matchesSetting":current, "fileTitle":p.file_title,"printFonts":p.print_css.is_some()});
                if proof.page > 1 {
                    actions.push("previousPage");
                }
                if proof.page < proof.count {
                    actions.push("nextPage");
                }
                if current {
                    actions.push("savePdfDialog");
                }
                actions.push("pdfSettings");
            } else if let Some(e) = edition {
                let current = e.strict_line_breaks() == self.workspace.strict_line_breaks;
                summary = json!({"files":e.files(),"bytes":e.bytes(),"hidden":e.hidden,"noteEmbeds":e.note_embeds,"linkedEmbeds":e.linked_embeds,"tagCount":e.tag_count,"added":e.added,
                    "htmlBlake3":e.html_digest(),"htmlChanged":e.html_changed,"previousOutput":e.previous_output,
                    "changed":e.changed,"removed":e.removed.len(),"strictLineBreaks":e.strict_line_breaks(),
                    "matchesSetting":current,"visual":visual,"separatePreview":p.visual.as_ref().is_some_and(|v| v.separate()),"printable":printable && current,"showChanges":p.changes});
                if !visual {
                    let body = if p.changes { &e.changes } else { &e.preview };
                    let pages = body.len().div_ceil(TEXT_PAGE).max(1);
                    let current = p.text_page.min(pages - 1);
                    summary["textPage"] = json!(current + 1);
                    summary["textPages"] = json!(pages);
                    if current > 0 {
                        actions.push("previousPage");
                    }
                    if current + 1 < pages {
                        actions.push("nextPage");
                    }
                }
                text = match part {
                    "preview" => Some(e.preview.as_str()),
                    "changes" if p.note.is_none() => Some(e.changes.as_str()),
                    "html" => Some(e.html()),
                    "state" => None,
                    _ => return Err("Unavailable edition part"),
                };
                actions.extend(["review", "text"]);
                if p.note.is_some() {
                    summary["fileTitle"] = json!(p.file_title);
                    summary["printFonts"] = json!(p.print_css.is_some());
                    if !visual || printable {
                        actions.extend(["fileTitle", "printFonts"]);
                    }
                }
                if current {
                    actions.push("saveDialog");
                }
                if p.note.is_none() {
                    actions.extend(["back", "changes"]);
                    if current {
                        actions.push("publishDialog");
                    }
                }
                if !visual {
                    actions.push("visual");
                }
                #[cfg(not(windows))]
                if p.visual.as_ref().is_some_and(|v| v.separate()) {
                    actions.push("focusPreview");
                }
                if printable && current {
                    actions.push("printDialog");
                    if p.note.is_some() {
                        summary["pdf"] = p.pdf.describe();
                        actions.extend([
                            "savePdfDialog",
                            "pdfPreview",
                            "pdfPaper",
                            "pdfLandscape",
                            "pdfMarginMm",
                            "pdfMarginPreset",
                            "pdfScalePercent",
                            "pdfBackgrounds",
                            "pdfReset",
                        ]);
                    }
                }
            } else if p.note.is_some() {
                actions.push("review");
            } else {
                let conflicts = plan.exceptions().collect::<Vec<_>>();
                pending = conflicts
                    .iter()
                    .filter(|(_, selected, approved)| *selected && !*approved)
                    .count();
                // Include off-screen choices as well. A folder rule or batch operation
                // can alter files that are not in the active filter.
                selection = plan
                    .selection_revision()
                    .map_err(|_| "Cannot read publication selection")?;
                let q = query.to_lowercase();
                if mode == "site" {
                    rows = plan
                        .selected_notes()
                        .filter(|path| path.to_lowercase().contains(&q))
                        .map(|path| (path, "", Some(true)))
                        .collect();
                    actions.extend([
                        "filter",
                        "title",
                        "home",
                        "autoHome",
                        "outline",
                        "backlinks",
                        "tags",
                        "applySite",
                        "cancelSite",
                    ]);
                } else {
                    (rows, selected_count, sources) =
                        p.visible_rows(plan, &q, self.appearance.language);
                    actions.push("review");
                    if p.exceptions {
                        actions.extend(["files", "select", "deselect", "dismissExceptions"]);
                        if pending > 0 {
                            actions.push("approve");
                        }
                    } else {
                        actions.extend(["filter", "linked", "site"]);
                        if p.folders {
                            actions.extend(["files", "cycle"]);
                        } else {
                            actions.extend([
                                "folders",
                                "select",
                                "deselect",
                                "selectPage",
                                "deselectPage",
                            ]);
                        }
                    }
                }
            }
        }
        let start = p
            .network
            .as_ref()
            .map_or(p.offset, |f| f.offset)
            .min(rows.len().saturating_sub(1) / 100 * 100);
        let shown = &rows[start..(start + 100).min(rows.len())];
        if start > 0 {
            actions.push("previousPage");
        }
        if start + shown.len() < rows.len() {
            actions.push("nextPage");
        }
        let selected = (mode == "files").then_some(selected_count);
        let hidden = selected
            .map(|n| n.saturating_sub(shown.iter().filter(|row| row.2 == Some(true)).count()));
        let token = digest_hex(
            &json!([
                format!("{:?}", p.input.entity_id()),
                mode,
                p.review_version,
                self.appearance.language.key(),
                p.note,
                filter,
                query,
                start,
                options,
                selection,
                summary,
                p.error,
                composing,
                self.workspace.strict_line_breaks
            ])
            .to_string(),
        );
        if (write || offset > 0 || a.get("token").is_some() || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err("Publication changed. Refresh desktop_publish.");
        }
        if !write {
            if let Some(text) = text {
                if a.get("itemOffset").is_some() || !text.is_char_boundary(offset) {
                    return Err("Use a UTF-8 byte offset from nextOffset");
                }
                let end = text.floor_char_boundary((offset + TEXT_PAGE).min(text.len()));
                return Ok(
                    json!({"token":token,"part":part,"text":&text[offset..end],"bytes":text.len(),
                    "nextOffset":(end<text.len()).then_some(end)}),
                );
            }
            if offset > shown.len() {
                return Err("Invalid publication page offset");
            }
            let (items,next)=record_page(a,offset,shown.len(),shown.iter().skip(offset).take(limit).map(|(path,status,selected)|{
                let exception=plan.and_then(|plan|plan.exception_folder(path));
                let approved=exception.map(|_|plan.is_some_and(|p|p.exception_approved(path)));
                let rule=(mode=="folders").then(||match plan.and_then(|p|p.folder_rule_value(path)){
                    Some(true)=>"include",Some(false)=>"exclude",None=>"auto"
                });
                let mut item = json!({"path":path,"status":status,"selected":selected,"excludedFolder":exception,"approved":approved,"rule":rule});
                if let Some(paths) = sources.get(path) {
                    item["linkedFrom"] = json!(paths[0]);
                    item["sourceCount"] = json!(paths.len());
                }
                item
            }))?;
            return Ok(
                json!({"mode":mode,"comparisonSource":if p.plan.as_ref().is_some_and(|plan| plan.reviewing_upload()) {"lastVerifiedUpload"} else {"lastOutput"},"output":if p.network.is_some() {"httpsHtml"} else if p.proof.is_some() {"localPdf"} else {"localHtml"},"networkPublish":p.network.is_some(),"token":token,"busy":p.busy || composing,"error":p.error,"note":p.note,
                "site":options,"filter":filter,"query":query,"pendingApprovals":pending,"selectedFiles":selected,"selectedOutsidePage":hidden,"edition":summary,
                "actions":actions,"page":start/100+1,"total":rows.len(),"pageSize":shown.len(),"pages":rows.len().div_ceil(100),"items":items,"nextOffset":next}),
            );
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        if !actions.contains(&op) || composing {
            return Err("Action unavailable or input unfinished");
        }
        let sensitive = matches!(
            op,
            "compareSite" | "uploadSite" | "rememberMatch" | "confirmRemoval" | "copySiteUrl"
        );
        if sensitive && a["reviewed"] != true || !sensitive && a.get("reviewed").is_some() {
            return Err("Supply reviewed=true only for a reviewed site action");
        }
        if matches!(op, "select" | "deselect" | "approve" | "cycle" | "home")
            != a.get("path").is_some()
            || matches!(
                op,
                "filter"
                    | "title"
                    | "pdfPaper"
                    | "pdfMarginMm"
                    | "pdfMarginPreset"
                    | "pdfScalePercent"
            ) != a.get("value").is_some()
            || matches!(
                op,
                "outline"
                    | "backlinks"
                    | "tags"
                    | "fileTitle"
                    | "printFonts"
                    | "pdfLandscape"
                    | "pdfBackgrounds"
            ) != a.get("enabled").is_some()
            || (a.get("category").is_some() && !(op == "filter" && mode == "files"))
        {
            return Err("Missing or unexpected publication argument");
        }
        let path = a["path"].as_str().unwrap_or("");
        let value = a["value"].as_str().unwrap_or("");
        if value.chars().any(char::is_control) {
            return Err("Use a single-line value");
        }
        if a.get("path").is_some() {
            let (_, _, checked) = shown
                .iter()
                .find(|(v, _, _)| *v == path)
                .ok_or("Path is not on the displayed page")?;
            if (op == "select" && *checked != Some(false))
                || (op == "deselect" && *checked != Some(true))
                || (op == "approve"
                    && !plan
                        .unwrap()
                        .exceptions()
                        .any(|(v, s, ok)| v == path && s && !ok))
            {
                return Err("Action unavailable for this path");
            }
        }
        let batch = shown
            .iter()
            .filter(|(_, _, checked)| *checked == Some(op == "deselectPage"))
            .map(|(path, _, _)| path.to_string())
            .collect::<Vec<_>>();
        let p = self.publish.as_mut().unwrap();
        match op {
            "close" => self.close_publish(w, cx),
            "publishDialog" => self.open_publication_network(w, cx),
            "compareSite" => self.send_publication(network::Action::Inspect, cx),
            "uploadSite" => self.send_publication(network::Action::Upload, cx),
            "rememberMatch" => self.send_publication(network::Action::Remember, cx),
            "requestRemoval" | "cancelRemoval" => {
                p.network
                    .as_mut()
                    .ok_or("Open network panel")?
                    .set_removal(op == "requestRemoval");
                p.review_version += 1;
            }
            "confirmRemoval" => self.send_publication(network::Action::Remove, cx),
            "copySiteUrl" => {
                let url = p
                    .network
                    .as_ref()
                    .and_then(network::Form::verified_url)
                    .ok_or("No confirmed site")?;
                cx.write_to_clipboard(ClipboardItem::new_string(url));
            }
            "back" if mode == "network" => self.leave_network(w, cx),
            "nextPage" if mode == "network" => p.network.as_mut().unwrap().offset = start + 100,
            "previousPage" if mode == "network" => {
                p.network.as_mut().unwrap().offset = start.saturating_sub(100)
            }
            "review" => self.review_publish(cx),
            "printFonts" => self.set_print_fonts(
                a["enabled"].as_bool().ok_or("Expected boolean enabled")?,
                w,
                cx,
            ),
            "fileTitle" => self.set_export_title(
                a["enabled"].as_bool().ok_or("Expected boolean enabled")?,
                w,
                cx,
            ),
            "saveDialog" => self.prompt_publish_file(false, w, cx),
            "savePdfDialog" => self.prompt_publish_file(true, w, cx),
            "pdfPreview" => self.generate_note_pdf(None, w, cx),
            "pdfSettings" => self.leave_pdf_proof(w, cx),
            "nextPage" | "previousPage" if mode == "pdfPreview" => {
                self.turn_pdf_proof(op == "nextPage", cx)
            }
            "pdfReset" => {
                p.pdf = PdfSettings::default();
                p.error.clear();
            }
            "pdfPaper" | "pdfLandscape" | "pdfMarginMm" | "pdfMarginPreset" | "pdfScalePercent"
            | "pdfBackgrounds" => {
                p.pdf.set(op, value, a["enabled"].as_bool())?;
                p.error.clear();
            }
            "back" | "changes" | "text" => {
                {
                    p.visual = None;
                }
                p.text_page = 0;
                p.changes = op == "changes";
                if op == "back" {
                    p.edition = None;
                    p.error.clear();
                }
            }
            "visual" => {
                p.changes = false;
                p.text_page = 0;
                self.toggle_site(w, cx);
            }
            #[cfg(not(windows))]
            "focusPreview" => {
                p.error = p.visual.as_ref().unwrap().focus().err().unwrap_or_default();
            }
            "printDialog" => {
                p.error = p.visual.as_ref().unwrap().print().err().unwrap_or_default();
            }
            "nextPage" if mode == "review" => p.text_page += 1,
            "previousPage" if mode == "review" => p.text_page = p.text_page.saturating_sub(1),
            "nextPage" => p.offset = start + 100,
            "previousPage" => p.offset = start.saturating_sub(100),
            "site" | "cancelSite" | "applySite" => self.configure_site(op == "applySite", w, cx),
            "filter" | "folders" | "files" => {
                if let Some(category) = a["category"].as_str() {
                    p.filter = FILTERS
                        .iter()
                        .find(|(k, _)| *k == category)
                        .ok_or("Unknown category")?
                        .1;
                }
                if op != "filter" {
                    p.exceptions = false;
                    p.folders = op == "folders";
                }
                p.offset = 0;
                p.input
                    .update(cx, |field, cx| field.set_value(value.to_owned(), w, cx));
            }
            "title" | "home" | "autoHome" | "outline" | "backlinks" | "tags" => {
                let form = p.site.as_mut().ok_or("Open site settings")?;
                match op {
                    "title" => form
                        .title
                        .update(cx, |field, cx| field.set_value(value.to_owned(), w, cx)),
                    "home" => form.options.home = Some(path.to_owned()),
                    "autoHome" => form.options.home = None,
                    "tags" => form.options.hide_tags = a["enabled"] != true,
                    "outline" => form.options.hide_outline = a["enabled"] != true,
                    _ => form.options.hide_backlinks = a["enabled"] != true,
                }
            }
            _ => {
                let plan = p
                    .plan
                    .as_mut()
                    .and_then(Arc::get_mut)
                    .ok_or("Publication still busy")?;
                match op {
                    "select" | "deselect" => plan.toggle(path),
                    "cycle" => plan.cycle(path),
                    "linked" => plan.linked(),
                    "dismissExceptions" => plan.dismiss_exceptions(),
                    "approve" => plan.approve_exception(path),
                    "selectPage" | "deselectPage" => {
                        for path in batch {
                            plan.toggle(&path);
                        }
                    }
                    _ => return Err("Unsupported publication action"),
                }
                p.error.clear();
            }
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
