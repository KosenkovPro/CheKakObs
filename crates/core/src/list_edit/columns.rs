//! Markdown continuation lines follow the item's content column, including
//! when a numeric marker crosses a power of ten. All offsets are pre-edit.
use super::*;

impl Item<'_> {
    pub(super) fn content_column(&self, marker_len: usize) -> usize {
        let quote = width(self.quote, 4);
        let start = quote + width_after(quote, self.indent);
        if marker_len == 0 {
            return start;
        }
        let marker_end = start + marker_len;
        let padding = width_after(marker_end, self.space);
        marker_end
            + if (1..=4).contains(&padding) {
                padding
            } else {
                1
            }
    }

    pub(super) fn continuation_shift(
        &self,
        marker_len: usize,
        raw: &str,
    ) -> Option<(usize, isize)> {
        let old = self.content_column(self.marker.len());
        let new = self.content_column(marker_len);
        if old == new {
            return None;
        }
        let rest = raw.strip_prefix(self.quote)?;
        let body = rest.trim_start_matches([' ', '\t']);
        if body.is_empty() {
            return None;
        }
        let at = raw.len() - body.len();
        // Leave lazy paragraph continuations alone.
        (width(&raw[..at], 4) >= old).then_some((at, new as isize - old as isize))
    }
}

fn width_after(start: usize, text: &str) -> usize {
    text.bytes().fold(start, |col, b| {
        col + if b == b'\t' { 4 - col % 4 } else { 1 }
    }) - start
}

// Preserve tabs outside the changed suffix. If the boundary crosses a tab
// stop, replace just that tab with the remaining spaces.
pub(super) fn shift(raw: &str, at: usize, delta: isize) -> Option<(Range<usize>, String)> {
    if delta >= 0 {
        return Some((at..at, " ".repeat(delta as usize)));
    }
    let target = width(&raw[..at], 4).checked_sub(delta.unsigned_abs())?;
    let mut col = 0;
    for (i, b) in raw[..at].bytes().enumerate() {
        let next = col + if b == b'\t' { 4 - col % 4 } else { 1 };
        if next > target {
            if !raw[i..at].bytes().all(|c| matches!(c, b' ' | b'\t')) {
                return None;
            }
            return Some((i..at, " ".repeat(target - col)));
        }
        col = next;
    }
    None
}

#[derive(Default)]
pub(super) struct Shifts(BTreeMap<(usize, usize), isize>);

impl Shifts {
    pub(super) fn add<'a>(
        &mut self,
        item: &Item,
        rows: Range<usize>,
        marker_len: usize,
        line: impl Fn(usize) -> &'a str,
    ) {
        if marker_len == item.marker.len() {
            return;
        }
        for row in rows {
            if let Some((at, delta)) = item.continuation_shift(marker_len, line(row)) {
                *self.0.entry((row, at)).or_default() += delta;
            }
        }
    }

    pub(super) fn adjust_generated(&self, item: &Item, value: &mut String) -> Option<()> {
        let at = item.marker_at(0);
        let Some(&delta) = self.0.get(&(item.row, at)) else {
            return Some(());
        };
        let prefix = value.trim_start_matches(['\r', '\n']);
        let lead = value.len() - prefix.len();
        let (r, padding) = shift(prefix, at, delta)?;
        value.replace_range(lead + r.start..lead + r.end, &padding);
        Some(())
    }

    pub(super) fn apply<'a>(
        self,
        starts: &[usize],
        line: impl Fn(usize) -> &'a str,
        changes: &mut Vec<(Range<usize>, String)>,
    ) -> Option<()> {
        if self.0.is_empty() {
            return Some(());
        }
        // An empty item exited with Enter already has its entire prefix
        // replaced by the parent prefix (or a bare quote).
        let replaced: BTreeSet<_> = changes
            .iter()
            .filter_map(|(r, _)| {
                let row = starts.binary_search(&r.start).ok()?;
                (r.len() == line(row).len() && !r.is_empty()).then_some(row)
            })
            .collect();
        for ((row, at), delta) in self.0 {
            if replaced.contains(&row) {
                continue;
            }
            if delta == 0 {
                continue;
            }
            let (r, text) = shift(line(row), at, delta)?;
            changes.push((starts[row] + r.start..starts[row] + r.end, text));
        }
        Some(())
    }
}
