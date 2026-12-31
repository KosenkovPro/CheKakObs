use super::source::Source;
use super::*;

pub(super) type Span = (PointInText, PointInText);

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
        let ranges = editor
            .selections()
            .into_iter()
            .filter(|(range, _)| !range.is_empty())
            .collect();
        self.project_ranges(ranges, page, rows, hidden)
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
