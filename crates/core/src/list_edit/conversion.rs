//! Plan list formatting against the original tree. Continuations belong to
//! their selected item, while each child list has an independent counter.
type ListCounters = BTreeMap<(Option<usize>, usize), (usize, usize, Option<usize>)>;

use super::*;
use crate::Result;

pub(crate) struct Layout<'a> {
    items: BTreeMap<usize, Item<'a>>,
    counters: ListCounters,
    previous: BTreeMap<usize, usize>,
    converted: Vec<Range<usize>>,
    shifts: columns::Shifts,
}

impl<'a> Layout<'a> {
    pub(crate) fn new(
        src: &'a str,
        base: usize,
        starts: &[usize],
        selected: &mut BTreeSet<usize>,
        line: impl Fn(usize) -> &'a str,
    ) -> Result<Self> {
        let parsed = structure(src, base, starts, &line).ok_or("Проверьте структуру списка")?;
        let items = parsed.items;
        let comments = if src[base..].contains("%%") {
            crate::delimiters::comments(&crate::references::mask_code(src), base)
        } else {
            Vec::new()
        };
        let mut covered = None;
        let mut hidden = false;
        selected.retain(|&row| {
            let at = starts[row];
            if comments
                .get(comments.partition_point(|r| r.end <= at))
                .is_some_and(|r| r.start < at + line(row).len().max(1))
            {
                hidden = true;
            }
            if let Some(item) = items.get(&row) {
                covered = Some(covered.unwrap_or(0).max(item.last));
                true
            } else {
                covered.is_none_or(|last| row > last)
            }
        });
        if hidden {
            return Err("Выделение затрагивает комментарий Markdown".into());
        }
        let mut last = BTreeMap::new();
        let mut previous = BTreeMap::new();
        for item in items.values() {
            if let Some(row) = last.insert(item.list, item.row) {
                previous.insert(item.row, row);
            }
        }
        Ok(Self {
            items,
            previous,
            counters: BTreeMap::new(),
            converted: Vec::new(),
            shifts: Default::default(),
        })
    }

    pub(crate) fn number(&mut self, row: usize, quote_depth: usize) -> usize {
        let item = self.items.get(&row);
        let key = (item.and_then(|i| i.parent), quote_depth);
        let n = self
            .counters
            .get(&key)
            .filter(|(last, _, header)| {
                *last + 1 == row || (header.is_some() && self.previous.get(&row) == header.as_ref())
            })
            .map_or(1, |(_, n, _)| n + 1);
        self.counters
            .insert(key, (item.map_or(row, |i| i.last), n, item.map(|i| i.row)));
        n
    }

    pub(crate) fn change_marker(
        &mut self,
        row: usize,
        start: usize,
        prefix: &str,
        line: impl Fn(usize) -> &'a str,
    ) -> Option<(Range<usize>, String)> {
        let item = self.items.get(&row)?;
        let at = item.marker_at(start);
        let marker = prefix.trim_end();
        if !marker.is_empty() && self.converted.last().is_none_or(|r| r.end <= row) {
            self.converted.push(row..item.last + 1);
        }
        self.shifts
            .add(item, row + 1..item.last + 1, marker.len(), line);
        // Keep the original marker padding, including tabs and multiple spaces.
        let end = at
            + item.marker.len()
            + if marker.is_empty() {
                item.space.len()
            } else {
                0
            };
        Some((at..end, marker.to_owned()))
    }

    pub(crate) fn finish(
        &mut self,
        starts: &[usize],
        line: impl Fn(usize) -> &'a str,
        changes: &mut Vec<(Range<usize>, String)>,
    ) -> Result<()> {
        std::mem::take(&mut self.shifts)
            .apply(starts, line, changes)
            .ok_or("Не удалось сохранить отступы списка")?;
        changes.sort_by_key(|(r, _)| (r.start, r.end));
        if changes.windows(2).any(|p| p[0].0.end > p[1].0.start) {
            return Err("Пересекающиеся отступы списка".into());
        }
        Ok(())
    }

    // A changed tab stop or a newly adjacent paragraph can silently detach
    // children. Validate the affected subtrees before touching the editor.
    pub(crate) fn validate(&self, src: &str, edit: &FormatEdit) -> Result<()> {
        if self.converted.is_empty() {
            return Ok(());
        }
        let mut next = src.to_owned();
        next.replace_range(edit.range.clone(), &edit.text);
        let starts: Vec<_> = std::iter::once(0)
            .chain(next.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let base = next.len() - properties::body(&next).len();
        let line = |row: usize| {
            next[starts[row]..starts.get(row + 1).copied().unwrap_or(next.len())]
                .trim_end_matches(['\r', '\n'])
        };
        let message = "Смена маркеров изменит структуру списка. Проверьте отступы";
        let after = structure(&next, base, &starts, line).ok_or(message)?;
        for range in &self.converted {
            let before = self.items.range(range.clone());
            let mut result = after.items.range(range.clone());
            for (row, old) in before {
                let (new_row, new) = result.next().ok_or(message)?;
                if row != new_row
                    || old.parent != new.parent
                    || old.task != new.task
                    || new.last < old.last
                {
                    return Err(message.into());
                }
            }
            if result.next().is_some() {
                return Err(message.into());
            }
        }
        Ok(())
    }
}
