use super::*;

pub(crate) const ARROW: f32 = 20.0;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Direction {
    #[default]
    Horizontal,
    Vertical,
}

impl Direction {
    pub(crate) fn component(self, p: Point<Pixels>) -> Pixels {
        match self {
            Self::Horizontal => p.x,
            Self::Vertical => p.y,
        }
    }

    pub(crate) fn start(self, b: Bounds<Pixels>) -> Pixels {
        self.component(b.origin)
    }

    pub(crate) fn end(self, b: Bounds<Pixels>) -> Pixels {
        match self {
            Self::Horizontal => b.right(),
            Self::Vertical => b.bottom(),
        }
    }

    pub(crate) fn span(self, b: Bounds<Pixels>) -> Pixels {
        match self {
            Self::Horizontal => b.size.width,
            Self::Vertical => b.size.height,
        }
    }

    pub(crate) fn set(self, scroll: &ScrollHandle, value: Pixels) {
        let mut offset = scroll.offset();
        match self {
            Self::Horizontal => offset.x = value,
            Self::Vertical => offset.y = value,
        }
        scroll.set_offset(offset);
    }
}

// Reveal the nearest clipped tab. Advance at most one viewport for tabs
// wider than the strip, so even the middle of a long label stays reachable.
pub(crate) fn target(scroll: &ScrollHandle, gap: Option<usize>, right: bool) -> Option<Pixels> {
    target_on(Direction::Horizontal, scroll, gap, right)
}

fn target_on(
    axis: Direction,
    scroll: &ScrollHandle,
    gap: Option<usize>,
    forward: bool,
) -> Option<Pixels> {
    let tabs = (0..scroll.children_count())
        .filter(|&i| Some(i) != gap)
        .filter_map(|i| scroll.bounds_for_item(i));
    clipped_target(
        axis,
        scroll.bounds(),
        scroll.offset(),
        scroll.max_offset(),
        tabs,
        forward,
    )
}

fn clipped_target(
    axis: Direction,
    bounds: Bounds<Pixels>,
    offset: Point<Pixels>,
    limit: Point<Pixels>,
    mut tabs: impl DoubleEndedIterator<Item = Bounds<Pixels>>,
    forward: bool,
) -> Option<Pixels> {
    let span = axis.span(bounds);
    if span <= px(0.) {
        return None;
    }
    let old = axis.component(offset);
    let max = axis.component(limit);
    let delta = if forward {
        tabs.find_map(|tab| {
            let clipped = axis.end(tab) + old - axis.end(bounds);
            (clipped > px(0.5)).then_some(clipped)
        })
        .unwrap_or(max + old)
    } else {
        tabs.rev()
            .find_map(|tab| {
                let clipped = axis.start(tab) + old - axis.start(bounds);
                (clipped < px(-0.5)).then_some(clipped)
            })
            .unwrap_or(old)
    };
    let next = (old - delta.clamp(-span, span)).clamp(-max, px(0.));
    (next != old).then_some(-next)
}

#[cfg(test)]
#[test]
fn clipped_header_steps_follow_the_active_axis() {
    for axis in [Direction::Horizontal, Direction::Vertical] {
        let coords = |along, across| match axis {
            Direction::Horizontal => point(px(along), px(across)),
            Direction::Vertical => point(px(across), px(along)),
        };
        let rect = |at, len| {
            let extent = coords(len, 40.);
            Bounds::new(coords(at + 17., 91.), size(extent.x, extent.y))
        };
        let step = |at: f32, forward| {
            clipped_target(
                axis,
                rect(0., 80.),
                coords(-at, 0.),
                coords(48., 0.),
                (0..4).map(|i| rect(i as f32 * 32., 32.)),
                forward,
            )
        };
        assert_eq!(step(0., false), None);
        assert_eq!(step(0., true), Some(px(16.)));
        assert_eq!(step(16., true), Some(px(48.)));
        assert_eq!(step(48., true), None);
        assert_eq!(step(48., false), Some(px(32.)));
        assert_eq!(step(32., false), Some(px(0.)));
    }
}

pub(crate) fn step(
    axis: Direction,
    scroll: &ScrollHandle,
    gap: Option<usize>,
    right: bool,
) -> bool {
    let Some(x) = target_on(axis, scroll, gap, right) else {
        return false;
    };
    axis.set(scroll, -x);
    true
}

pub(crate) type Edges = Rc<Cell<Option<[bool; 2]>>>;

pub(crate) fn measure(
    axis: Direction,
    scroll: &ScrollHandle,
    arrows: &Edges,
    shown: bool,
    enabled: bool,
    gap: Option<usize>,
    w: &Window,
) {
    // Both gutters stay reserved at either end. Compare with
    // the width without gutters to avoid resize oscillation.
    let max = axis.component(scroll.max_offset());
    let x = -axis.component(scroll.offset());
    let gutters = if shown { px(2. * ARROW) } else { px(0.) };
    // A leading or trailing drop target may extend the scrollable range
    // beyond the actual headers. Keep internal gaps in the measured span.
    let width = axis.span(scroll.bounds());
    let count = scroll.children_count();
    let first = usize::from(gap == Some(0));
    let end = count.saturating_sub(usize::from(gap.is_some_and(|i| i + 1 == count)));
    let left = scroll.bounds_for_item(first).map_or(px(0.), |tab| {
        (axis.start(tab) - axis.start(scroll.bounds())).max(px(0.))
    });
    let right = end
        .checked_sub(1)
        .and_then(|i| scroll.bounds_for_item(i))
        .map_or(max, |tab| {
            (axis.end(tab) - axis.end(scroll.bounds())).min(max)
        });
    let next = (enabled
        && first < end
        && right - left > gutters + px(0.5)
        && width + gutters >= px(2. * ARROW + 32.))
    .then_some([x - left > px(0.5), right - x > px(0.5)]);
    if arrows.replace(next) != next {
        w.on_next_frame(|w, _| w.refresh());
    }
}
pub(crate) fn arrow(
    axis: Direction,
    desk: &Desk,
    id: (&'static str, usize),
    handle: ScrollHandle,
    gap: Option<usize>,
    forward: bool,
    enabled: bool,
) -> Stateful<Div> {
    let lang = desk.appearance.language;
    let (icon, label) = if axis == Direction::Vertical {
        if forward {
            (
                Icon::ChevronDown,
                lang.text("Прокрутить вкладки вниз", "Scroll tabs down"),
            )
        } else {
            (
                Icon::ChevronUp,
                lang.text("Прокрутить вкладки вверх", "Scroll tabs up"),
            )
        }
    } else if forward {
        (
            Icon::ChevronRight,
            lang.text("Прокрутить вкладки вправо", "Scroll tabs right"),
        )
    } else {
        (
            Icon::ChevronLeft,
            lang.text("Прокрутить вкладки влево", "Scroll tabs left"),
        )
    };
    let hover = desk.chrome_hover();
    div()
        .id(id)
        .flex_none()
        .w(px(if axis == Direction::Vertical {
            28.
        } else {
            ARROW
        }))
        .h(px(if axis == Direction::Vertical {
            ARROW
        } else {
            28.
        }))
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .child(desk.glyph(icon, 14.))
        .when(!enabled, |b| b.opacity(0.3))
        .when(enabled, |b| {
            b.role(Role::Button)
                .aria_label(label)
                .cursor_pointer()
                .hover(move |b| b.bg(hover))
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
                .on_mouse_down(MouseButton::Left, |_, w, cx| {
                    w.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(move |_, w, cx| {
                    if !cx.has_active_drag() && step(axis, &handle, gap, forward) {
                        w.refresh();
                    }
                    cx.stop_propagation();
                })
        })
}
impl Strip {
    pub(super) fn edge_drag<T: 'static>(&self, item: Stateful<Div>) -> Stateful<Div> {
        let handle = self.scroll.clone();
        let motion = self.moving.clone();
        item.on_drag_move::<T>(move |event, w, _| {
            if event.bounds.contains(&event.event.position) {
                motion.start(&handle, drag_scroll::Axis::Tabs(ARROW), w);
            }
        })
    }

    pub(crate) fn edge(&self, desk: &Desk, bar: Div, slot: usize, right: bool) -> Div {
        let Some(edges) = self.arrows.get() else {
            return bar;
        };
        let button = arrow(
            Direction::Horizontal,
            desk,
            ("document-tab-edge", slot * 2 + usize::from(right)),
            self.scroll.clone(),
            self.gap.get(),
            right,
            edges[usize::from(right)],
        );
        let button = self.edge_drag::<DragTab>(button);
        let button = self.edge_drag::<grid::BranchDrag>(button);
        let button = self.edge_drag::<file_tabs::Drag>(button);
        bar.child(self.edge_drag::<empty_tabs::EmptyDrag>(button))
    }
}
