use super::*;

use sha2::{Digest, Sha256};

// A selection belongs to a rendered generation. Carry only the source and
// display data needed to validate its range, never focus handles or gestures.
#[derive(Clone)]
struct Address {
    origin: Arc<vault::ReadingOrigin>,
    depth: usize,
    row: u32,
}

impl Address {
    fn new(line: &vault::ReadingLine) -> Option<Self> {
        Some(Self {
            origin: line.origin.clone()?,
            depth: line.depth,
            row: line.source_row,
        })
    }

    fn matches(&self, line: &vault::ReadingLine) -> bool {
        self.depth == line.depth
            && self.row == line.source_row
            && line
                .origin
                .as_ref()
                .is_some_and(|o| self.origin.path == o.path && self.origin.revision == o.revision)
    }
}

// Link targets and formatting can change without altering a rendered
// caption or its byte offsets. Do not retain the raw Markdown in a return hint.
#[derive(PartialEq)]
pub(super) struct TableSnapshot {
    raw_digest: [u8; 32],
    source: Range<usize>,
    header: usize,
    complete: bool,
    cells: Vec<Range<usize>>,
}

impl TableSnapshot {
    pub(super) fn capture(table: &vault::ReadingRow) -> Self {
        Self {
            raw_digest: Sha256::digest(table.raw.as_bytes()).into(),
            source: table.original.source.clone(),
            header: table.original.header,
            complete: table.original.complete(),
            cells: table.cells.clone(),
        }
    }
}

struct Row {
    address: Address,
    text_digest: [u8; 32],
    map: Vec<(Range<usize>, usize)>,
    table: Option<TableSnapshot>,
    prefix: usize,
    selectable: bool,
    hidden: bool,
}

impl Row {
    fn capture(line: &vault::ReadingLine, hidden: bool) -> Option<Self> {
        Some(Self {
            address: Address::new(line)?,
            text_digest: Sha256::digest(line.text.as_bytes()).into(),
            map: line.source_map.clone(),
            table: line.table.as_ref().map(TableSnapshot::capture),
            prefix: prefix(line),
            selectable: selectable(line),
            hidden,
        })
    }

    fn matches(&self, line: &vault::ReadingLine, hidden: bool) -> bool {
        self.address.matches(line)
            && self.hidden == hidden
            && self.selectable == selectable(line)
            && self.prefix == prefix(line)
            && self.map == line.source_map
            && self.table == line.table.as_ref().map(TableSnapshot::capture)
            && self.text_digest == <[u8; 32]>::from(Sha256::digest(line.text.as_bytes()))
    }
}

struct LiteralFragments {
    ranges: Vec<(Range<usize>, bool)>,
    secondary_rows: Vec<Row>,
}

pub(crate) struct MovedSelection {
    anchor: PointInText,
    head: PointInText,
    rectangle: bool,
    multiple: Option<LiteralFragments>,
    requested_ranges: Option<Arc<multiple::RequestedRanges>>,
    parts: Vec<Arc<MovedSelection>>,
    location: Location,
    rows: Vec<Row>,
}

/// Address an occurrence by the complete chain of embedding rows.
/// Rendered row offsets can change while the destination window opens.
pub(super) struct Location {
    parents: Vec<Address>,
    target: Address,
}

impl Location {
    pub(super) fn capture(lines: &[vault::ReadingLine], start: usize) -> Option<Self> {
        let target = Address::new(lines.get(start)?)?;
        let mut chain = Vec::new();
        for line in &lines[..start] {
            chain.truncate(line.depth);
            chain.push(line);
        }
        chain.truncate(target.depth);
        if chain.len() != target.depth {
            return None;
        }
        let parents = chain.into_iter().map(Address::new).collect::<Option<_>>()?;
        Some(Self { parents, target })
    }

    pub(super) fn locate(&self, lines: &[vault::ReadingLine]) -> Option<usize> {
        let mut chain = Vec::new();
        let mut found = None;
        for (i, line) in lines.iter().enumerate() {
            chain.truncate(line.depth);
            if self.target.matches(line)
                && chain.len() == self.parents.len()
                && self.parents.iter().zip(&chain).all(|(a, &b)| a.matches(b))
            {
                if found.is_some() {
                    return None;
                }
                found = Some(i);
            }
            chain.push(line);
        }
        found
    }
}

impl Selection {
    // Spans are ordered and disjoint. Validate each touched row once, even
    // when thousands of cursors share a line. The primary is stored separately.
    fn secondary_rows(&self) -> impl Iterator<Item = usize> + '_ {
        let primary = self.anchor.0.min(self.head.0)..=self.anchor.0.max(self.head.0);
        let mut previous = None;
        self.multiple
            .iter()
            .flat_map(|&((start, _), (end, _))| start..=end)
            .filter(move |&i| !primary.contains(&i) && previous.replace(i) != Some(i))
    }

    pub(crate) fn for_move(
        &self,
        desk: &Desk,
        page: &Arc<Page>,
        lines: &[vault::ReadingLine],
    ) -> Option<Arc<MovedSelection>> {
        if self.dragging || !self.active(page) {
            return None;
        }
        self.capture_visible(page, lines, &desk.selection_hidden(lines))
    }

    pub(super) fn capture_visible(
        &self,
        page: &Arc<Page>,
        lines: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<Arc<MovedSelection>> {
        let (anchor, head) = self
            .cells
            .as_ref()
            .map_or((self.anchor, self.head), |c| (c.anchor, c.head));
        let start = anchor.0.min(head.0);
        let end = anchor.0.max(head.0);
        let location = Location::capture(lines, start)?;
        let mut rows = Vec::new();
        for (line, &hidden) in lines.get(start..=end)?.iter().zip(hidden.get(start..=end)?) {
            rows.push(Row::capture(line, hidden)?);
        }
        let mut multiple = None;
        let mut parts = Vec::new();
        if !self.multiple.is_empty() {
            if let Some(literal) = self.literal_ranges(page, lines, hidden) {
                let secondary_rows = self
                    .secondary_rows()
                    .map(|i| Row::capture(lines.get(i)?, *hidden.get(i)?))
                    .collect::<Option<_>>()?;
                multiple = Some(LiteralFragments {
                    ranges: literal,
                    secondary_rows,
                });
            } else {
                // Formatted fragments have no lossless literal range. Validate
                // every occurrence separately, including the inactive ones.
                let primary = self.bounds(page)?;
                for &(anchor, head) in &self.multiple {
                    if (anchor, head) == primary {
                        continue;
                    }
                    let part = Selection {
                        page: self.page.clone(),
                        anchor,
                        head,
                        ..Default::default()
                    };
                    parts.push(part.capture_visible(page, lines, hidden)?);
                }
                if parts.len() + 1 != self.multiple.len() {
                    return None;
                }
            }
        }
        Some(Arc::new(MovedSelection {
            anchor,
            head,
            rectangle: self.cells.is_some(),
            requested_ranges: self.requested_ranges.clone(),
            multiple,
            parts,
            location,
            rows,
        }))
    }
}

impl MovedSelection {
    pub(crate) fn restore(
        &self,
        desk: &Desk,
        page: &Arc<Page>,
        lines: &[vault::ReadingLine],
    ) -> Option<Selection> {
        let hidden = desk.selection_hidden(lines);
        self.restore_visible(page, lines, &hidden)
    }

    pub(super) fn restore_visible(
        &self,
        page: &Arc<Page>,
        lines: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<Selection> {
        let old_start = self.anchor.0.min(self.head.0);
        let start = self.location.locate(lines)?;
        let end = start.checked_add(self.rows.len().checked_sub(1)?)?;
        let anchor = (start + (self.anchor.0 - old_start), self.anchor.1);
        let head = (start + (self.head.0 - old_start), self.head.1);
        for (i, (a, b)) in self.rows.iter().zip(lines.get(start..=end)?).enumerate() {
            if !a.matches(b, *hidden.get(start + i)?) {
                return None;
            }
        }
        if hidden[start] || hidden[end] {
            return None;
        }
        let mut result = Selection::default();
        if let Some(literal) = &self.multiple {
            result.project_ranges(literal.ranges.clone(), page, lines, hidden)?;
            if (result.anchor, result.head) != (anchor, head) {
                return None;
            }
            let mut saved = literal.secondary_rows.iter();
            for i in result.secondary_rows() {
                if !saved.next()?.matches(lines.get(i)?, *hidden.get(i)?) {
                    return None;
                }
            }
            if saved.next().is_some() {
                return None;
            }
        } else if self.rectangle {
            result
                .select_cells(page, lines, hidden, anchor, head)
                .ok()?;
        } else {
            result.page = Arc::downgrade(page);
            result.anchor = anchor;
            result.head = head;
        }
        if !self.parts.is_empty() {
            if lines.len().saturating_mul(self.parts.len() + 1) > 1_000_000 {
                return None;
            }
            let mut parts = vec![result];
            for part in &self.parts {
                parts.push(part.restore_visible(page, lines, hidden)?);
            }
            result = Selection::default();
            result.join_parts(parts, page)?;
        }
        result.requested_ranges = self.requested_ranges.clone();
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(path: &str, depth: usize, row: u32) -> vault::ReadingLine {
        vault::ReadingLine {
            origin: Some(Arc::new(vault::ReadingOrigin {
                path: path.into(),
                revision: "same".into(),
                base_path: None,
            })),
            depth,
            source_row: row,
            text: "Ёж".into(),
            source_map: vec![(0..4, 0)],
            ..Default::default()
        }
    }

    #[test]
    fn multiple_ranges_reject_stale_secondary_text_and_revision() {
        let before = Arc::new(Page::default());
        let after = Arc::new(Page::default());
        let mut rows = vec![line("Root.md", 0, 0), line("Root.md", 0, 1)];
        rows[1].source_map[0].1 = 5;
        let mut selection = Selection::default();
        selection
            .project_ranges(
                vec![(5..9, true), (0..2, false), (2..4, false)],
                &before,
                &rows,
                &[false; 2],
            )
            .unwrap();
        let moved = selection
            .capture_visible(&before, &rows, &[false; 2])
            .unwrap();
        assert_eq!(moved.multiple.as_ref().unwrap().secondary_rows.len(), 1);
        rows.insert(1, line("Other.md", 1, 0));
        let restore =
            |lines: &[vault::ReadingLine]| moved.restore_visible(&after, lines, &[false; 3]);
        let result = restore(&rows).unwrap();
        assert_eq!((result.anchor, result.head), ((2, 4), (2, 0)));
        assert_eq!(result.fragment_count(&after), 3);
        rows[0].text = "ёж".into();
        assert!(restore(&rows).is_none());
        rows[0].text = "Ёж".into();
        rows[0].origin = Some(Arc::new(vault::ReadingOrigin {
            path: "Root.md".into(),
            revision: "changed".into(),
            base_path: None,
        }));
        assert!(restore(&rows).is_none());
    }

    #[test]
    fn unchanged_table_caption_does_not_hide_a_replaced_link() {
        let table = |raw: &str| {
            let markdown = format!("| Name |\n| --- |\n{raw}\n");
            let mut row = line("Root.md", 0, 2);
            row.table = Some(vault::ReadingRow {
                raw: raw.into(),
                original: vault::markdown_rows(&markdown)
                    .into_iter()
                    .find(|r| r.row == 2)
                    .unwrap(),
                cells: std::iter::once(0..4).collect(),
            });
            row
        };
        let original = table("| [Ёж](a.md) |");
        let saved = Row::capture(&original, false).unwrap();
        assert!(saved.matches(&original, false));
        assert!(!saved.matches(&table("| [Ёж](b.md) |"), false));
    }

    fn repeated() -> Vec<vault::ReadingLine> {
        vec![
            line("Root.md", 0, 1),
            line("Parent.md", 1, 2),
            line("Leaf.md", 2, 1),
            line("Root.md", 0, 3),
            line("Parent.md", 1, 2),
            line("Leaf.md", 2, 1),
        ]
    }

    #[test]
    fn reversed_selection_tracks_only_the_second_nested_occurrence() {
        let page = Arc::new(Page::default());
        let next = Arc::new(Page::default());
        let selection = Selection {
            page: Arc::downgrade(&page),
            anchor: (5, 4),
            head: (5, 0),
            ..Default::default()
        };
        let moved = selection
            .capture_visible(&page, &repeated(), &[false; 6])
            .unwrap();
        let mut lines = repeated();
        lines.insert(3, line("Parent.md", 1, 3));
        let mut hidden = [false; 7];
        let restored = moved.restore_visible(&next, &lines, &hidden).unwrap();
        assert_eq!((restored.anchor, restored.head), ((6, 4), (6, 0)));
        assert_eq!(
            restored.text(&next, &lines, &hidden, 10).as_deref(),
            Some("Ёж")
        );
        hidden[6] = true;
        assert!(moved.restore_visible(&next, &lines, &hidden).is_none());
        hidden[6] = false;
        lines[4].source_row = 1;
        assert!(moved.restore_visible(&next, &lines, &hidden).is_none());
        lines[4].source_row = 3;
        lines[6].text = "ёж".into();
        assert!(moved.restore_visible(&next, &lines, &hidden).is_none());
    }
}
