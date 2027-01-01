use super::*;
use crate::mcp_session::{check_parameters, digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Outline changed. Refresh desktop_outline.";

pub(crate) struct Panel {
    pub owner: EntityId,
    pub window: Option<(AnyWindowHandle, bool)>,
    pub source: Arc<()>,
    pub input: Entity<InputState>,
    pub scroll: ScrollHandle,
    pub filter: String,
    pub display_limit: usize,
    pub active: bool,
    pub pinned: bool,
    pub saved: bool,
    pub current: Option<usize>,
    pub dirty_hash: Option<String>,
}

impl Desk {
    fn outline_parts(
        &mut self,
        window: Option<(AnyWindowHandle, bool)>,
    ) -> Result<(&mut Tree, Option<&mut usize>), &'static str> {
        if let Some((h, _)) = window {
            let (tree, limit) = self.window_outline_parts(h).ok_or(STALE)?;
            Ok((tree, Some(limit)))
        } else {
            Ok((
                &mut self.panel_note_mut(RightTab::Outline).ok_or(STALE)?.outline,
                None,
            ))
        }
    }
}
impl Desk {
    pub(crate) fn mcp_outline(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let t = self
            .panel_note(RightTab::Outline)
            .ok_or("Select a note first")?;
        let owner = t.e.entity_id();
        let live = self
            .live_outline(owner, cx)
            .ok_or("Open the Outline panel and wait for headings")?;
        let tree = &t.outline;
        let input = self.outline_input().ok_or("Open Outline first")?;
        if !self.outline_valid(owner, &live.token, cx)
            || input.read(cx).value().as_ref() != tree.filter_text
        {
            return Err("Finish input and wait for Outline to refresh");
        }

        let pinned = self.panel_path(RightTab::Outline).is_some();

        let active = self
            .visible_note()
            .is_some_and(|doc| doc.e.entity_id() == owner);
        let saved =
            tree.revision == t.n.rev && t.conflict.is_none() && self.linked_editor(owner).is_none();
        let panel = Panel {
            owner,
            window: None,
            source: live.token.clone(),
            input: input.clone(),
            scroll: tree.list_scroll().clone(),
            filter: tree.filter_text.clone(),
            display_limit: tree.limit,
            active,
            pinned,
            saved,
            current: tree.current,
            dirty_hash: (!saved).then(|| digest_hex(&live.text.to_string())),
        };
        self.dispatch_outline(panel, name, a, w, cx)
    }
    pub(crate) fn dispatch_outline(
        &mut self,
        panel: Panel,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let Panel {
            owner,
            window,
            source,
            input,
            scroll,
            filter,
            display_limit,
            active,
            pinned,
            saved,
            current,
            dirty_hash,
        } = panel;
        let t = self.link_source(owner).ok_or(STALE)?;
        let tree = if let Some((h, _)) = window {
            self.window_outline_tree(h).ok_or(STALE)?
        } else {
            &t.outline
        };
        let query = filter.trim().to_lowercase();
        let following = tree.following();
        let target = actions::Target {
            owner,
            token: source.clone(),
            window: window.map(|(h, _)| h),
        };
        let editable = target.editable(self, w, cx);
        let origin = || match window {
            Some((h, _)) => mark_edit::Heading::Window {
                window: h,
                token: source.clone(),
                revision: t.n.rev.clone(),
            },
            None => mark_edit::Heading::Main(owner, source.clone()),
        };
        let token = digest_hex(
            &json!([
                format!("{owner:?}"),
                a.get("view"),
                format!("{:p}", Arc::as_ptr(&source)),
                dirty_hash,
                window.map(|(h, reading)| format!("{:?}/{reading}", h.window_id())),
                t.n.path,
                t.n.rev,
                filter,
                tree.folded,
                tree.display_start(&query),
                tree.choice(),
                current,
                display_limit,
                pinned,
                following,
                active,
                editable,
                self.workspace.composer,
                self.workspace.bookmarks_enabled,
                self.appearance.language.text("ru", "en"),
                self.workspace.links.markdown,
                saved
            ])
            .to_string(),
        );
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (name != "desktop_outline"
            || offset != 0
            || a.get("itemOffset").is_some()
            || a.get("token").is_some())
            && a["token"] != token
        {
            return Err(STALE);
        }
        if name == "desktop_outline" {
            if a.get("format").is_some() || a.get("line").is_some() {
                if a["token"] != token {
                    return Err(STALE);
                }
                check_parameters(a, &["view", "format", "line", "itemOffset"])?;
                let format = a["format"].as_str().ok_or("Specify an outline format")?;
                if format == "menu" {
                    let row = a["line"]
                        .as_u64()
                        .and_then(|n| n.checked_sub(1))
                        .ok_or("Specify a one-based heading line")?
                        as usize;
                    let (i, h) = tree
                        .visible(&query)
                        .find(|(_, h)| h.row == row)
                        .ok_or("Heading hidden or unavailable")?;
                    let lang = self.appearance.language;
                    let mut items: Vec<_> = actions::available(editable, self.workspace.composer)
                        .map(|(op, ru, en)| json!({
                            "label":lang.text(ru, en),"control":{"operation":op,"line":row+1},
                            "requiresTitle":op=="renameHeadingLocal","writesClipboard":op.starts_with("copy")
                        })).collect();
                    if editable {
                        for (section, label, max) in actions::level_menus(tree, i, lang) {
                            let operation = if section {
                                "setSectionLevel"
                            } else {
                                "setLevel"
                            };
                            let levels = (1..=max)
                            .map(|level: usize| {
                                json!({
                                    "label":format!("{} {level}",lang.text("Заголовок","Heading")),
                                    "checked":level==h.level,
                                    "control":{"operation":operation,"line":row+1,"level":level}
                                })
                            })
                            .collect::<Vec<_>>();
                            items.push(json!({"label":label,"items":levels}));
                        }
                    }
                    if let Some((_, label)) = origin().bookmark_item(self, row, cx) {
                        items.push(json!({"label":label,"control":{"operation":"bookmarkHeading","line":row+1}}));
                    }
                    if a.get("itemOffset").is_some() {
                        return Err("The heading menu does not accept itemOffset");
                    }
                    return Ok(
                        json!({"path":t.n.path,"token":token,"line":row+1,"format":format,"items":items}),
                    );
                }
                if matches!(
                    format,
                    "allOutline" | "allToc" | "matchedOutline" | "matchedToc"
                ) {
                    let filtered = format.starts_with("matched");
                    if a.get("line").is_some()
                        || (filtered && query.is_empty())
                        || input.read(cx).is_composing()
                    {
                        return Err(
                            "Omit line and finish typing a nonempty filter for matched formats",
                        );
                    }
                    let terms = if filtered { query.as_str() } else { "" };
                    let value = match target.document(self, terms, format.ends_with("Toc"), w, cx) {
                        Ok(value) => value,
                        Err(message) => return Ok(json!({"state":"refused","message":message})),
                    };
                    let (items, _) = record_page(a, 0, 1, std::iter::once(json!({"text":value})))?;
                    return Ok(
                        json!({"path":t.n.path,"token":token,"format":format,"items":items}),
                    );
                }
                let op = match a["format"].as_str() {
                    Some("section") => "copySection",
                    Some("body") => "copyBody",
                    Some("outline") => "copyOutline",
                    Some("toc") => "copyToc",
                    Some("link") => "copyLink",
                    Some("wiki") => "copyWiki",
                    Some("markdown") => "copyMarkdown",
                    Some("obsidianUri") => "copyObsidianUri",
                    Some("embed") => "copyEmbed",
                    Some("uri") => "copyUri",
                    _ => {
                        return Err(
                            "Specify format section, body, outline, toc, link, wiki, markdown, embed, uri or obsidianUri",
                        );
                    }
                };
                let row = a["line"]
                    .as_u64()
                    .and_then(|n| n.checked_sub(1))
                    .ok_or("Specify a one-based line")? as usize;
                if !tree.visible(&query).any(|(_, h)| h.row == row) {
                    return Err("Heading hidden or unavailable");
                }
                let value = match target.extract(self, row, op, w, cx) {
                    Ok(value) => value,
                    Err(message) => return Ok(json!({"state":"refused","message":message})),
                };
                let (items, _) = record_page(a, 0, 1, std::iter::once(json!({"text":value})))?;
                return Ok(
                    json!({"path":t.n.path,"token":token,"line":row+1,"format":a["format"],"items":items}),
                );
            }
            let total = tree.visible(&query).count();
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let (items,next)=record_page(a,offset,total,tree.visible_from(&query,offset).take(limit).map(|(i,h)|{
                let end = tree.subtree_end(i);
                json!({"line":h.row+1,"level":h.level,"depth":h.depth,"title":h.title,"parent":tree.parent(i),
                    "maxSectionLevel":tree.max_section_level(i),"descendants":end-i-1,"foldedDescendants":tree.folded.range(i+1..end).count(),
                    "titleRanges":super::labels::ranges(&h.title, &query).iter().map(|r| [r.start,r.end]).collect::<Vec<_>>(),
                    "syntax":if h.underline.is_some() {"setext"} else {"atx"},
                    "underlineLine":h.underline.map(|row|row+1),
                    "folded":tree.folded.contains(&i),"current":current==Some(i),"selected":tree.choice()==Some(i)})
            }))?;

            return Ok(
                json!({"path":t.n.path,"revision":t.n.rev,"saved":saved,"active":active,"pinned":pinned,
                "editable":editable,"canExtract":editable && self.workspace.composer,"following":following,"filter":filter,"headingCount":tree.headings.len(),"token":token,"items":items,"total":total,"nextOffset":next,
                "selectedLine":tree.choice().and_then(|i|tree.headings.get(i)).map(|h|h.row+1),"displayStart":tree.display_start(&query),"displayLimit":display_limit,
                "scrollY":-f32::from(scroll.offset().y),"maxScrollY":f32::from(scroll.max_offset().y)}),
            );
        }
        if a["path"] != t.n.path
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
        {
            return Err(STALE);
        }
        let heading = |field: &str| {
            let row = a[field]
                .as_u64()
                .and_then(|n| n.checked_sub(1))
                .ok_or("Specify a one-based heading line")? as usize;
            tree.visible(&query)
                .find(|(_, h)| h.row == row)
                .ok_or("Heading hidden or unavailable")
        };
        if name == "desktop_move_section" {
            check_parameters(
                a,
                &[
                    "view",
                    "fromLine",
                    "ontoLine",
                    "matchLevel",
                    "updateLocalLinks",
                ],
            )?;
            let update_local_links = match a.get("updateLocalLinks") {
                None => false,
                Some(v) => v.as_bool().ok_or("Expected boolean updateLocalLinks")?,
            };
            let match_level = match a.get("matchLevel") {
                None => false,
                Some(v) => v.as_bool().ok_or("Expected boolean matchLevel")?,
            };
            if window.is_some() && !active {
                return Err("Focus the pinned note in this window and refresh desktop_outline");
            }
            if !query.is_empty() || a["revision"] != t.n.rev {
                return Err("Use an unfiltered outline with the current revision");
            }
            if !saved && (!editable || !active) {
                return Err("Focus the draft in its editor and refresh desktop_outline");
            }
            let (from_index, from) = heading("fromLine")?;
            let (onto_index, onto) = heading("ontoLine")?;
            let resulting_level = onto.level;
            if from.level != resulting_level && !match_level {
                return Err("Use matchLevel=true to shift the moved subtree to the target level");
            }
            if (from.row..from.end).contains(&onto.row) {
                return Err("Cannot drop a section onto itself or its descendants");
            }
            if resulting_level > tree.max_section_level(from_index) {
                return Err("Target exceeds maxSectionLevel for the source subtree");
            }
            let drag = |i: usize, h: &vault::Heading| DragHeading {
                buffer: !saved,
                owner,
                main: window.is_none().then(|| source.clone()),
                window: window.map(|(w, r)| (w.window_id(), source.clone(), r)),
                revision: t.n.rev.clone(),
                title: h.title.clone(),
                row: h.row,
                end: h.end,
                max_level: tree.max_section_level(i),
                level: h.level,
            };
            let from = drag(from_index, from);
            let dest = drag(onto_index, onto);
            let options = vault::SectionDrop {
                match_level,
                update_local_links,
            };
            let moved = if window.is_some() {
                self.drop_window_heading(&from, &dest, options, w, cx)
            } else {
                self.drop_outline_row(&from, owner, dest.row, options, w, cx)
            };
            if !moved {
                return Err("Section move rejected. Check heading levels and note revision.");
            }
            let revision = self
                .tabs
                .iter()
                .find(|t| t.e.entity_id() == owner)
                .map(|t| &t.n.rev);
            return Ok(
                json!({"moved":true,"level":resulting_level,"revision":revision,"mode":if saved {"saved"} else {"buffer"}}),
            );
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        check_parameters(
            a,
            match op {
                "renameHeadingLocal" => &["view", "line", "title"],
                _ if actions::ACTIONS.iter().any(|&(id, _, _)| id == op) => &["view", "line"],
                "setLevel" | "setSectionLevel" => &["view", "line", "level"],
                "filter" => &["view", "query"],
                "navigate" => &["view", "direction"],
                "bookmarkHeading" | "go" | "duplicate" | "fold" | "unfold" | "foldBranch"
                | "unfoldBranch" => &["view", "line"],
                "follow" | "pin" => &["view", "enabled"],
                "scroll" => &["view", "pixels"],
                _ => &["view"],
            },
        )?;
        let enabled = || a["enabled"].as_bool().ok_or("Specify enabled");
        match op {
            "bookmarkHeading" => {
                let row = heading("line")?.1.row;
                let origin = origin();
                let (mark, _) = origin.bookmark_item(self, row, cx).ok_or(STALE)?;
                if !origin.open_bookmark(self, row, &mark, w, cx) {
                    return Err(STALE);
                }
                return Ok(json!({"dispatched":true,"editor":"desktop_bookmarks"}));
            }
            "copyAllOutline" | "copyAllToc" | "copyMatchedOutline" | "copyMatchedToc" => {
                let filtered = op.starts_with("copyMatched");
                if input.read(cx).is_composing() || (filtered && query.is_empty()) {
                    return Err("Finish typing a nonempty filter for matched formats");
                }
                let terms = if filtered { query.as_str() } else { "" };
                if let Err(message) = target.copy_document(self, terms, op.ends_with("Toc"), w, cx)
                {
                    return Ok(json!({"dispatched":false,"message":message}));
                }
            }
            "renameHeadingLocal" => {
                if !editable {
                    return Err("Focus the editable note first");
                }
                let row = heading("line")?.1.row;
                let title = a["title"].as_str().ok_or("Supply a new heading title")?;
                if let Err(message) =
                    self.rename_outline_heading(owner, row, Some(title.to_owned()), w, cx)
                {
                    return Ok(json!({"dispatched":false,"message":message}));
                }
            }
            "setLevel" | "setSectionLevel" => {
                let row = heading("line")?.1.row;
                let level = a["level"]
                    .as_u64()
                    .filter(|n| (1..=6).contains(n))
                    .ok_or("Specify a heading level from 1 to 6")?
                    as usize;
                return Ok(
                    match target.set_level(self, row, (level, op == "setSectionLevel"), w, cx) {
                        Ok(changed) => json!({"dispatched":true,"changed":changed,"level":level}),
                        Err(message) => json!({"dispatched":false,"message":message}),
                    },
                );
            }
            "filter" => {
                let text = a["query"]
                    .as_str()
                    .filter(|s| !s.chars().any(char::is_control))
                    .ok_or("Specify a single-line filter")?;
                input.update(cx, |field, cx| field.set_value(text.to_owned(), w, cx));
                if let Some((h, _)) = window {
                    self.reset_window_outline_filter(h);
                } else {
                    self.panel_note_mut(RightTab::Outline)
                        .ok_or(STALE)?
                        .outline
                        .sync_filter(cx);
                }
            }
            _ if actions::ACTIONS.iter().any(|&(id, _, _)| id == op) => {
                let row = heading("line")?.1.row;
                if let Err(message) = target.run(self, row, op, w, cx) {
                    return Ok(json!({"dispatched":false,"message":message}));
                }
            }
            "navigate" => {
                let direction = a["direction"].as_str().ok_or("Specify direction")?;
                let (tree, _) = self.outline_parts(window)?;
                let line = tree.navigate(&query, direction, display_limit, &scroll, current)?;
                cx.notify();
                return Ok(json!({"dispatched":true,"selectedLine":line}));
            }
            "clearSelection" => tree.clear_choice(),
            "go" | "duplicate" | "openSelected" | "duplicateSelected" => {
                let h = if matches!(op, "go" | "duplicate") {
                    heading("line")?.1
                } else {
                    let selected = tree
                        .choice()
                        .ok_or("Select a heading with navigate first")?;
                    tree.visible(&query)
                        .find(|(i, _)| *i == selected)
                        .ok_or(STALE)?
                        .1
                };
                let duplicate = matches!(op, "duplicate" | "duplicateSelected");
                if let Some((win, _)) = window {
                    self.window_outline_go(win, source, h.row, duplicate, cx)?;
                } else {
                    self.go_heading(owner, h.row, &source, duplicate, w, cx);
                }
            }
            "pin" => {
                if pinned != enabled()? {
                    if let Some((win, _)) = window {
                        self.window_reference_pin(
                            win,
                            RightTab::Outline,
                            (!pinned).then_some(owner),
                            cx,
                        );
                    } else {
                        self.toggle_panel_pin(RightTab::Outline);
                    }
                }
            }
            "scroll" => {
                let pixels = a["pixels"].as_u64().ok_or("Specify pixels")?;
                scroll.set_offset(point(px(0.), -px(pixels as f32).min(scroll.max_offset().y)));
            }
            "more" => {
                let (tree, limit) = self.outline_parts(window)?;
                let start = tree.display_start(&query);
                if tree
                    .visible_from(&query, start)
                    .nth(display_limit)
                    .is_some()
                {
                    if let Some(limit) = limit {
                        *limit += crate::popout::OUTLINE_PAGE;
                    } else {
                        tree.limit += OutlineState::PAGE;
                    }
                }
            }
            "previous" if !query.is_empty() => tree.earlier_matches(display_limit, &scroll),
            _ if !query.is_empty() => return Err("Clear the heading filter first"),
            "fold" | "unfold" | "foldBranch" | "unfoldBranch" => {
                let (i, _) = heading("line")?;
                if !tree.parent(i) {
                    return Err("Heading has no children");
                }
                if matches!(op, "foldBranch" | "unfoldBranch") {
                    self.outline_parts(window)?
                        .0
                        .set_subtree(i, op == "foldBranch");
                } else if tree.folded.contains(&i) != (op == "fold") {
                    self.outline_parts(window)?.0.toggle(Some(i));
                }
            }
            "foldAll" | "unfoldAll" => {
                let (tree, _) = self.outline_parts(window)?;
                tree.reset_navigation();
                tree.history.dormant.clear();
                tree.folded.clear();
                if op == "foldAll" {
                    tree.toggle(None);
                } else {
                    tree.clamp_page();
                }
            }
            "follow" => {
                if following != enabled()? {
                    tree.follow_action(0, display_limit, &scroll);
                }
            }
            "reveal" => tree.follow_action(1, display_limit, &scroll),
            "previous" => tree.follow_action(2, display_limit, &scroll),
            _ => return Err("Unknown outline action"),
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
