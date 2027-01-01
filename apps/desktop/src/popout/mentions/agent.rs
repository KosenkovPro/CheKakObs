use super::*;
use chekakobs_mcp::Reply;
use gpui_component::WindowExt as _;
use serde_json::{Value, json};

impl Popout {
    pub(crate) fn window_panels(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let (result, left_action) = self
            .desk
            .clone()
            .update(cx, |d, cx| self.panel_request(d, name, a, w, cx))
            .map_err(|_| "Workspace closed")??;
        // Search and bookmarks access the owner through a weak handle.
        // Release the Desk borrow before calling the same handlers as the UI.
        match left_action {
            Some("visitStack") => {
                let pos = result["index"].as_u64().ok_or("Missing stack index")? as usize;
                self.visit_stack_position(pos, w, cx);
            }
            Some(key @ ("files" | "search" | "bookmarks" | "hide")) => {
                self.set_left_panel(key, w, cx)
            }
            Some("resize") => self.search.width = Some(panel_order::width(a)?),
            Some("resetWidth") => self.search.width = None,
            _ => {}
        }
        if name == "desktop_panel_control" {
            cx.notify();
        }
        Ok(result)
    }

    fn panel_request<'a>(
        &self,
        d: &mut Desk,
        name: &str,
        a: &'a Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<(Value, Option<&'a str>), &'static str> {
        let h = w.window_handle();
        if !d.has_window(h) || d.v.name().is_none() {
            return Err("Editor window closed");
        }
        let rail = d.window_mentions.get(&h.window_id());
        let kind = rail.map_or_else(|| d.default_rail(), |r| r.kind);
        let visible = rail.is_some_and(|r| r.visible && d.rail_enabled(kind));
        let left = self.left_key().is_some();
        let left_tabs = d.window_left_keys();
        let left_active = self.preferred_left(&left_tabs);
        let tabs = d
            .right_tabs()
            .into_iter()
            .filter(|(_, (k, _, _))| d.rail_enabled(*k))
            .collect::<Vec<_>>();
        let keys = tabs.iter().map(|(key, _)| *key).collect::<Vec<_>>();
        let active = tabs
            .iter()
            .find(|(_, (k, _, _))| *k == kind)
            .map(|(key, _)| *key);
        let companion = rail
            .filter(|_| visible && left)
            .and_then(|r| r.companion)
            .and_then(|tab| {
                tabs.iter()
                    .find(|(_, (k, _, _))| *k == tab)
                    .map(|(key, _)| *key)
            });
        let all = rail.is_some_and(|r| r.catalog.active);
        let note_panel = |key: &str| key != "tags" && !(all && key == "properties");
        let extra_note = companion.is_some_and(note_panel);
        let primary_note = kind != RightTab::Tags && !(all && kind == RightTab::Properties);
        let doc = rail
            .filter(|_| primary_note)
            .and_then(|r| r.source(d, kind));
        let note = doc.map(|t| t.e.entity_id());
        let path = doc.map(|t| t.n.path.as_str());
        let pinned = note.is_some_and(|id| rail.is_some_and(|r| r.pinned_to(kind, id)));
        let extra_kind = rail.filter(|_| extra_note).and_then(|r| r.companion);
        let extra_doc = extra_kind.and_then(|k| rail?.source(d, k));
        let other_id = extra_doc.map(|t| t.e.entity_id());
        let other_path = extra_doc.map(|t| t.n.path.as_str());
        let other_pinned = extra_kind
            .zip(other_id)
            .is_some_and(|(k, id)| rail.is_some_and(|r| r.pinned_to(k, id)));
        let mut dialogs = Vec::new();
        let mut add = |kind: &str, read: Option<&str>, pending: bool| {
            dialogs.push(json!({"kind":kind,"read":read,"pending":pending}));
        };
        if w.has_active_dialog(cx) {
            add("windowDialog", None, false);
        }
        if self.field_sheet.is_some() {
            add("property", Some("desktop_property_form"), false);
        }
        if let Some(p) = &self.palette {
            add(p.dialog_kind(), Some("desktop_picker"), false);
        }
        if self.picture.is_some() {
            add("picture", Some("desktop_picture"), false);
        }
        if self.link_choice.is_some() {
            add("links", Some("desktop_picker"), false);
        }
        if self.block_choice.is_some() {
            add("openingBlockChoice", None, true);
        }
        if d.window_slides.contains_key(&h.window_id()) {
            add("slides", Some("desktop_slides"), false);
        }
        let composing = self.search.input.read(cx).is_composing()
            || self.blank.input.read(cx).is_composing()
            || d.tag_filter_composing(Some(h.window_id()), cx)
            || rail.is_some_and(|r| r.report_composing(cx) || r.index.composing(cx));
        let main_dialog = d.mcp_dialog_open();
        let jumping = d.jump_busy(cx);
        let dragging = cx.has_active_drag();
        let busy = !dialogs.is_empty() || main_dialog || composing || jumping || dragging;
        let can_pin = visible && !busy && note.is_some();
        let can_pin_other = visible && !busy && other_id.is_some();
        let widths = self.panel_widths(d, w).map(f32::from);
        let mut data = json!({
            "window":format!("{:?}",h.window_id()), "busy":busy,
            "dialogs":dialogs, "mainDialogBlocked":main_dialog,
            "composing":composing, "jumpBusy":jumping, "dragging":dragging,
            "left":{"visible":left,"expanded":left,"active":left_active,
                "tabs":left_tabs,"width":self.left_width(),"effectiveWidth":widths[0],"canReorder":left_tabs.len()>1,"orderScope":"vault"},
            "right":{"visible":visible,"expanded":visible,"active":active,"tabs":keys,
                "width":rail.map_or(DEFAULT_WIDTH,|r|r.width),"effectiveWidth":widths[1],
                "path":path.filter(|_| primary_note),"pinned":primary_note && pinned,"canChangePin":primary_note && can_pin,"orderScope":"vault"}
        });
        let docked = left && rail.is_some_and(|r| r.is_docked(d));
        data["right"]["dockedTabs"] = json!(
            keys.iter()
                .filter(|key| rail.is_some_and(|r| r.docked.contains(**key)))
                .collect::<Vec<_>>()
        );
        data["right"]["allProperties"] = json!(all);
        data["right"]["companion"] = json!(companion);
        data["right"]["companionPath"] = json!(other_path);
        data["right"]["companionPinned"] = json!(other_pinned);
        data["right"]["canChangeCompanionPin"] = json!(can_pin_other);
        data["right"]["docked"] = json!(docked);
        data["right"]["bodyWidth"] = json!(if docked { widths[0] } else { widths[1] });
        data["stackMetrics"] = json!(
            d.appearance
                .theme_colors
                .tasks(d.appearance.light)
                .stack_metrics()
        );
        data["stacked"] = json!(d.window_rows.get(&h.window_id()).is_some_and(|r| r.stacked));
        let mut targets = [None, None];
        let mut ordering = Vec::new();
        if data["stacked"] == true {
            let tabs = d.window_tabs(h);
            let (active, range) = self.stack_positions(d, w, &tabs);
            let total = tabs.len() + d.window_blanks.get(&h.window_id()).map_or(0, Vec::len);
            let row = &d.window_rows[&h.window_id()];
            for pos in 0..total {
                let logical = row.slots.logical(pos, tabs.len(), 0);
                ordering.push((
                    logical,
                    tabs.get(logical).map(|t| format!("{:?}", t.e.entity_id())),
                ));
            }
            targets = [
                range.start.checked_sub(1),
                (range.end < total).then_some(range.end),
            ];
            data["hiddenLeft"] = json!(range.start);
            data["hiddenRight"] = json!(total - range.end);
            data["stackRange"] = json!({"active":active,"start":range.start,"end":range.end,
                "widths":row.stack_view.get().map(|v| v.widths)});
        }
        data["navigationPercent"] = json!(rail.map_or(50, |r| r.navigation_percent));
        data["tabLabels"] = json!(d.sidebar_labels());
        data["headers"] = d.panel_headers.describe(Some(h.window_id()));
        d.panel_positions(&mut data);
        let token = mcp_session::digest_hex(
            &json!([
                format!("{:p}", Arc::as_ptr(&d.v)),
                ordering,
                a["view"],
                data,
                format!("{:?}", self.search.input.entity_id()),
                rail.map(|r| format!("{:?}", r.id())),
                note.map(|n| format!("{n:?}")),
                other_id.map(|n| format!("{n:?}")),
                d.sidebar_tabs_snapshot()
            ])
            .to_string(),
        );
        if name == "desktop_panels" {
            data["token"] = json!(token);
            return Ok((data, None));
        }
        if busy {
            return Err("Finish the current dialog, edit or drag first");
        }
        if a["token"] != token {
            return Err("Sidebar changed. Refresh desktop_panels");
        }
        if a.get("group").is_some() {
            return Err("Omit group for a separate window");
        }
        let op = panel_order::operation(a)?;
        if matches!(
            op,
            "scrollHeader" | "revealTab" | "headerLeft" | "headerRight" | "headerUp" | "headerDown"
        ) {
            d.panel_headers.control(Some(h.window_id()), a)?;
            cx.notify();
            return Ok((json!({"dispatched":true}), None));
        }
        if matches!(op, "stackLeft" | "stackRight") {
            if a.get("side").is_some() {
                return Err("Omit side for the tab group");
            }
            let index = targets[usize::from(op == "stackRight")]
                .ok_or("No hidden tab on this side of the stack")?;
            return Ok((json!({"dispatched":true,"index":index}), Some("visitStack")));
        }
        if matches!(op, "stack" | "unstack") {
            if a.get("side").is_some() {
                return Err("Omit side for the tab group");
            }
            let row = d
                .window_rows
                .get_mut(&h.window_id())
                .ok_or("Window closed")?;
            row.stacked = op == "stack";
            cx.notify();
            return Ok((json!({"dispatched":true,"stacked":op=="stack"}), None));
        }
        let side = d.panel_side(a)?;
        if op == "swapSides" {
            d.swap_sidebars(cx)?;
            return Ok((json!({"dispatched":true}), None));
        }
        if side == panel_order::Side::Left {
            if left_tabs.is_empty() {
                return Err("No left panels available");
            }
            if op != "show" && !left {
                return Err("Show this panel first");
            }
            if op == "splitHeight" && (docked || companion.is_some()) {
                let percent = a["navigationPercent"]
                    .as_u64()
                    .filter(|p| (20..=80).contains(p))
                    .ok_or("Expected navigationPercent 20..80")?;
                d.window_mentions
                    .get_mut(&h.window_id())
                    .ok_or("Inspector closed")?
                    .navigation_percent = percent as u8;
                cx.notify();
                return Ok((json!({"dispatched":true}), None));
            }
            if matches!(op, "move" | "resetOrder") {
                d.reorder_panel(panel_order::Side::Left, &left_tabs, a, cx)?;
                return Ok((json!({"dispatched":true}), None));
            }
            let left_action = match op {
                "show" if !left => left_active.ok_or("No left panels available")?,
                "hide" => "hide",
                "select" => left_tabs
                    .iter()
                    .copied()
                    .find(|k| a["tab"] == *k && Some(*k) != left_active)
                    .ok_or("Choose another available left panel")?,
                "resize" | "resetWidth" => op,
                _ => return Err("Left panel action unavailable"),
            };
            return Ok((json!({"dispatched":true}), Some(left_action)));
        }
        if keys.is_empty() {
            return Err("Choose an available sidebar");
        }
        match op {
            "allProperties" | "noteProperties" => {
                if !keys.contains(&"properties") {
                    return Err("Properties unavailable");
                }
                let all = op == "allProperties";
                d.rail_command(
                    if all {
                        Cmd::AllProperties
                    } else {
                        Cmd::Properties
                    },
                    w,
                    cx,
                );
                if !d
                    .window_mentions
                    .get(&h.window_id())
                    .is_some_and(|r| r.shows(RightTab::Properties) && r.catalog.active == all)
                {
                    return Err("Properties panel unavailable");
                }
            }
            "show" | "hide" => {
                if visible == (op == "show") {
                    return Err("Panel already in requested state");
                }
                d.rail_command(Cmd::ToggleRight, w, cx);
                if !d
                    .window_mentions
                    .get(&h.window_id())
                    .is_some_and(|r| r.visible == (op == "show") && d.rail_enabled(r.kind))
                {
                    return Err("Panel toggle unavailable");
                }
            }
            _ if !visible => return Err("Show this panel first"),
            "select" => {
                let next = tabs
                    .iter()
                    .find(|(key, _)| a["tab"] == *key)
                    .map(|(_, (k, _, _))| *k)
                    .filter(|k| *k != kind)
                    .ok_or("Choose another available tab")?;
                d.select_rail(h, rail.unwrap().id(), next, w, cx);
            }
            "dock" | "undock" => {
                let tab = keys
                    .iter()
                    .copied()
                    .find(|k| a["tab"] == *k)
                    .ok_or("Choose an available inspector tab")?;
                d.place_window_inspector(h.window_id(), tab, op == "dock", w, cx)?;
            }
            "resize" | "resetWidth" if docked => {
                return Err("Resize the navigation group holding this inspector");
            }
            "move" | "resetOrder" => d.reorder_panel(panel_order::Side::Right, &keys, a, cx)?,
            "resize" | "resetWidth" => {
                let width = if op == "resize" {
                    panel_order::width(a)?
                } else {
                    DEFAULT_WIDTH
                };
                d.resize_rail(h, rail.unwrap().id(), width, w, cx);
            }
            "pin" | "unpin" => {
                let tab = a["tab"].as_str().ok_or("Choose a visible note panel")?;
                let (kind, can_pin, path, pinned, note) = if Some(tab) == companion {
                    (
                        extra_kind.ok_or("Companion unavailable")?,
                        can_pin_other,
                        other_path,
                        other_pinned,
                        other_id,
                    )
                } else if Some(tab) == active {
                    (kind, can_pin, path, pinned, note)
                } else {
                    return Err("Choose a visible note panel");
                };
                if !can_pin || path != a["path"].as_str() || pinned == (op == "pin") {
                    return Err("Check current tab, path and pin state");
                }
                d.window_mentions
                    .get_mut(&h.window_id())
                    .unwrap()
                    .set_pin(kind, if op == "pin" { note } else { None });
                d.watch_backlinks(cx);
            }
            _ => return Err("Unknown panel action"),
        }
        cx.notify();
        Ok((json!({"dispatched":true}), None))
    }
}
