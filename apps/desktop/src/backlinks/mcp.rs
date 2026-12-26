use super::*;
use crate::mcp_session::{digest_hex, record_page, references::Session};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use vault::mentions::{PAGE_SIZE, Source};

const WAIT: &str = "Open the requested backlinks panel and wait for it to refresh";
const STALE: &str = "Backlinks changed. Refresh desktop_backlinks.";
const INVALID: &str = "Unavailable backlink operation, source or occurrence";

struct View<'a> {
    panel: &'a Panel,
    owner: Option<EntityId>,
    target: EntityId,
    section: usize,
    pinned: bool,
    side: bool,
}

impl Desk {
    fn backlink_view(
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
                        .filter(|r| r.visible && r.is_mentions())
                        .ok_or(WAIT)?;
                    let id = r.source(self).ok_or(WAIT)?.e.entity_id();
                    (
                        &r.panel,
                        Some(r.id()),
                        r.kind == RightTab::Mentions,
                        r.pinned_to(id),
                    )
                } else {
                    if !self.sidebar_visible()
                        || !matches!(self.right_tab(), RightTab::Backlinks | RightTab::Mentions)
                    {
                        return Err(WAIT);
                    }
                    (
                        self.backlinks.as_ref().ok_or(WAIT)?,
                        None,
                        self.sidebar.plain,
                        self.pinned_path().is_some(),
                    )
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

    pub(crate) fn mcp_backlinks(
        &mut self,
        session: &mut Session,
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
        let token = digest_hex(
            &json!([
                "backlinks",
                session.epoch(&p.stamp),
                phase,
                p.target,
                p.target_rev,
                section,
                pinned,
                p.page,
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
        if reading {
            let limit = a["limit"].as_u64().unwrap_or(20) as usize;
            let mut out = json!({
                "token":token,"path":p.target,"revision":p.target_rev,"phase":phase,"section":section,
                "pinned":pinned,"filterVisible":p.show_filter,"query":(p.query.len()<=8192).then_some(&p.query),
                "order":p.order,"sortMenu":p.menu,"context":p.expanded,"collapsed":p.collapsed,"folded":p.folded[s],
                "files":groups.len(),"matches":groups.iter().map(|g|g.count).sum::<usize>(),
                "page":start/PAGE,"pages":groups.len().div_ceil(PAGE),"skipped":report.map(|r|r.skipped),
                "error":p.result.as_ref().and_then(|r|r.as_ref().err()),"detailError":p.detail_error,
                "pending":pending.is_some()
            });
            let (total, records) = if a.get("source").is_some() {
                let (_, g) = source()?;
                if closed(g) {
                    return Err(INVALID);
                }
                out["source"] = json!(g.path);
                out["count"] = json!(g.count);
                let items = g.hits.iter().enumerate().skip(offset).take(limit).map(|(j,h)|{
                    let replacement = if s == 1 {self.v.mention_markup(h,self.workspace.links).ok()} else {None};
                    let card = h.card_position().map(|(number,line)|json!({"number":number,"line":line}));
                    json!({
                        "hit":g.offset+j, "line":h.row+1, "card":card,
                        "before":h.before, "matched":h.text, "after":h.after,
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
                        "source":g.path, "count":g.count, "collapsed":closed(g), "navigable":g.navigable(),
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
            "order" => &["order"],
            "filter" => &["query"],
            "page" => &["page"],
            "pin" | "foldSection" | "filterVisible" | "collapse" | "context" => &["enabled"],
            "foldSource" => &["source", "enabled"],
            "excerpts" => &["source", "start"],
            "open" => &["source"],
            "go" | "duplicate" => &["source", "hit"],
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
        let action = match op {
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
                        self.window_reference_pin(h, (!pinned).then_some(target), cx)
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
            "open" | "go" | "duplicate" | "link" => {
                let (i, g) = source()?;
                let path = g.path.clone();
                let hit = if op == "open" {
                    None
                } else {
                    if closed(g) || pending.is_some() {
                        return Err(INVALID);
                    }
                    let j = num("hit")?.checked_sub(g.offset).ok_or(INVALID)?;
                    let hit = g.hits.get(j).ok_or(INVALID)?;
                    if op == "link" {
                        if s != 1
                            || !hit
                                .source_revision()
                                .is_some_and(|rev| a["sourceRevision"] == rev)
                            || !self
                                .v
                                .mention_markup(hit, self.workspace.links)
                                .is_ok_and(|text| a["replacement"] == text)
                        {
                            return Err(INVALID);
                        }
                        return Ok(match self.commit_mention(owner, i, j, w, cx) {
                            Ok(saved) => {
                                json!({"state":"saved","source":path,"sourceRevision":saved.revision,"warning":saved.warning})
                            }
                            Err(message) => json!({"state":"error","error":message}),
                        });
                    }
                    Some(hit.navigation())
                };
                let duplicate = op == "duplicate";
                if duplicate && !self.v.contains_note(&path) {
                    return Err("Use go for Canvas occurrences");
                }
                if let Some((_, host)) = origin {
                    let id = owner.ok_or(STALE)?;
                    let stamp = p.stamp.clone();
                    if side {
                        self.open_rail_hit(host, id, stamp, path, hit, duplicate, w, cx)
                    } else {
                        self.linked_route(host, cx, move |desk, w, cx| {
                            if desk
                                .mentions_mut(Some(id))
                                .is_some_and(|p| Arc::ptr_eq(&p.stamp, &stamp))
                                && !desk.jump_busy(cx)
                            {
                                desk.navigate_backlink(path, hit, duplicate, w, cx)
                            }
                        })
                    }
                } else {
                    self.navigate_backlink(path, hit, duplicate, w, cx)
                }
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

    fn navigate_backlink(
        &mut self,
        path: String,
        hit: Option<vault::SearchHit>,
        duplicate: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match hit {
            Some(hit) if duplicate => self.duplicate_search_hit(path, hit, w, cx),
            Some(hit) => self.open_checked_hit(path, hit, true, w, cx),
            None => self.action(Cmd::Open(path), w, cx),
        }
    }
}
