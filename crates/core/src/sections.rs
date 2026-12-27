use super::*;
use std::ops::Range;

mod editor;
pub use editor::{SectionAction, edit_section};

/// Permutation of outline indices for the two adjacent blocks exchanged by a move.
/// Includes nested headings even when the client has collapsed their parents.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SectionOrder {
    start: usize,
    split: usize,
    end: usize,
    source: usize,
}
impl SectionOrder {
    pub fn remap(self, index: usize) -> usize {
        if !(self.start..self.end).contains(&index) {
            index
        } else if index < self.split {
            index + (self.end - self.split)
        } else {
            index - (self.split - self.start)
        }
    }
    pub fn destination(self) -> usize {
        self.remap(self.source)
    }
    pub fn inverse(self) -> Self {
        Self {
            split: self.start + (self.end - self.split),
            source: self.destination(),
            ..self
        }
    }
}
pub struct SectionMove {
    pub order: SectionOrder,
    pub note: Note,
    pub range: Range<usize>,
    pub row: usize,
}

impl Vault {
    /// Dropping down inserts after the target subtree, dropping up before it.
    pub fn move_section(
        &self,
        path: &str,
        revision: &str,
        from: usize,
        onto: usize,
    ) -> Result<SectionMove> {
        let mut note = self.read(path)?;
        if note.rev != revision {
            return Err("Заметка изменилась. Повторите перенос".into());
        }
        let text = &note.text;
        if text.starts_with("---\n") && properties::body(text).len() == text.len() {
            return Err("Не удалось определить границы свойств".into());
        }
        let mut headings = outline(text);
        let index = |row| {
            headings
                .binary_search_by_key(&row, |h| h.row)
                .map_err(|_| "Заголовок не найден")
        };
        let (a, b) = (index(from)?, index(onto)?);
        if a == b || headings[a].level != headings[b].level {
            return Err("Выберите другой заголовок того же уровня".into());
        }
        let (begin, middle, end) = if a < b {
            (from, headings[a].end, headings[b].end)
        } else {
            (onto, from, headings[a].end)
        };
        let mut offsets = text
            .split_inclusive('\n')
            .scan(0, |pos, line| {
                let start = *pos;
                *pos += line.len();
                Some(start)
            })
            .collect::<Vec<_>>();
        offsets.push(text.len());
        let start = offsets[begin];
        let split = offsets[middle];
        let finish = offsets[end];
        // Keep separators in their original slots, including the final newline policy.
        let left = text[start..split].trim_end_matches('\n');
        let right = text[split..finish].trim_end_matches('\n');
        let gap = &text[start + left.len()..split];
        let last = split + right.len();
        let row = if a < b {
            begin + right.lines().count() - 1 + gap.len()
        } else {
            begin
        };
        let mut next = text.clone();
        next.replace_range(start..last, &format!("{right}{gap}{left}"));
        let i = headings.partition_point(|h| h.row < begin);
        let j = headings.partition_point(|h| h.row < middle);
        let k = headings.partition_point(|h| h.row < end);
        headings[i..k].rotate_left(j - i);
        let actual = outline(&next);
        if actual.len() != headings.len()
            || !actual.iter().zip(&headings).all(|(x, y)| {
                x.source_title == y.source_title && x.title == y.title && x.level == y.level
            })
        {
            return Err("Перенос меняет разметку заголовков. Проверьте блоки кода".into());
        }
        note.rev = self.save(path, revision, &next)?;
        note.links = links(&next);
        note.text = next;
        Ok(SectionMove {
            order: SectionOrder {
                start: i,
                split: j,
                end: k,
                source: a,
            },
            note,
            range: start..last,
            row,
        })
    }
}
