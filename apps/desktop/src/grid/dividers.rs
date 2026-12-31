use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

#[derive(Clone, Copy)]
enum Change {
    Half,
    Rotate,
    Balance,
    Ratio(u16),
}

fn divider_menu(lang: vault::UiLanguage) -> [(&'static str, &'static str, Change); 3] {
    [
        (
            "half",
            lang.text("Разделить поровну", "Split evenly"),
            Change::Half,
        ),
        (
            "rotate",
            lang.text("Повернуть разделитель", "Rotate divider"),
            Change::Rotate,
        ),
        (
            "balance",
            lang.text("Выровнять все группы", "Balance all groups"),
            Change::Balance,
        ),
    ]
}

fn group_label(lang: vault::UiLanguage, i: usize, title: Option<&str>) -> String {
    let mut text = format!("{} {}", lang.text("Группа", "Group"), i + 1);
    if let Some(title) = title {
        text.push_str(" · ");
        text.push_str(title);
    }
    text
}

#[derive(Clone)]
struct Region {
    groups: std::ops::Range<usize>,
    cells: [usize; 2],
    child: Option<usize>,
}
struct Cut {
    first: Region,
    second: Region,
    down: bool,
}

// Group numbers are visual positions in the split tree, independent of
// which document group currently occupies each physical slot.
fn split_tree(order: &[usize], splits: impl DoubleEndedIterator<Item = (usize, bool)>) -> Vec<Cut> {
    // Every subtree spans consecutive visual groups. Keep half-open ranges
    // while reconstructing the tree so nested splits need only linear space.
    let mut positions = vec![0; order.len()];
    for (i, &slot) in order.iter().enumerate() {
        positions[slot] = i + 1;
    }
    let mut slots: Vec<_> = positions
        .into_iter()
        .map(|n| Region {
            groups: n..n + 1,
            cells: [1, 1],
            child: None,
        })
        .collect();
    // Rebuild from the leaves. Perpendicular children share the same span.
    let mut cuts = Vec::new();
    for (parent, down) in splits.rev() {
        let Some(second) = slots.pop() else {
            return Vec::new();
        };
        if parent >= slots.len() {
            return Vec::new();
        }
        let first = slots[parent].clone();
        let axis = down as usize;
        slots[parent].groups.end = second.groups.end;
        slots[parent].cells[axis] += second.cells[axis];
        slots[parent].cells[1 - axis] = first.cells[1 - axis].max(second.cells[1 - axis]);
        slots[parent].child = Some(slots.len() - 1);
        cuts.push(Cut {
            first,
            second,
            down,
        });
    }
    cuts.reverse();
    cuts
}

#[derive(PartialEq)]
pub(crate) struct Divider {
    pub index: usize,
    pub first: std::ops::Range<usize>,
    pub second: std::ops::Range<usize>,
    pub down: bool,
    pub ratio: u16,
}

impl Cut {
    fn divider(self, index: usize, ratio: u16) -> Divider {
        Divider {
            index,
            first: self.first.groups,
            second: self.second.groups,
            down: self.down,
            ratio,
        }
    }
}

impl Divider {
    pub(crate) fn record(&self) -> Value {
        json!({
            "divider": self.index,
            "first": self.first.clone().collect::<Vec<_>>(),
            "second": self.second.clone().collect::<Vec<_>>(),
            "orientation": if self.down { "topBottom" } else { "leftRight" },
            "ratio": self.ratio
        })
    }
}

pub(crate) fn saved_dividers(data: &vault::Layout) -> Vec<Divider> {
    let Some(base) = &data.split else {
        return vec![];
    };
    let branches = data
        .grid
        .as_ref()
        .map_or(&[][..], |g| g.branches.as_slice());
    let cuts = std::iter::once((0, base)).chain(branches.iter().map(|(slot, p)| (*slot, p)));
    let tree = split_tree(
        &visual_slots(branches),
        cuts.clone().map(|(slot, p)| (slot, p.down)),
    );
    tree.into_iter()
        .zip(cuts)
        .enumerate()
        .map(|(i, (cut, (_, p)))| cut.divider(i + 1, p.ratio))
        .collect()
}

impl Pane {
    fn measured(&self) -> [f32; 2] {
        let size = self.bounds.get().size;
        [f32::from(size.width), f32::from(size.height)]
    }
    fn limits(&self) -> Option<(u16, u16)> {
        let span = self.measured()[self.state.down as usize];
        (span > 0.).then(|| {
            (
                groups::ratio_at(0., span, self.state.down),
                groups::ratio_at(span, span, self.state.down),
            )
        })
    }
}

impl Desk {
    pub(crate) fn zoom_group_menu(&self, cx: &Context<Self>) -> impl IntoElement {
        use gpui_component::{
            button::{Button, ButtonVariants},
            menu::DropdownMenu,
        };
        let lang = self.appearance.language;
        let weak = cx.weak_entity();
        let label = lang.text("Перейти к группе", "Go to group");
        let order = self.grid.group_order();
        let role = usize::from(self.split.as_ref().is_some_and(|p| p.state.second_active));
        let current = order.iter().position(|&id| id == role).unwrap_or_default();
        Button::new("maximized-group-list")
            .ghost()
            .compact()
            .child(format!("{}/{}", current + 1, order.len()))
            .tooltip(label)
            .accessibility_label(label)
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, _, cx| {
                let Some(entity) = weak.upgrade() else {
                    return menu;
                };
                let desk = entity.read(cx);
                let groups = desk.graph_groups();
                let titles = desk.group_titles(groups.len());
                for (i, group) in groups.into_iter().enumerate() {
                    let weak = weak.clone();
                    let selected = Arc::ptr_eq(&group, &desk.main_links[0].group);
                    let text = group_label(lang, i, titles[i].as_deref());
                    menu = menu.item(PopupMenuItem::new(text).checked(selected).on_click(
                        move |_, w, cx| {
                            let _ = weak.update(cx, |desk, cx| {
                                if desk.group_zoomed() {
                                    let _ = desk.select_group_for_zoom(&group, false, w, cx);
                                }
                            });
                        },
                    ));
                }
                menu
            })
    }

    // Resolve the stable group identity again after switching. A failed
    // save, an IME session or a closed tab can prevent focus from moving.
    pub(crate) fn select_group_for_zoom(
        &mut self,
        group: &Arc<()>,
        zoom: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        tab_search::Views::guard_tabs(self, cx)?;
        if self.split.is_none() || self.group_input_pending(cx) {
            return Err("Finish editing and refresh desktop_groups");
        }
        let was_active = Arc::ptr_eq(&self.main_links[0].group, group);
        if !was_active {
            let at = self
                .graph_groups()
                .iter()
                .position(|g| Arc::ptr_eq(g, group))
                .ok_or("Group closed")?;
            let role = *self.grid.group_order().get(at).ok_or("Group unavailable")?;
            if !self.enabled(&Cmd::NextGroup) {
                return Err("Group navigation unavailable");
            }
            self.focus_group_id(role, w, cx);
            if self.split.is_none() || !Arc::ptr_eq(&self.main_links[0].group, group) {
                return Err("Could not activate group. Refresh desktop_groups");
            }
        }
        if zoom && !self.group_zoomed() {
            if !self.set_group_zoom(true, cx) {
                return Err("Unable to maximize group");
            }
        } else if was_active {
            return Err("Group already focused. Refresh desktop_groups");
        }
        Ok(())
    }

    pub(crate) fn group_zoomed(&self) -> bool {
        self.split.is_some() && self.grid.maximized
    }

    pub(crate) fn maximized_slot(&self) -> Option<usize> {
        if !self.grid.maximized {
            return None;
        }
        let role = usize::from(self.split.as_ref()?.state.second_active);
        Some(if self.grid.branches.is_empty() {
            role
        } else {
            self.grid.position(role)
        })
    }

    pub(crate) fn set_group_zoom(&mut self, zoom: bool, cx: &mut Context<Self>) -> bool {
        if self.split.is_none()
            || self.grid.maximized == zoom
            || self.resize.is_some()
            || cx.has_active_drag()
            || self.cuts().any(|(_, p)| p.resizing.is_some())
        {
            return false;
        }
        self.grid.maximized = zoom;
        cx.notify();
        true
    }

    fn cuts(&self) -> impl DoubleEndedIterator<Item = (usize, &Pane)> {
        self.split
            .iter()
            .map(|p| (0, p))
            .chain(self.grid.branches.iter().map(|(slot, p)| (*slot, p)))
    }
    fn cut_mut(&mut self, index: usize) -> Option<&mut Pane> {
        if index == 0 {
            self.split.as_mut()
        } else {
            self.grid.branches.get_mut(index - 1).map(|(_, p)| p)
        }
    }
    fn cut_tree(&self) -> Vec<Cut> {
        if self.split.is_none() {
            return Vec::new();
        }
        split_tree(
            &visual_slots(&self.grid.branches),
            self.cuts().map(|(slot, p)| (slot, p.state.down)),
        )
    }
    pub(crate) fn balance_group_command(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &self.split {
            self.change_cut(0, p.mirror.entity_id(), Change::Balance, cx);
        }
    }

    fn balance_groups(&mut self) {
        let Some(pane) = &self.split else { return };
        let tree = self.cut_tree();
        // Use planned parent sizes. Child bounds from the previous frame may be much smaller.
        let mut sizes = vec![pane.measured(); tree.len()];
        for (i, cut) in tree.iter().enumerate() {
            let axis = cut.down as usize;
            let span = sizes[i][axis];
            let first = cut.first.cells[axis] as f32;
            let count = first + cut.second.cells[axis] as f32;
            let ratio = if span > 0. {
                // Internal dividers consume five pixels each. The two flex
                // children share the remaining space after this cut.
                let first_span = (span + 5.) * first / count - 5.;
                let fraction = first_span / (span - 5.).max(1.);
                groups::ratio_at(span * fraction, span, cut.down)
            } else {
                (1000. * first / count).round().clamp(150., 850.) as u16
            };
            self.cut_mut(i).unwrap().state.ratio = ratio;
            for (region, portion) in [(&cut.first, ratio), (&cut.second, 1000 - ratio)] {
                if let Some(child) = region.child {
                    let mut size = sizes[i];
                    size[axis] = (span - 5.).max(0.) * f32::from(portion) / 1000.;
                    sizes[child] = size;
                }
            }
        }
    }
    fn change_cut(
        &mut self,
        index: usize,
        owner: EntityId,
        change: Change,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.group_zoomed()
            || self.resize.is_some()
            || self.cuts().any(|(_, p)| p.resizing.is_some())
        {
            return false;
        }
        let Some(p) = self
            .cut_mut(index)
            .filter(|p| p.mirror.entity_id() == owner)
        else {
            return false;
        };
        match change {
            Change::Rotate => p.state.down = !p.state.down,
            Change::Half => p.state.ratio = 500,
            Change::Ratio(n) => {
                if !p.limits().is_some_and(|(lo, hi)| (lo..=hi).contains(&n)) {
                    return false;
                }
                p.state.ratio = n;
            }
            Change::Balance => self.balance_groups(),
        }
        cx.notify();
        true
    }
    pub(crate) fn group_divider(
        &self,
        index: usize,
        p: &Pane,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let owner = p.mirror.entity_id();
        let desk = cx.weak_entity();
        let accent = self.accent();
        let lang = self.appearance.language;
        let id = if index == 0 {
            ElementId::from("group-divider")
        } else {
            ElementId::from(("branch-divider", index - 1))
        };
        div()
            .id(id)
            .flex_none()
            .bg(self.chrome_line())
            .hover(move |d| d.bg(accent))
            .when(p.state.down, |d| d.h(px(5.)).cursor(CursorStyle::ResizeRow))
            .when(!p.state.down, |d| {
                d.w(px(5.)).cursor(CursorStyle::ResizeColumn)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    if let Some(p) = s.cut_mut(index).filter(|p| p.mirror.entity_id() == owner) {
                        p.resizing = (e.click_count == 1).then_some((e.position, p.state.ratio));
                        if e.click_count == 2 {
                            p.state.ratio = 500;
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .context_menu(move |menu, _, _| {
                let item = |title: &'static str, change: Change| {
                    let desk = desk.clone();
                    PopupMenuItem::new(title).on_click(move |_, _, cx| {
                        let _ = desk.update(cx, |s, cx| s.change_cut(index, owner, change, cx));
                    })
                };
                divider_menu(lang)
                    .into_iter()
                    .fold(menu, |m, (_, title, change)| m.item(item(title, change)))
            })
    }
    pub(crate) fn mcp_groups(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let order = if self.split.is_some() {
            self.grid.group_order()
        } else {
            vec![0]
        };
        let active = usize::from(self.split.as_ref().is_some_and(|p| p.state.second_active));
        let current = order
            .iter()
            .position(|&id| id == active)
            .ok_or("Refresh groups")?
            + 1;
        let busy = self.v.name().is_none()
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || self.resize.is_some()
            || cx.has_active_drag()
            || self.cuts().any(|(_, p)| p.resizing.is_some());
        let maximized = self.group_zoomed();
        let lang = self.appearance.language;
        let tree = self.cut_tree();
        let mut owners = Vec::new();
        let mut dividers = Vec::new();
        for (i, ((_, p), cut)) in self.cuts().zip(tree).enumerate() {
            let limits = p.limits();
            owners.push(p.mirror.entity_id());
            let mut row = cut.divider(i + 1, p.state.ratio).record();
            row["minRatio"] = json!(limits.map(|v| v.0));
            row["maxRatio"] = json!(limits.map(|v| v.1));
            row["size"] = json!(p.measured());
            row["menu"] = json!(
                divider_menu(lang)
                    .into_iter()
                    .filter(|_| !maximized)
                    .map(|(op, title, _)| {
                        let mut entry = json!({"operation":op,"title":title,"available":!busy});
                        if op != "balance" {
                            entry["divider"] = json!(i + 1);
                        }
                        entry
                    })
                    .collect::<Vec<_>>()
            );
            dividers.push(row);
        }
        let titles = self.group_titles(order.len());
        let can_focus = maximized
            && !busy
            && tab_search::Views::guard_tabs(self, cx).is_ok()
            && !self.group_input_pending(cx)
            && self.enabled(&Cmd::NextGroup);
        let group_menu = titles
            .iter()
            .enumerate()
            .filter(|_| maximized)
            .map(|(i, title)| {
                let selected = i + 1 == current;
                json!({"title":group_label(lang,i,title.as_deref()),"operation":"focus","group":i+1,
                "selected":selected,"available":can_focus && !selected})
            })
            .collect::<Vec<_>>();
        let identities = self
            .graph_groups()
            .iter()
            .map(|g| format!("{:p}", Arc::as_ptr(g)))
            .collect::<Vec<_>>();
        let mut data = json!({"busy":busy,"visible":true,"groups":order.len(),"active":current,
            "titles":titles,"groupMenu":group_menu,"maximized":maximized,"dividersVisible":!maximized && !dividers.is_empty(),"dividers":dividers});
        let token = mcp_session::digest_hex(
            &json!([
                format!("{:p}", Arc::as_ptr(&self.v)),
                format!("{owners:?}"),
                identities,
                order,
                data
            ])
            .to_string(),
        );
        if name == "desktop_groups" {
            data["token"] = json!(token);
            return Ok(data);
        }
        if busy || self.split.is_none() {
            return Err("Show split groups and finish the active dialog, drag or edit first");
        }
        if a["token"] != token {
            return Err("Layout changed. Refresh desktop_groups");
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        let fields: &[&str] = match op {
            "maximize" if a.get("group").is_some() => &["group"],
            "balance" | "maximize" | "restore" => &[],
            "focus" => &["group"],
            "half" | "rotate" => &["divider"],
            "resize" => &["divider", "ratio"],
            _ => return Err("Unknown group action"),
        };
        for k in ["group", "divider", "ratio"] {
            if a.get(k).is_some() != fields.contains(&k) {
                return Err("Missing or unrelated group arguments");
            }
        }
        let index = |k: &str| {
            a[k].as_u64()
                .and_then(|v| v.checked_sub(1))
                .map(|n| n as usize)
                .ok_or("Expected one-based index")
        };
        if op == "focus" || (op == "maximize" && a.get("group").is_some()) {
            let group = self
                .graph_groups()
                .get(index("group")?)
                .cloned()
                .ok_or("Group unavailable")?;
            self.select_group_for_zoom(&group, op == "maximize", w, cx)?;
        } else if matches!(op, "maximize" | "restore") {
            if !self.set_group_zoom(op == "maximize", cx) {
                return Err("Group zoom unchanged. Refresh desktop_groups");
            }
        } else {
            if maximized {
                return Err("Restore groups before adjusting dividers");
            }
            let i = if op == "balance" {
                0
            } else {
                index("divider")?
            };
            let owner = *owners.get(i).ok_or("Divider unavailable")?;
            let change = match op {
                "balance" => Change::Balance,
                "rotate" => Change::Rotate,
                "half" => Change::Half,
                "resize" => Change::Ratio(
                    a["ratio"]
                        .as_u64()
                        .filter(|v| (150..=850).contains(v))
                        .ok_or("Expected ratio in thousandths")? as u16,
                ),
                _ => return Err("Invalid group operation"),
            };
            if !self.change_cut(i, owner, change, cx) {
                return Err("Check measured ratio limits and refresh desktop_groups");
            }
        }
        Ok(json!({"dispatched":true}))
    }
}
