use super::*;
use crate::mcp_session::{digest_hex, record_page, references::Session};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use vault::mentions::{PAGE_SIZE, Source};

const WAIT: &str = "Open the requested backlinks panel and wait for it to refresh";
const STALE: &str = "Backlinks changed. Refresh desktop_backlinks.";
const INVALID: &str = "Unavailable backlink operation, source or occurrence";

pub(super) struct View<'a> {
    pub(super) panel: &'a Panel,
    pub(super) owner: Option<EntityId>,
    target: EntityId,
    section: usize,
    pinned: bool,
    side: bool,
}

impl Desk {
    pub(super) fn backlink_view(
        &self,
        window: Option<AnyWindowHandle>,
        a: &Value,
        cx: &App,
    ) -> Result<View<'_>, &'static str> {
        if !self.workspace.backlinks {
            return Err(WAIT);
        }
        let surface = a["surface"].as_str().unwrap_or("side");
        let requested = a["panelPath"].as_str();
        let key = window.map(|h| h.window_id());
        let (panel, owner, plain, pinned) = match surface {
            "side" if requested.is_none() => {
                if let Some(id) = key {
                    let r = self
                        .window_mentions
                        .get(&id)
                        .filter(|r| r.visible && r.report_kind().is_some())
                        .ok_or(WAIT)?;
                    let id = r
                        .source(self, RightTab::Backlinks)
                        .ok_or(WAIT)?
                        .e
                        .entity_id();
                    let kind = match a.get("section") {
                        Some(value) if value == "linked" => RightTab::Backlinks,
                        Some(value) if value == "plain" => RightTab::Mentions,
                        Some(_) => return Err(INVALID),
                        None => r.report_kind().ok_or(WAIT)?,
                    };
                    let report = r
                        .report(kind)
                        .ok_or("Requested backlink section is not visible")?;
                    (
                        report,
                        Some(report.filter.entity_id()),
                        kind == RightTab::Mentions,
                        r.pinned_to(RightTab::Backlinks, id),
                    )
                } else {
                    if !self.sidebar_visible() {
                        return Err(WAIT);
                    }
                    let primary = self.right_tab();
                    let kind = match a.get("section") {
                        Some(value) if value == "linked" => RightTab::Backlinks,
                        Some(value) if value == "plain" => RightTab::Mentions,
                        Some(_) => return Err(INVALID),
                        None if matches!(primary, RightTab::Backlinks | RightTab::Mentions) => {
                            primary
                        }
                        None => self.companion_kind().ok_or(WAIT)?,
                    };
                    if !matches!(kind, RightTab::Backlinks | RightTab::Mentions) {
                        return Err(WAIT);
                    }
                    let plain = kind == RightTab::Mentions;
                    let (p, owner) = if primary == kind {
                        (self.backlinks.as_ref().ok_or(WAIT)?, None)
                    } else if self.companion_kind() == Some(kind) {
                        let (_, p) = self
                            .sidebar
                            .companion_links
                            .as_ref()
                            .filter(|(mode, _)| *mode == plain)
                            .ok_or(WAIT)?;
                        (p, Some(p.filter.entity_id()))
                    } else {
                        return Err("Requested backlink section is not visible");
                    };
                    (p, owner, plain, self.pinned_path().is_some())
                }
            }
            "footer" if window.is_none() => {
                let t = self
                    .visible_note()
                    .filter(|t| t.show_footer && requested.is_none_or(|path| path == t.n.path))
                    .ok_or(WAIT)?;
                if self.document_owner(&t.n.path) != Some(t.e.entity_id())
                    || !self.live_views().any(|v| v.path == t.n.path)
                {
                    return Err(WAIT);
                }
                (
                    t.footer.as_ref().ok_or(WAIT)?,
                    Some(t.e.entity_id()),
                    false,
                    false,
                )
            }
            "linked" => {
                let visible = self.visible_linked();
                let l = self
                    .linked_backlinks
                    .iter()
                    .rev()
                    .find(|l| {
                        self.linked_window(l) == key
                            && visible.contains(&l.id())
                            && requested.is_none_or(|path| {
                                self.link_source(l.note).is_some_and(|t| t.n.path == path)
                            })
                    })
                    .ok_or(WAIT)?;
                (&l.panel, Some(l.id()), false, false)
            }
            _ => return Err(INVALID),
        };
        let section = a["section"]
            .as_str()
            .map_or(usize::from(plain), |s| usize::from(s == "plain"));
        if surface == "side" && (section == 1) != plain {
            return Err("Switch between backlinks and unlinked first");
        }
        let t = self.mention_tab(owner).ok_or(WAIT)?;
        let q = panel.filter.read(cx);
        if t.opening
            || t.n.path != panel.target
            || t.n.rev != panel.target_rev
            || panel.write_epoch != self.search_index.write_epoch()
            || !panel.source.ptr_eq(&Arc::downgrade(&self.v))
            || panel.excluded != self.workspace.search.excluded
            || q.is_composing()
            || (panel.show_filter && q.value().as_ref() != panel.query)
            || (!panel.show_filter && !panel.query.is_empty())
        {
            return Err(WAIT);
        }
        Ok(View {
            panel,
            owner,
            target: t.e.entity_id(),
            section,
            pinned,
            side: surface == "side",
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn mcp_backlinks(
        &mut self,
        session: &mut Session,
        pending_match: &mut Option<crate::search_navigation::MatchRead>,
        origin: Option<(AnyWindowHandle, AnyWindowHandle)>,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if self.mcp_dialog_open() || self.jump_busy(cx) || cx.has_active_drag() {
            return Err("Finish current operation first");
        }
        let window = origin.map(|(h, _)| h);
        let View {
            panel: p,
            owner,
            target,
            section: s,
            pinned,
            side,
        } = self.backlink_view(window, a, cx)?;
        let report = p.result.as_ref().and_then(|r| r.as_ref().ok());
        let groups = report.map_or(&[][..], |r| {
            if s == 0 {
                r.linked.as_slice()
            } else {
                r.plain.as_slice()
            }
        });
        let start = p.page[s];
        let end = (start + PAGE).min(groups.len());
        let visible = groups.get(start..end).unwrap_or_default();
        let closed = |g: &Source| p.collapsed ^ p.exceptions[s].contains(&g.path);
        let section = if s == 0 { "linked" } else { "plain" };
        let phase = match &p.result {
            None => "loading",
            Some(Err(_)) => "error",
            Some(Ok(_)) => "ready",
        };
        let pending = p
            .pending
            .as_ref()
            .map(|(kind, i, token)| (*kind, *i, session.epoch(token)));
        let active = match window {
            Some(h) => self.window_tab(h),
            None => self.visible_note(),
        }
        .map(|t| format!("{:?}", t.e.entity_id()));
        let heading = crate::tree_style::Style::new(self).describe_heading();
        let footer_height = (a["surface"] == "footer").then_some(p.footer_height);
        let token = digest_hex(
            &json!([
                "backlinks",
                heading,
                self.document_pane_signature(),
                session.epoch(&p.stamp),
                footer_height,
                phase,
                p.target,
                p.target_rev,
                section,
                pinned,
                p.page,
                p.selected_section,
                p.cursor.selected,
                p.menu,
                p.show_filter,
                p.query,
                p.window_options(),
                pending,
                p.detail_error,
                self.workspace.links,
                visible.iter().map(closed).collect::<Vec<_>>(),
                a["view"],
                a["surface"],
                a["panelPath"],
                active
            ])
            .to_string(),
        );
        let reading = name == "desktop_backlinks";
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (!reading
            || offset > 0
            || a.get("token").is_some()
            || a.get("itemOffset").is_some()
            || a.get("source").is_some())
            && a["token"] != token
        {
            return Err(STALE);
        }
        let source = || {
            if p.folded[s] {
                return Err(INVALID);
            }
            let i = visible
                .iter()
                .position(|g| a["source"] == g.path)
                .ok_or(INVALID)?
                + start;
            Ok((i, p.source(s, i, &groups[i])))
        };
        let occurrence = || {
            let (i, g) = source()?;
            let hit = if let Some(at) = a.get("hit") {
                let at = at
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or(INVALID)?;
                let j = at.checked_sub(g.offset).ok_or(INVALID)?;
                Some((at, g.hits.get(j).ok_or(INVALID)?.navigation()))
            } else {
                None
            };
            Ok::<_, &'static str>(BacklinkMatch::new(
                window,
                owner,
                p,
                s,
                i,
                g.path.clone(),
                hit,
            ))
        };
        if reading {
            if a.get("part").is_some() {
                if a.get("limit").is_some()
                    || a.get("itemOffset").is_some()
                    || a.get("offset").is_some_and(|n| n.as_u64().is_none())
                    || a.get("chunkBytes")
                        .is_some_and(|n| !n.as_u64().is_some_and(|b| (4..=49152).contains(&b)))
                {
                    return Err(
                        "Use a UTF-8 byte offset and chunkBytes from 4 to 49152 without list pagination",
                    );
                }
                return occurrence()?.read(a, self, pending_match, cx);
            }
            if a.get("hit").is_some() || a.get("chunkBytes").is_some() {
                return Err("Supply part and source to read an occurrence");
            }
            let limit = a["limit"].as_u64().unwrap_or(20) as usize;
            let mut out = json!({
                "token":token,"path":p.target,"revision":p.target_rev,"phase":phase,"section":section,
                "pinned":pinned,"filterVisible":p.show_filter,"query":(p.query.len()<=8192).then_some(&p.query),
                "order":p.order,"sortMenu":p.menu,"context":p.expanded,"collapsed":p.collapsed,"folded":p.folded[s],"headingStyle":heading,
                "files":groups.len(),"matches":groups.iter().map(|g|g.count).sum::<usize>(),
                "page":start/PAGE,"pages":groups.len().div_ceil(PAGE),"skipped":report.map(|r|r.skipped),
                "error":p.result.as_ref().and_then(|r|r.as_ref().err()),"detailError":p.detail_error,
                "selection":p.choice(s).map(|(i,hit)|json!({"source":groups[i].path,"hit":hit})),
                "pending":pending.is_some(),
                "lastMatchCopy":self.search_panel.match_copy.as_ref().and_then(|job| job.record(p.filter.entity_id()))
            });
            if let Some(height) = footer_height {
                out["footerHeight"] = json!(height);
                out["scrollY"] = json!((-f32::from(p.scroll.offset().y)).max(0.));
                out["maxScrollY"] = json!(f32::from(p.scroll.max_offset().y).max(0.));
                out["footerHeightRange"] =
                    json!({"min":footer::MIN,"max":footer::MAX,"default":footer::DEFAULT});
            }
            let (total, records) = if a.get("source").is_some() {
                let (i, g) = source()?;
                if closed(g) {
                    return Err(INVALID);
                }
                out["source"] = json!(g.path);
                out["count"] = json!(g.count);
                let review = p.selection(i, self.workspace.links).filter(|_| s == 1);
                out["reviewHit"] = json!(review.map(|r| g.offset + r.seed));
                out["reviewCount"] = json!(review.map_or(0, |r| r.selected.len()));
                out["reviewTotal"] = json!(review.map_or(0, |r| r.members.len()));
                let items = g.hits.iter().enumerate().skip(offset).take(limit).map(|(j,h)|{
                    let candidate = review.and_then(|r| r.replacement(j));
                    let replacement = candidate.map(str::to_owned).or_else(||
                        if s == 1 {self.v.mention_markup(h,self.workspace.links).ok()} else {None});
                    let card_replacement = if s == 1 && self.workspace.canvas && h.card_position().is_some() {
                        self.v.canvas_mention_markup(&g.path, &p.target, h, self.workspace.links).ok()
                    } else { None };
                    let card = h.card_position().map(|(number,line)|json!({"number":number,"line":line}));
                    json!({
                        "hit":g.offset+j, "line":h.row+1, "card":card, "cardReplacement":card_replacement,
                        "before":h.before, "matched":h.text,"matchedClipped":h.clipped(),"contextClipped":h.context_clipped,"tableCell":h.in_table(), "after":h.after,
                        "individualOnly":h.individual_only(),
                        "reviewMember":candidate.is_some(), "reviewed":review.is_some_and(|r| r.selected.contains(&j)), "repeatCount":g.repeated(j).map_or(0, |v| v.len()),
                        "sourceRevision":h.source_revision(), "canLink":replacement.is_some(), "replacement":replacement
                    })
                });
                (g.hits.len(), record_page(a, offset, g.hits.len(), items)?)
            } else {
                let total = if p.folded[s] { 0 } else { visible.len() };
                let rows = (offset..total.min(offset+limit)).map(|k|{
                    let g = p.source(s,start+k,&visible[k]);
                    let end = g.offset + g.hits.len();
                    json!({
                        "source":g.path, "canOpenTab":self.can_open_document_tab(&g.path),"tabBehavior":self.document_tab_behavior(&g.path), "canOpenWindow":self.tree_window_available(&g.path), "canSplit":self.can_split_document(&g.path), "count":g.count, "collapsed":closed(g), "navigable":g.navigable(),
                        "start":g.offset, "loaded":g.hits.len(),
                        "previousStart":(g.offset>0).then(||g.offset.saturating_sub(PAGE_SIZE)),
                        "nextStart":(g.navigable()&&end<g.count).then_some(end)
                    })
                });
                (total, record_page(a, offset, total, rows)?)
            };
            if offset > total {
                return Err(STALE);
            }
            out["total"] = json!(total);
            out["items"] = json!(records.0);
            out["nextOffset"] = json!(records.1);
            return Ok(out);
        }
        if a["path"] != p.target || a["revision"] != p.target_rev {
            return Err(STALE);
        }
        let op = a["operation"].as_str().ok_or(INVALID)?;
        let fields: &[&str] = match op {
            "scrollFooter" => &["scrollY"],
            "resizeFooter" => &["height"],
            "resetFooter" => &[],
            "order" => &["order"],
            "filter" => &["query"],
            "page" => &["page"],
            "pin" | "foldSection" | "filterVisible" | "collapse" | "context" => &["enabled"],
            "foldSource" => &["source", "enabled"],
            "excerpts" => &["source", "start"],
            "navigate" => &["direction"],
            "select" => &["source", "hit"],
            "open" => &["source"],
            "copyResult" => &["source", "hit", "part"],
            "go" | "duplicate" | "right" | "down" | "window" => &["source", "hit"],
            "draftCardLink" => &["source", "hit", "replacement"],
            "previewBatch" => &["source", "hit"],
            "includeBatch" => &["source", "hit", "enabled"],
            "selectBatch" => &["source", "selection"],
            "cancelBatch" => &["source"],
            "applyBatch" => &["source", "hit", "sourceRevision", "count"],
            "link" => &["source", "hit", "sourceRevision", "replacement"],
            _ => &[],
        };
        if !a.as_object().is_some_and(|obj| {
            obj.keys().all(|k| {
                matches!(
                    k.as_str(),
                    "operation"
                        | "token"
                        | "path"
                        | "revision"
                        | "section"
                        | "panelPath"
                        | "surface"
                        | "view"
                ) || fields.contains(&k.as_str())
            })
        }) {
            return Err(INVALID);
        }
        let enabled = || a["enabled"].as_bool().ok_or(INVALID);
        let num = |key: &str| a[key].as_u64().map(|n| n as usize).ok_or(INVALID);
        if op == "scrollFooter" {
            footer_height.ok_or(INVALID)?;
            if phase != "ready" {
                return Err(INVALID);
            }
            let y = a["scrollY"]
                .as_f64()
                .filter(|n| {
                    n.is_finite() && *n >= 0. && *n <= f64::from(vault::FooterPosition::MAX_SCROLL)
                })
                .ok_or(INVALID)? as f32;
            let y = px(y).min(p.scroll.max_offset().y.max(px(0.)));
            p.scroll.set_offset(point(px(0.), -y));
            cx.notify();
            return Ok(json!({"state":"dispatched","scrollY":f32::from(y)}));
        }
        if matches!(op, "resizeFooter" | "resetFooter") {
            footer_height.ok_or(INVALID)?;
            let height = if op == "resetFooter" {
                footer::DEFAULT
            } else {
                u16::try_from(num("height")?).map_err(|_| INVALID)?
            };
            let panel = p.filter.entity_id();
            if !self.set_footer_height(owner.ok_or(INVALID)?, panel, height, cx) {
                return Err(INVALID);
            }
            return Ok(json!({"state":"dispatched","footerHeight":height}));
        }
        let action = match op {
            "clearSelection" => {
                self.mentions_mut(owner).ok_or(STALE)?.clear_cursor();
                None
            }
            "navigate" if !p.folded[s] && !groups.is_empty() && pending.is_none() => {
                let dir = a["direction"]
                    .as_str()
                    .filter(|v| {
                        matches!(
                            *v,
                            "first"
                                | "last"
                                | "up"
                                | "down"
                                | "left"
                                | "right"
                                | "pageUp"
                                | "pageDown"
                        )
                    })
                    .ok_or(INVALID)?;
                self.move_mention(owner, Some(s), dir, cx);
                None
            }
            "select" if pending.is_none() => {
                let (i, g) = source()?;
                let hit = if a.get("hit").is_some() {
                    let j = num("hit")?;
                    if closed(g) || !(g.offset..g.offset + g.hits.len()).contains(&j) {
                        return Err(INVALID);
                    }
                    Some(j)
                } else {
                    None
                };
                self.mentions_mut(owner).ok_or(STALE)?.choose(s, (i, hit));
                None
            }
            "refresh" => Some(Op::Refresh),
            "sortMenu" => Some(Op::Sort),
            "order" => Some(Op::Order(
                serde_json::from_value(a["order"].clone()).map_err(|_| INVALID)?,
            )),
            "context" => (enabled()? != p.expanded).then_some(Op::Context),
            "collapse" => {
                self.mentions_mut(owner)
                    .ok_or(STALE)?
                    .set_collapsed(enabled()?);
                None
            }
            "filterVisible" => (enabled()? != p.show_filter).then_some(Op::Filter),
            "filter" => {
                let query = a["query"]
                    .as_str()
                    .filter(|q| vault::WindowPanel::filter_valid(q))
                    .ok_or(INVALID)?;
                let input = p.filter.clone();
                let show = !p.show_filter;
                input.update(cx, |field, cx| field.set_value(query.to_owned(), w, cx));
                show.then_some(Op::Filter)
            }
            "pin" if side => {
                if pinned != enabled()? {
                    if let Some(h) = window {
                        self.window_reference_pin(
                            h,
                            RightTab::Backlinks,
                            (!pinned).then_some(target),
                            cx,
                        )
                    } else {
                        self.toggle_panel_pin(RightTab::Backlinks)
                    }
                }
                None
            }
            "foldSection" if report.is_some() => {
                (enabled()? != p.folded[s]).then_some(Op::Section(s))
            }
            "page" if !p.folded[s] => {
                let page = num("page")?;
                if page >= groups.len().div_ceil(PAGE) {
                    return Err(INVALID);
                }
                Some(Op::Page(s, page * PAGE))
            }
            "foldSource" => {
                let (_, g) = source()?;
                (enabled()? != closed(g)).then(|| Op::ToggleSource(s, g.path.clone()))
            }
            "excerpts" => {
                let (i, g) = source()?;
                let at = num("start")?;
                if closed(g) || pending.is_some() || !g.navigable() || at >= g.count {
                    return Err(INVALID);
                }
                Some(Op::Hits(s, i, at, p.stamp.clone()))
            }
            "includeBatch" | "selectBatch" if s == 1 && pending.is_none() => {
                let (i, g) = source()?;
                if closed(g) {
                    return Err(INVALID);
                }
                let review = p.selection(i, self.workspace.links).ok_or(INVALID)?;
                let mark = if op == "includeBatch" {
                    let j = num("hit")?.checked_sub(g.offset).ok_or(INVALID)?;
                    if !review.members.contains(&j) {
                        return Err(INVALID);
                    }
                    Mark::One(j, enabled()?)
                } else {
                    match a["selection"].as_str() {
                        Some("all") => Mark::All(true),
                        Some("none") => Mark::All(false),
                        Some("invert") => Mark::Invert,
                        Some("tables") => Mark::Tables(true),
                        Some("outside") => Mark::Tables(false),
                        _ => return Err(INVALID),
                    }
                };
                Some(Op::MarkReview(i, mark, p.stamp.clone()))
            }
            "previewBatch" | "cancelBatch" if s == 1 && pending.is_none() => {
                let (i, g) = source()?;
                if closed(g) {
                    return Err(INVALID);
                }
                if op == "cancelBatch" {
                    p.selection(i, self.workspace.links).ok_or(INVALID)?;
                    Some(Op::CancelReview(p.stamp.clone()))
                } else {
                    let j = num("hit")?.checked_sub(g.offset).ok_or(INVALID)?;
                    g.repeated(j).ok_or(INVALID)?;
                    Some(Op::Review(i, j, p.stamp.clone()))
                }
            }
            "draftCardLink" if s == 1 && pending.is_none() && self.workspace.canvas => {
                let (i, g) = source()?;
                if closed(g) {
                    return Err(INVALID);
                }
                let index = num("hit")?;
                let hit = g
                    .hits
                    .get(index.checked_sub(g.offset).ok_or(INVALID)?)
                    .ok_or(INVALID)?;
                let replacement = self
                    .v
                    .canvas_mention_markup(&g.path, &p.target, hit, self.workspace.links)
                    .map_err(|_| INVALID)?;
                if a["replacement"] != replacement {
                    return Err(INVALID);
                }
                let action = Op::Card(i, index, p.stamp.clone(), Some(replacement));
                if let Some((_, host)) = origin {
                    self.linked_route(host, cx, move |desk, w, cx| {
                        desk.mention_op(owner, action, w, cx);
                    });
                } else {
                    self.mention_op(owner, action, w, cx);
                }
                return Ok(json!({"state":"dispatched"}));
            }
            "copyResult" => {
                return occurrence()?.copy(a["part"].as_str().ok_or(INVALID)?, self, cx);
            }
            "open" | "go" | "duplicate" | "right" | "down" | "window" | "link" | "applyBatch" => {
                let (i, g) = source()?;
                let path = g.path.clone();
                let hit = if op == "open"
                    || (matches!(op, "duplicate" | "right" | "down" | "window")
                        && a.get("hit").is_none())
                {
                    None
                } else {
                    if closed(g) || pending.is_some() {
                        return Err(INVALID);
                    }
                    let j = num("hit")?.checked_sub(g.offset).ok_or(INVALID)?;
                    let hit = g.hits.get(j).ok_or(INVALID)?;
                    if matches!(op, "link" | "applyBatch") {
                        let batch = op == "applyBatch";
                        if batch {
                            let review = p.selection(i, self.workspace.links).ok_or(INVALID)?;
                            if review.seed != j
                                || review.selected.is_empty()
                                || review.selected.len() != num("count")?
                            {
                                return Err(INVALID);
                            }
                        }
                        if s != 1
                            || !hit
                                .source_revision()
                                .is_some_and(|rev| a["sourceRevision"] == rev)
                            || !batch
                                && !self
                                    .v
                                    .mention_markup(hit, self.workspace.links)
                                    .is_ok_and(|text| a["replacement"] == text)
                        {
                            return Err(INVALID);
                        }
                        return Ok(match self.commit_mention(owner, i, j, batch, w, cx) {
                            Ok(saved) => {
                                json!({"state":"saved","source":path,"sourceRevision":saved.revision,"warning":saved.warning})
                            }
                            Err(message) => json!({"state":"error","error":message}),
                        });
                    }
                    Some(hit.navigation())
                };
                let opening = match op {
                    "duplicate" => SearchOpen::Duplicate,
                    "window" => SearchOpen::WINDOW,
                    "right" | "down" => SearchOpen::split(op == "down"),
                    _ => SearchOpen::Current,
                };
                if opening == SearchOpen::Duplicate && !self.can_open_document_tab(&path)
                    || matches!(op, "right" | "down") && !self.can_split_document(&path)
                    || opening == SearchOpen::WINDOW && !self.tree_window_available(&path)
                {
                    return Err("Destination unavailable for this backlink source");
                }
                let stamp = p.stamp.clone();
                self.route_backlink(
                    owner,
                    origin.map(|(_, host)| host),
                    stamp,
                    path,
                    hit,
                    opening,
                    w,
                    cx,
                );
                return Ok(json!({"state":"dispatched"}));
            }
            _ => return Err(INVALID),
        };
        if let Some(action) = action {
            self.mention_op(owner, action, w, cx)
        }
        self.watch_panel(owner, cx);
        cx.notify();
        Ok(json!({"state":"dispatched"}))
    }
}
