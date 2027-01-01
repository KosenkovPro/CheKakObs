use super::*;

// Store only the visible order for folded results. Flat tables need no index.
// The view drops its selection on a change of folds, order or data generation.
#[derive(Clone)]
pub(super) enum Visible {
    Flat(usize),
    Folded(std::rc::Rc<[usize]>),
}

impl Visible {
    pub(super) fn new(view: &View, table: &Table) -> Self {
        if !view.folds.any() {
            return Self::Flat(table.rows.len());
        }
        let mut rows = Vec::with_capacity(table.rows.len().saturating_sub(view.folds.hidden_rows));
        let mut i = 0;
        while i < table.rows.len() {
            let end = table.group_range(i).map_or(i + 1, |g| g.end);
            if !view.folds.hidden(table, i) {
                rows.extend(i..end)
            }
            i = end;
        }
        Self::Folded(rows.into())
    }
    fn before(&self, index: usize) -> usize {
        match self {
            Self::Flat(n) => index.min(*n),
            Self::Folded(rows) => rows.partition_point(|&r| r < index),
        }
    }
    pub(super) fn get(&self, rank: usize) -> Option<usize> {
        match self {
            Self::Flat(n) => (rank < *n).then_some(rank),
            Self::Folded(rows) => rows.get(rank).copied(),
        }
    }
    pub(super) fn contains(&self, row: usize) -> bool {
        self.get(self.before(row)) == Some(row)
    }
    pub(super) fn ranks(&self, rows: std::ops::RangeInclusive<usize>) -> std::ops::Range<usize> {
        self.before(*rows.start())..self.before(rows.end().saturating_add(1))
    }
    pub(super) fn span(&self, offset: usize, end: usize) -> Option<(usize, usize)> {
        let first = self.get(self.before(offset))?;
        let last = self.get(self.before(end).checked_sub(1)?)?;
        (first <= last).then_some((first, last))
    }
    pub(super) fn step(&self, row: usize, delta: isize) -> usize {
        let rank = self.before(row).saturating_add_signed(delta);
        self.get(rank).unwrap_or(row)
    }
    pub(super) fn adjacent(&self, row: usize, forward: bool) -> Option<usize> {
        let start = row / PAGE * PAGE;
        let rank = if forward {
            self.before(start + PAGE)
        } else {
            self.before(start).checked_sub(1)?
        };
        self.get(rank)
    }

    // Preserve the relative row on the next nonempty page, even across a
    // folded group spanning whole pages. Prefer the earlier row on a tie.
    pub(super) fn page(&self, row: usize, forward: bool) -> Option<usize> {
        let page = self.adjacent(row, forward)? / PAGE * PAGE;
        let wanted = page + row % PAGE;
        let pos = self.before(wanted);
        [pos.checked_sub(1), Some(pos)]
            .into_iter()
            .flatten()
            .filter_map(|i| self.get(i))
            .filter(|&i| i / PAGE == page / PAGE)
            .min_by_key(|i| i.abs_diff(wanted))
    }
}

impl Selection {
    // Traverse visible ranks, never raw row indices. A rectangle cycles inside
    // its bounds. A single cell advances through the whole loaded table.
    pub(super) fn traverse(&self, vertical: bool, reverse: bool, table: &Table) -> Cell {
        let single = self.anchor == self.head;
        let ranks = if single {
            0..self.visible.before(table.rows.len())
        } else {
            self.visible.ranks(self.rows())
        };
        let cols = if single {
            0..=table.headers.len() - 1
        } else {
            self.columns()
        };
        let advance = |value: usize, first: usize, last: usize| {
            if reverse {
                if value == first {
                    (last, true)
                } else {
                    (value - 1, false)
                }
            } else if value == last {
                (first, true)
            } else {
                (value + 1, false)
            }
        };
        let mut row = self.visible.before(self.cursor.0);
        let mut col = self.cursor.1;
        let step_row = |r| advance(r, ranks.start, ranks.end - 1);
        let step_col = |c| advance(c, *cols.start(), *cols.end());
        let mut wrapped;
        if vertical {
            (row, wrapped) = step_row(row);
            if wrapped {
                (col, wrapped) = step_col(col);
            }
        } else {
            (col, wrapped) = step_col(col);
            if wrapped {
                (row, wrapped) = step_row(row);
            }
        }
        if single && wrapped {
            return self.cursor;
        }
        (self.visible.get(row).unwrap_or(self.cursor.0), col)
    }
}

impl Change {
    pub(super) fn key(e: &KeyDownEvent) -> Option<Self> {
        let m = e.keystroke.modifiers;
        if m.alt || (m.platform && (!cfg!(target_os = "macos") || m.control)) {
            return None;
        }
        let command = crate::hotkeys::primary(m);
        if command && let Some(shortcut) = crate::hotkeys::chord(&e.keystroke) {
            return Some(match shortcut.as_str() {
                "Ctrl+Z" => Self::History(false),
                "Ctrl+Shift+Z" | "Ctrl+Y" => Self::History(true),
                "Ctrl+C" => Self::Copy(RangeCopy::Cells),
                "Ctrl+Shift+C" => Self::Copy(RangeCopy::Markdown),
                "Ctrl+V" => Self::Paste(RangeMode::Values),
                "Ctrl+R" => Self::Paste(RangeMode::FillRight),
                "Ctrl+Shift+R" => Self::Paste(RangeMode::FillLeft),
                "Ctrl+D" => Self::Paste(RangeMode::FillDown),
                "Ctrl+Shift+D" => Self::Paste(RangeMode::FillUp),
                "Ctrl+A" => Self::Group,
                "Ctrl+Shift+A" => Self::AllResults,
                _ => return None,
            });
        }
        let k = e.keystroke.key.as_str();
        Some(match (command, k) {
            (true, "up" | "down" | "left" | "right") if m.shift => {
                Self::Direction(matches!(k, "up" | "down"), matches!(k, "down" | "right"))
            }
            (false, "delete" | "backspace") if !m.shift && !e.is_held => {
                Self::Paste(RangeMode::DeleteProperties)
            }
            (false, "enter") if !m.shift && !e.is_held => Self::Activate,
            (false, "tab") => Self::Traverse(false, m.shift),
            (false, "enter") if m.shift => Self::Traverse(true, true),
            (false, "space" | " ") if m.shift => Self::Rows,
            (false, "space" | " ") => Self::Links,
            (true, "space" | " ") if !m.shift => Self::Columns,
            (false, "escape") => Self::Clear,
            (false, "left") => Self::Move(0, -1, m.shift),
            (false, "right") => Self::Move(0, 1, m.shift),
            (false, "up") => Self::Move(-1, 0, m.shift),
            (false, "down") => Self::Move(1, 0, m.shift),
            (false, "pageup" | "pagedown") => Self::Page(k == "pagedown", m.shift),
            (_, "home" | "end") => Self::Edge(k == "end", command, m.shift),
            _ => return None,
        })
    }
}
