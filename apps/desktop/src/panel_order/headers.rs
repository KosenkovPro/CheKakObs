use super::*;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

#[derive(Default)]
struct Row {
    scroll: ScrollHandle,
    motion: drag_scroll::Motion,
    geometry: Rc<Cell<Option<(Pixels, Pixels, Pixels)>>>,
    keys: Vec<&'static str>,
    active: Option<usize>,
    labels: bool,
    axis: Direction,
    pending: Rc<RefCell<Option<vault::SidebarAnchor>>>,
    visible: Rc<Cell<bool>>,
    arrows: Rc<Cell<Option<[bool; 2]>>>,
}

#[derive(Default)]
pub(crate) struct Headers(RefCell<HashMap<(Option<WindowId>, &'static str), Row>>);

use crate::tabs::overflow::{ARROW, Direction, arrow as scroll_arrow, measure, step};

impl Row {
    fn snapshot(&self) -> Option<vault::SidebarAnchor> {
        if let Some(saved) = self.pending.borrow().as_ref() {
            return Some(saved.clone());
        }
        let axis = self.axis;
        let bounds = self.scroll.bounds();
        if axis.span(bounds) <= px(0.) || axis.component(self.scroll.max_offset()) <= px(0.5) {
            return None;
        }
        let start = axis.start(bounds) - axis.component(self.scroll.offset());
        self.keys.iter().enumerate().find_map(|(index, key)| {
            let item = self.scroll.bounds_for_item(index)?;
            if axis.end(item) <= start + px(0.5) || axis.start(item) >= start + axis.span(bounds) {
                return None;
            }
            Some(vault::SidebarAnchor {
                first: (*key).into(),
                clipped: f32::from(start - axis.start(item)).round().clamp(0., 4096.) as u16,
                vertical: axis == Direction::Vertical,
                active: self
                    .active
                    .and_then(|i| self.keys.get(i))
                    .map(|k| (*k).into()),
            })
        })
    }
}

impl Headers {
    pub(crate) fn snapshot(&self, host: Option<WindowId>) -> vault::SidebarPositions {
        self.0
            .borrow()
            .iter()
            .filter(|((id, _), _)| *id == host)
            .filter_map(|((_, name), row)| Some(((*name).into(), row.snapshot()?)))
            .collect()
    }

    pub(crate) fn restore(&self, host: Option<WindowId>, mut saved: vault::SidebarPositions) {
        let mut rows = self.0.borrow_mut();
        rows.retain(|(id, _), _| *id != host);
        for name in ["navigation", "inspector", "docked"] {
            if let Some(anchor) = saved.remove(name) {
                let axis = if anchor.vertical {
                    Direction::Vertical
                } else {
                    Direction::Horizontal
                };
                let row = Row {
                    axis,
                    ..Default::default()
                };
                row.pending.replace(Some(anchor));
                rows.insert((host, name), row);
            }
        }
    }

    pub(crate) fn begin(&self, host: Option<WindowId>) {
        for ((window, _), row) in self.0.borrow_mut().iter_mut() {
            if host == *window {
                row.visible.set(false);
            }
        }
    }

    pub(crate) fn close(&self, id: WindowId) {
        self.0.borrow_mut().retain(|(host, _), _| *host != Some(id));
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn render(
        &self,
        desk: &Desk,
        bar: Div,
        host: Option<WindowId>,
        name: &'static str,
        keys: &[&'static str],
        active: Option<usize>,
        vertical: bool,
    ) -> Div {
        let mut rows = self.0.borrow_mut();
        let row = rows.entry((host, name)).or_default();
        let axis = if vertical {
            Direction::Vertical
        } else {
            Direction::Horizontal
        };
        if row.axis != axis {
            // The same inspector can move between a horizontal bar and the narrow rail.
            *row = Row {
                axis,
                ..Default::default()
            };
        }
        let drag_axis = move |gutter| {
            if vertical {
                drag_scroll::Axis::PanelColumn(gutter)
            } else {
                drag_scroll::Axis::PanelTabs(gutter)
            }
        };
        let measured = row.visible.clone();
        let labels = !vertical && desk.sidebar_labels();
        if row.active != active || row.keys != keys || row.labels != labels {
            row.keys = keys.to_vec();
            row.active = active;
            row.labels = labels;
            row.geometry.set(None);
            if let Some(i) = active {
                row.scroll.scroll_to_item(i);
            }
        }
        let pending = row.pending.clone();
        let restore_index = pending.borrow().as_ref().and_then(|saved| {
            if saved.active.as_deref() != active.and_then(|i| keys.get(i).copied()) {
                return None;
            }
            keys.iter().position(|key| *key == saved.first)
        });
        let scroll = row.scroll.clone();
        let geometry = row.geometry.clone();
        let motion = row.motion.clone();
        let drag = scroll.clone();
        let arrows = row.arrows.clone();
        let shown = arrows.get();
        let strip = bar
            .flex_1()
            .min_w_0()
            .min_h_0()
            .on_children_prepainted(move |_, w, cx| {
                measured.set(true);
                measure(axis, &scroll, &arrows, shown.is_some(), true, None, w);
                // Wait for the arrow gutters to settle before overriding automatic
                // active-tab centering. Never replay a stale offset over a new selection.
                if pending.borrow().is_some() && axis.span(scroll.bounds()) > px(0.) {
                    if arrows.get().is_some() != shown.is_some() && !cx.has_active_drag() {
                        return;
                    }
                    let saved = pending.take();
                    if !cx.has_active_drag()
                        && let (Some(anchor), Some(index)) = (saved, restore_index)
                        && let Some(item) = scroll.bounds_for_item(index)
                    {
                        let clipped =
                            px(anchor.clipped as f32).min((axis.span(item) - px(1.)).max(px(0.)));
                        let distance = axis.start(item) - axis.start(scroll.bounds()) + clipped;
                        axis.set(
                            &scroll,
                            -distance.clamp(px(0.), axis.component(scroll.max_offset())),
                        );
                        if let Some(tab) = active.and_then(|i| scroll.bounds_for_item(i)) {
                            let b = scroll.bounds();
                            geometry.set(Some((
                                axis.span(b),
                                axis.start(tab) - axis.start(b),
                                axis.span(tab),
                            )));
                        }
                        w.on_next_frame(|w, _| w.refresh());
                        return;
                    }
                }
                let Some(i) = active else { return };
                let Some(tab) = scroll.bounds_for_item(i) else {
                    return;
                };
                let bounds = scroll.bounds();
                let metrics = (
                    axis.span(bounds),
                    axis.start(tab) - axis.start(bounds),
                    axis.span(tab),
                );
                if geometry.replace(Some(metrics)) != Some(metrics) && !cx.has_active_drag() {
                    let x = axis.start(tab) + axis.component(scroll.offset());
                    if x < axis.start(bounds) || x + axis.span(tab) > axis.end(bounds) {
                        scroll.scroll_to_item(i);
                        w.request_animation_frame();
                    }
                }
            })
            .id(name)
            .when(vertical, |strip| strip.overflow_y_scroll())
            .when(!vertical, |strip| strip.overflow_x_scroll())
            .track_scroll(&row.scroll)
            .on_drag_move::<Drag>(move |event, w, _| {
                if event.bounds.contains(&event.event.position) {
                    motion.start(
                        &drag,
                        drag_axis(if shown.is_some() { ARROW } else { 0. }),
                        w,
                    );
                }
            });
        let bar = div()
            .flex_none()
            .flex()
            .items_center()
            .when(vertical, |bar| {
                bar.flex_col()
                    .w(px(40.))
                    .min_h_0()
                    .h_full()
                    .bg(desk.panel())
            })
            .when(!vertical, |bar| bar.w_full().min_w_0().h(px(40.)));
        let Some([left, right]) = shown else {
            return bar.child(strip);
        };
        let arrow = |forward: bool, enabled: bool| {
            let drag = row.scroll.clone();
            let motion = row.motion.clone();
            scroll_arrow(
                axis,
                desk,
                (name, usize::from(forward)),
                row.scroll.clone(),
                None,
                forward,
                enabled,
            )
            .on_drag_move::<Drag>(move |event, w, _| {
                if event.bounds.contains(&event.event.position) {
                    motion.start(&drag, drag_axis(ARROW), w);
                }
            })
        };
        bar.child(arrow(false, left))
            .child(strip)
            .child(arrow(true, right))
    }

    pub(crate) fn describe(&self, host: Option<WindowId>) -> Value {
        let rows = self.0.borrow();
        let mut result = json!({});
        for ((window, name), row) in rows.iter().filter(|(_, r)| r.visible.get()) {
            if *window != host {
                continue;
            }
            let scroll = &row.scroll;
            let bounds = scroll.bounds();
            let axis = row.axis;
            let vertical = axis == Direction::Vertical;
            let span = axis.span(bounds);
            let offset = axis.component(scroll.offset());
            let tabs = row
                .keys
                .iter()
                .enumerate()
                .map(|(i, key)| {
                    let item = scroll.bounds_for_item(i).filter(|_| span > px(0.));
                    let start = item.map(|b| axis.start(b) + offset - axis.start(bounds));
                    let end = item.map(|b| axis.end(b) + offset - axis.start(bounds));
                    let mut tab = json!({"tab":key,
                        "firstTarget":row.keys.first().filter(|target| *target != key),
                        "lastTarget":row.keys.last().filter(|target| *target != key),
                        "inViewport":start.zip(end).map(|(a,b)| a < span && b > px(0.))
                    });
                    tab[if vertical { "topPx" } else { "leftPx" }] = json!(start.map(f32::from));
                    tab[if vertical { "heightPx" } else { "widthPx" }] =
                        json!(item.map(|b| f32::from(axis.span(b))));
                    tab[if vertical {
                        "clippedTop"
                    } else {
                        "clippedLeft"
                    }] = json!(start.map(|a| a < px(-0.5)));
                    tab[if vertical {
                        "clippedBottom"
                    } else {
                        "clippedRight"
                    }] = json!(end.map(|b| b > span + px(0.5)));
                    tab
                })
                .collect::<Vec<_>>();
            let arrows = row.arrows.get();
            let [back, forward] = arrows.unwrap_or_default();
            let mut data = json!({"vertical":vertical,"labels":row.labels,"arrows":arrows.is_some(),
                "activeTab":row.active.and_then(|i| row.keys.get(i)),"tabs":tabs,
                "widthPx":f32::from(bounds.size.width),"heightPx":f32::from(bounds.size.height)});
            data["restoring"] = json!(row.pending.borrow().is_some());
            data[if vertical {
                "canScrollUp"
            } else {
                "canScrollLeft"
            }] = json!(back);
            data[if vertical {
                "canScrollDown"
            } else {
                "canScrollRight"
            }] = json!(forward);
            data[if vertical { "scrollY" } else { "scrollX" }] = json!(f32::from(-offset));
            data[if vertical { "maxScrollY" } else { "maxScrollX" }] =
                json!(f32::from(axis.component(scroll.max_offset())));
            result[*name] = data;
        }
        result
    }

    pub(crate) fn control(&self, host: Option<WindowId>, a: &Value) -> Result<(), &'static str> {
        if a.get("side").is_some() {
            return Err("Specify header instead of side");
        }
        let name = match a["header"].as_str() {
            Some("navigation") => "navigation",
            Some("inspector") => "inspector",
            Some("docked") => "docked",
            _ => return Err("Choose a header"),
        };
        let rows = self.0.borrow();
        let row = rows
            .get(&(host, name))
            .filter(|r| r.visible.get() && r.axis.span(r.scroll.bounds()) > px(0.))
            .ok_or("Choose a visible sidebar header")?;
        if row.pending.borrow().is_some() {
            return Err("Header is restoring. Refresh desktop_panels");
        }
        if matches!(
            a["operation"].as_str(),
            Some("headerLeft" | "headerRight" | "headerUp" | "headerDown")
        ) {
            let vertical = matches!(a["operation"].as_str(), Some("headerUp" | "headerDown"));
            if vertical != (row.axis == Direction::Vertical) {
                return Err("Header direction mismatch");
            }
            let right = a["operation"] == "headerRight" || a["operation"] == "headerDown";
            if !row
                .arrows
                .get()
                .is_some_and(|edges| edges[usize::from(right)])
                || !step(row.axis, &row.scroll, None, right)
            {
                return Err("No hidden tab on this side of the header");
            }
        } else if a["operation"] == "scrollHeader" {
            let x = a["pixels"].as_u64().ok_or("Specify pixels")? as f32;
            row.axis.set(
                &row.scroll,
                -px(x).min(row.axis.component(row.scroll.max_offset())),
            );
        } else {
            let i = row
                .keys
                .iter()
                .position(|k| a["tab"] == *k)
                .ok_or("Tab is not in this header")?;
            row.scroll.scroll_to_item(i);
        }
        Ok(())
    }
}

impl Desk {
    pub(crate) fn sidebar_labels(&self) -> bool {
        self.appearance
            .theme_colors
            .tasks(self.appearance.light)
            .sidebar_labels()
    }
}

pub(crate) fn caption(label: &'static str) -> Div {
    div().min_w_0().truncate().text_size(px(13.)).child(label)
}
