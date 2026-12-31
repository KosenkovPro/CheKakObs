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

struct Row {
    address: Address,
    text_digest: [u8; 32],
    map: Vec<(Range<usize>, usize)>,
    cells: Option<Vec<Range<usize>>>,
    prefix: usize,
    selectable: bool,
    hidden: bool,
}

pub(crate) struct MovedSelection {
    anchor: PointInText,
    head: PointInText,
    rectangle: bool,
    multiple: Vec<(Range<usize>, bool)>,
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
            rows.push(Row {
                address: Address::new(line)?,
                text_digest: Sha256::digest(line.text.as_bytes()).into(),
                map: line.source_map.clone(),
                cells: line.table.as_ref().map(|t| t.cells.clone()),
                prefix: prefix(line),
                selectable: selectable(line),
                hidden,
            });
        }
        Some(Arc::new(MovedSelection {
            anchor,
            head,
            rectangle: self.cells.is_some(),
            multiple: if self.multiple.is_empty() {
                Vec::new()
            } else {
                self.literal_ranges(page, lines, hidden)?
            },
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
            if !a.address.matches(b)
                || a.text_digest != <[u8; 32]>::from(Sha256::digest(b.text.as_bytes()))
                || a.map != b.source_map
                || a.cells.as_ref() != b.table.as_ref().map(|t| &t.cells)
                || a.selectable != selectable(b)
                || a.prefix != prefix(b)
                || a.hidden != hidden[start + i]
            {
                return None;
            }
        }
        if hidden[start] || hidden[end] {
            return None;
        }
        let mut result = Selection::default();
        if !self.multiple.is_empty() {
            result.project_ranges(self.multiple.clone(), page, lines, hidden)?;
        } else if self.rectangle {
            result
                .select_cells(page, lines, hidden, anchor, head)
                .ok()?;
        } else {
            result.page = Arc::downgrade(page);
            result.anchor = anchor;
            result.head = head;
        }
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
