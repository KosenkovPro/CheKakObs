use super::*;
use std::ops::Range;

mod drop_links;
pub use drop_links::SectionDrop;
mod editor;
mod rename_heading;
mod reorder;
pub use editor::{SectionAction, edit_section, edit_section_with_order};

/// A normalized editor snapshot can be compared across autosaves, undo and
/// redo even when the file encoding or the on-disk revision hash differs.
pub fn outline_digest(text: &str) -> [u8; 32] {
    *blake3::hash(text.as_bytes()).as_bytes()
}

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
    pub fn affected(self) -> Range<usize> {
        self.start..self.end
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
    /// Original editor span, before changing heading markers.
    pub range: Range<usize>,
    /// Corresponding replacement span in the new note.
    pub inserted: Range<usize>,
    pub row: usize,
}

/// One replacement and its outline permutation, shared by saved and draft outlines.
pub struct SectionReorder {
    pub order: SectionOrder,
    pub edit: FormatEdit,
    pub row: usize,
    pub headings: Vec<Heading>,
}

pub fn plan_section_move(text: &str, from: usize, onto: usize) -> Result<SectionReorder> {
    plan_section_drop(text, from, onto, false)
}

pub fn plan_section_drop(
    text: &str,
    from: usize,
    onto: usize,
    match_level: bool,
) -> Result<SectionReorder> {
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
    let shift = headings[a].level != headings[b].level;
    if (from..headings[a].end).contains(&onto) {
        return Err("Нельзя перенести раздел в него самого или в его подраздел".into());
    }
    if shift && !match_level {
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
    let start = *offsets.get(begin).ok_or("Недоступно начало раздела")?;
    let split = *offsets.get(middle).ok_or("Недоступна граница раздела")?;
    let finish = *offsets.get(end).ok_or("Недоступен конец раздела")?;
    if !(start < split && split < finish) {
        return Err("Не удалось определить границы разделов".into());
    }
    // Keep separators in their original slots, including the final newline policy.
    let left = text[start..split].trim_end_matches(['\r', '\n']);
    let right = text[split..finish].trim_end_matches(['\r', '\n']);
    let gap = &text[start + left.len()..split];
    let last = split + right.len();
    let row = if a < b {
        begin + right.lines().count() - 1 + gap.bytes().filter(|&b| b == b'\n').count()
    } else {
        begin
    };
    // Determine both subtrees before changing any levels. Otherwise a
    // promoted heading could absorb siblings from its original location.
    let mut replacement = if a < b { left } else { right }.to_owned();
    if shift {
        let at = offsets[from];
        let target = headings[b].level;
        let level_edit = edit_section(text, &[(at..at, false)], SectionAction::SetLevel(target))?;
        if level_edit.range.start < at || level_edit.range.end > at + replacement.len() {
            return Err("Правка выходит за границы раздела".into());
        }
        replacement.replace_range(
            level_edit.range.start - at..level_edit.range.end - at,
            &level_edit.text,
        );
        let delta = target as isize - headings[a].level as isize;
        let source_end = headings[a].end;
        for h in headings[a..].iter_mut().take_while(|h| h.row < source_end) {
            h.level = h.level.saturating_add_signed(delta);
        }
    }
    let moved = if a < b {
        format!("{right}{gap}{replacement}")
    } else {
        format!("{replacement}{gap}{left}")
    };
    let mut next = text.to_owned();
    next.replace_range(start..last, &moved);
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
    let order = SectionOrder {
        start: i,
        split: j,
        end: k,
        source: a,
    };
    let at = if a < b {
        start + right.len() + gap.len()
    } else {
        start
    };
    if actual.get(order.destination()).is_none_or(|h| h.row != row) {
        return Err("Не удалось проверить положение заголовка".into());
    }
    let edit = FormatEdit {
        range: start..last,
        text: moved,
        selections: vec![(at..at, false)],
    };
    if !edit.body_only(text) {
        return Err("Перенос затрагивает свойства заметки".into());
    }
    Ok(SectionReorder {
        order,
        edit,
        row,
        headings: actual,
    })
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
        self.drop_section(path, revision, from, onto, false)
    }

    pub fn drop_section(
        &self,
        path: &str,
        revision: &str,
        from: usize,
        onto: usize,
        options: impl Into<SectionDrop>,
    ) -> Result<SectionMove> {
        let mut note = self.read(path)?;
        if note.rev != revision {
            return Err("Заметка изменилась. Повторите перенос".into());
        }
        let SectionReorder {
            order, edit, row, ..
        } = self.plan_outline_drop(path, &note.text, from, onto, options.into())?;
        let range = edit.range;
        let inserted = range.start..range.start + edit.text.len();
        note.text.replace_range(range.clone(), &edit.text);
        note.rev = self.save(path, revision, &note.text)?;
        note.links = links(&note.text);
        Ok(SectionMove {
            order,
            note,
            range,
            inserted,
            row,
        })
    }
}

#[cfg(test)]
mod drop_tests {
    use super::*;

    #[test]
    fn shift_and_move_one_branch_without_absorbing_its_siblings() {
        let src = "---\ntitle: T\n---\n# A\n## One\n#### Deep\ntext\n## Two\n# B\nend";
        assert!(plan_section_move(src, 4, 8).is_err());
        assert!(plan_section_drop(src, 4, 5, true).is_err());
        let plan = plan_section_drop(src, 4, 8, true).unwrap();
        let mut next = src.to_owned();
        next.replace_range(plan.edit.range, &plan.edit.text);
        assert_eq!(
            next,
            "---\ntitle: T\n---\n# A\n## Two\n# B\nend\n# One\n### Deep\ntext"
        );
        assert_eq!(plan.row, 7);
        assert_eq!(plan.order.destination(), 3);
        assert_eq!(plan.order.remap(2), 4);
        assert_eq!(plan.order.inverse().remap(4), 2);
        let back = plan_section_drop(&next, 7, 4, true).unwrap();
        next.replace_range(back.edit.range, &back.edit.text);
        assert_eq!(next, src);
    }

    #[test]
    fn shift_drop_rejects_overflow_and_keeps_final_newline_policy() {
        let src = "# Root\n## Child\n# Other\n###### Deep\n";
        assert!(plan_section_drop(src, 0, 3, true).is_err());
        let src = "### Target\nfirst\n\nLast\n====";
        let plan = plan_section_drop(src, 3, 0, true).unwrap();
        let mut next = src.to_owned();
        next.replace_range(plan.edit.range, &plan.edit.text);
        assert_eq!(next, "### Last\n\n### Target\nfirst");
        assert_eq!(plan.row, 0);
    }
}
