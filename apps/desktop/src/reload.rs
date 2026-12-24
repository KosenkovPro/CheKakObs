use super::{Context, EditorState, Window};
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
    let lines = |text: &str| text.bytes().filter(|&c| c == b'\n').take(32_769).count();
    if !matches!(lines(&old[prefix..tail]), 2..=32_768)
        || !matches!(lines(&new[prefix..end]), 2..=32_768)
    {
        return vec![];
    }
    fn unique(text: &str, span: Range<usize>) -> HashMap<&str, Option<usize>> {
        let mut map = HashMap::new();
        let mut at = span.start;
        for line in text[span].split_inclusive('\n') {
            if (at == 0 || text.as_bytes()[at - 1] == b'\n')
                && line.ends_with('\n')
                && !line.trim().is_empty()
            {
                map.entry(line)
                    .and_modify(|p| *p = None)
                    .or_insert(Some(at));
            }
            at += line.len();
        }
        map
    }
    let before = unique(old, prefix..tail);
    let after = unique(new, prefix..end);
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
            && last.source.end == a.source.start
            && last.target + last.source.len() == a.target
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

pub(super) fn remap_view(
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
    let mut middle = None;
    for (r, reversed) in ranges.iter_mut() {
        if r.end <= prefix {
            continue;
        }
        if r.start >= tail {
            let shift = |p| new.len() - (old.len() - p);
            *r = shift(r.start)..shift(r.end);
        } else {
            let spans = middle.get_or_insert_with(|| anchors(old, new, prefix, tail));
            let i = spans.partition_point(|a| a.source.start <= r.start);
            if let Some(a) = i.checked_sub(1).map(|idx| &spans[idx])
                && r.start < a.source.end
                && r.end <= a.source.end
            {
                let start = a.target + (r.start - a.source.start);
                *r = start..start + r.len();
            } else {
                let at = i.checked_sub(1).map_or(prefix, |idx| {
                    let a = &spans[idx];
                    a.target + (r.start - a.source.start).min(a.source.len())
                });
                *r = at..at;
                *reversed = false;
            }
        }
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
    let anchor = remap_view(old, new, &mut selections, e.viewport_anchor());
    e.set_selected_range(range, cx);
    e.replace(text.to_owned(), w, cx);
    if e.value().as_ref() != new {
        e.set_value(new.to_owned(), w, cx);
    }
    e.set_selections(selections, cx);
    e.restore_viewport(scroll, anchor, cx);
}

pub(super) fn replace(
    e: &mut EditorState,
    old: &str,
    new: &str,
    w: &mut Window,
    cx: &mut Context<EditorState>,
) {
    let mut selections = e.selections();
    let scroll = e.requested_scroll_offset();
    let anchor = remap_view(old, new, &mut selections, e.viewport_anchor());
    e.set_value(new.to_owned(), w, cx);
    e.set_selections(selections, cx);
    e.restore_viewport(scroll, anchor, cx);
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
