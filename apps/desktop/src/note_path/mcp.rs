use super::*;
use crate::mcp_session::digest_hex;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const UNAVAILABLE: &str =
    "Select a visible Markdown note with the view header or inline title enabled";

impl Desk {
    fn path_target(
        &self,
        hit: Option<&tab_search::Hit>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Result<(NotePath, EntityId), &'static str> {
        if let Some(hit) = hit {
            if hit.selected_in_group(self) != Some(true) {
                return Err(UNAVAILABLE);
            }
            if let Some(child) = hit.editor_window() {
                let (tab, visit) = self.selected_window_note(child).ok_or(UNAVAILABLE)?;
                let id = tab.e.entity_id();
                if hit.linked_panel_source() != Some(id)
                    || visit.is_some() != hit.selected_link(self).is_some()
                {
                    return Err(UNAVAILABLE);
                }
                return Ok((
                    NotePath::detached(
                        self,
                        cx.weak_entity(),
                        w.window_handle(),
                        child,
                        tab,
                        visit,
                    ),
                    id,
                ));
            }
        }
        let pane = hit
            .and_then(|h| {
                h.visible_split_note(self)
                    .or_else(|| h.visible_split_link(self))
            })
            .unwrap_or(PaneTarget::Active);
        if pane == PaneTarget::Active && (self.graph.is_some() || self.web.active.is_some()) {
            return Err(UNAVAILABLE);
        }
        if let Some(link) = self.pane_link(pane) {
            if hit.is_some_and(|h| {
                h.linked_panel_source() != Some(link.source)
                    || (h.visible_split_link(self).is_none() && h.selected_link(self).is_none())
            }) {
                return Err(UNAVAILABLE);
            }
            return Ok((NotePath::linked(self, pane, link, cx), link.source));
        }
        let tab = if pane == PaneTarget::Active {
            let tab = self.tabs.get(self.active).ok_or(UNAVAILABLE)?;
            if self.special_view()
                || self.empty_index().is_some()
                || tab.popout.is_some()
                || hit.is_some_and(|h| !h.main_editor(tab.e.entity_id()))
            {
                return Err(UNAVAILABLE);
            }
            tab
        } else {
            let id = hit
                .and_then(|h| h.linked_panel_source())
                .ok_or(UNAVAILABLE)?;
            self.tabs
                .iter()
                .find(|t| t.e.entity_id() == id)
                .ok_or(UNAVAILABLE)?
        };
        Ok((
            NotePath::group(self, pane, &tab.n.path, cx),
            tab.e.entity_id(),
        ))
    }

    pub(crate) fn mcp_note_title(
        &mut self,
        name: &str,
        args: &Value,
        views: &mut tab_search::Views,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let hit = args
            .get("view")
            .map(|_| views.resolve(self, args))
            .transpose()?;
        let (target, id) = self.path_target(hit.as_ref(), w, cx)?;
        let tab = self.link_source(id).ok_or(UNAVAILABLE)?;
        let (pane, window, visit) = match target.origin {
            Origin::Group(pane) => (Some(pane), None, None),
            Origin::Linked(pane, _, visit) => (Some(pane), None, Some(visit)),
            Origin::Window { child, visit, .. } => (None, Some(child.window_id()), visit),
        };
        let header = self.workspace.header;
        let title = self.workspace.show_title() && visit.is_none();
        if (!header && !title) || tab.opening || !target.valid(self) {
            return Err(UNAVAILABLE);
        }
        let path = target.path.as_ref();
        let layout = (
            self.grid.group_order(),
            self.split.as_ref().map(|p| p.state.second_active),
        );
        let (live_override, mirror) = match target.origin {
            Origin::Group(pane) if pane != PaneTarget::Active => {
                let p = pane.pane(self).ok_or(UNAVAILABLE)?;
                (p.live_override(), Some(p.mirror.entity_id()))
            }
            _ => (tab.live_override, None),
        };
        let options = (
            header,
            self.workspace.show_title(),
            self.workspace.readable,
            self.workspace.links.markdown,
            target.files,
            self.workspace.live,
            live_override,
            mirror,
        );
        let busy = self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.deleting.is_some()
            || self.q.read(cx).is_composing()
            || self
                .tabs
                .iter()
                .chain(self.linked_sources.values())
                .any(|t| {
                    t.e.read(cx).is_composing()
                        || (t.n.path == path
                            && (t.conflict.is_some()
                                || t.picture_paste.pending()
                                || t.html_paste.pending()))
                });
        let links = self.link_preview(path);
        let text = tab.e.read(cx).committed_text();
        let pending = text != tab.n.text.as_str();
        let pending_digest = pending.then(|| {
            use sha2::{Digest, Sha256};
            let mut h = Sha256::new();
            for chunk in text.chunks() {
                h.update(chunk.as_bytes());
            }
            h.finalize()
        });
        let external = self.tabs.iter().any(|t| t.e.entity_id() == id) && !busy && !pending;
        let mut actions = Vec::new();
        let mut menu = Vec::new();
        for (operation, label, action) in target.menu_items() {
            let enabled = match action {
                Action::External => external,
                Action::Export => {
                    !self.mcp_dialog_open() && !self.jump_busy(cx) && !self.recovery_in_progress()
                }
                Action::ExplicitLink(_) | Action::Link => links[operation].is_string(),
                _ => true,
            };
            if enabled {
                actions.push(operation);
            }
            menu.push(
                json!({"operation":operation,"title":label,"available":enabled && !busy,
                "clipboard":operation.starts_with("copy")}),
            );
        }
        actions.extend(["move", "toggleHeader"]);
        if target.files && header && path.contains('/') {
            actions.push("revealFolder");
        }
        if self.workspace.graph {
            actions.extend(["localGraph", "localGraphWindow"]);
        }
        let token = digest_hex(&format!(
            "note-path/{:p}/{id:?}/{pane:?}/{window:?}/{visit:?}/{layout:?}/{options:?}/{path:?}/{pending_digest:?}/{actions:?}/{links}/{menu:?}/{}",
            Arc::as_ptr(&self.vault_session),
            tab.n.rev
        ));
        if name == "desktop_note_title" {
            return Ok(
                json!({"path":path,"title":target.name(),"token":token,"busy":busy,
                "inline":title,"titleVisible":title,"header":header,"unsaved":pending,
                "linked":visit.is_some(),"readable":self.workspace.readable,"livePreview":live_override.unwrap_or(self.workspace.live),"liveOverride":live_override,"editorDefault":if self.workspace.live{"live"}else{"source"},
                "folders":path.split('/').take(path.matches('/').count()).collect::<Vec<_>>(),
                "actions":actions,"menu":menu,"linkPreview":links,"style":self.appearance.theme_colors
                    .tasks(self.appearance.light).inline_title(self.appearance.note_font())}),
            );
        }
        if args["token"] != token || busy || self.v.changed(path, &tab.n.rev) {
            return Err("Note changed or busy. Refresh desktop_note_title");
        }
        let action = if name == "desktop_edit_title" {
            if !title {
                return Err("Select a visible inline title");
            }
            Action::EditTitle
        } else {
            let op = args["operation"]
                .as_str()
                .ok_or("Choose a note path action")?;
            if !actions.contains(&op) || args.get("folder").is_some() != (op == "revealFolder") {
                return Err("Choose an available action. Only revealFolder takes folder");
            }
            match op {
                "revealFolder" => {
                    let i = args["folder"]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or("Expected a zero-based folder index")?;
                    let (at, _) = path
                        .match_indices('/')
                        .nth(i)
                        .ok_or("Unknown parent folder")?;
                    Action::Reveal(at + 1)
                }
                "move" => Action::Move,
                "toggleHeader" => Action::ToggleHeader,
                "localGraph" => Action::LocalGraph,
                "localGraphWindow" => Action::LocalGraphWindow,
                _ => target
                    .menu_items()
                    .find(|(key, _, _)| *key == op)
                    .map(|(_, _, action)| action)
                    .ok_or("Unknown path action")?,
            }
        };
        let field =
            if let (Action::EditTitle, Origin::Window { child, .. }) = (action, target.origin) {
                Some(
                    child
                        .update(cx, |_, win, cx| target.title_field(win, cx))
                        .map_err(|_| "Note window closed")?,
                )
            } else {
                None
            };
        let result = target.perform(action, field, self, w, cx);
        cx.notify();
        result?;
        if matches!(action, Action::EditTitle | Action::Rename | Action::Move) {
            let inline = self
                .rename
                .as_ref()
                .is_some_and(|r| r.window_title().is_some() || self.title_target(r).is_some());
            return Ok(json!({"opened":true,"inline":inline,"path":path}));
        }
        Ok(json!({"dispatched":true,"path":path}))
    }
}
