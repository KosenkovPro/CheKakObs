use super::*;
use std::{cell::Cell, rc::Rc, time::Instant};

#[derive(Clone, Copy)]
pub(super) enum Axis {
    Tree,
    Ribbon,
    PanelTabs(f32),
    PanelColumn(f32),
    Outline(EntityId),
    GraphGroups(EntityId),
    Tabs(f32),
}

#[derive(Default, Clone)]
pub(super) struct Motion(Rc<Cell<bool>>);
impl Motion {
    pub fn start(&self, scroll: &ScrollHandle, axis: Axis, w: &Window) {
        if !self.0.replace(true) {
            advance(scroll.clone(), self.clone(), axis, Instant::now(), w)
        }
    }
}

pub(super) fn edge_speed(x: f32, width: f32) -> f32 {
    if width <= 0. || x < 0. || x > width {
        return 0.;
    }
    let zone = (width * 0.25).min(42.);
    let distance = x.min(width - x);
    let direction = if x < width * 0.5 { 1. } else { -1. };
    direction * 760. * (1. - distance / zone).max(0.)
}

fn advance(scroll: ScrollHandle, moving: Motion, axis: Axis, previous: Instant, w: &Window) {
    w.on_next_frame(move |w, cx| {
        moving.0.set(false);
        let bounds = scroll.bounds();
        let mut pointer = w.mouse_position();
        if let Axis::PanelTabs(gutter) | Axis::Tabs(gutter) = axis {
            // Reserve the arrow buttons as drag-scroll targets too.
            if gutter > 0.
                && bounds.size.width > px(1.)
                && pointer.x >= bounds.left() - px(gutter)
                && pointer.x <= bounds.right() + px(gutter)
            {
                pointer.x = pointer.x.clamp(bounds.left(), bounds.right() - px(0.1));
            }
        }
        if let Axis::PanelColumn(gutter) = axis
            && gutter > 0.
            && bounds.size.height > px(1.)
            && pointer.y >= bounds.top() - px(gutter)
            && pointer.y <= bounds.bottom() + px(gutter)
        {
            pointer.y = pointer.y.clamp(bounds.top(), bounds.bottom() - px(0.1));
        }
        if !cx.has_active_drag()
            || !bounds.contains(&pointer)
            || !match axis {
                Axis::PanelTabs(_) | Axis::PanelColumn(_) => panel_order::dragging(w, cx),
                Axis::Ribbon => ribbon::dragging(w, cx),
                Axis::Tree => tree_selection::dragging(w, cx) || popout::files_dragging(w, cx),
                Axis::Outline(owner) => outline::dragging(owner, w, cx),
                Axis::GraphGroups(owner) => graph::dragging_group(owner, w, cx),
                Axis::Tabs(_) => tabs::dragging(w, cx),
            }
        {
            return;
        }
        let (distance, extent) = match axis {
            Axis::PanelColumn(_)
            | Axis::Tree
            | Axis::Ribbon
            | Axis::Outline(_)
            | Axis::GraphGroups(_) => (pointer.y - bounds.top(), bounds.size.height),
            Axis::Tabs(_) | Axis::PanelTabs(_) => (pointer.x - bounds.left(), bounds.size.width),
        };
        let speed = edge_speed(distance.into(), extent.into());
        let now = Instant::now();
        let delta = speed * now.duration_since(previous).as_secs_f32().min(0.05);
        let offset = scroll.offset();
        let mut next = offset;
        let max = scroll.max_offset();
        match axis {
            Axis::PanelColumn(_)
            | Axis::Tree
            | Axis::Ribbon
            | Axis::Outline(_)
            | Axis::GraphGroups(_) => next.y = (offset.y + px(delta)).clamp(-max.y, px(0.)),
            Axis::Tabs(_) | Axis::PanelTabs(_) => {
                next.x = (offset.x + px(delta)).clamp(-max.x, px(0.))
            }
        }
        if next != offset {
            scroll.set_offset(next);
            w.refresh();
            moving.0.set(true);
            advance(scroll, moving, axis, now, w);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::edge_speed;
    #[test]
    fn drag_scroll_edges_are_symmetric_and_leave_a_neutral_center() {
        for width in [24., 120., 640.] {
            assert_eq!(edge_speed(-1., width), 0.);
            assert_eq!(edge_speed(width + 1., width), 0.);
            assert_eq!(edge_speed(width / 2., width), 0.);
            assert!(edge_speed(1., width) > edge_speed(4., width));
            assert_eq!(edge_speed(1., width), -edge_speed(width - 1., width));
        }
        assert_eq!(edge_speed(0., 0.), 0.);
    }
}
