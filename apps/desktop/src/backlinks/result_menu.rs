use super::*;
use crate::search_panel::{MatchPart, ResultAction, copy_result, result_menu};
use chekakobs_mcp::Reply;
use serde_json::json;

// Keep the absolute occurrence, since a panel may page its excerpts independently
// of the file list. A menu can outlive either page or the pane that supplied it.
pub(crate) struct BacklinkMatch {
    pub(crate) window: Option<AnyWindowHandle>,
    owner: Option<EntityId>,
    stamp: Weak<()>,
    section: usize,
    index: usize,
    path: String,
    occurrence: Option<(usize, vault::SearchHit)>,
}

impl BacklinkMatch {
    pub(super) fn new(
        window: Option<AnyWindowHandle>,
        owner: Option<EntityId>,
        p: &Panel,
        section: usize,
        index: usize,
        path: String,
        occurrence: Option<(usize, vault::SearchHit)>,
    ) -> Self {
        Self {
            window,
            owner,
            stamp: Arc::downgrade(&p.stamp),
            section,
            index,
            path,
            occurrence,
        }
    }

    fn panel<'a>(&self, d: &'a Desk, cx: &App) -> Option<&'a Panel> {
        let surface = match self.owner {
            Some(id) if d.linked_backlinks.iter().any(|l| l.id() == id) => "linked",
            Some(id) if d.companion_report(id).is_none() && d.rail_by_id(id).is_none() => "footer",
            _ => "side",
        };
        let section = if self.section == 0 { "linked" } else { "plain" };
        let mut request = json!({"surface":surface, "section":section});
        if surface == "linked" {
            request["panelPath"] = json!(d.mention_tab(self.owner)?.n.path);
        }
        let view = d.backlink_view(self.window, &request, cx).ok()?;
        let p = view.panel;
        let s = self.section;
        if view.owner != self.owner
            || !self.stamp.ptr_eq(&Arc::downgrade(&p.stamp))
            || p.folded[s]
            || !(p.page[s]..p.page[s] + PAGE).contains(&self.index)
        {
            return None;
        }
        let report = p.result.as_ref()?.as_ref().ok()?;
        let groups = if s == 0 {
            &report.linked
        } else {
            &report.plain
        };
        let g = p.source(s, self.index, groups.get(self.index)?);
        if g.path != self.path {
            return None;
        }
        if let Some((at, hit)) = &self.occurrence
            && (p.collapsed ^ p.exceptions[s].contains(&self.path)
                || p.pending
                    .as_ref()
                    .is_some_and(|(section, i, _)| *section == s && *i == self.index)
                || g.hits.get(at.checked_sub(g.offset)?)?.navigation() != *hit)
        {
            return None;
        }
        Some(p)
    }

    pub(crate) fn current(&self, d: &Desk, cx: &App) -> bool {
        self.panel(d, cx).is_some()
    }

    pub(super) fn read(
        self,
        a: &serde_json::Value,
        d: &Desk,
        pending: &mut Option<crate::search_navigation::MatchRead>,
        cx: &App,
    ) -> Reply {
        use crate::search_navigation::MatchRead;
        let panel = self.panel(d, cx).ok_or("Refresh the backlinks panel")?;
        let hit = self.occurrence.as_ref().map(|(_, hit)| hit);
        let id = a["part"].as_str().ok_or("Invalid result part")?;
        let section = if self.section == 0 { "linked" } else { "plain" };
        if id == "menu" {
            if a.get("offset").is_some() || a.get("chunkBytes").is_some() {
                return Err("Omit pagination for a result menu");
            }
            return Ok(json!({
                "token":a["token"],"section":section,"part":id,"path":panel.target,
                "revision":panel.target_rev,"source":self.path,"hit":a["hit"],
                "items":d.describe_result_menu(&self.path, hit, crate::search_panel::ResultPanel::Backlinks)
            }));
        }
        if let Some(part) = MatchPart::parse(id) {
            if part != MatchPart::Text && !d.v.contains_note(&self.path) {
                return Err("Select a Markdown occurrence");
            }
            let hit = hit
                .filter(|h| h.match_bytes() > 0)
                .ok_or("Choose a visible occurrence")?
                .clone();
            let mut args = a.clone();
            args["section"] = json!(part.id());
            *pending = Some(
                MatchRead::start(
                    d,
                    self.path.clone(),
                    hit,
                    preview::SearchSource::Mention(Arc::new(self)),
                    panel.filter.clone(),
                    &args,
                    cx,
                )
                .for_backlinks(section),
            );
            return Ok(serde_json::Value::Null);
        }
        let text =
            copy_result(&d.v, &self.path, hit, id).ok_or("Unavailable part or occurrence")?;
        let mut page = MatchRead::byte_page(&text, a)?;
        if let Some(hit) = hit {
            page["line"] = json!(hit.row + 1);
            page["hit"] = a["hit"].clone();
        }
        page["section"] = json!(section);
        page["part"] = json!(id);
        Ok(page)
    }

    pub(super) fn copy(self, part: &str, d: &mut Desk, cx: &mut Context<Desk>) -> Reply {
        let panel = self.panel(d, cx).ok_or("Refresh the backlinks panel")?;
        let hit = self.occurrence.as_ref().map(|(_, hit)| hit);
        if let Some(part) = MatchPart::parse(part) {
            if part != MatchPart::Text && !d.v.contains_note(&self.path) {
                return Err("Select a Markdown occurrence");
            }
            let hit = hit.ok_or("Choose a visible occurrence")?.clone();
            let input = panel.filter.clone();
            return d.copy_search_match(
                self.path.clone(),
                hit,
                preview::SearchSource::Mention(Arc::new(self)),
                input,
                part,
                cx,
            );
        }
        let text =
            copy_result(&d.v, &self.path, hit, part).ok_or("Unavailable part or occurrence")?;
        // A pending checked copy must never overwrite a later menu action.
        d.search_panel.match_copy = None;
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        Ok(json!({"state":"copied"}))
    }
}

impl Desk {
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn mention_menu(
        &self,
        button: Stateful<Div>,
        owner: Option<EntityId>,
        host: Option<AnyWindowHandle>,
        p: &Panel,
        section: usize,
        index: usize,
        path: &str,
        occurrence: Option<(usize, vault::SearchHit)>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let desk = cx.weak_entity();
        let stamp = Arc::downgrade(&p.stamp);
        let path = path.to_owned();
        let occurrence = std::rc::Rc::new(occurrence);
        let saved = occurrence.clone();
        let click_path = path.clone();
        let click_stamp = stamp.clone();
        let clicked = occurrence.clone();
        let button = button.on_click(cx.listener(move |d, event: &ClickEvent, w, cx| {
            cx.stop_propagation();
            let Some(stamp) = click_stamp.upgrade() else {
                return;
            };
            let hit = clicked.as_ref().as_ref().map(|(_, hit)| hit.clone());
            d.route_backlink(
                owner,
                host,
                stamp,
                click_path.clone(),
                hit,
                SearchOpen::from_modifiers(event.modifiers()),
                w,
                cx,
            );
        }));
        result_menu(
            button,
            self.appearance.language,
            self.result_source(&path),
            path.clone(),
            saved.as_ref().as_ref().map(|(_, hit)| hit),
            move |action, w, cx| {
                let _ = desk.update(cx, |d, cx| {
                    if d.mcp_dialog_open() || d.jump_busy(cx) {
                        return;
                    }
                    let key = BacklinkMatch {
                        window: host.map(|_| w.window_handle()),
                        owner,
                        stamp: stamp.clone(),
                        section,
                        index,
                        path: path.clone(),
                        occurrence: occurrence.as_ref().clone(),
                    };
                    match action {
                        ResultAction::Open(opening) => {
                            if !key.current(d, cx) {
                                return;
                            }
                            let Some(stamp) = stamp.upgrade() else { return };
                            d.route_backlink(
                                owner,
                                host,
                                stamp,
                                key.path,
                                key.occurrence.map(|(_, hit)| hit),
                                opening,
                                w,
                                cx,
                            );
                        }
                        ResultAction::Copy(part) => {
                            let _ = key.copy(part, d, cx);
                        }
                        ResultAction::Checked(part) => {
                            let _ = key.copy(part.id(), d, cx);
                        }
                    }
                });
            },
        )
    }
}
