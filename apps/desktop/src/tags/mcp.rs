use super::*;
use crate::mcp_session::{check_parameters, digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Tag panel changed. Refresh desktop_tags.";
const INVALID: &str = "Unavailable tag operation or row";

pub(crate) enum TagResult {
    Reply(Value),
    Search(String, bool, bool),
}

fn copy_text(
    desk: &Desk,
    tag: &str,
    a: &Value,
    token: &str,
) -> Result<(String, String), &'static str> {
    let format = a["format"]
        .as_str()
        .and_then(menu::CopyAs::parse)
        .ok_or(INVALID)?;
    let exact = match a.get("exact") {
        None => false,
        Some(value) => value.as_bool().ok_or(INVALID)?,
    };
    if exact && matches!(format, menu::CopyAs::Tag | menu::CopyAs::Name) {
        return Err(INVALID);
    }
    let text = format.text(desk, tag, exact)?;
    let stamp = digest_hex(&json!([token, a["index"], a["format"], exact, text]).to_string());
    if a.get("copyToken")
        .is_some_and(|expected| expected != &stamp)
    {
        return Err("Tag copy changed. Refresh the preview");
    }
    Ok((text, stamp))
}

impl Desk {
    pub(crate) fn mcp_tags(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let term = self.q.read(cx).value();
        match self.dispatch_tags(None, &term, name, a, w, cx)? {
            TagResult::Reply(value) => Ok(value),
            TagResult::Search(tag, toggle, exact) => {
                self.select_panel_tag(&tag, toggle, exact, w, cx);
                Ok(json!({"dispatched":true,"tag":tag,"exact":exact}))
            }
        }
    }

    pub(crate) fn dispatch_tags(
        &mut self,
        window: Option<WindowId>,
        term: &str,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<TagResult, &'static str> {
        let panel = self
            .tags
            .as_ref()
            .ok_or("Open Tags with desktop_execute tags")?;
        let p = panel
            .view(window)
            .filter(|v| self.tag_current(window, &v.stamp))
            .ok_or("Show Tags in the requested window")?;
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let total = p.rows.len().min(p.limit);
        let theme = crate::tree_style::Style::new(self);
        let step = p.page_step(theme);
        let style = theme.describe();
        let scroll_y = f32::from(-p.scroll.offset().y);
        let max_scroll_y = f32::from(p.scroll.max_offset().y);
        let controls_y = f32::from(-p.controls.offset().y);
        let max_controls_y = f32::from(p.controls.max_offset().y);
        let marks = self.tag_bookmarks();
        let mark_stamp = marks.as_ref().map(|m| m.stamp());
        let form = self.tag_edit.as_ref().filter(|e| e.window == window);
        let edit = form.map(|e| {
            let plan = e.plan.as_deref();
            let input = e.input.read(cx);
            json!({"id":format!("{:?}",e.input.entity_id()),"source":e.source,
                "mode":if e.recovery {"recovery"} else if e.moving {"move"} else {"rename"},
                "input":(input.value().len()<=4096).then(||input.value().to_string()),
                "composing":input.is_composing(),"busy":e.busy,"writing":e.writing,"error":e.error,
                "target":plan.map(|p|p.target()),"planToken":e.review.as_ref().map(|r|r.plan_token()),
                "merge":plan.is_some_and(|p|p.merging()),"files":plan.map(|p|p.files().len()),
                "reviewedPages":e.reviewed,"fieldPages":e.review.as_ref().map(|r|r.pages().len()),"canvasCount":plan.map(|p|p.canvases().len())})
        });
        let token = digest_hex(
            &json!([
                p.epoch,
                p.cursor,
                step,
                scroll_y,
                max_scroll_y,
                controls_y,
                max_controls_y,
                p.pending_position.is_some(),
                style,
                p.limit,
                panel.loading,
                self.appearance.language,
                term,
                self.workspace.search_enabled,
                mark_stamp,
                edit,
                a["view"]
            ])
            .to_string(),
        );
        if (name != "desktop_tags"
            || offset > 0
            || a.get("itemOffset").is_some()
            || a.get("token").is_some())
            && a["token"] != token
        {
            return Err(STALE);
        }
        let filter_busy = p.filter.input.as_ref().is_some_and(|q| {
            q.read(cx).is_composing() || q.read(cx).value().as_ref() != p.filter.query
        });
        let current_fields = || {
            let e = form.ok_or(INVALID)?;
            let index = e.reviewed;
            let (path, text) = e
                .review
                .as_ref()
                .and_then(|r| r.pages().get(index))
                .ok_or(INVALID)?;
            let stamp = digest_hex(&json!([token, index, path, text]).to_string());
            Ok::<_, &'static str>((index, path, text, stamp))
        };
        if name == "desktop_tags" {
            let section = a["section"].as_str().unwrap_or("rows");
            if section == "renameFields" {
                check_parameters(a, &["view", "section"])?;
                if a["token"] != token {
                    return Err(STALE);
                }
                let (index, path, text, stamp) = current_fields()?;
                return Ok(TagResult::Reply(
                    json!({"token":token,"form":edit,"index":index,"path":path,"text":text,"pageToken":stamp}),
                ));
            }
            if section == "renameFiles" {
                check_parameters(a, &["view", "section", "offset", "itemOffset", "limit"])?;
                let plan = form.and_then(|e| e.plan.as_ref()).ok_or(INVALID)?;
                let count = plan.files().len();
                if a["token"] != token || offset > count {
                    return Err(STALE);
                }
                let files = plan
                    .files()
                    .map(|(path, row, n)| json!({"path":path,"canvas":self.v.is_board(path),"firstLine":row+1,"count":n}));
                let (items, next) = record_page(a, offset, count, files.skip(offset).take(limit))?;
                return Ok(TagResult::Reply(
                    json!({"token":token,"form":edit,"total":count,"items":items,"nextOffset":next}),
                ));
            }
            if section != "rows" {
                if a["token"] != token || panel.loading || filter_busy {
                    return Err(STALE);
                }
                let index = a["index"]
                    .as_u64()
                    .filter(|&i| i < total as u64)
                    .ok_or(INVALID)? as usize;
                let row = &p.rows[index];
                if section == "menu" {
                    check_parameters(a, &["view", "section", "index"])?;
                    let items = menu::describe(self, row, index, marks.as_deref());
                    return Ok(TagResult::Reply(json!({
                        "section":section, "token":token, "index":index, "items":items,
                        "busy":self.mcp_dialog_open() || self.jump_busy(cx) || cx.has_active_drag()
                    })));
                }
                if section != "copyPreview" {
                    return Err(INVALID);
                }
                check_parameters(
                    a,
                    &[
                        "view",
                        "section",
                        "index",
                        "exact",
                        "format",
                        "itemOffset",
                        "copyToken",
                    ],
                )?;
                if a.get("itemOffset").is_some() && a.get("copyToken").is_none() {
                    return Err("Supply copyToken to continue the tag preview");
                }
                let (text, stamp) = copy_text(self, &row.name, a, &token)?;
                let (mut preview, _) = record_page(a, 0, 1, std::iter::once(json!({"text":text})))?;
                return Ok(TagResult::Reply(json!({
                    "section":section, "token":token, "index":index, "format":a["format"],
                    "exact":a["exact"].as_bool().unwrap_or(false), "copyToken":stamp,
                    "bytes":text.len(), "preview":preview.pop()
                })));
            }
            check_parameters(a, &["view", "section", "offset", "limit", "itemOffset"])?;
            if offset > total {
                return Err(STALE);
            }
            let selected = selected_tags(term);
            let rows=(offset..total.min(offset+limit)).map(|i|{
                let r=&p.rows[i];
                json!({"index":i,"name":r.name,"depth":r.depth,"count":r.count,"branch":r.branch,
                "collapsed":r.branch&&p.collapsed.contains(&r.key),"selected":selected.contains_key(&r.key),
                "exact":selected.get(&r.key)==Some(&true),
                "branchBookmarked":marks.as_ref().is_some_and(|m| m.tag_search(&r.key, false).is_some()),
                "exactBookmarked":marks.as_ref().is_some_and(|m| m.tag_search(&r.key, true).is_some()),
                "directCount":r.direct_count,"branchCount":r.branch_count})
            });
            let (items, next) = record_page(a, offset, total, rows)?;
            return Ok(TagResult::Reply(json!({
                "restoringPosition":p.pending_position.is_some(),"filterActive":p.filter.saved.is_some(),
                "controlsScrollY":controls_y,"maxControlsScrollY":max_controls_y,
                "token":token,"cursor":p.cursor,"pageStep":step,"scrollY":scroll_y,"maxScrollY":max_scroll_y,"style":style,"loading":panel.loading,"skippedFiles":panel.catalog.skipped,"tree":p.tree,"filter":(p.filter.query.len()<=8192).then_some(&p.filter.query),
                "sort":if p.frequency{"count"}else{"name"},"descending":p.frequency!=p.reverse,
                "canBookmark":marks.is_some(),"form":edit,
                "searchEnabled":self.workspace.search_enabled,"query":(term.len()<=8192).then_some(term),
                "items":items,"total":total,"more":total<p.rows.len(),"unfoldedRows":p.rows.len(),"nextOffset":next
            })));
        }
        if self.mcp_dialog_open() || self.jump_busy(cx) || cx.has_active_drag() {
            return Err("Finish current operation first");
        }
        let op = a["operation"].as_str().ok_or(INVALID)?;
        if matches!(
            op,
            "rename" | "move" | "recoverTags" | "reviewFields" | "applyRename" | "cancelRename"
        ) {
            if self
                .tag_edit
                .as_ref()
                .is_some_and(|e| e.writing || e.window != window || e.input.read(cx).is_composing())
            {
                return Err("Finish the tag form in its window");
            }
            match op {
                "cancelRename" => {
                    check_parameters(a, &["view"])?;
                    self.tag_edit = None;
                }
                "reviewFields" => {
                    check_parameters(a, &["view", "reviewed", "pageToken"])?;
                    let (index, _, _, stamp) = current_fields()?;
                    if a["reviewed"] != true || a["pageToken"] != stamp {
                        return Err(STALE);
                    }
                    let plan = form.and_then(|e| e.plan.clone()).ok_or(INVALID)?;
                    self.tag_edit
                        .as_mut()
                        .ok_or(INVALID)?
                        .confirm_page(&plan, index)?;
                    cx.notify();
                }
                "applyRename" => {
                    check_parameters(a, &["view", "reviewed", "merge", "planToken"])?;
                    let plan = form.and_then(|e| e.plan.clone()).ok_or(INVALID)?;
                    let review = form.and_then(|e| e.review.as_ref()).ok_or(INVALID)?;
                    if a["reviewed"] != true || a["planToken"] != review.plan_token() {
                        return Err(STALE);
                    }
                    self.commit_tag_edit(plan, a["merge"] == true, cx)?;
                }
                "recoverTags" => {
                    check_parameters(a, &["view"])?;
                    self.begin_tag_edit(window, String::new(), false, None, w, cx);
                }
                _ => {
                    check_parameters(a, &["view", "index", "target"])?;
                    if panel.loading || filter_busy {
                        return Err(STALE);
                    }
                    let index = a["index"]
                        .as_u64()
                        .filter(|i| *i < total as u64)
                        .ok_or(INVALID)? as usize;
                    let source = p.rows[index].name.clone();
                    let initial = a
                        .get("target")
                        .map(|v| {
                            v.as_str()
                                .filter(|s| s.len() <= 1024 && !s.chars().any(char::is_control))
                                .map(str::to_owned)
                                .ok_or(INVALID)
                        })
                        .transpose()?;
                    let preview = initial.is_some();
                    self.begin_tag_edit(window, source, op == "move", initial, w, cx);
                    if preview {
                        self.preview_tag_edit(cx);
                    }
                }
            }
            cx.notify();
            return Ok(TagResult::Reply(json!({"operation":op,"dispatched":true})));
        }
        let indexed = matches!(
            op,
            "branch"
                | "expandBranch"
                | "foldBranch"
                | "copy"
                | "bookmark"
                | "search"
                | "toggle"
                | "select"
        );
        check_parameters(
            a,
            if op == "filter" {
                &["view", "query"]
            } else if matches!(op, "scroll" | "scrollControls") {
                &["view", "pixels"]
            } else if op == "navigate" {
                &["view", "direction"]
            } else if op == "copy" {
                &["view", "index", "format", "exact", "copyToken"]
            } else if matches!(op, "search" | "toggle" | "bookmark") {
                &["view", "index", "exact"]
            } else if indexed {
                &["view", "index"]
            } else {
                &["view"]
            },
        )?;
        if panel.loading
            && (indexed || matches!(op, "fold" | "expand" | "more" | "refresh" | "navigate"))
        {
            return Err("Wait for tag scan");
        }
        if filter_busy {
            return Err("Finish tag filter input first");
        }
        if op == "filter" {
            let q = p.filter.input.as_ref().ok_or(STALE)?.clone();
            let text = a["query"]
                .as_str()
                .filter(|s| vault::WindowPanel::filter_valid(s))
                .ok_or(INVALID)?;
            q.update(cx, |q, cx| q.set_value(text.to_owned(), w, cx));
            self.apply_tag_filter(window, &q, cx);
            return Ok(TagResult::Reply(json!({"operation":op,"dispatched":true})));
        }
        if op == "scrollControls" {
            let pixels = a["pixels"].as_u64().ok_or(INVALID)? as f32;
            p.controls
                .set_offset(point(px(0.), -px(pixels.min(max_controls_y))));
            cx.notify();
            return Ok(TagResult::Reply(json!({"operation":op,"dispatched":true})));
        }
        if op == "scroll" {
            if p.pending_position.is_some() {
                return Err("Wait for tag scan");
            }
            let pixels = a["pixels"].as_u64().ok_or(INVALID)? as f32;
            p.reveal.set(false);
            p.scroll
                .set_offset(point(px(0.), -px(pixels.min(max_scroll_y))));
            cx.notify();
            return Ok(TagResult::Reply(json!({"operation":op,"dispatched":true})));
        }
        let row = || {
            a["index"]
                .as_u64()
                .map(|n| n as usize)
                .filter(|i| *i < total)
                .and_then(|i| p.rows.get(i))
                .ok_or(INVALID)
        };
        let tool = match op {
            "navigate" => p
                .navigate(a["direction"].as_str().ok_or(INVALID)?, step)
                .ok_or(INVALID)?,
            "select" => {
                let i = a["index"]
                    .as_u64()
                    .filter(|i| *i < total as u64)
                    .ok_or(INVALID)?;
                Tool::Select(Some(i as usize))
            }
            "clearSelection" => Tool::Select(None),
            "tree" => Tool::Tree,
            "sort" => Tool::Sort,
            "reverse" => Tool::Reverse,
            "expand" if p.tree => Tool::Expand,
            "fold" if p.tree => Tool::Fold,
            "more" if total < p.rows.len() => Tool::More,
            "refresh" => Tool::Refresh,
            "branch" if row()?.branch => Tool::Branch(row()?.key.clone()),
            "expandBranch" | "foldBranch" if row()?.branch => {
                Tool::Subtree(row()?.key.clone(), op == "foldBranch")
            }
            "copy" => {
                let (text, stamp) = copy_text(self, &row()?.name, a, &token)?;
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                return Ok(TagResult::Reply(
                    json!({"state":"copied","format":a["format"],"copyToken":stamp}),
                ));
            }
            "search" | "toggle" | "bookmark" if self.workspace.search_enabled => {
                let exact = match a.get("exact") {
                    None => false,
                    Some(value) => value.as_bool().ok_or(INVALID)?,
                };
                if window.is_none() && self.q.read(cx).is_composing() {
                    return Err("Finish search input first");
                }
                let tag = row()?.name.clone();
                if op == "bookmark" {
                    let editing =
                        self.bookmark_tag(&tag, exact, mark_stamp.ok_or(INVALID)?, w, cx)?;
                    return Ok(TagResult::Reply(
                        json!({"state":"form","mode":if editing {"edit"} else {"add"},"tag":tag,"exact":exact}),
                    ));
                }
                return Ok(TagResult::Search(tag, op == "toggle", exact));
            }
            _ => return Err(INVALID),
        };
        let stamp = p.stamp.clone();
        self.tag_tool(window, &stamp, tool, cx);
        Ok(TagResult::Reply(json!({"operation":op,"dispatched":true})))
    }
}
