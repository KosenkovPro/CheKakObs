use super::*;

impl Views {
    pub(crate) fn tab_strip(
        &mut self,
        desk: &mut Desk,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        if a.get("group").is_some() == a.get("view").is_some() {
            return Err("Supply one main group number or a view in a separate editor window");
        }
        let (host, ((scroll, active), palette)) = if a.get("view").is_some() {
            let h = self
                .resolve(desk, a)?
                .editor_window()
                .ok_or("Expected a separate editor window")?;
            let viewport = h
                .update(cx, |_, other, cx| popout::tab_viewport(other, cx))
                .map_err(|_| STALE)?
                .ok_or(STALE)?;
            (Some(h), viewport)
        } else {
            self.refresh(desk);
            let index = a["group"]
                .as_u64()
                .and_then(|n| n.checked_sub(1))
                .ok_or("Expected a one-based group")? as usize;
            let role = self.groups.get(index).ok_or("Unknown main group")?.role;
            let strip = if role < 2 {
                &desk.strips[role]
            } else {
                &desk
                    .grid
                    .branches
                    .get(role - 2)
                    .ok_or(STALE)?
                    .1
                    .branch_strip
            };
            (None, (strip.viewport(), desk.labels.palette))
        };
        let row = scroll.bounds();
        let width = row.size.width;
        let max = scroll.max_offset().x.max(px(0.));
        let x = (-scroll.offset().x).clamp(px(0.), max);
        let ready = width > px(0.) && scroll.children_count() > 0;
        let current = active.and_then(|i| scroll.bounds_for_item(i)).map(|b| {
            let left = b.left() - row.left() - x;
            let right = left + b.size.width;
            (left, right)
        });
        let busy = Self::guard_tabs(desk, cx).is_err();
        let mut actions = vec![];
        if !busy && desk.picker.is_none() && !desk.web_obscured() && desk.enabled(&Cmd::FindTabs) {
            actions.push("list");
        }
        if ready && !busy {
            if max > px(0.) {
                actions.push("scroll");
            }
            if x > px(0.) {
                actions.extend(["first", "pageLeft"]);
            }
            if x < max {
                actions.extend(["last", "pageRight"]);
            }
            if current.is_some_and(|(l, r)| l < px(0.) || r > width) {
                actions.push("showActive");
            }
        }
        let mut state = json!({"group":a["group"],"view":a["view"],"snapshot":self.revision,
            "colors":{"focused":palette.focused,"container":format!("#{:08x}",palette.strip),
                "activeBackground":format!("#{:08x}",palette.selected),"divider":format!("#{:08x}",palette.divider),
                "text":format!("#{:08x}",palette.text[0]),"activeText":format!("#{:08x}",palette.text[1])},
            "ready":ready,"busy":busy,"width":f32::from(width),"scrollX":f32::from(x),"maxScrollX":f32::from(max),
            "activeHeader":current.map(|(l,r)|json!({"left":f32::from(l),"right":f32::from(r),
                "visible":r>px(0.) && l<width,"fullyVisible":l>=px(0.) && r<=width})),
            "actions":actions});
        let token = crate::mcp_session::digest_hex(&state.to_string());
        if name == "desktop_tab_strip" {
            state["token"] = json!(token);
            return Ok(state);
        }
        if a["token"] != token {
            return Err("Strip changed. Refresh desktop_tab_strip");
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        if !actions.contains(&op) {
            return Err("Action unavailable for this tab strip");
        }
        if (op == "scroll") != a.get("x").is_some() {
            return Err("Only scroll requires x");
        }
        if op == "list" {
            let query = if let Some(h) = host {
                let numbers = desk.tab_window_numbers();
                format!("window:{} ", numbers.get(&h.window_id()).ok_or(STALE)?)
            } else {
                format!("group:{} ", a["group"])
            };
            if !desk.scoped_tabs(query.clone(), w, cx) {
                return Err("Cannot open tab list now");
            }
            w.activate_window();
            return Ok(json!({"query":query,"dispatched":true}));
        }
        let target = match op {
            "first" => px(0.),
            "last" => max,
            "pageLeft" => x - width,
            "pageRight" => x + width,
            "scroll" => px(a["x"].as_u64().ok_or("Expected absolute pixel offset")? as f32),
            "showActive" => {
                let (l, r) = current.ok_or("Active tab is not measured")?;
                if l < px(0.) || r - l > width {
                    x + l
                } else {
                    x + r - width
                }
            }
            _ => return Err("Unknown strip action"),
        }
        .clamp(px(0.), max);
        let apply = |w: &mut Window| {
            scroll.set_offset(point(-target, scroll.offset().y));
            w.refresh();
        };
        if let Some(h) = host {
            h.update(cx, |_, other, _| apply(other))
                .map_err(|_| STALE)?;
        } else {
            apply(w);
        }
        Ok(json!({"scrollX":f32::from(target),"dispatched":true}))
    }
}
