use super::source::Source;
use super::*;

pub(super) type Span = (PointInText, PointInText);

// Source intervals belong to an explicit reading-mode request. Normal
// projections from an editor must leave all its existing carets untouched.
#[derive(Debug)]
pub(super) struct RequestedRanges {
    ranges: Vec<(Range<usize>, bool)>,
    adjacent: bool,
}

impl Selection {
    // All nonempty ranges must survive a round trip through the literal
    // Markdown map. A partial projection would silently shorten Ctrl+C.
    pub(super) fn project_multiple(
        &mut self,
        editor: &EditorState,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<()> {
        if editor.is_composing() || editor.selection_summary().0 < 2 {
            return None;
        }
        let ranges: Vec<_> = editor
            .selections()
            .into_iter()
            .filter(|(range, _)| !range.is_empty())
            .collect();
        self.project_sources(ranges, editor.committed_text(), page, rows, hidden)
    }

    pub(super) fn select_ranges(
        &mut self,
        input: &serde_json::Value,
        text: &gpui_component::input::Rope,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Result<(), &'static str> {
        let items = input
            .as_array()
            .filter(|v| (2..=1024).contains(&v.len()))
            .ok_or("Expected 2 to 1024 source ranges")?;
        let mut ranges = Vec::with_capacity(items.len());
        for item in items {
            let pair = item
                .as_object()
                .filter(|p| p.len() == 2)
                .ok_or("Each range requires only anchor and head")?;
            let endpoint = |key: &str| {
                pair.get(key)
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|v| usize::try_from(v).ok())
                    .filter(|&v| v <= text.len() && text.is_char_boundary(v))
                    .ok_or("Expected absolute UTF-8 byte boundaries in the current note")
            };
            let (a, b) = (endpoint("anchor")?, endpoint("head")?);
            if a == b {
                return Err("Source ranges must be nonempty");
            }
            ranges.push((a.min(b)..a.max(b), a > b));
        }
        // Keep the first input as primary regardless of document order.
        let mut ordered: Vec<_> = ranges.iter().map(|(r, _)| (r.start, r.end)).collect();
        ordered.sort_unstable();
        if ordered.windows(2).any(|p| p[0].1 > p[1].0) {
            return Err("Source ranges must not overlap");
        }
        let adjacent = ordered.windows(2).any(|p| p[0].1 == p[1].0);
        self.project_sources(ranges.clone(), text, page, rows, hidden)
            .ok_or("Select visible literal ranges or up to 32 complete Markdown fragments within 64 KiB")?;
        self.requested_ranges = Some(Arc::new(RequestedRanges { ranges, adjacent }));
        Ok(())
    }

    pub(super) fn requested_editor_ranges(
        &self,
        text: &gpui_component::input::Rope,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<Vec<(Range<usize>, bool)>> {
        let request = self.requested_ranges.as_ref()?;
        // GPUI coalesces touching ranges. Retain the reader's separate
        // fragments in ReadingReturns instead of silently merging them.
        if request.adjacent
            || request.ranges.len() != self.multiple.len()
            || request.ranges.iter().any(|(r, _)| {
                r.end > text.len()
                    || !text.is_char_boundary(r.start)
                    || !text.is_char_boundary(r.end)
            })
        {
            return None;
        }
        let mut projected = Self::default();
        projected.project_sources(request.ranges.clone(), text, page, rows, hidden)?;
        if projected.multiple != self.multiple
            || projected.anchor != self.anchor
            || projected.head != self.head
        {
            return None;
        }
        Some(request.ranges.clone())
    }

    fn project_sources(
        &mut self,
        ranges: Vec<(Range<usize>, bool)>,
        text: &gpui_component::input::Rope,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<()> {
        if ranges.is_empty() {
            return None;
        }
        // Keep the linear literal path for large cursor sets. Standalone
        // Markdown projection searches the page per fragment, so bound both
        // the search work and the total amount of inline markup to parse.
        if ranges.len() > 32 || rows.len().saturating_mul(ranges.len()) > 1_000_000 {
            return self.project_ranges(ranges, page, rows, hidden);
        }
        if self
            .project_ranges(ranges.clone(), page, rows, hidden)
            .is_some()
        {
            return Some(());
        }
        let mut budget = 64 * 1024usize;
        let mut parts = Vec::with_capacity(ranges.len());
        for (range, reversed) in ranges {
            budget = budget.checked_sub(range.len())?;
            let source = if reversed {
                Source {
                    anchor: range.end,
                    head: range.start,
                }
            } else {
                Source {
                    anchor: range.start,
                    head: range.end,
                }
            };
            let mut part = Self::default();
            if part.select_source(source, page, rows, hidden).is_none() {
                let (anchor, head) = Self::markdown_bounds(source, text, rows, hidden)?;
                part.page = Arc::downgrade(page);
                part.anchor = anchor;
                part.head = head;
            }
            parts.push(part);
        }
        self.join_parts(parts, page)
    }

    pub(super) fn join_parts(&mut self, parts: Vec<Self>, page: &Arc<Page>) -> Option<()> {
        let first = parts.first()?;
        let mut spans = parts
            .iter()
            .map(|s| s.bounds(page))
            .collect::<Option<Vec<_>>>()?;
        spans.sort_unstable();
        if spans.windows(2).any(|pair| pair[0].1 > pair[1].0) {
            return None;
        }
        *self = Self {
            anchor: first.anchor,
            head: first.head,
            page: Arc::downgrade(page),
            layouts: self.layouts.clone(),
            multiple: if spans.len() > 1 { spans } else { Vec::new() },
            ..Default::default()
        };
        Some(())
    }

    pub(super) fn literal_ranges(
        &self,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<Vec<(Range<usize>, bool)>> {
        let primary = self.bounds(page)?;
        let mut ranges = Vec::with_capacity(self.multiple.len());
        for &(anchor, head) in &self.multiple {
            let span = Self {
                page: self.page.clone(),
                anchor,
                head,
                ..Default::default()
            };
            let source = span.source(page, rows, hidden)?;
            let active = (anchor, head) == primary;
            ranges.push((
                source.anchor..source.head,
                active && self.anchor > self.head,
            ));
            if active {
                let i = ranges.len() - 1;
                ranges.swap(0, i);
            }
        }
        Some(ranges)
    }

    pub(super) fn project_ranges(
        &mut self,
        mut ranges: Vec<(Range<usize>, bool)>,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<()> {
        let primary = ranges.first()?.0.clone();
        ranges.sort_unstable_by_key(|(r, _)| r.start);
        let mut endpoints = vec![(None, None); ranges.len()];
        // Scan the page once. Endpoints at a delimiter belong to the run on
        // the right for a start, and the one on the left for an end.
        for (row, line) in rows.iter().enumerate() {
            if line.depth != 0 || line.origin.is_none() || hidden[row] || !selectable(line) {
                continue;
            }
            for (shown, base) in &line.source_map {
                let end = base.checked_add(shown.len())?;
                let first = ranges.partition_point(|(range, _)| range.end <= *base);
                for (i, (range, _)) in ranges.iter().enumerate().skip(first) {
                    if range.start >= end {
                        break;
                    }
                    if range.start >= *base {
                        let at = shown.start + (range.start - base);
                        if !line.text.is_char_boundary(at)
                            || endpoints[i].0.replace((row, at)).is_some()
                        {
                            return None;
                        }
                    }
                    if range.end <= end {
                        let at = shown.start + (range.end - base);
                        if !line.text.is_char_boundary(at)
                            || endpoints[i].1.replace((row, at)).is_some()
                        {
                            return None;
                        }
                    }
                }
            }
        }
        let mut next = Self {
            page: Arc::downgrade(page),
            layouts: self.layouts.clone(),
            ..Default::default()
        };
        let mut spans: Vec<Span> = Vec::with_capacity(ranges.len());
        for ((range, reversed), (left, right)) in ranges.into_iter().zip(endpoints) {
            let (left, right) = (left?, right?);
            if left >= right || spans.last().is_some_and(|s| s.1 > left) {
                return None;
            }
            let candidate = Self {
                page: next.page.clone(),
                anchor: left,
                head: right,
                ..Default::default()
            };
            if candidate.source(page, rows, hidden)
                != Some(Source {
                    anchor: range.start,
                    head: range.end,
                })
            {
                return None;
            }
            if range == primary {
                (next.anchor, next.head) = if reversed {
                    (right, left)
                } else {
                    (left, right)
                };
            }
            spans.push((left, right));
        }
        if spans.len() > 1 {
            next.multiple = spans;
        }
        *self = next;
        Some(())
    }

    pub(crate) fn fragment_count(&self, page: &Arc<Page>) -> usize {
        if self.active(page) {
            self.multiple.len().max(1)
        } else {
            0
        }
    }

    pub(crate) fn highlights(
        &self,
        page: &Arc<Page>,
        row: usize,
        run: Range<usize>,
    ) -> Vec<Range<usize>> {
        let Some(primary) = self.bounds(page) else {
            return Vec::new();
        };
        let ranges = if self.multiple.is_empty() {
            std::slice::from_ref(&primary)
        } else {
            &self.multiple[..]
        };
        let first = ranges.partition_point(|s| s.1 <= (row, run.start));
        ranges[first..]
            .iter()
            .take_while(|s| s.0 < (row, run.end))
            .filter_map(|&((a, start), (b, end))| {
                let left = if row == a {
                    start.max(run.start)
                } else {
                    run.start
                };
                let right = if row == b { end.min(run.end) } else { run.end };
                (left < right).then(|| left - run.start..right - run.start)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_ranges_are_atomic_and_accept_mixed_markdown() {
        use serde_json::json;
        let page = Arc::new(Page::default());
        let text = gpui_component::input::Rope::from("Я **мир**");
        let rows = [vault::ReadingLine {
            origin: Some(Arc::new(vault::ReadingOrigin {
                path: "synthetic.md".into(),
                revision: "same".into(),
                base_path: None,
            })),
            text: "Я мир".into(),
            source_map: vec![(0..3, 0), (3..9, 5)],
            ..Default::default()
        }];
        let mut selected = Selection::default();
        let valid = json!([{"anchor":13,"head":3},{"anchor":0,"head":2}]);
        selected
            .select_ranges(&valid, &text, &page, &rows, &[false])
            .unwrap();
        assert_eq!((selected.anchor, selected.head), ((0, 9), (0, 3)));
        assert_eq!(
            selected.text(&page, &rows, &[false], 20).as_deref(),
            Some("Я\nмир")
        );
        let moved = selected.capture_visible(&page, &rows, &[false]).unwrap();
        let other = Arc::new(Page::default());
        let restored = moved.restore_visible(&other, &rows, &[false]).unwrap();
        assert_eq!(
            restored.requested_editor_ranges(&text, &other, &rows, &[false]),
            Some(vec![(3..13, true), (0..2, false)])
        );
        assert!(
            restored
                .requested_editor_ranges(&text, &other, &rows, &[true])
                .is_none()
        );
        for invalid in [
            json!([{"anchor":0,"head":2},{"anchor":1,"head":3}]),
            json!([{"anchor":0,"head":3},{"anchor":0,"head":2}]),
            json!([{"anchor":0,"head":2},{"anchor":3,"head":3}]),
            json!([{"anchor":0,"head":2},{"anchor":3,"head":5}]),
        ] {
            assert!(
                selected
                    .select_ranges(&invalid, &text, &page, &rows, &[false])
                    .is_err()
            );
        }
        assert!(
            selected
                .select_ranges(&valid, &text, &page, &rows, &[true])
                .is_err()
        );
        assert_eq!(selected.fragment_count(&page), 2);
        assert_eq!((selected.anchor, selected.head), ((0, 9), (0, 3)));
        selected
            .select_ranges(
                &json!([{"anchor":5,"head":7},{"anchor":11,"head":7}]),
                &text,
                &page,
                &rows,
                &[false],
            )
            .unwrap();
        assert_eq!(selected.fragment_count(&page), 2);
        assert!(
            selected
                .requested_editor_ranges(&text, &page, &rows, &[false])
                .is_none()
        );
    }

    #[test]
    fn reversed_primary_and_an_earlier_selection_on_one_row() {
        let page = Arc::new(Page::default());
        let row = vault::ReadingLine {
            origin: Some(Arc::new(vault::ReadingOrigin {
                path: "synthetic.md".into(),
                revision: "same".into(),
                base_path: None,
            })),
            text: "Я и 🌍".into(),
            source_map: vec![(0..10, 4)],
            ..Default::default()
        };
        let rows = [row];
        let mut selected = Selection::default();
        selected
            .project_ranges(vec![(10..14, true), (4..6, false)], &page, &rows, &[false])
            .unwrap();
        assert_eq!(selected.highlights(&page, 0, 0..10), vec![0..2, 6..10]);
        assert_eq!(selected.highlights(&page, 0, 3..10), vec![3..7]);
        assert_eq!((selected.anchor, selected.head), ((0, 10), (0, 6)));
        assert_eq!(
            selected.text(&page, &rows, &[false], 7).as_deref(),
            Some("Я\n🌍")
        );
        assert!(selected.source(&page, &rows, &[false]).is_none());
        assert!(
            selected
                .project_ranges(vec![(4..6, false), (7..15, true)], &page, &rows, &[false])
                .is_none()
        );
        assert_eq!(selected.fragment_count(&page), 2);
    }
}
