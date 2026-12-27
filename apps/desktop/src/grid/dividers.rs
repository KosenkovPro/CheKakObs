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

#[derive(Clone)]
struct Region {
    groups: Vec<usize>,
    cells: [usize; 2],
    child: Option<usize>,
}
struct Cut {
    first: Region,
    second: Region,
    down: bool,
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
    // Reverse the split sequence just as branch_views does. A perpendicular
    // subdivision shares the same width (or height) as its sibling.
    fn cut_tree(&self, order: &[usize]) -> Vec<Cut> {
        if self.split.is_none() {
            return Vec::new();
        }
        let mut slots: Vec<_> = (0..order.len())
            .map(|slot| {
                let id = self.grid.order.get(slot).copied().unwrap_or(slot);
                Region {
                    groups: vec![order.iter().position(|&n| n == id).unwrap() + 1],
                    cells: [1, 1],
                    child: None,
                }
            })
            .collect();
        let mut cuts = Vec::new();
        for (parent, pane) in self.cuts().rev() {
            let second = slots.pop().unwrap();
            let first = slots[parent].clone();
            let down = pane.state.down;
            let axis = down as usize;
            slots[parent].groups.extend_from_slice(&second.groups);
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
    pub(crate) fn balance_group_command(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &self.split {
            self.change_cut(0, p.mirror.entity_id(), Change::Balance, cx);
        }
    }

    fn balance_groups(&mut self) {
        let Some(pane) = &self.split else { return };
        let tree = self.cut_tree(&self.grid.group_order());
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
        if self.graph.is_some()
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
                menu.item(item("Разделить поровну", Change::Half))
                    .item(item("Повернуть разделитель", Change::Rotate))
                    .item(item("Выровнять все группы", Change::Balance))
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
            || self.graph.is_some()
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || self.resize.is_some()
            || cx.has_active_drag()
            || self.cuts().any(|(_, p)| p.resizing.is_some());
        let tree = self.cut_tree(&order);
        let mut owners = Vec::new();
        let mut dividers = Vec::new();
        for (i, ((_, p), cut)) in self.cuts().zip(tree).enumerate() {
            let limits = p.limits();
            owners.push(p.mirror.entity_id());
            dividers.push(json!({
                "divider": i + 1,
                "first": cut.first.groups,
                "second": cut.second.groups,
                "orientation": if cut.down { "topBottom" } else { "leftRight" },
                "ratio": p.state.ratio,
                "minRatio": limits.map(|v| v.0),
                "maxRatio": limits.map(|v| v.1),
                "size": p.measured()
            }));
        }
        let mut data = json!({"busy":busy,"visible":self.graph.is_none(),"groups":order.len(),"active":current,"dividers":dividers});
        let token = mcp_session::digest_hex(
            &json!([
                format!("{:p}", Arc::as_ptr(&self.v)),
                format!("{owners:?}"),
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
            "balance" => &[],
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
        if op == "focus" {
            let id = *order.get(index("group")?).ok_or("Group unavailable")?;
            if id == active {
                return Err("Group already focused");
            }
            if !self.enabled(&Cmd::NextGroup) {
                return Err("Group navigation unavailable");
            }
            self.focus_group_id(id, w, cx)
        } else {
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
