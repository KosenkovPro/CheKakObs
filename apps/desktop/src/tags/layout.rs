use super::*;
use vault::{FilteredTags, OutlineState, TagPosition, WindowPanel, WindowTags};

pub(super) struct SavedList {
    pub branches: BTreeSet<String>,
    pub limit: usize,
    pub position: Option<TagPosition>,
}

fn branches(keys: &BTreeSet<String>) -> Vec<String> {
    let mut bytes = 0;
    keys.iter()
        .filter(|s| !s.is_empty() && WindowPanel::filter_valid(s))
        .take(4096)
        .take_while(|s| {
            bytes += s.len();
            bytes <= WindowTags::MAX_BYTES
        })
        .cloned()
        .collect()
}

impl View {
    pub(super) fn position(&self) -> Option<TagPosition> {
        if let Some(position) = &self.pending_position {
            return Some(position.clone());
        }
        let cursor = self
            .cursor
            .and_then(|i| self.rows.get(i))
            .map(|r| &r.key)
            .filter(|key| !key.is_empty() && WindowPanel::filter_valid(key))
            .cloned();
        let scroll_y =
            (f32::from(-self.scroll.offset().y).round() as u32).min(OutlineState::MAX_SCROLL);
        (cursor.is_some() || scroll_y > 0).then_some(TagPosition { cursor, scroll_y })
    }

    pub(super) fn restore_position(&mut self, position: TagPosition) {
        self.cursor = position
            .cursor
            .and_then(|key| self.rows.iter().take(self.limit).position(|r| r.key == key));
        self.scroll
            .set_offset(point(px(0.), -px(position.scroll_y as f32)));
        // A wheel scroll can intentionally leave the keyboard row off screen.
        self.reveal.set(false);
    }

    pub(crate) fn snapshot(&self) -> WindowTags {
        let before = self.filter.saved.as_ref();
        let position = self.position();
        let filtered = before
            .filter(|_| WindowPanel::filter_valid(&self.filter.query))
            .map(|_| FilteredTags {
                query: self.filter.query.clone(),
                limit: self.limit.min(OutlineState::MAX_ROWS),
                collapsed: branches(&self.collapsed),
                position: position.clone(),
            });
        let controls_y =
            (f32::from(-self.controls.offset().y).round() as u32).min(OutlineState::MAX_SCROLL);
        WindowTags {
            controls_scroll_y: (controls_y > 0).then_some(controls_y),
            tree: self.tree,
            frequency: self.frequency,
            reverse: self.reverse,
            limit: before
                .map_or(self.limit, |s| s.limit)
                .min(OutlineState::MAX_ROWS),
            collapsed: branches(before.map_or(&self.collapsed, |s| &s.branches)),
            position: before.map_or(position, |s| s.position.clone()),
            filtered,
        }
    }

    pub(super) fn restore(&mut self, state: WindowTags) {
        if let Some(y) = state.controls_scroll_y {
            self.controls.set_offset(point(px(0.), -px(y as f32)));
        }
        self.tree = state.tree;
        self.frequency = state.frequency;
        self.reverse = state.reverse;
        self.limit = state.limit;
        self.collapsed = state.collapsed.into_iter().collect();
        self.pending_position = state.position;
        if let Some(filtered) = state.filtered {
            self.filter.saved = Some(SavedList {
                branches: std::mem::take(&mut self.collapsed),
                limit: self.limit,
                position: self.pending_position.take(),
            });
            self.filter.query = filtered.query;
            self.limit = filtered.limit;
            self.collapsed = filtered.collapsed.into_iter().collect();
            self.pending_position = filtered.position;
        }
    }
}
