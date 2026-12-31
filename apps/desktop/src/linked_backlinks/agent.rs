use super::*;
use crate::{mcp_session::digest_hex, tab_search::Views};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Refresh desktop_linked_panels and use the new token and panel index";
const INVALID: &str = "Invalid linked panel operation or arguments";

impl Desk {
    pub(crate) fn mcp_linked_panels(
        &mut self,
        views: &mut Views,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if !self.workspace.backlinks {
            return Err("Backlinks module disabled");
        }
        let order = self.linked_group_order();
        let visible = self.visible_linked();
        let maximized = self.maximized_slot();
        let mut rows = Vec::new();
        let mut identities = Vec::new();
        for (index, l) in self.linked_backlinks.iter().enumerate() {
            let Some(t) = self.link_source(l.note) else {
                return Err(STALE);
            };
            let dock = self.panel_dock(l);
            let mut sizes = l.sizes;
            let position = |slot| order.iter().position(|&s| s == slot).map(|i| i + 1);
            let (place, group, window) = match dock {
                Dock::Right => ("right", None, "main".to_owned()),
                Dock::Group(slot) => ("group", position(slot), "main".to_owned()),
                Dock::Window(id) => ("window", None, format!("{id:?}")),
            };
            let range = dock.range();
            identities.push(format!("{:?}/{:?}/{:?}", l.id(), l.note, l.anchor));
            rows.push(json!({"panel":index, "path":t.n.path,"visible":visible.contains(&l.id()),
                "dock":place, "group":group,
                "hiddenByZoom":matches!(dock, Dock::Group(slot) if maximized.is_some_and(|s| slot != s)),"assignedGroup":l.slot.and_then(position),"window":window,
                "size":dock.preference(&mut sizes),"unit":if dock==Dock::Right {"px"} else {"permille"},
                "minimum":range.start(),"maximum":range.end()}));
        }
        let groups = self
            .graph_groups()
            .iter()
            .map(|g| format!("{:p}", Arc::as_ptr(g)))
            .collect::<Vec<_>>();
        let token = digest_hex(
            &json!([identities, rows, order, groups, self.web.active, maximized]).to_string(),
        );
        if name == "desktop_linked_panels" {
            let offset = a["offset"].as_u64().unwrap_or(0) as usize;
            if offset > rows.len()
                || (offset > 0 || a.get("token").is_some()) && a["token"] != token
            {
                return Err(STALE);
            }
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let end = (offset + limit).min(rows.len());
            return Ok(
                json!({"token":token, "items":&rows[offset..end],"total":rows.len(),
                "groupCount":order.len(),"nextOffset":(end < rows.len()).then_some(end)}),
            );
        }
        if self.jump_busy(cx)
            || self.mcp_dialog_open()
            || cx.has_active_drag()
            || self.window_move_pending()
        {
            return Err("Finish current operation before changing backlink panels");
        }
        if a["token"] != token {
            return Err(STALE);
        }
        let op = a["operation"].as_str().ok_or(INVALID)?;
        let keys: &[&str] = match op {
            "open" => &["view"],
            "select" | "close" | "right" | "reset" => &["panel"],
            "group" => &["panel", "group"],
            "window" => &["panel", "view"],
            "resize" => &["panel", "size"],
            _ => return Err(INVALID),
        };
        if !a.as_object().is_some_and(|obj| {
            obj.len() == keys.len() + 2 && keys.iter().all(|k| obj.contains_key(*k))
        }) {
            return Err(INVALID);
        }
        if op == "open" {
            let source = views
                .resolve(self, a)?
                .linked_panel_source()
                .ok_or("Select an open Markdown note or linked view")?;
            self.show_linked(source, w, cx);
            if !self
                .linked_backlinks
                .last()
                .is_some_and(|l| l.note == source)
            {
                return Err(STALE);
            }
        } else {
            let index = a["panel"].as_u64().ok_or(INVALID)? as usize;
            let panel = self.linked_backlinks.get(index).ok_or(STALE)?;
            let id = panel.id();
            let note = panel.note;
            if panel.panel.filter.read(cx).is_composing() {
                return Err("Finish filter composition first");
            }
            match op {
                "select" => self.show_linked(note, w, cx),
                "close" => self.action(Cmd::CloseLinked(note), w, cx),
                "right" => self.action(Cmd::DockLinked(note, None), w, cx),
                "group" => {
                    let position = a["group"]
                        .as_u64()
                        .and_then(|n| n.checked_sub(1))
                        .ok_or(INVALID)?;
                    let slot = *order.get(position as usize).ok_or(INVALID)?;
                    self.action(Cmd::DockLinked(note, Some(slot)), w, cx);
                }
                "window" => {
                    let (_, anchor) = views
                        .resolve(self, a)?
                        .popout_editor()
                        .ok_or("Select a detached Markdown note")?;
                    self.action(Cmd::WindowLinked(note, anchor), w, cx);
                }
                "resize" | "reset" => {
                    let dock = self.panel_dock(panel);
                    let size = if op == "reset" {
                        None
                    } else {
                        Some(
                            a["size"]
                                .as_u64()
                                .and_then(|n| u16::try_from(n).ok())
                                .ok_or(INVALID)?,
                        )
                    };
                    if !self.resize_linked(id, dock, size, cx) {
                        return Err("Select a visible panel and use its size range");
                    }
                }
                _ => return Err(INVALID),
            }
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
