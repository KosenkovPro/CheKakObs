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
        let (host, current_group, stacked, ((scroll, active, gap, arrows), palette)) =
            if a.get("view").is_some() {
                let h = self
                    .resolve(desk, a)?
                    .editor_window()
                    .ok_or("Expected a separate editor window")?;
                let viewport = h
                    .update(cx, |_, other, cx| popout::tab_viewport(other, cx))
                    .map_err(|_| STALE)?
                    .ok_or(STALE)?;
                let stacked = desk
                    .window_rows
                    .get(&h.window_id())
                    .is_some_and(|r| r.stacked);
                (Some(h), true, stacked, viewport)
            } else {
                self.refresh(desk);
                let index = a["group"]
                    .as_u64()
                    .and_then(|n| n.checked_sub(1))
                    .ok_or("Expected a one-based group")? as usize;
                let group = self.groups.get(index).ok_or("Unknown main group")?;
                if !group.visible {
                    return Err(
                        "Focus this group or restore the split layout before reading its strip",
                    );
                }
                let role = group.role;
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
                let current =
                    usize::from(desk.split.as_ref().is_some_and(|p| p.state.second_active));
                let stacked = if role < 2 {
                    desk.is_stack(role != current)
                } else {
                    desk.branch_stacked(&desk.grid.branches[role - 2].1)
                };
                (
                    None,
                    role == current,
                    stacked,
                    (strip.viewport(), desk.labels.palette),
                )
            };
        let row = scroll.bounds();
        let width = row.size.width;
        let max = scroll.max_offset().x.max(px(0.));
        let x = (-scroll.offset().x).clamp(px(0.), max);
        // Reconstruct visual order independently of search rank and pagination.
        // A detached web view still owns a return header in the main window.
        let group = a["group"].as_u64().map(|n| n as usize);
        let mut members = self
            .hits
            .iter()
            .enumerate()
            .filter(|(_, hit)| match host {
                Some(h) => hit.editor_window() == Some(h),
                None => hit.strip_group == group,
            })
            .collect::<Vec<_>>();
        members.sort_unstable_by_key(|(_, hit)| hit.strip_position);
        let strip_count = members.len();
        let stack_row = if !stacked {
            None
        } else if let Some(h) = host {
            desk.window_rows.get(&h.window_id())
        } else {
            let role = self.destination_group(&a["group"])?.role;
            if role < 2 {
                Some(&desk.main_links[usize::from(!current_group)])
            } else {
                desk.grid
                    .branches
                    .get(role - 2)
                    .map(|(_, p)| &p.branch_links)
            }
        };
        let stack_members = if stacked {
            members.clone()
        } else {
            Default::default()
        };
        let selected = |hit: &Hit| {
            if let Some(i) = hit.page_index(desk) {
                desk.web.active == Some(i) || desk.parked_pages().any(|page| page == i)
            } else {
                hit.selected_in_group(desk) == Some(true)
            }
        };
        if stacked {
            members.retain(|(_, hit)| selected(hit));
        }
        let measured = scroll.children_count();
        let active_matches = active.is_none_or(|i| {
            let index = i - usize::from(gap.is_some_and(|g| g < i));
            gap != Some(i) && members.get(index).is_some_and(|(_, hit)| selected(hit))
        });
        let mapped = measured.saturating_sub(usize::from(gap.is_some_and(|i| i < measured)))
            == members.len()
            && (!stacked || members.len() == 1)
            && active_matches;
        let stack_view = stack_row.and_then(|r| r.stack_view.get()).filter(|v| {
            mapped
                && v.count == strip_count
                && members
                    .first()
                    .is_some_and(|(_, hit)| hit.strip_position == Some(v.active + 1))
        });
        let preferred = stack_row
            .and_then(|row| row.stack_anchor.get())
            .map(|pos| pos.first + 1);
        let spines = stack_view.map(|v| {
            let visible = v.range().map(|pos| {
                let (i, _) = stack_members[pos];
                json!({"view":format!("{}-{i}",self.revision),"stripPosition":pos+1,"active":pos==v.active})
            }).collect::<Vec<_>>();
            let reach = v.reachable();
            json!({"visible":visible,"widths":v.widths,"preferredFirst":preferred,"firstReachable":reach.start+1,"lastReachable":reach.end,
                "hiddenLeft":v.range().start,"hiddenRight":v.count-v.range().end})
        });
        let header_view = |index: usize| {
            if !mapped {
                return None;
            }
            let (i, hit) = members.get(index)?;
            Some((format!("{}-{i}", self.revision), hit.strip_position))
        };
        let mut headers = Vec::new();
        let mut visible = Vec::new();
        let mut active_number = None;
        let mut current = None;
        for i in 0..measured {
            if gap == Some(i) {
                continue;
            }
            let Some(b) = scroll.bounds_for_item(i) else {
                return Err("Header layout changed. Refresh desktop_tab_strip");
            };
            let left = b.left() - row.left() - x;
            let right = left + b.size.width;
            headers.push((left, right));
            if active == Some(i) {
                active_number = Some(headers.len());
                current = Some((left, right));
            }
            if width > px(0.) && right > px(0.) && left < width {
                let identity = header_view(headers.len() - 1);
                visible.push(
                    json!({"header":headers.len(),"view":identity.as_ref().map(|v| &v.0),
                    "stripPosition":identity.and_then(|v| v.1),"left":f32::from(left),
                    "right":f32::from(right),"fullyVisible":left >= px(0.) && right <= width,
                    "active":active == Some(i)}),
                );
            }
        }
        let ready = width > px(0.) && !headers.is_empty();
        let busy = Self::guard_tabs(desk, cx).is_err();
        let arrows = arrows.filter(|_| !stacked);
        let [left, right] = arrows.unwrap_or_default();
        let mut actions = vec![];
        if !busy && desk.picker.is_none() && !desk.web_obscured() && desk.enabled(&Cmd::FindTabs) {
            actions.push("list");
        }
        if ready && !busy {
            if preferred.is_some() {
                actions.push("centerStack");
            }
            if stack_view.is_some_and(|v| v.reachable() != v.range()) {
                actions.push("showSpine");
                if stack_view.and_then(|v| v.shift(-1)).is_some() {
                    actions.push("stackLeft");
                }
                if stack_view.and_then(|v| v.shift(1)).is_some() {
                    actions.push("stackRight");
                }
            }
            if max > px(0.) {
                actions.extend(["scroll", "showHeader"]);
                if mapped {
                    actions.push("showView");
                }
            }
            if left {
                actions.push("headerLeft");
            }
            if right {
                actions.push("headerRight");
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
            "metrics":desk.appearance.theme_colors.tasks(desk.appearance.light).tab_metrics(),
            "stackMetrics":palette.stack,
            "colors":{"outline":format!("#{:08x}",desk.appearance.theme_colors
                .get(desk.appearance.light,"--tab-outline-color").unwrap_or(palette.divider)),
                "focused":palette.focused,"currentGroup":current_group,
                "currentText":format!("#{:08x}",palette.current_text),
                "highlightedText":format!("#{:08x}",palette.highlighted_text),
                "otherGroupActiveText":format!("#{:08x}",palette.text[1]),
                "container":format!("#{:08x}",palette.strip),
                "activeBackground":format!("#{:08x}",palette.selected),"divider":format!("#{:08x}",palette.divider),
                "text":format!("#{:08x}",palette.text[0]),"activeText":format!("#{:08x}",palette.ink(true, current_group))},
            "arrows":arrows.is_some(),"canScrollLeft":left,"canScrollRight":right,
            "ready":ready,"busy":busy,"width":f32::from(width),"scrollX":f32::from(x),"maxScrollX":f32::from(max),
            "stacked":stacked,"spines":spines,"stripCount":strip_count,"viewsMapped":mapped,
            "activeView":active_number.and_then(|n| header_view(n - 1)).map(|v| v.0),
            "headerCount":headers.len(),"activeNumber":active_number,"visibleHeaders":visible,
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
        if (op == "showHeader") != a.get("header").is_some() {
            return Err("Only showHeader requires header");
        }
        if matches!(op, "showView" | "showSpine") != a.get("targetView").is_some() {
            return Err("Only showView and showSpine require targetView");
        }
        if op == "centerStack" {
            let row = stack_row.ok_or(STALE)?;
            if let Some(h) = host {
                h.update(cx, |_, other, _| {
                    row.center_stack();
                    other.refresh();
                })
                .map_err(|_| STALE)?;
            } else {
                row.center_stack();
                cx.notify();
            }
            return Ok(json!({"dispatched":true}));
        }
        if matches!(op, "showSpine" | "stackLeft" | "stackRight") {
            let view = stack_view.ok_or(STALE)?;
            let (next, pos) = if op == "showSpine" {
                let target = self.hit_index(&a["targetView"])?;
                let pos = stack_members
                    .iter()
                    .position(|(i, _)| *i == target)
                    .ok_or("Expected a view in this stack")?;
                (
                    view.reveal(pos)
                        .ok_or("Cannot show both spines at this width")?,
                    pos,
                )
            } else {
                let right = op == "stackRight";
                let next = view.shift(if right { 1 } else { -1 }).ok_or(STALE)?;
                let pos = if right {
                    next.range().end - 1
                } else {
                    next.range().start
                };
                (next, pos)
            };
            let row = stack_row.ok_or(STALE)?;
            if let Some(h) = host {
                h.update(cx, |_, other, _| {
                    row.pan_stack(next);
                    other.refresh();
                })
                .map_err(|_| STALE)?;
            } else {
                row.pan_stack(next);
                cx.notify();
            }
            return Ok(json!({"dispatched":true,"stripPosition":pos+1,
                "firstVisible":next.range().start+1,"lastVisible":next.range().end}));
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
            "headerLeft" | "headerRight" => {
                crate::tabs::overflow::target(&scroll, gap, op == "headerRight")
                    .ok_or("Header edge changed. Refresh desktop_tab_strip")?
            }
            "first" => px(0.),
            "last" => max,
            "pageLeft" => x - width,
            "pageRight" => x + width,
            "scroll" => px(a["x"].as_u64().ok_or("Expected absolute pixel offset")? as f32),
            "showActive" | "showHeader" | "showView" => {
                let (l, r) = if op == "showView" {
                    let target = self.hit_index(&a["targetView"])?;
                    let index = members
                        .iter()
                        .position(|(i, _)| *i == target)
                        .ok_or("Expected a current desktop_views ID with a header in this strip")?;
                    headers.get(index).copied().ok_or(STALE)?
                } else if op == "showHeader" {
                    a["header"]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .and_then(|n| n.checked_sub(1))
                        .and_then(|i| headers.get(i).copied())
                        .ok_or("Expected a one-based measured header number")?
                } else {
                    current.ok_or("Active tab is not measured")?
                };
                if l >= px(0.) && r <= width {
                    x
                } else if l < px(0.) || r - l > width {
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
