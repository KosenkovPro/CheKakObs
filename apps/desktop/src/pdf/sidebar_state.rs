use super::*;
use vault::{PdfListPosition, PdfSidebarState};

pub(super) fn position(
    scroll: &UniformListScrollHandle,
    height: f32,
    page: u32,
) -> PdfListPosition {
    let y = f32::from(-scroll.0.borrow().base_handle.offset().y).max(0.) / height;
    PdfListPosition {
        page,
        row: y.floor() as u32,
        fraction: (y.fract() * 1000.).floor().min(999.) as u16,
    }
}

pub(super) fn restore(scroll: &UniformListScrollHandle, height: f32, pos: PdfListPosition) {
    let y = (pos.row as f32 + f32::from(pos.fraction) / 1000.) * height;
    scroll
        .0
        .borrow()
        .base_handle
        .set_offset(point(px(0.), -px(y)));
}

impl Pdf {
    // The inactive list keeps its own anchor. Saving while the worker is
    // pending must not replace the previous outline with an empty list.
    pub(super) fn sidebar_snapshot(&self) -> Option<PdfSidebarState> {
        let mut state = self.sidebar_memory.clone()?;
        let t = self.active.as_ref()?;
        state.open = self.sidebar.is_some();
        if let Some(side) = &self.sidebar {
            state.outline = side.outline.is_some();
            if let Some(o) = &side.outline {
                if o.stamp.is_some() && state.matches(o.stamp) {
                    state.collapsed = o.collapsed.iter().map(|&i| i as u16).collect();
                    if !o.visible.is_empty() {
                        let mut pos = position(&o.scroll, 32., t.page);
                        pos.row = pos.row.min(o.visible.len() as u32 - 1);
                        state.sections = Some(pos);
                    }
                }
            } else if side.current == t.page && side.row_height.get() > 0. && side.count > 0 {
                let mut pos = position(&side.scroll, side.row_height.get(), t.page);
                pos.row = pos.row.min(side.count - 1);
                state.thumbnails = Some(pos);
            }
        }
        Some(state)
    }

    pub(super) fn saved_sidebar(&self) -> Option<PdfSidebarState> {
        self.sidebar_snapshot().filter(|s| {
            s.open
                || s.outline
                || s.sections.is_some()
                || s.thumbnails.is_some()
                || !s.collapsed.is_empty()
        })
    }

    pub(super) fn remember_sidebar(&mut self) {
        self.sidebar_memory = self.sidebar_snapshot();
        if let Some(side) = &mut self.sidebar
            && let Some(o) = side.outline.take()
        {
            self.parked_outline = Some(o).filter(|o| o.stamp.is_some());
        }
    }

    pub(super) fn check_sidebar_version(&mut self, stamp: Stamp) {
        if self
            .sidebar_memory
            .as_ref()
            .is_none_or(|s| !s.matches(stamp))
        {
            self.parked_outline = None;
            self.sidebar_memory = PdfSidebarState::new(stamp);
        }
    }
}

impl thumbnails::Sidebar {
    pub(super) fn prepare_thumbnails(&mut self, page: u32, state: Option<&PdfSidebarState>) {
        self.current = if state
            .and_then(|s| s.thumbnails)
            .is_some_and(|p| p.page == page && p.row < self.count)
        {
            page
        } else {
            0
        };
        self.visible = 0..0;
        self.row_height.set(0.);
        self.scroll = UniformListScrollHandle::new();
        self.restore
            .set(state.and_then(|s| s.thumbnails).filter(|p| p.page == page));
    }

    pub(super) fn measure_thumbnails(&self, height: f32, page: u32) {
        if self.count == 0 || self.outline.is_some() {
            return;
        }
        let previous = self.row_height.get();
        let anchor = self.restore.take().or_else(|| {
            (previous > 0. && previous != height && self.current == page)
                .then(|| position(&self.scroll, previous, page))
        });
        if let Some(pos) = anchor
            && pos.page == page
            && pos.row < self.count
        {
            restore(&self.scroll, height, pos);
        }
        self.row_height.set(height);
    }
}

impl outline::Outline {
    pub(super) fn restore_state(&mut self, state: Option<&PdfSidebarState>, page: u32) {
        let saved = state.filter(|s| s.matches(self.stamp));
        self.collapsed = saved
            .into_iter()
            .flat_map(|s| s.collapsed.iter())
            .map(|&i| i as usize)
            .filter(|&i| self.branch(i))
            .collect();
        self.rebuild();
        self.scroll = UniformListScrollHandle::new();
        self.current = None;
        if let Some(pos) = saved.and_then(|s| s.sections)
            && pos.page == page
            && (pos.row as usize) < self.visible.len()
        {
            // Merely restoring the same page must not unfold a branch
            // deliberately hidden by the user.
            self.current = self.current_section(page);
            restore(&self.scroll, 32., pos);
        } else {
            self.follow(page);
        }
    }
}
