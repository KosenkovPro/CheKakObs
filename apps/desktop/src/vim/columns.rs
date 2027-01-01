//! Vim cursor columns are cells, never UTF-8 bytes or UTF-16 offsets.
use super::*;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy)]
pub(super) struct Column {
    pub(super) pos: usize,
    pub(super) cell: usize,
    pub(super) tab_size: u8,
    pub(super) display: Option<usize>,
}

impl Source<'_> {
    fn advance(&self, cell: usize, cluster: &str) -> usize {
        let width = if cluster == "\t" {
            let stop = usize::from(self.1.indent.max(1));
            stop - cell % stop
        } else {
            cluster.width().max(1)
        };
        cell.saturating_add(width)
    }

    fn cells_before(&self, start: usize, at: usize) -> usize {
        self.rope()
            .slice(start..at)
            .to_string()
            .graphemes(true)
            .fold(0, |col, g| self.advance(col, g))
    }

    pub(super) fn cell_target(&self, range: Range<usize>, cell: usize) -> usize {
        if cell == usize::MAX {
            return if range.is_empty() {
                range.start
            } else {
                self.step(range.end, false).max(range.start)
            };
        }
        let mut target = range.start;
        let mut col = 0;
        let start = range.start;
        for (byte, g) in self.rope().slice(range).to_string().grapheme_indices(true) {
            target = start + byte;
            col = self.advance(col, g);
            if col > cell {
                break;
            }
        }
        target
    }

    fn adjacent_text_row(&self, mut row: usize, down: bool) -> Option<usize> {
        let map = self.0.display_map();
        loop {
            row = if down {
                row.checked_add(1)?
            } else {
                row.checked_sub(1)?
            };
            if row >= map.display_row_count() {
                return None;
            }
            if !map.is_spacer_row(row) {
                return Some(row);
            }
        }
    }

    pub(super) fn adjacent_lines(&self, mut line: usize, down: bool, count: usize) -> usize {
        let map = self.0.display_map();
        let first = self.row(self.first());
        let last = self.row(self.last());
        let direct = if down {
            line.saturating_add(count).min(last)
        } else {
            line.saturating_sub(count).max(first)
        };
        if map.display_row_count() == 0
            || (!ropes_are_instances(map.text(), self.rope()) && map.text() != self.rope())
        {
            return direct;
        }
        // Fast path for ordinary source lines. Folds can also be projected
        // by Live Preview, so consult the editor's visible row ranges.
        if count == 1 && !map.is_buffer_line_hidden(direct) {
            return direct;
        }
        for _ in 0..count {
            let Some(rows) = map.buffer_line_to_display_row_range(line) else {
                break;
            };
            let edge = if down {
                rows.end.saturating_sub(1)
            } else {
                rows.start
            };
            let Some(next) = self.adjacent_text_row(edge, down) else {
                break;
            };
            let target = map.display_row_to_buffer_line(next);
            if !(first..=last).contains(&target) || target == line {
                break;
            }
            line = target;
        }
        line
    }

    pub(super) fn display_range(&self, row: usize) -> Option<Range<usize>> {
        let map = self.0.display_map();
        if row >= map.display_row_count() || map.is_spacer_row(row) {
            return None;
        }
        let start = map.display_row_column_to_offset(row, 0).max(self.first());
        // The map clamps a byte column to the row end. Avoid usize::MAX,
        // which would overflow when added to a continuation row's start.
        let end = map
            .display_row_column_to_offset(row, self.last())
            .min(self.end(map.display_row_to_buffer_line(row)));
        if start > end || end > self.last() {
            return None;
        }
        for offset in [start, end] {
            if !self.rope().is_char_boundary(offset)
                || (offset > self.first() && self.step(self.step(offset, false), true) != offset)
            {
                return None;
            }
        }
        Some(start..end)
    }
}

impl State {
    fn preferred(&self, s: &Source, start: usize, head: usize, display: Option<usize>) -> usize {
        self.column
            .filter(|c| c.pos == head && c.tab_size == s.1.indent && c.display == display)
            .map_or_else(|| s.cells_before(start, head), |c| c.cell)
    }

    pub(super) fn logical_target(
        &mut self,
        s: &Source,
        head: usize,
        key: char,
        count: usize,
        to: usize,
    ) -> usize {
        let row = s.row(to);
        let cell = match key {
            'j' | 'k' => self.preferred(s, s.start(s.row(head)), head, None),
            '$' => usize::MAX,
            '|' => count.max(1) - 1,
            _ => return to,
        };
        let pos = if matches!(key, 'j' | 'k') {
            s.cell_target(s.start(row)..s.end(row), cell)
        } else {
            to
        };
        self.column = Some(Column {
            pos,
            cell,
            tab_size: s.1.indent,
            display: None,
        });
        pos
    }

    pub(super) fn screen_move(
        &mut self,
        s: &Source,
        key: char,
        count: usize,
        op: Option<char>,
    ) -> Option<Action> {
        let map = s.0.display_map();
        if !ropes_are_instances(map.text(), s.rope()) && map.text() != s.rope() {
            return None;
        }
        let head = self
            .visual
            .map_or(s.0.cursor().max(s.first()), |(_, h, _)| h);
        let mut row = map.offset_to_display_row(head, false);
        let origin = s.display_range(row)?;
        if head < origin.start || head > origin.end {
            return None;
        }
        let steps = match key {
            'j' | 'k' => count,
            '$' => count - 1,
            _ => 0,
        };
        let down = key != 'k';
        let first = map.offset_to_display_row(s.first(), false);
        for _ in 0..steps {
            let Some(next) = s.adjacent_text_row(row, down).filter(|r| *r >= first) else {
                break;
            };
            row = next;
        }
        let range = s.display_range(row)?;
        let version = Some(map.version());
        let cell = match key {
            'j' | 'k' => self.preferred(s, origin.start, head, version),
            '$' => usize::MAX,
            '^' => {
                let content = s.rope().slice(range.clone()).to_string();
                let offset = content
                    .grapheme_indices(true)
                    .find(|(_, g)| !g.chars().all(char::is_whitespace))
                    .map_or(0, |(i, _)| i);
                s.cells_before(range.start, range.start + offset)
            }
            _ => 0,
        };
        let target = s.cell_target(range.clone(), cell);
        if let Some(operator) = op {
            self.column = None;
            let end = if key == '$' { range.end } else { target };
            if end == head {
                return None;
            }
            return Some(self.operate(s, operator, head.min(end)..head.max(end), false));
        }
        self.column = Some(Column {
            pos: target,
            cell,
            tab_size: s.1.indent,
            display: version,
        });
        Some(if let Some((a, _, lines)) = self.visual {
            self.select(s, a, target, lines)
        } else {
            cursor(target)
        })
    }
}
