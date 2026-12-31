use super::*;
use vault::TreePosition;

pub(crate) fn snapshot(
    pending: &Option<TreePosition>,
    rows: &[String],
    scroll: &UniformListScrollHandle,
    selection: &Selection,
    cursor: &Option<String>,
    d: &Desk,
) -> Option<TreePosition> {
    if pending.is_some() {
        return pending.clone();
    }
    let y = f32::from(-scroll.0.borrow().base_handle.offset().y)
        .clamp(0., vault::OutlineState::MAX_SCROLL as f32);
    let mut state = TreePosition {
        cursor: cursor.clone(),
        scroll_y: y.round() as u32,
        ..Default::default()
    };
    if y > 0. {
        let row = y / tree_style::Style::new(d).row_height;
        state.top = rows.get(row as usize).cloned();
        if state.top.is_some() {
            state.fraction = (row.fract() * 1000.) as u16;
        }
    }
    // Never persist a truncated selection that could change a group action.
    if selection.files.len() <= vault::WindowSearch::MAX_FOLDS
        && selection.files.iter().map(String::len).sum::<usize>()
            <= vault::WindowSearch::MAX_FOLD_BYTES
    {
        state.selected.clone_from(&selection.files);
        state.anchor.clone_from(&selection.anchor);
        if !state.valid() {
            state.selected.clear();
            state.anchor = None;
        }
    }
    (state != TreePosition::default() && state.valid()).then_some(state)
}

pub(crate) fn restore(
    saved: TreePosition,
    rows: &[String],
    scroll: &UniformListScrollHandle,
    selection: &mut Selection,
    cursor: &mut Option<String>,
    height: f32,
) {
    let mut count = 0;
    let mut y = saved.scroll_y as f32;
    let mut closest = 0;
    *cursor = None;
    *selection = Selection::default();
    for (i, path) in rows.iter().enumerate() {
        // Row order can change independently of the stored pixel offset.
        // Only scroll to an ancestor. Never substitute it for the selection.
        if let Some(top) = &saved.top
            && path.len() > closest
            && (path == top || path.ends_with('/') && top.starts_with(path))
        {
            closest = path.len();
            let fraction = if path == top {
                f32::from(saved.fraction) / 1000.
            } else {
                0.
            };
            y = (i as f32 + fraction) * height;
        }
        if saved.cursor.as_ref() == Some(path) {
            *cursor = Some(path.clone());
        }
        if saved.anchor.as_ref() == Some(path) {
            selection.anchor = Some(path.clone());
        }
        count += usize::from(saved.selected.contains(path));
    }
    if count == saved.selected.len() {
        selection.files = saved.selected;
    } else {
        selection.anchor = None;
    }
    let y = y
        .min(rows.len().saturating_sub(1) as f32 * height)
        .min(vault::OutlineState::MAX_SCROLL as f32);
    scroll
        .0
        .borrow()
        .base_handle
        .set_offset(point(px(0.), -px(y)));
}

impl Desk {
    pub(crate) fn restore_tree_rows(&mut self) {
        if let Some(saved) = self.pending_tree.take() {
            let height = tree_style::Style::new(self).row_height;
            restore(
                saved,
                &self.paths,
                &self.tree_scroll,
                &mut self.selection,
                &mut self.tree_cursor,
                height,
            );
        } else if self
            .tree_cursor
            .as_ref()
            .is_some_and(|p| !self.paths.contains(p))
        {
            self.tree_cursor = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn restored(top: &str, rows: &[&str]) -> (f32, Selection, Option<String>) {
        let saved = TreePosition {
            top: Some(top.into()),
            cursor: Some(top.into()),
            anchor: Some(top.into()),
            selected: [top.to_owned(), "A/".to_owned()].into_iter().collect(),
            fraction: 500,
            scroll_y: 4,
        };
        let scroll = UniformListScrollHandle::default();
        let mut selection = Selection::default();
        let mut cursor = None;
        let paths = rows.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        restore(saved, &paths, &scroll, &mut selection, &mut cursor, 20.);
        let y = f32::from(-scroll.0.borrow().base_handle.offset().y);
        (y, selection, cursor)
    }

    #[test]
    fn exact_row_keeps_fraction_and_selection() {
        let (y, selection, cursor) = restored("A/X.md", &["A/", "A/X.md", "B/"]);
        assert_eq!(y, 30.);
        assert_eq!(cursor.as_deref(), Some("A/X.md"));
        assert_eq!(selection.files.len(), 2);
    }

    #[test]
    fn nearest_visible_parent_is_only_a_scroll_target() {
        let (y, selection, cursor) = restored("A/B/C/X.md", &["A/", "A/B/", "A/BB/", "Z/"]);
        assert_eq!(y, 20.);
        assert!(selection.files.is_empty() && selection.anchor.is_none() && cursor.is_none());
        assert_eq!(restored("AB/X.md", &["A/", "B/"]).0, 4.);
    }
}
