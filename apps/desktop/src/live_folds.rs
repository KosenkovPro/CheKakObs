use super::*;
use gpui_component::input::{FoldRange, InputHitArea};
use std::collections::BTreeMap;

type Key = (String, usize);
pub(super) type Choices = BTreeMap<Key, bool>;

pub(super) struct Fold {
    range: FoldRange,
    marker: usize,
    key: Key,
    arrow: usize,
    closed: bool,
}
impl Fold {
    fn contains_selection(&self, editor: &EditorState) -> bool {
        editor.selections().iter().any(|(r, _)| {
            let at = |b| editor.text().byte_to_line_idx(b, LineType::LF);
            at(r.start) < self.range.end_line
                && (self.key.0 == "---" || at(r.end) > self.range.start_line)
        })
    }
}

pub(super) fn split_markers(
    src: &str,
    folds: Vec<vault::LiveFold>,
    parts: &mut projection::Parts,
) -> Vec<Fold> {
    if folds.is_empty() {
        return vec![];
    }
    let mut names = BTreeMap::new();
    let mut result = Vec::new();
    let mut rows = folds.into_iter().peekable();
    for (mut r, c) in std::mem::take(parts) {
        while rows.peek().is_some_and(|f| f.marker < r.start) {
            rows.next();
        }
        if rows.peek().is_some_and(|f| f.marker == r.start) && r.len() > 1 && c.is_some() {
            let f = rows.next().unwrap();
            let title = src[f.marker..].split('\n').next().unwrap();
            let occurrence = names.entry(title).or_insert(0);
            result.push(Fold {
                range: FoldRange::new(f.row, f.end),
                marker: f.marker,
                key: (title.to_owned(), *occurrence),
                arrow: parts.len(),
                closed: f.closed,
            });
            *occurrence += 1;
            parts.push((r.start..r.start + 1, Some('▾')));
            r.start += 1;
        }
        parts.push((r, c));
    }
    result
}

impl Snapshot {
    pub(super) fn install(
        &mut self,
        editor: &mut EditorState,
        choices: &mut Choices,
        cx: &mut Context<EditorState>,
    ) {
        let previous = std::mem::take(choices);
        if self.folds.is_empty() {
            return;
        }
        let mut candidates = Vec::new();
        let mut closed = Vec::new();
        for f in &mut self.folds {
            f.closed =
                previous.get(&f.key).copied().unwrap_or(f.closed) && !f.contains_selection(editor);
            choices.insert(f.key.clone(), f.closed);
            self.parts[f.arrow].1 = Some(if f.closed { '▸' } else { '▾' });
            candidates.push(f.range);
            if f.closed {
                closed.push(f.range.start_line)
            }
        }
        // Keep highlighter folds elsewhere in the buffer. A callout owns its header.
        for r in editor.display_map().folded_ranges().to_vec() {
            if let Ok(i) = self
                .folds
                .binary_search_by_key(&r.start_line, |f| f.range.start_line)
                && (!self.folds[i].closed || self.folds[i].range != r)
            {
                editor.set_folded(r.start_line, false, cx);
            }
        }
        candidates.extend_from_slice(editor.fold_candidates());
        editor.apply_highlighter_fold_candidates(candidates, cx);
        editor.set_initial_folded_lines(closed, cx);
        // Revealing the first body byte before the async fold can scroll a long
        // YAML header above the viewport. Only realign the initial body caret.
        if previous.is_empty()
            && let Some(f) = self.folds.first()
            && f.closed
            && f.key.0 == "---"
            && editor.selections().len() == 1
        {
            let at = self.source.line_to_byte_idx(f.range.end_line, LineType::LF);
            if editor.selected_range() == (at..at) {
                editor.set_scroll_y_f64(0., cx);
            }
        }
    }

    pub(super) fn remove(&self, editor: &mut EditorState, cx: &mut Context<EditorState>) {
        if self.folds.is_empty() {
            return;
        }
        let candidates = editor
            .fold_candidates()
            .iter()
            .copied()
            .filter(|r| {
                self.folds
                    .binary_search_by_key(&r.start_line, |f| f.range.start_line)
                    .ok()
                    .is_none_or(|i| self.folds[i].range != *r)
            })
            .collect();
        editor.apply_highlighter_fold_candidates(candidates, cx);
    }

    // A background Markdown parse can arrive after Live Preview. It replaces
    // all candidates, including the end lines of already folded callouts.
    pub(super) fn missing_ranges(&self, editor: &EditorState) -> bool {
        let candidates = editor.fold_candidates();
        self.folds.iter().any(|f| {
            candidates
                .binary_search_by_key(&f.range.start_line, |r| r.start_line)
                .map_or(true, |i| candidates[i] != f.range)
        })
    }

    pub(super) fn sync_arrows(&mut self, editor: &EditorState, choices: &mut Choices) -> bool {
        let mut changed = false;
        let closed = editor.display_map().folded_ranges();
        for f in &mut self.folds {
            let now = closed
                .binary_search_by_key(&f.range.start_line, |r| r.start_line)
                .is_ok();
            if now != f.closed {
                f.closed = now;
                choices.insert(f.key.clone(), now);
                self.parts[f.arrow].1 = Some(if now { '▸' } else { '▾' });
                changed = true;
            }
        }
        changed
    }

    fn arrow_at(&self, editor: &EditorState, point: Point<Pixels>) -> Option<usize> {
        if self.folds.is_empty()
            || editor.is_composing()
            || !ropes_are_instances(editor.text(), &self.source)
        {
            return None;
        }
        let hit = editor.hit_test(point)?;
        if hit.spacer || !matches!(hit.area, InputHitArea::Text { .. }) {
            return None;
        }
        let i = self
            .folds
            .binary_search_by_key(&hit.row?, |f| f.range.start_line)
            .ok()?;
        let f = &self.folds[i];
        if self.active.iter().any(|r| r.contains(&f.marker)) {
            return None;
        }
        let end = if f.key.0 == "---" { 3 } else { f.marker + 1 };
        editor
            .range_to_bounds(&(f.marker..end))?
            .contains(&point)
            .then_some(i)
    }
}

impl Surface<'_> {
    pub(super) fn press_fold(&self, ev: &MouseDownEvent, cx: &App) -> bool {
        let mut current = self.live.0.borrow_mut();
        let Some(s) = current.as_mut() else {
            return false;
        };
        s.fold_press = None;
        if ev.button != MouseButton::Left
            || ev.click_count != 1
            || ev.modifiers != Modifiers::default()
        {
            return false;
        }
        let Some(i) = s.arrow_at(self.e.read(cx), ev.position) else {
            return false;
        };
        s.fold_press = Some((i, ev.position));
        true
    }
    pub(super) fn release_fold(
        &self,
        ev: &MouseUpEvent,
        properties: bool,
        cx: &mut Context<Desk>,
    ) -> bool {
        let mut current = self.live.0.borrow_mut();
        let Some(s) = current.as_mut() else {
            return false;
        };
        let Some((i, p)) = s.fold_press.take() else {
            return false;
        };
        if ev.button != MouseButton::Left
            || ev.modifiers != Modifiers::default()
            || (p.x - ev.position.x).abs() > px(3.)
            || (p.y - ev.position.y).abs() > px(3.)
            || s.arrow_at(self.e.read(cx), ev.position) != Some(i)
        {
            return true;
        }
        let f = &s.folds[i];
        let row = f.range.start_line;
        if properties && self.target == crate::PaneTarget::Active && f.key.0 == "---" && f.closed {
            let rows = &self.live.1.property_rows;
            let open = rows.get() == 0;
            if open {
                self.live.1.property_scroll.set_offset(Point::default());
            }
            rows.set(if open {
                (f.range.end_line * 3 / 2).clamp(4, 10)
            } else {
                0
            });
            let arrow = f.arrow;
            s.parts[arrow].1 = Some(if open { '▾' } else { '▸' });
            drop(current);
            self.e.update(cx, |editor, cx| editor.refresh_spacers(cx));
            cx.notify();
            return true;
        }
        let close = !f.closed;
        let move_to = if close && f.contains_selection(self.e.read(cx)) {
            let target = if f.key.0 == "---" {
                f.range.end_line
            } else {
                row
            };
            Some(s.source.line_to_byte_idx(target, LineType::LF))
        } else {
            None
        };
        drop(current);
        self.e.update(cx, |editor, cx| {
            if let Some(b) = move_to {
                editor.set_selected_range(b..b, cx);
            }
            editor.set_folded(row, close, cx);
        });
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::split_markers;
    #[test]
    fn duplicate_titles_keep_separate_choices_and_utf8_indices() {
        let src = "Ж🌱\n> [!tip]-\n> Один\n\n> [!tip]-\n> Два\n\n> [!note]\n> Три";
        let (spans, ranges) = vault::live_model(src);
        let mut parts = vault::live_projection(src, &spans);
        let folds = split_markers(src, ranges, &mut parts);
        assert_eq!(folds.len(), 2);
        assert_ne!(folds[0].key, folds[1].key);
        for f in &folds {
            assert_eq!(&src[parts[f.arrow].0.clone()], ">");
            assert_eq!(parts[f.arrow + 1].1, Some('✦'));
        }
        assert!(parts.windows(2).all(|p| p[0].0.end <= p[1].0.start));
        assert!(parts.iter().all(|(r, _)| src.get(r.clone()).is_some()));
    }
}
