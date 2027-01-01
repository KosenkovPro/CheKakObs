use super::*;
use crate::mcp_session::{check_parameters, digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Link completion changed. Read desktop_link_completions again.";
const CLOSED: &str = "Focus an editable Markdown note with a single caret in the requested window.";

impl Desk {
    pub(crate) fn link_completions_mcp(
        &mut self,
        tool: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let owner = self.wiki_owner(w);
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || (owner.is_none() && (self.special_view() || self.preview() || self.graph.is_some()))
            || cx.has_active_drag()
            || !w.is_window_active()
        {
            return Err(CLOSED);
        }
        let tab = self
            .wiki_tab(w)
            .filter(|t| !t.opening && t.conflict.is_none())
            .ok_or(CLOSED)?;
        let input = tab.e.read(cx);
        if !input.is_editable()
            || input.is_composing()
            || !input.focus_handle(cx).is_focused(w)
            || input.selections().len() != 1
            || !input.selected_range().is_empty()
        {
            return Err(CLOSED);
        }
        let path = &tab.n.path;
        let revision = &tab.n.rev;
        let at = input.selected_range().start;
        let draft = input.value();
        let popup = self.wiki.popup_in(owner).filter(|p| p.current(self, w, cx));
        let capacity = page::capacity(w);
        let token = digest_hex(
            &json!([
                format!(
                    "{:?}/{:?}",
                    w.window_handle().window_id(),
                    tab.e.entity_id()
                ),
                a["view"],
                path,
                revision,
                at,
                digest_hex(&draft),
                self.workspace.links,
                popup.map(|p| (p.serial, p.selected, capacity, self.appearance.language))
            ])
            .to_string(),
        );
        if tool == "desktop_link_completions" {
            let offset = a["offset"].as_u64().unwrap_or_default() as usize;
            if (offset > 0 || a.get("token").is_some() || a.get("itemOffset").is_some())
                && a["token"] != token
            {
                return Err(STALE);
            }
            let mut out = json!({"view":a["view"],"path":path,"revision":revision,"token":token,"cursor":at,
                "open":popup.is_some(),"pending":false,"items":[],"total":0,"matched":0,"more":false,
                "canOpen":Query::editor(&draft,at).is_some(),"dirty":draft.as_ref()!=tab.n.text.as_str()});
            let Some(p) = popup else { return Ok(out) };
            out["kind"] = json!(if p.query.is_tag() { "tag" } else { "link" });
            let total = p.list.choices.len();
            let visible = p.visible(capacity);
            out["term"] = json!(p.query.search_term());
            out["acceptKey"] =
                json!((total > 0).then(|| if p.enter_in_editor() { "tab" } else { "enter" }));
            out["page"] = json!({"start":visible.start,"end":visible.end,"capacity":capacity,
                "previous":visible.start>0,"next":visible.end<total});
            if offset > total {
                return Err(STALE);
            }
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let rows = p.list.choices.iter().enumerate().skip(offset).take(limit).map(|(index,c)| {
                let caption = page::Caption::new(c, &p.query, self.appearance.language);
                json!({"index":index,"label":c.label,"destination":c.path,"target":c.link,
                    "firstLine":c.target_rows.as_ref().map(|r|r.start+1),"lastLine":c.target_rows.as_ref().map(|r|r.end),
                    "visible":visible.contains(&index),"detail":caption.detail,"match":caption.ranges(),
                    "tagNoteCount":c.tag_count,"tagDraftCount":c.tag_count.map(|_|c.tag_draft_count),"tagCanvasCount":c.tag_count.map(|_|c.tag_canvas_count),"tagCanvasDraftCount":c.tag_count.map(|_|c.tag_canvas_draft_count),"draftAlias":c.draft_alias(),"draftFragment":c.draft_fragment(),"targetRevision":c.source_revision(),"baseView":c.base_view(),"excluded":c.excluded,"createsId":c.needs_id(),
                    "writesPair":c.needs_id() && c.path!=*path})
            });
            let (page, next) = record_page(a, offset, total, rows)?;
            out["pending"] = json!(p.pending);
            out["total"] = json!(total);
            out["matched"] = json!(p.list.matched);
            out["more"] = json!(p.list.more);
            out["selected"] = json!((p.selected < total).then_some(p.selected));
            out["items"] = json!(page);
            out["nextOffset"] = json!(next);
            return Ok(out);
        }
        if a["token"] != token || a["path"] != *path || a["revision"] != *revision {
            return Err(STALE);
        }
        let op = a["operation"].as_str().ok_or(STALE)?;
        check_parameters(
            a,
            match op {
                "open" | "dismiss" | "previousPage" | "nextPage" | "first" | "last" => &["view"],
                "select" | "preview" => &["view", "index", "destination", "target"],
                "accept" => &["view", "index", "destination", "target", "review"],
                _ => return Err("Unknown completion action"),
            },
        )?;
        if op == "open" {
            if Query::editor(&draft, at).is_none() {
                return Err("Place the caret inside a wiki link or inline tag first.");
            }
            self.wiki.changed(tab.popout, tab.e.entity_id());
            self.sync_wiki(w, cx);
            cx.notify();
            return Ok(json!({"open":self.wiki.popup_in(owner).is_some()}));
        }
        let p = popup.ok_or(STALE)?;
        if op == "dismiss" {
            *self.wiki.slot(owner) = None;
            self.wiki.take_dirty(owner);
            cx.notify();
            return Ok(json!({"open":false}));
        }
        if matches!(op, "previousPage" | "nextPage" | "first" | "last") {
            let p = self.wiki.slot(owner).as_mut().ok_or(STALE)?;
            if p.list.choices.is_empty() {
                return Err("No completion rows");
            }
            if matches!(op, "first" | "last") {
                p.highlight(if op == "first" {
                    0
                } else {
                    p.list.choices.len() - 1
                });
            } else if !p.turn(op == "nextPage", capacity) {
                return Err("No further completion page in that direction");
            }
            let selected = p.selected;
            cx.notify();
            return Ok(json!({"selected":selected}));
        }
        if p.pending {
            return Err("Wait for pending=false and read the updated token.");
        }
        let index = a["index"].as_u64().ok_or(STALE)? as usize;
        let choice = p
            .list
            .choices
            .get(index)
            .filter(|c| a["destination"] == c.path && a["target"] == c.link)
            .ok_or(STALE)?;
        if op == "select" {
            self.wiki
                .slot(owner)
                .as_mut()
                .ok_or(STALE)?
                .highlight(index);
            cx.notify();
            return Ok(json!({"selected":index}));
        }
        let draft_alias = choice.draft_alias();
        let draft_fragment = choice.draft_fragment();
        let choice = self.confirm_wiki_target(choice, cx).ok_or(STALE)?;
        let pair = choice.needs_id() && choice.path != *path;
        if pair {
            self.check_target(&choice.path, cx)
                .map_err(|_| "Resolve pending edits in the destination first.")?;
        }
        if self.v.changed(path, revision) {
            return Err(STALE);
        }
        let (replacement, marker) = choice
            .preview(&self.v, path, &draft, &p.query, self.workspace.links)
            .map_err(|_| STALE)?;
        let range = p.query.range.clone();
        let before = draft.get(range.clone()).ok_or(STALE)?;
        let mut plan = json!({"path":path,"revision":revision,"index":index,"destination":choice.path,
            "kind":if p.query.is_tag() { "tag" } else { "link" },"target":choice.link,"targetRevision":choice.source_revision(),"baseView":choice.base_view(),"start":range.start,"end":range.end,
            "before":before,"replacement":replacement,"writesPair":pair,"draftAlias":draft_alias,"draftFragment":draft_fragment,
            "syncBeforePair":pair && draft.as_ref()!=tab.n.text.as_str(),
            "marker":marker.map(|(at,text)|json!({"path":choice.path,"at":at,"text":text}))});
        let unchanged = p.query.is_tag() && plan["replacement"] == before;
        if p.query.is_tag() {
            plan["textUnchanged"] = json!(unchanged);
        }
        let review = digest_hex(&format!("{token}:{}", plan));
        if op == "preview" {
            plan["review"] = json!(review);
            return Ok(plan);
        }
        if a["review"] != review {
            return Err("Read the matching preview before accepting.");
        }
        let stamp = p.token();
        if !self.try_accept_wiki(index, &stamp, w, cx) {
            return Err(
                "Completion failed. Inspect editor, status and affected notes before retrying.",
            );
        }
        Ok(json!({"state":if unchanged { "unchanged" } else { "inserted" },"writesPair":pair}))
    }
}
