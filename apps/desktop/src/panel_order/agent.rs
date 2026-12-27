use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

impl Desk {
    pub(crate) fn mcp_panels(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let left_active = if self.bookmarks {
            "bookmarks"
        } else if self.main_search_visible(w, cx) {
            "search"
        } else {
            "files"
        };
        let mut left = [
            ("files", Cmd::FilesPane),
            ("search", Cmd::SearchPane),
            ("bookmarks", Cmd::Bookmarks),
        ];
        Side::Left.sort(&self.workspace, &mut left);
        let left_keys = left
            .iter()
            .filter(|(_, c)| self.enabled(c))
            .map(|(key, _)| *key)
            .collect::<Vec<_>>();
        let kind = self.right_tab();
        let right = self.right_tabs();
        let right_keys = right
            .iter()
            .filter(|(_, (t, _, _))| self.enabled(&sidebar::command(*t)))
            .map(|(key, _)| *key)
            .collect::<Vec<_>>();
        let right_active = right
            .iter()
            .find(|(_, (t, _, _))| *t == kind)
            .map(|(key, _)| *key);
        let widths = self.panel_widths(w).map(f32::from);
        let visible = self.sidebar_visible();
        let busy = self.v.name().is_none()
            || self.rename.is_some()
            || self.deleting.is_some()
            || self.drafts.is_some()
            || self.trash.is_some()
            || self.sidebar.cleanup.is_some()
            || self.sidebar.history_request.is_some()
            || self.mcp_background_busy()
            || self.jump_busy(cx)
            || self.resize.is_some()
            || cx.has_active_drag();
        let pin = match kind {
            RightTab::Properties if self.sidebar.catalog.active => None,
            RightTab::Properties | RightTab::Outline | RightTab::Footnotes => {
                Some(Cmd::PinPanel(kind))
            }
            RightTab::Backlinks | RightTab::Outgoing | RightTab::Mentions => Some(Cmd::PinLinks),
            _ => None,
        };
        let doc = if kind == RightTab::History {
            self.visible_note()
        } else {
            pin.as_ref().and_then(|_| self.panel_note(kind))
        };
        let pinned = self.panel_path(kind).is_some();
        let can_pin =
            !busy && visible && doc.is_some() && pin.as_ref().is_some_and(|c| self.enabled(c));
        let path = doc.map(|t| t.n.path.as_str());
        let mut data = json!({"busy":busy,
        "left":{"visible":self.left,"expanded":self.left,"active":left_active,"tabs":left_keys,"width":self.widths[0],"effectiveWidth":if self.left{widths[0]}else{0.}},
        "right":{"visible":visible,"expanded":self.right,"active":right_active,"tabs":right_keys,"width":self.widths[1],"effectiveWidth":if visible{widths[1]}else{0.},"path":path,"pinned":pinned,"canChangePin":can_pin}
        });
        let token = mcp_session::digest_hex(
            &json!([
                format!("{:p}", Arc::as_ptr(&self.v)),
                doc.map(|t| format!("{:?}", t.e.entity_id())),
                self.workspace.left_tab_order,
                self.workspace.right_tab_order,
                data
            ])
            .to_string(),
        );
        if name == "desktop_panels" {
            data["token"] = json!(token);
            return Ok(data);
        }
        if busy {
            return Err("Finish the current dialog, edit or drag first");
        }
        if a["token"] != token {
            return Err("Sidebar changed. Refresh desktop_panels");
        }
        let side = match a["side"].as_str() {
            Some("left") => Side::Left,
            Some("right") => Side::Right,
            _ => return Err("Expected left or right"),
        };
        let (i, keys, expanded, shown, toggle, active) = match side {
            Side::Left => (
                0,
                left_keys,
                self.left,
                self.left,
                Cmd::ToggleLeft,
                Some(left_active),
            ),
            Side::Right => (
                1,
                right_keys,
                self.right,
                visible,
                Cmd::ToggleRight,
                right_active,
            ),
        };
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        let fields: &[&str] = match op {
            "show" | "hide" | "resetWidth" | "resetOrder" => &[],
            "pin" | "unpin" => &["tab", "path"],
            "select" => &["tab"],
            "resize" => &["width"],
            "move" => &["tab", "target"],
            _ => return Err("Unknown panel action"),
        };
        for k in ["tab", "target", "path", "width"] {
            if a.get(k).is_some() != fields.contains(&k) {
                return Err("Missing or unrelated panel parameter");
            }
        }
        let tab = |field: &str| {
            keys.iter()
                .copied()
                .find(|k| a[field] == *k)
                .ok_or("Expected an available tab on this side")
        };
        match op {
            "show" | "hide" => {
                if (op == "show") == expanded || !self.enabled(&toggle) {
                    return Err("Panel toggle unavailable or already set");
                }
                self.action(toggle, w, cx)
            }
            _ if !shown => return Err("Show this panel first"),
            "select" => {
                let key = tab("tab")?;
                if active == Some(key) {
                    return Err("Tab already active");
                }
                let cmd = match side {
                    Side::Left => left.into_iter().find(|(k, _)| *k == key).map(|(_, c)| c),
                    Side::Right => right
                        .into_iter()
                        .find(|(k, _)| *k == key)
                        .map(|(_, (t, _, _))| sidebar::command(t)),
                }
                .ok_or("Tab unavailable")?;
                self.action(cmd, w, cx)
            }
            "move" | "resetOrder" => {
                let (key, change) = if op == "move" {
                    let key = tab("tab")?;
                    let dest = tab("target")?;
                    if key == dest {
                        return Err("Choose a different target");
                    }
                    (key, Move::To(dest))
                } else {
                    ("", Move::Reset)
                };
                if let Err(e) = self.save_panel_order(side, key, change) {
                    self.status = e;
                    cx.notify();
                    return Err("Could not save tab order. Refresh the workspace");
                }
            }
            "resize" => {
                self.widths[i] = a["width"]
                    .as_u64()
                    .filter(|n| (160..=600).contains(n))
                    .ok_or("Expected width 160..600")? as u16
            }
            "resetWidth" => self.widths[i] = vault::Layout::default().widths[i],
            "pin" | "unpin" => {
                if side != Side::Right
                    || !can_pin
                    || active != Some(tab("tab")?)
                    || a["path"].as_str() != path
                    || pinned == (op == "pin")
                {
                    return Err("Check current tab, path and pin state");
                }
                self.action(pin.ok_or("Pin unavailable")?, w, cx)
            }
            _ => return Err("Unknown panel action"),
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
