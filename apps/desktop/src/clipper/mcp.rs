use super::*;
use crate::mcp_session::{digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

fn cursor(a: &Value, token: &str, write: bool) -> Result<(usize, usize), &'static str> {
    let offset = a["offset"].as_u64().unwrap_or(0) as usize;
    if (write || offset > 0 || a.get("itemOffset").is_some() || a.get("token").is_some())
        && a["token"] != token
    {
        return Err("Web clip changed. Refresh the dialog or rules.");
    }
    Ok((offset, a["limit"].as_u64().unwrap_or(25) as usize))
}

impl Desk {
    pub(crate) fn mcp_clip_rules(
        &mut self,
        name: &str,
        a: &Value,
        cx: &mut Context<Self>,
    ) -> Reply {
        let write = name == "desktop_clip_forget";
        let rules = &self.workspace.clip_rules;
        let errors = rules
            .values()
            .map(|rule| {
                self.v
                    .check_indexed_clip_rule(&self.workspace.journal, rule)
                    .err()
            })
            .collect::<Vec<_>>();
        let token = digest_hex(&json!(["clipRules", rules, errors]).to_string());
        let (offset, limit) = cursor(a, &token, write)?;
        if write {
            if self.mcp_dialog_open() {
                return Err("Close active dialogs first");
            }
            let site = a["site"].as_str().ok_or("Missing site")?;
            let mut next = self.workspace.clone();
            next.clip_rules.remove(site).ok_or("Unknown site")?;
            self.v
                .save_workspace(&self.workspace, &next)
                .map_err(|_| "Cannot persist clip rules. Refresh settings.")?;
            self.workspace = next;
            cx.notify();
            return Ok(json!({"removed":site}));
        }
        let total = rules.len();
        if offset > total {
            return Err("Invalid rules offset");
        }
        let records = rules.iter().zip(errors).skip(offset).take(limit).map(|((site,rule),error)| {
            json!({"site":site,"folder":if rule.folder.is_empty(){"/"}else{&rule.folder},"template":rule.template,"error":error})
        });
        let (items, next) = record_page(a, offset, total, records)?;
        Ok(json!({"token":token,"total":total,"items":items,"nextOffset":next}))
    }

    pub(crate) fn mcp_clip(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let write = name == "desktop_clip_control";
        let Some(p) = self.clip.as_ref() else {
            if write
                || a.get("token").is_some()
                || a.get("offset").is_some()
                || a.get("itemOffset").is_some()
            {
                return Err("Web clip dialog closed");
            }
            return Ok(json!({"phase":"closed"}));
        };
        let title = p.title.read(cx).value().to_string();
        let folder = p.folder.read(cx).value().to_string();
        let rule = self.workspace.clip_rules.get(&p.site);
        let path = p.draft.as_ref().map(ClipDraft::path);
        let phase = if p.choices.is_some() {
            "templates"
        } else if path.is_some() {
            "review"
        } else {
            "input"
        };
        let (page, pages) = p.visible_page();
        // Clip content is immutable for this panel. Every new draft gets a distinct generation.
        let token = digest_hex(
            &json!([
                format!("{:?}", p.title.entity_id()),
                p.review_id,
                page,
                p.clip.url,
                self.appearance.language.key(),
                p.source_digest,
                p.draft.as_ref().map(|_| &p.draft_digest),
                self.workspace.journal.templates,
                self.workspace.journal.library,
                phase,
                title,
                folder,
                p.template,
                path,
                rule,
                p.choices.as_ref().map(|(rows, _)| rows)
            ])
            .to_string(),
        );
        let (offset, limit) = cursor(a, &token, write)?;
        let busy = p.title.read(cx).is_composing()
            || p.folder.read(cx).is_composing()
            || self.mcp_background_except_clip()
            || self.rename.is_some()
            || self.review.is_some()
            || self.manager.is_some()
            || self.mark_edit.is_some()
            || self.trash.is_some()
            || self.history_blocks_dialogs()
            || self.drafts.is_some()
            || self.deleting.is_some();
        if !write {
            let text = p
                .draft
                .as_ref()
                .map_or_else(|| p.clip.preview(), ClipDraft::markdown);
            let total = p
                .choices
                .as_ref()
                .map_or_else(|| text.len().div_ceil(CHUNK), |(items, _)| items.len());
            if offset > total {
                return Err("Invalid clip offset");
            }
            let rows = (offset..total).take(limit).map(|index| {
                if let Some((items, _)) = &p.choices {
                    json!({"index":index,"path":items[index]})
                } else {
                    json!({"index":index,"text":clip_chunk(text, index)})
                }
            });
            let (items, next) = record_page(a, offset, total, rows)?;
            return Ok(
                json!({"phase":phase,"token":token,"busy":busy,"site":p.site,"url":p.clip.url,
                "page":page,"pages":pages,"pageOffset":if phase == "templates" { page * CHOICES_PER_PAGE } else { page },
                "title":title,"folder":if folder.is_empty(){"/"}else{&folder},"template":p.template,
                "templatesEnabled":self.workspace.journal.templates,"structured":p.clip.is_structured(),
                "readerLinkCount":p.reader_variant.as_ref().map(|(_, count)| count),
                "formatAction":if phase == "input" && !busy && p.reader_variant.is_some() {
                    Some(if p.clip.is_structured() { "plainText" } else { "withLinks" })
                } else { None },
                "csvCount":p.clip.csv_count(),"csvPaths":p.draft.as_ref().map(|d| d.csv_paths().collect::<Vec<_>>()),
                "taskCount":p.clip.task_counts().1,"completedTaskCount":p.clip.task_counts().0,
                "pdfPages":p.clip.pdf_pages(),"pdfPath":p.draft.as_ref().and_then(ClipDraft::pdf_path),
                "imageCount":p.clip.image_count(),"imagePaths":p.draft.as_ref().map(|d| d.image_paths().collect::<Vec<_>>()),
                "path":path,"savedRule":rule,"ruleStatus":crate::web::messages::display(&p.rule_status,self.appearance.language),"error":crate::web::messages::display(&p.error,self.appearance.language),
                "total":total,"items":items,"nextOffset":next}),
            );
        }
        if busy {
            return Err("Finish composing or close other dialogs first");
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        let allowed: &[&str] = match op {
            "edit" => &["title", "folder"],
            "save" => &["path"],
            "choose" | "showPage" => &["index"],
            "remember" | "forget" => &["site"],
            _ => &[],
        };
        if !a.as_object().is_some_and(|obj| {
            obj.keys().all(|k| {
                matches!(k.as_str(), "token" | "operation") || allowed.contains(&k.as_str())
            })
        }) {
            return Err("Unexpected clip argument");
        }
        match op {
            "close" => self.close_clip(w, cx),
            "withLinks" | "plainText"
                if phase == "input"
                    && p.reader_variant.is_some()
                    && p.clip.is_structured() == (op == "plainText") =>
            {
                if !self.clip.as_mut().is_some_and(Panel::switch_reader_format) {
                    return Err("Clip format unavailable");
                }
            }
            "showPage" => {
                let index = a["index"].as_u64().ok_or("Missing page index")? as usize;
                if !self.clip.as_mut().unwrap().show_page(index) {
                    return Err("Invalid clip page index");
                }
            }
            "edit" if phase == "input" => {
                let title = a["title"].as_str();
                let folder = a["folder"].as_str();
                if (title.is_none() && folder.is_none())
                    || title
                        .into_iter()
                        .chain(folder)
                        .any(|s| s.trim().is_empty() || s.chars().any(char::is_control))
                {
                    return Err("Specify a single-line title or folder");
                }
                if let Some(value) = title {
                    p.title
                        .clone()
                        .update(cx, |field, cx| field.set_value(value.to_owned(), w, cx));
                }
                if let Some(value) = folder {
                    p.folder.clone().update(cx, |field, cx| {
                        field.set_value(
                            if value == "/" {
                                String::new()
                            } else {
                                value.to_owned()
                            },
                            w,
                            cx,
                        )
                    });
                }
                self.clip.as_mut().unwrap().error.clear();
            }
            "templates" if phase == "input" && self.workspace.journal.templates => {
                let items = self
                    .v
                    .templates(&self.workspace.journal)
                    .map_err(|_| "Template library unavailable or empty")?;
                let panel = self.clip.as_mut().unwrap();
                panel.choices = Some((items, 0));
                panel.error.clear();
            }
            "choose" if phase == "templates" => {
                let index = a["index"].as_u64().ok_or("Missing template index")? as usize;
                let path = p
                    .choices
                    .as_ref()
                    .and_then(|(rows, _)| rows.get(index))
                    .ok_or("Unknown template")?
                    .clone();
                let panel = self.clip.as_mut().unwrap();
                panel.template = Some(path);
                panel.choices = None;
                panel.page = 0;
            }
            "reset" if phase != "review" => {
                let panel = self.clip.as_mut().unwrap();
                panel.template = None;
                panel.choices = None;
                panel.error.clear();
            }
            "back" if phase != "input" => {
                let panel = self.clip.as_mut().unwrap();
                panel.choices = None;
                panel.draft = None;
                panel.page = 0;
                panel.title.update(cx, |field, cx| field.focus(w, cx));
            }
            "remember" | "forget"
                if phase != "templates"
                    && a["site"] == p.site
                    && ((op == "remember" && phase == "review")
                        || (op == "forget" && rule.is_some())) =>
            {
                self.set_clip_rule(op == "remember", cx);
            }
            "preview" if phase == "input" => self.review_clip(w, cx),
            "save" if phase == "review" && a["path"].as_str() == path => {
                let target = path.unwrap().to_owned();
                self.review_clip(w, cx);
                if self.clip.is_none() {
                    return Ok(json!({"saved":true,"path":target}));
                }
                return Err("Clip not saved. Refresh desktop_clip and review again.");
            }
            _ => return Err("Operation unavailable or target mismatch. Refresh desktop_clip."),
        }
        cx.notify();
        Ok(json!({"dispatched":true,"error":self.clip.as_ref().map(|p|&p.error)}))
    }
}
