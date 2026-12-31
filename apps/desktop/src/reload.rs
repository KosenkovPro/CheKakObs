use super::{Context, EditorState, Window};
use gpui_component::input::Rope;
use ropey::LineType;
use std::ops::Range;

// Multiple replacements may leave complete lines intact between edits.
// Only trust unique, ordered matches. Never guess which duplicate to select.
struct Anchor {
    source: Range<usize>,
    target: usize,
}

fn anchors(old: &str, new: &str, prefix: usize, tail: usize) -> Vec<Anchor> {
    use std::collections::HashMap;
    let end = new.len() - (old.len() - tail);
    let left = &old[prefix..tail];
    let right = &new[prefix..end];
    let inline = !left.contains('\n') && !right.contains('\n');
    if inline {
        // Keep the UI-side fallback bounded even for minified documents.
        if left.len().max(right.len()) > 32 * 1024 {
            return vec![];
        }
    } else {
        let lines = |text: &str| text.bytes().filter(|&c| c == b'\n').take(32_769).count();
        if !matches!(lines(left), 2..=32_768) || !matches!(lines(right), 2..=32_768) {
            return vec![];
        }
    }
    fn unique(text: &str, span: Range<usize>, inline: bool) -> HashMap<&str, Option<usize>> {
        let mut map = HashMap::new();
        let mut add = |part, at| {
            map.entry(part)
                .and_modify(|p| *p = None)
                .or_insert(Some(at));
        };
        let mut at = span.start;
        if inline {
            // Exclude partial words at the two edit boundaries. Splitting
            // only on whitespace keeps Markdown punctuation with its token.
            let mut rest = &text[span];
            for word in rest.split_whitespace() {
                let skip = rest.len() - rest.trim_start().len();
                at += skip;
                rest = &rest[skip + word.len()..];
                if (at == 0 || text[..at].ends_with(char::is_whitespace))
                    && (at + word.len() == text.len()
                        || text[at + word.len()..].starts_with(char::is_whitespace))
                {
                    add(word, at);
                }
                at += word.len();
            }
        } else {
            for line in text[span].split_inclusive('\n') {
                if (at == 0 || text.as_bytes()[at - 1] == b'\n')
                    && line.ends_with('\n')
                    && !line.trim().is_empty()
                {
                    add(line, at);
                }
                at += line.len();
            }
        }
        map
    }
    let before = unique(old, prefix..tail, inline);
    let after = unique(new, prefix..end, inline);
    let mut matched: Vec<_> = before
        .into_iter()
        .filter_map(|(line, at)| {
            let start = at?;
            let target = (*after.get(line)?)?;
            Some(Anchor {
                source: start..start + line.len(),
                target,
            })
        })
        .collect();
    matched.sort_unstable_by_key(|a| a.source.start);
    if matched.windows(2).any(|w| w[0].target >= w[1].target) {
        return vec![];
    }
    let mut spans: Vec<Anchor> = vec![];
    for a in matched {
        if let Some(last) = spans.last_mut()
            // Equal bytes bounded by two ordered, unique anchors also
            // identify whitespace and repeated words/lines unambiguously.
            && old[last.source.end..a.source.start] == new[last.target + last.source.len()..a.target]
        {
            last.source.end = a.source.end;
        } else {
            spans.push(a);
        }
    }
    spans
}

#[cfg(test)]
fn remap(old: &str, new: &str, ranges: &mut Vec<(Range<usize>, bool)>) {
    remap_view(old, new, ranges, None);
}

pub(super) struct Mapping {
    prefix: usize,
    tail: usize,
    middle: Option<Vec<Anchor>>,
}

impl Mapping {
    fn new(old: &str, new: &str) -> Self {
        let prefix = old
            .bytes()
            .zip(new.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let prefix = old.floor_char_boundary(prefix);
        let suffix = old[prefix..]
            .bytes()
            .rev()
            .zip(new[prefix..].bytes().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let tail = old.ceil_char_boundary(old.len() - suffix);
        Self {
            prefix,
            tail,
            middle: None,
        }
    }

    // Only the text is frozen on the worker. The user can keep scrolling
    // and selecting until the UI installs the verified revision.
    pub(super) fn prepare(old: &str, new: &str) -> Self {
        let mut map = Self::new(old, new);
        map.middle = Some(anchors(old, new, map.prefix, map.tail));
        map
    }

    // Return the unchanged range, or the fallback caret for an edited span.
    fn intact(&mut self, old: &str, new: &str, r: Range<usize>) -> Result<Range<usize>, usize> {
        if r.end <= self.prefix {
            return Ok(r);
        }
        if r.start >= self.tail {
            let shift = |p| new.len() - (old.len() - p);
            return Ok(shift(r.start)..shift(r.end));
        }
        let spans = self
            .middle
            .get_or_insert_with(|| anchors(old, new, self.prefix, self.tail));
        let i = spans.partition_point(|a| a.source.start <= r.start);
        let a = &spans[i.checked_sub(1).ok_or(self.prefix)?];
        let start = a.target + (r.start - a.source.start).min(a.source.len());
        if r.start < a.source.end && r.end <= a.source.end {
            Ok(start..start + r.len())
        } else {
            Err(start)
        }
    }
}

pub(super) fn remap_view(
    old: &str,
    new: &str,
    ranges: &mut Vec<(Range<usize>, bool)>,
    anchor: Option<(usize, u16)>,
) -> Option<(usize, u16)> {
    apply_mapping(&mut Mapping::new(old, new), old, new, ranges, anchor)
}

struct WholeLines<'a> {
    before: &'a Rope,
    after: &'a Rope,
    old: &'a str,
    new: &'a str,
    map: &'a mut Mapping,
    old_count: usize,
    new_count: usize,
}

impl<'a> WholeLines<'a> {
    fn new(
        before: &'a Rope,
        after: &'a Rope,
        old: &'a str,
        new: &'a str,
        map: &'a mut Mapping,
    ) -> Self {
        Self {
            before,
            after,
            old,
            new,
            map,
            old_count: before.byte_to_line_idx(before.len(), LineType::LF) + 1,
            new_count: after.byte_to_line_idx(after.len(), LineType::LF) + 1,
        }
    }

    // A shifted substring inside a different line isn't the same block.
    // The exclusive end can be one past the final (possibly empty) line.
    fn translate(&mut self, start: usize, end: usize) -> Option<(usize, usize)> {
        if start >= end || end > self.old_count {
            return None;
        }
        let boundary = |text: &Rope, row, count| {
            if row == count {
                text.len()
            } else {
                text.line_to_byte_idx(row, LineType::LF)
            }
        };
        let left = boundary(self.before, start, self.old_count);
        let right = boundary(self.before, end, self.old_count);
        let span = self.map.intact(self.old, self.new, left..right).ok()?;
        let first = self.after.byte_to_line_idx(span.start, LineType::LF);
        let last = first + (end - start);
        (last <= self.new_count
            && boundary(self.after, first, self.new_count) == span.start
            && boundary(self.after, last, self.new_count) == span.end)
            .then_some((first, last))
    }

    fn folds(&mut self, saved: vault::EditorFolds) -> Option<vault::EditorFolds> {
        if saved.ranges.is_empty()
            || !saved.valid()
            || saved.digest != vault::outline_digest(self.old)
        {
            return None;
        }
        let ranges: Vec<_> = saved
            .ranges
            .into_iter()
            .filter_map(|(a, b, closed)| {
                let (first, last) = self.translate(a as usize, b as usize)?;
                Some((
                    u32::try_from(first).ok()?,
                    u32::try_from(last).ok()?,
                    closed,
                ))
            })
            .collect();
        if ranges.is_empty() {
            return None;
        }
        // The editor still checks the candidate boundaries after parsing,
        // including delayed indent candidates and suppressed heading rows.
        let result = vault::EditorFolds {
            digest: vault::outline_digest(self.new),
            ranges,
        };
        result.valid().then_some(result)
    }

    fn keeps_selection(&mut self, ranges: &[(Range<usize>, bool)]) -> bool {
        let [(span, _)] = ranges else { return false };
        if span.is_empty() {
            return false;
        }
        let first = self.before.byte_to_line_idx(span.start, LineType::LF);
        let last = self.before.byte_to_line_idx(span.end, LineType::LF);
        self.translate(first, last + 1).is_some()
    }
}

pub(super) fn mirror_mapping(
    before: &Rope,
    after: &Rope,
    old: &str,
    new: &str,
    saved: Option<vault::EditorFolds>,
) -> (Mapping, Option<vault::EditorFolds>) {
    let mut map = Mapping::new(old, new);
    let folds = saved.and_then(|s| WholeLines::new(before, after, old, new, &mut map).folds(s));
    (map, folds)
}

// Both modes of a hidden pane refer to the same pair of source revisions.
// Share the (lazy) match table but keep each mode's own clipping units.
pub(super) fn remap_hidden(
    before: &Rope,
    after: &Rope,
    old: &str,
    new: &str,
    ranges: &mut Vec<(Range<usize>, bool)>,
    view: &mut vault::View,
) {
    let mut map = Mapping::new(old, new);
    let mut lines = WholeLines::new(before, after, old, new, &mut map);
    view.editor_folds = view
        .editor_folds
        .take()
        .and_then(|saved| lines.folds(saved));
    if view.table_anchor_right.is_some() && !lines.keeps_selection(ranges) {
        view.table_anchor_right = None;
    }
    view.scroll_anchor = apply_mapping(&mut map, old, new, ranges, view.scroll_anchor);
    view.block_scroll &= view.scroll_anchor.is_some();
    view.reading_anchor = view.reading_anchor.and_then(|(at, clipped)| {
        let (byte, _) = apply_mapping(&mut map, old, new, &mut vec![], Some((at, 0)))?;
        Some((byte, clipped))
    });
}

fn apply_mapping(
    mapping: &mut Mapping,
    old: &str,
    new: &str,
    ranges: &mut Vec<(Range<usize>, bool)>,
    anchor: Option<(usize, u16)>,
) -> Option<(usize, u16)> {
    // Track one complete scalar, not an empty caret. An insertion precisely at
    // the boundary should carry the viewport along with the original content.
    let clipped = anchor.and_then(|(at, part)| {
        let c = old.get(at..)?.chars().next()?;
        ranges.push((at..at + c.len_utf8(), false));
        Some(part)
    });
    for (r, reversed) in ranges.iter_mut() {
        *r = mapping.intact(old, new, r.clone()).unwrap_or_else(|at| {
            *reversed = false;
            at..at
        });
    }
    let anchor = clipped.and_then(|part| {
        let (r, _) = ranges.pop()?;
        (!r.is_empty()).then_some((r.start, part))
    });
    ranges.dedup_by(|a, b| a.0 == b.0);
    anchor
}

pub(super) fn replace_edit(
    e: &mut EditorState,
    old: &str,
    new: &str,
    range: Option<std::ops::Range<usize>>,
    w: &mut Window,
    cx: &mut Context<EditorState>,
) {
    // Only record an undo step when the saved edit is confined to this mention.
    let edit = range.and_then(|r| {
        old.get(r.clone())?;
        let text = new
            .strip_prefix(&old[..r.start])?
            .strip_suffix(&old[r.end..])?;
        Some((r, text))
    });
    let Some((range, text)) = edit.filter(|_| e.is_editable() && e.value().as_ref() == old) else {
        return replace(e, old, new, w, cx);
    };
    let mut selections = e.selections();
    let scroll = e.requested_scroll_offset();
    let (anchor, block) = e.saved_viewport_anchor();
    let anchor = remap_view(old, new, &mut selections, anchor);
    if !e.replace_exact_edit(range, text.to_owned(), w, cx) || e.value().as_ref() != new {
        e.set_value(new.to_owned(), w, cx);
    }
    e.set_selections(selections, cx);
    e.restore_saved_viewport(scroll, anchor, block, cx);
}

pub(super) fn replace(
    e: &mut EditorState,
    old: &str,
    new: &str,
    w: &mut Window,
    cx: &mut Context<EditorState>,
) {
    replace_with_map(e, None, old, new, w, cx)
}

pub(super) fn replace_with_map(
    e: &mut EditorState,
    mapping: Option<Mapping>,
    old: &str,
    new: &str,
    w: &mut Window,
    cx: &mut Context<EditorState>,
) {
    let mut selections = e.selections();
    let scroll = e.requested_scroll_offset();
    let (anchor, block) = e.saved_viewport_anchor();
    let mut map = mapping.unwrap_or_else(|| Mapping::new(old, new));
    let anchor = apply_mapping(&mut map, old, new, &mut selections, anchor);
    e.set_value(new.to_owned(), w, cx);
    e.set_selections(selections, cx);
    e.restore_saved_viewport(scroll, anchor, block, cx);
}

#[test]
fn reload_preserves_only_intact_ranges() {
    let mut sel = vec![(0..2, true), (2..6, false), (6..8, true)];
    remap("Я🧭Б", "ЯёБ", &mut sel);
    assert_eq!(sel, [(0..2, true), (2..2, false), (4..6, true)]);
    let mut sel = vec![(2..2, false)];
    remap("Я", "Я ещё", &mut sel);
    assert_eq!(sel, [(2..2, false)]);
    remap("Я ещё", "🧭Я ещё", &mut sel);
    assert_eq!(sel, [(6..6, false)]);
    let mut sel = vec![(0..2, true), (2..4, false)];
    remap("аб", "ав", &mut sel);
    assert_eq!(sel, [(0..2, true), (2..2, false)]);
    remap("ав", "", &mut sel);
    assert_eq!(sel, [(0..0, false)]);
}

#[test]
fn keep_intact_lines_between_edits_and_undo() {
    let old = "до\nЯ🧭Б\nстрока\nконец";
    let new = "длиннее\nЯ🧭Б\nстрока\nфинал";
    let selected = |s: &str| {
        let start = s.find('🧭').unwrap();
        let cursor = s.find("ока").unwrap();
        vec![(start..start + 4, true), (cursor..cursor, false)]
    };
    let mut ranges = selected(old);
    remap(old, new, &mut ranges);
    assert_eq!(ranges, selected(new));
    remap(new, old, &mut ranges);
    assert_eq!(ranges, selected(old));
    let mut block = vec![(old.find('Б').unwrap()..old.find("ока").unwrap(), true)];
    remap(old, new, &mut block);
    assert_eq!(&new[block[0].0.clone()], "Б\nстр");
    assert!(block[0].1);
}

#[test]
fn avoid_ambiguous_or_reordered_middle_lines() {
    for (old, new) in [
        ("x\nя\nя\nz", "a\nя\nb"),
        ("x\nя\nz", "a\nя\nя\nb"),
        ("x\nя\nты\nz", "a\nты\nя\nb"),
        ("x\nя\nz", "a\nдругая\nb"),
        ("x\nя\nz", "a\nя! \nb"),
    ] {
        let mut ranges = vec![(2..4, true)];
        remap(old, new, &mut ranges);
        assert_eq!(ranges, [(0..0, false)]);
    }
}

#[test]
fn scroll_follows_text_at_insertion_and_drops_deleted_or_invalid_anchors() {
    let old = "до\n🧭 курс\nпосле";
    let at = old.find('🧭').unwrap();
    let next = old.replace("🧭", "новое\n🧭");
    let shifted = next.find('🧭').unwrap();
    let mut caret = vec![(at..at, false)];
    assert_eq!(
        remap_view(old, &next, &mut caret, Some((at, 1390))),
        Some((shifted, 1390))
    );
    assert_eq!(caret, [(at..at, false)]);
    assert_eq!(
        remap_view(&next, old, &mut caret, Some((shifted, 1390))),
        Some((at, 1390))
    );
    assert_eq!(
        remap_view(old, "до\nпосле", &mut caret, Some((at, 1390))),
        None
    );
    for invalid in [at + 1, old.len(), usize::MAX] {
        assert_eq!(remap_view(old, &next, &mut caret, Some((invalid, 0))), None);
        assert_eq!(caret, [(at..at, false)]);
    }
}
