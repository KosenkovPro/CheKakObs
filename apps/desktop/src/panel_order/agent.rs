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
        Side::Left.sort(self, &mut left);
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
        let panels = self.panel_widths(w);
        let center_width = f32::from(self.center_width(w, panels));
        let widths = panels.map(f32::from);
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
            || self.inspector_composing(cx)
            || self.resize.is_some()
            || cx.has_active_drag();
        let pin_command = |kind| match kind {
            RightTab::Properties if self.sidebar.catalog.active => None,
            RightTab::Properties | RightTab::Outline | RightTab::Footnotes | RightTab::Outgoing => {
                Some(Cmd::PinPanel(kind))
            }
            RightTab::Backlinks | RightTab::Mentions => Some(Cmd::PinLinks),
            _ => None,
        };
        let pin = pin_command(kind);
        let doc = if kind == RightTab::History {
            self.visible_note()
        } else {
            pin.as_ref().and_then(|_| self.panel_note(kind))
        };
        let pinned = pin.is_some() && self.panel_path(kind).is_some();
        let can_pin =
            !busy && visible && doc.is_some() && pin.as_ref().is_some_and(|c| self.enabled(c));
        let path = doc.map(|t| t.n.path.as_str());
        let mut data = json!({"busy":busy,
        "centerWidth":center_width,
        "left":{"visible":self.left,"expanded":self.left,"active":left_active,"tabs":left_keys,"width":self.widths[0],"effectiveWidth":if self.left{widths[0]}else{0.}},
        "right":{"visible":visible,"expanded":self.right,"active":right_active,"tabs":right_keys,"width":self.widths[1],"effectiveWidth":if visible{widths[1]}else{0.},"path":path,"pinned":pinned,"canChangePin":can_pin}
        });
        let docked = self.inspector_docked();
        data["right"]["dockedTabs"] = json!(
            right_keys
                .iter()
                .filter(|key| self.navigation_inspectors().contains(**key))
                .collect::<Vec<_>>()
        );
        let companion = self.companion_kind();
        let other_pin = companion.and_then(pin_command);
        let other_note = companion
            .filter(|&k| other_pin.is_some() || k == RightTab::History)
            .and_then(|k| self.panel_note(k));
        let other_pinned =
            other_note.is_some() && companion.and_then(|k| self.panel_path(k)).is_some();
        let can_pin_other = !busy
            && other_note.is_some()
            && other_pin.as_ref().is_some_and(|cmd| self.enabled(cmd));
        data["right"]["allProperties"] = json!(self.sidebar.catalog.active);
        data["left"]["focusWithin"] =
            json!(self.left && self.navigation_focus.contains_focused(w, cx));
        data["right"]["focusWithin"] =
            json!(visible && self.inspector_focus.contains_focused(w, cx));
        data["right"]["companionFocusWithin"] =
            json!(companion.is_some() && self.companion_focus.contains_focused(w, cx));
        data["right"]["companion"] = json!(companion);
        data["right"]["companionPath"] = json!(other_note.map(|t| &t.n.path));
        data["right"]["companionPinned"] = json!(other_pinned);
        data["right"]["canChangeCompanionPin"] = json!(can_pin_other);
        data["right"]["docked"] = json!(docked);
        data["stacked"] = json!(self.stacked);
        data["stackMetrics"] = json!(
            self.appearance
                .theme_colors
                .tasks(self.appearance.light)
                .stack_metrics()
        );
        let mut stacks = Vec::new();
        let mut edges = Vec::new();
        let editor_width = self.editor_widths(w, panels).0;
        let layout = self.stack_layout(editor_width, None);
        let current = usize::from(self.split.as_ref().is_some_and(|p| p.state.second_active));
        let active_stack = layout.get(current).and_then(Option::as_ref).map(|p| p.view);
        data["activeContentWidth"] = json!(self.active_content_width(editor_width, active_stack));
        let order = if self.split.is_some() {
            self.grid.group_order()
        } else {
            vec![0]
        };
        let groups = self.graph_groups();
        let mut modes = Vec::new();
        for (index, role) in order.into_iter().enumerate() {
            let (stacked, available) = if role == current {
                (self.stacked, self.enabled(&Cmd::Stack))
            } else if role < 2 {
                (
                    self.split.as_ref().is_some_and(|p| p.state.stacked),
                    self.split.is_some(),
                )
            } else {
                let p = &self.grid.branches[role - 2].1;
                (p.state.stacked, true)
            };
            modes.push(json!({"group":index + 1,"active":role == current,"stacked":stacked,
                "canChange":available && !busy && self.review.is_none() && self.move_progress.is_none()}));
            let Some(stack) = layout.get(role).and_then(Option::as_ref) else {
                continue;
            };
            let bounds = json!({"active":stack.active,"start":stack.range.start,"end":stack.range.end,"widths":stack.view.widths});
            if role == current {
                data["stackRange"] = bounds.clone();
            }
            let slot = if role < 2 { role ^ current } else { role };
            let left = stack.range.start.checked_sub(1);
            let right = (stack.range.end < stack.count).then_some(stack.range.end);
            for (op, target) in [("stackLeft", left), ("stackRight", right)] {
                if let Some(target) = target
                    && let Some(pick) = self.stack_pick(slot, target)
                {
                    edges.push((index + 1, slot, op, target, pick));
                }
            }
            let pages = if slot < 2 {
                self.spines(slot == 1)
                    .into_iter()
                    .enumerate()
                    .filter_map(|(pos, item)| item.page.map(|i| (pos, i)))
                    .collect::<Vec<_>>()
            } else {
                let p = &self.grid.branches[slot - 2].1;
                let start = self.branch_items(&p.state).len();
                self.group_pages(&p.branch_links)
                    .into_iter()
                    .enumerate()
                    .map(|(pos, i)| (start + pos, i))
                    .collect()
            };
            let web_tabs = pages
                .iter()
                .map(|(pos, i)| json!({"index":pos, "pagePosition":i + 1}))
                .collect::<Vec<_>>();
            let graph_tabs = self
                .group_graphs(&groups[index])
                .map(|(_, g)| g.tab_key())
                .collect::<Vec<_>>();
            let graph_start = stack.count - graph_tabs.len();
            stacks.push(
                json!({"group":index + 1,"count":stack.count,"stackRange":bounds,
                "graphStart":graph_start,"graphTabs":graph_tabs,"webTabs":web_tabs,
                "hiddenLeft":stack.range.start,"hiddenRight":stack.count - stack.range.end}),
            );
        }
        data["vaultProfile"] = crate::vault_menu::Profile::resolve(self).describe(self.left);
        data["mainStacks"] = json!(stacks);
        data["stackGroups"] = json!(modes);
        data["navigationPercent"] = json!(self.navigation_percent);
        data["right"]["bodyWidth"] = json!(if !visible {
            0.
        } else if docked {
            widths[0]
        } else {
            widths[1]
        });
        data["tabLabels"] = json!(self.sidebar_labels());
        data["headers"] = self.panel_headers.describe(None);
        self.panel_positions(&mut data);
        let token = mcp_session::digest_hex(
            &json!([
                format!("{:p}", Arc::as_ptr(&self.v)),
                doc.map(|t| format!("{:?}", t.e.entity_id())),
                other_note.map(|t| format!("{:?}", t.e.entity_id())),
                groups
                    .iter()
                    .map(|g| format!("{:p}", Arc::as_ptr(g)))
                    .collect::<Vec<_>>(),
                format!("{edges:?}"),
                (0..self.web.items.len())
                    .filter_map(|i| self.web.key(i))
                    .map(|key| format!("{:p}", key.as_ptr()))
                    .collect::<Vec<_>>(),
                self.sidebar_tabs_snapshot(),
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
        let op = super::operation(a)?;
        if matches!(
            op,
            "scrollHeader" | "revealTab" | "headerLeft" | "headerRight" | "headerUp" | "headerDown"
        ) {
            self.panel_headers.control(None, a)?;
            cx.notify();
            return Ok(json!({"dispatched":true}));
        }
        if matches!(op, "stackLeft" | "stackRight") {
            if a.get("side").is_some()
                || a.get("view").is_some()
                || self.review.is_some()
                || self.move_progress.is_some()
            {
                return Err(
                    "Choose a main window group without side or view and finish current edits",
                );
            }
            let group = a["group"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("Expected one-based group number")?;
            let (_, slot, _, target, pick) = edges
                .into_iter()
                .find(|(number, _, action, _, _)| *number == group && *action == op)
                .ok_or("No hidden tab on this side of the stack")?;
            self.visit_spine(slot, pick, w, cx);
            return Ok(json!({"dispatched":true,"group":group,"index":target}));
        }
        if matches!(op, "stack" | "unstack") {
            if a.get("side").is_some() {
                return Err("Omit side for the tab group");
            }
            if let Some(number) = a.get("group") {
                let index = number
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .and_then(|n| n.checked_sub(1))
                    .ok_or("Expected one-based group number")?;
                let group = groups.get(index).ok_or("Group closed")?;
                if !Arc::ptr_eq(group, &self.main_links[0].group) {
                    self.set_inactive_stack(group, op == "stack", cx)?;
                    return Ok(json!({"dispatched":true,"stacked":op=="stack","group":number}));
                }
            }
            if !self.enabled(&Cmd::Stack) || self.review.is_some() || self.move_progress.is_some() {
                return Err("Choose a stackable group");
            }
            if self.stacked != (op == "stack") {
                self.action(Cmd::Stack, w, cx);
            }
            return Ok(json!({"dispatched":true,"stacked":self.stacked}));
        }
        let side = self.panel_side(a)?;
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
        let tab = |field: &str| {
            keys.iter()
                .copied()
                .find(|k| a[field] == *k)
                .ok_or("Expected an available tab on this side")
        };
        match op {
            "swapSides" => self.swap_sidebars(cx)?,
            "allProperties" | "noteProperties" if side == Side::Right => {
                let all = op == "allProperties";
                let command = if all {
                    Cmd::AllProperties
                } else {
                    Cmd::Properties
                };
                if !keys.contains(&"properties") || !self.enabled(&command) {
                    return Err("Properties unavailable");
                }
                self.action(command, w, cx);
                if self.sidebar.catalog.active != all
                    || !self.sidebar_visible()
                    || !self.inspector_shows(RightTab::Properties)
                {
                    return Err("Properties panel unavailable");
                }
            }
            "splitHeight" if side == Side::Left && (docked || companion.is_some()) => {
                self.navigation_percent = a["navigationPercent"]
                    .as_u64()
                    .filter(|p| (20..=80).contains(p))
                    .ok_or("Expected navigationPercent 20..80")?
                    as u8;
            }
            "show" | "hide" => {
                if (op == "show") == expanded || !self.enabled(&toggle) {
                    return Err("Panel toggle unavailable or already set");
                }
                self.action(toggle, w, cx)
            }
            _ if !shown => return Err("Show this panel first"),
            "select" => {
                let key = tab("tab")?;
                if active == Some(key) || key == "history" && self.history_visible() {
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
            "dock" | "undock" if side == Side::Right => {
                self.dock_inspector(tab("tab")?, op == "dock", cx)?;
            }
            "resize" | "resetWidth" if side == Side::Right && self.inspector_docked() => {
                return Err("Resize the navigation group holding this inspector");
            }
            "move" | "resetOrder" => self.reorder_panel(side, &keys, a, cx)?,
            "resize" => self.widths[i] = super::width(a)?,
            "resetWidth" => self.widths[i] = vault::Layout::default().widths[i],
            "pin" | "unpin"
                if side == Side::Right && companion.is_some() && a["tab"] == json!(companion) =>
            {
                if !can_pin_other
                    || a["path"].as_str() != other_note.map(|t| t.n.path.as_str())
                    || other_pinned == (op == "pin")
                {
                    return Err("Check companion path and pin state");
                }
                self.action(other_pin.ok_or("Companion pin unavailable")?, w, cx)
            }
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

    pub(crate) fn reorder_panel(
        &mut self,
        side: Side,
        keys: &[&'static str],
        a: &Value,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let tab = |field: &str| {
            keys.iter()
                .copied()
                .find(|k| a[field] == *k)
                .ok_or("Expected available tab")
        };
        let op = a["operation"].as_str().ok_or("Missing operation")?;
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

        Ok(())
    }
}
