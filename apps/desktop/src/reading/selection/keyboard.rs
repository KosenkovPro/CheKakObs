use super::*;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Direction {
    Left,
    Right,
    WordLeft,
    WordRight,
    DocumentStart,
    DocumentEnd,
    Up,
    Down,
    Home,
    End,
}

impl Direction {
    pub(super) fn shortcut(e: &KeyDownEvent) -> Option<Self> {
        let m = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        if !m.platform && !m.control && !m.alt {
            return Self::parse(key);
        }
        if cfg!(target_os = "macos") {
            if m.platform && !m.alt && !m.control {
                return match key {
                    "left" => Some(Self::Home),
                    "right" => Some(Self::End),
                    "up" => Some(Self::DocumentStart),
                    "down" => Some(Self::DocumentEnd),
                    _ => None,
                };
            }
            if !m.alt || m.platform || m.control {
                return None;
            }
        } else if !m.control || m.alt || m.platform {
            return None;
        }
        match key {
            "left" => Some(Self::WordLeft),
            "right" => Some(Self::WordRight),
            "home" if !cfg!(target_os = "macos") => Some(Self::DocumentStart),
            "end" if !cfg!(target_os = "macos") => Some(Self::DocumentEnd),
            _ => None,
        }
    }

    pub(super) fn parse(key: &str) -> Option<Self> {
        Some(match key {
            "wordLeft" => Self::WordLeft,
            "wordRight" => Self::WordRight,
            "documentStart" => Self::DocumentStart,
            "documentEnd" => Self::DocumentEnd,
            "left" => Self::Left,
            "right" => Self::Right,
            "up" => Self::Up,
            "down" => Self::Down,
            "home" => Self::Home,
            "end" => Self::End,
            _ => return None,
        })
    }
}

// One span per cell so the keyboard never lands in layout padding.
fn spans(line: &vault::ReadingLine) -> impl DoubleEndedIterator<Item = Range<usize>> + '_ {
    line.table
        .iter()
        .flat_map(|t| t.cells.iter().cloned())
        .chain(line.table.is_none().then(|| prefix(line)..line.text.len()))
        .filter(|r| line.text.get(r.clone()).is_some())
}

fn valid(rows: &[vault::ReadingLine], hidden: &[bool], (row, byte): PointInText) -> bool {
    rows.get(row).is_some_and(|line| {
        !hidden[row]
            && selectable(line)
            && line.text.is_char_boundary(byte)
            && spans(line).any(|s| s.start <= byte && byte <= s.end)
    })
}

fn horizontal(line: &vault::ReadingLine, at: usize, forward: bool, word: bool) -> Option<usize> {
    let span = if forward {
        spans(line).find(|s| s.end > at || s.start > at)?
    } else {
        spans(line).rev().find(|s| s.start < at || s.end < at)?
    };
    if at < span.start {
        return Some(span.start);
    }
    if at > span.end {
        return Some(span.end);
    }
    let text = &line.text[span.clone()];
    if word {
        // Segment the entire cell, so an endpoint inside an apostrophe,
        // combining sequence or emoji cannot create an artificial boundary.
        let mut units = text
            .split_word_bound_indices()
            .filter(|(_, s)| !s.trim().is_empty());
        let local = at - span.start;
        return Some(if forward {
            units
                .find(|(i, s)| i + s.len() > local)
                .map_or(span.end, |(i, s)| span.start + i + s.len())
        } else {
            units
                .rfind(|(i, _)| *i < local)
                .map_or(span.start, |(i, _)| span.start + i)
        });
    }
    let mut cursor = unicode_segmentation::GraphemeCursor::new(at - span.start, text.len(), true);
    let next = if forward {
        cursor.next_boundary(text, 0)
    } else {
        cursor.prev_boundary(text, 0)
    };
    next.ok().flatten().map(|pos| span.start + pos)
}

impl Selection {
    pub(super) fn step_cell(
        &mut self,
        dir: Direction,
        extend: bool,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Result<(), &'static str> {
        use Direction::*;
        if self.dragging {
            return Err("Finish dragging before moving between cells");
        }
        let rect = self.rectangle(page).ok_or("Select a table cell first")?;
        let (r, c) = rect.head;
        let table = rows
            .get(r)
            .and_then(|line| line.table.as_ref())
            .filter(|t| rect.same(t) && c < t.cells.len() && hidden.get(r) == Some(&false))
            .ok_or("Table changed")?;
        let next = match dir {
            Left => (r, c.saturating_sub(1)),
            Right => (r, (c + 1).min(table.cells.len().saturating_sub(1))),
            Home | WordLeft => (r, 0),
            End | WordRight => (r, table.cells.len().saturating_sub(1)),
            DocumentStart | DocumentEnd => {
                let mut row = r;
                while let Some(next) = if dir == DocumentStart {
                    row.checked_sub(1)
                } else {
                    row.checked_add(1)
                } {
                    if !rows.get(next).is_some_and(|line| {
                        hidden.get(next) == Some(&false)
                            && line.table.as_ref().is_some_and(|t| rect.same(t))
                    }) {
                        break;
                    }
                    row = next;
                }
                (
                    row,
                    if dir == DocumentStart {
                        0
                    } else {
                        table.cells.len().saturating_sub(1)
                    },
                )
            }
            Up => (r.saturating_sub(1), c),
            Down => (r + 1, c),
        };
        // A movement at an edge keeps the active cell. Releasing Shift
        // also collapses a reversed rectangle at its moving end.
        let target = if hidden.get(next.0) == Some(&false)
            && rows
                .get(next.0)
                .and_then(|line| line.table.as_ref())
                .is_some_and(|t| rect.same(t) && next.1 < t.cells.len())
        {
            next
        } else {
            rect.head
        };
        let anchor = if extend { rect.anchor } else { target };
        self.select_cells(page, rows, hidden, anchor, target)
    }

    pub(super) fn extend(
        &mut self,
        dir: Direction,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Result<(), &'static str> {
        use Direction::*;
        if !self.page.ptr_eq(&Arc::downgrade(page)) || self.dragging {
            return Err("Select a position first");
        }
        if self.rectangle(page).is_some() {
            return self.step_cell(dir, true, page, rows, hidden);
        }
        if !valid(rows, hidden, self.head) || !valid(rows, hidden, self.anchor) {
            return Err("Selection hidden or changed");
        }
        // Reader gestures edit the primary span only. The original set of
        // editor carets stays intact when the reader is closed.
        self.multiple.clear();
        self.requested_ranges = None;
        let (r, b) = self.head;
        let line = &rows[r];
        let forward = matches!(dir, Right | Down | WordRight | DocumentEnd);
        if !matches!(dir, Up | Down) {
            self.preferred_column = None;
            self.preferred_x = None;
        }
        if matches!(dir, DocumentStart | DocumentEnd) {
            let mut selectable_rows = rows
                .iter()
                .enumerate()
                .filter(|(i, line)| !hidden[*i] && selectable(line))
                .flat_map(|(i, line)| spans(line).map(move |span| (i, span)));
            self.head = if forward {
                selectable_rows.next_back().map(|(i, span)| (i, span.end))
            } else {
                selectable_rows.next().map(|(i, span)| (i, span.start))
            }
            .ok_or("No visible text")?;
            self.trailing = forward;
            return Ok(());
        }
        if self.visual_step(dir, rows, hidden) {
            return Ok(());
        }
        self.trailing = matches!(dir, Right | WordRight | End);
        let same = match dir {
            Left | Right => horizontal(line, b, forward, false),
            WordLeft | WordRight => {
                horizontal(line, b, forward, true).map(|pos| self.word_edge(pos, forward))
            }
            Home | End => spans(line)
                .find(|s| s.start <= b && b <= s.end)
                .map(|s| if dir == Home { s.start } else { s.end }),
            _ => None,
        };
        if let Some(pos) = same {
            self.head = (r, pos);
            return Ok(());
        }
        let mut row = r;
        loop {
            if forward {
                row += 1;
            } else if row == 0 {
                return Ok(());
            } else {
                row -= 1;
            }
            let Some(dest) = rows.get(row) else {
                return Ok(());
            };
            if hidden[row] || !selectable(dest) {
                continue;
            }
            let Some(first) = spans(dest).next() else {
                continue;
            };
            let pos = if matches!(dir, Up | Down) {
                let (index, source) = spans(line)
                    .enumerate()
                    .find(|(_, s)| s.start <= b && b <= s.end)
                    .ok_or("Invalid selection")?;
                let (index, column) = *self.preferred_column.get_or_insert_with(|| {
                    (index, line.text[source.start..b].graphemes(true).count())
                });
                let target = spans(dest)
                    .nth(index)
                    .or_else(|| spans(dest).next_back())
                    .unwrap_or(first);
                dest.text[target.clone()]
                    .grapheme_indices(true)
                    .nth(column)
                    .map_or(target.end, |(i, _)| target.start + i)
            } else if forward {
                first.start
            } else {
                spans(dest).next_back().unwrap_or(first).end
            };
            self.head = (row, pos);
            return Ok(());
        }
    }
    pub(crate) fn reveal_head(&self, scroll: &Viewport) {
        if self.reveal_visual(scroll) {
            return;
        }
        let row = self.cells.as_ref().map_or(self.head.0, |rect| rect.head.0);
        scroll.scroll_to_item(row);
    }
}
