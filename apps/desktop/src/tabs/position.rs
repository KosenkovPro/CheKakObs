use super::*;
use vault::StripPosition;

impl Strip {
    pub(crate) fn restore_anchor(&self, saved: Option<StripPosition>) {
        self.restore_position.set(saved.filter(|p| !p.stacked));
    }
}

fn visual(child: usize, gap: Option<usize>) -> usize {
    child - usize::from(gap.is_some_and(|i| i < child))
}

pub(crate) fn capture((scroll, active, gap, _): StripViewport) -> Option<StripPosition> {
    let active = active?;
    let count = scroll.children_count();
    let bounds = scroll.bounds();
    let offset = scroll.offset().x;
    if count < 2
        || bounds.size.width <= px(0.)
        || active == gap.unwrap_or(usize::MAX)
        || scroll.max_offset().x <= px(0.5)
    {
        return None;
    }
    let tab = scroll.bounds_for_item(active)?;
    let active_visible = tab.left() + offset >= bounds.left() - px(0.5)
        && tab.right() + offset <= bounds.right() + px(0.5);
    // The automatic reveal already covers a strip at the origin with its
    // selected header in view. Save a manual scroll back to the start too.
    if active_visible && offset >= px(-0.5) {
        return None;
    }
    let count_visible = count - usize::from(gap.is_some_and(|i| i < count));
    if count_visible < 2 {
        return None;
    }
    for i in 0..count {
        if Some(i) == gap {
            continue;
        }
        let b = scroll.bounds_for_item(i)?;
        if b.right() + offset <= bounds.left() + px(0.5) || b.size.width <= px(0.) {
            continue;
        }
        let cut = f32::from(bounds.left() - b.left() - offset) / f32::from(b.size.width);
        return Some(StripPosition {
            stacked: false,
            count: count_visible,
            active: visual(active, gap),
            first: visual(i, gap),
            clipped: (cut * 1000.).round().clamp(0., 999.) as u16,
            active_visible,
        });
    }
    None
}

pub(super) fn restore(
    saved: StripPosition,
    scroll: &ScrollHandle,
    active: usize,
    gap: Option<usize>,
) -> bool {
    let count = scroll.children_count();
    if saved.count != count - usize::from(gap.is_some_and(|i| i < count))
        || gap == Some(active)
        || saved.active != visual(active, gap)
        || saved.first >= saved.count
    {
        return false;
    }
    let index = saved.first + usize::from(gap.is_some_and(|i| i <= saved.first));
    let Some(anchor) = scroll.bounds_for_item(index) else {
        return false;
    };
    let bounds = scroll.bounds();
    let mut x = bounds.left() - anchor.left() - anchor.size.width * (saved.clipped as f32 / 1000.);
    if saved.active_visible
        && let Some(tab) = scroll.bounds_for_item(active)
    {
        // After a resize retain the selected header if it used to be visible.
        let left = bounds.left() - tab.left();
        x = x.clamp((bounds.right() - tab.right()).min(left), left);
    }
    scroll.set_offset(point(
        x.clamp(-scroll.max_offset().x, px(0.)),
        scroll.offset().y,
    ));
    true
}
