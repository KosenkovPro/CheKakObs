use super::{Block, ChangeTag, Comparison, Duration, Line, TextDiff};
use std::ops::Range;

struct Edit {
    base: Range<usize>,
    bytes: usize,
    disk: bool,
}

// Count bytes from the edit stream, never from rendered lines or context markers.
fn edits(base: &str, version: &str, disk: bool) -> Vec<Edit> {
    let mut changes = Vec::<Edit>::new();
    let mut at = 0;
    for change in TextDiff::configure()
        .timeout(Duration::from_millis(250))
        .diff_lines(base, version)
        .iter_all_changes()
    {
        let n = change.value().len();
        if change.tag() == ChangeTag::Equal {
            at += n;
            continue;
        }
        if changes.last().is_none_or(|e| e.base.end != at) {
            changes.push(Edit {
                base: at..at,
                bytes: 0,
                disk,
            });
        }
        let edit = changes.last_mut().unwrap();
        if change.tag() == ChangeTag::Delete {
            at += n;
            edit.base.end = at;
        } else {
            edit.bytes += n;
        }
    }
    changes
}

// Do not concatenate properties or offer this choice for an unclosed header.
fn body_start(text: &str) -> usize {
    if text
        .lines()
        .next()
        .is_some_and(|s| s.trim_start_matches('\u{feff}').trim() == "---")
    {
        crate::live::live_yaml_end(text).unwrap_or(text.len())
    } else {
        0
    }
}

// Model each side as one contiguous edit in the common ancestor. Use
// grapheme boundaries and reject ambiguous placement in a repeated run.
fn span<'a>(base: &str, version: &'a str) -> Option<(Range<usize>, &'a str)> {
    use unicode_segmentation::UnicodeSegmentation;
    let prefix = base
        .graphemes(true)
        .zip(version.graphemes(true))
        .take_while(|(a, b)| a == b)
        .map(|(s, _)| s.len())
        .sum::<usize>();
    let suffix = base
        .graphemes(true)
        .rev()
        .zip(version.graphemes(true).rev())
        .take_while(|(a, b)| a == b)
        .map(|(s, _)| s.len())
        .sum::<usize>();
    let replacement = version.get(prefix..version.len() - suffix)?;
    base.get(prefix..base.len() - suffix)?;
    Some((prefix..base.len() - suffix, replacement))
}

fn merge_line(base: &str, disk: &str, local: &str) -> Option<std::sync::Arc<String>> {
    // Limit the additional work on large or adversarial lines. Never
    // manufacture a missing final newline or resolve a deletion implicitly.
    let terminated = base.ends_with('\n');
    if [base, disk, local].iter().any(|s| {
        s.is_empty()
            || s.len() > 16 * 1024
            || s.ends_with('\n') != terminated
            || s.strip_suffix('\n').unwrap_or(s).contains(['\r', '\n'])
    }) {
        return None;
    }
    let mut first = span(base, disk)?;
    let mut last = span(base, local)?;
    if first.0.start > last.0.start {
        std::mem::swap(&mut first, &mut last);
    }
    let middle = base.get(first.0.end..last.0.start)?;
    if !middle.contains(char::is_whitespace) {
        return None;
    }
    let mut text = String::new();
    for piece in [
        &base[..first.0.start],
        first.1,
        middle,
        last.1,
        &base[last.0.end..],
    ] {
        text.push_str(piece);
    }
    Some(std::sync::Arc::new(text))
}

// Adjacent edits can occupy a single diff block. Offer a single reversible
// choice only when every row can be paired, without crossing a moved line.
fn merge_rows(base: &str, disk: &str, local: &str) -> Option<std::sync::Arc<String>> {
    if !base.strip_suffix('\n').unwrap_or(base).contains('\n') {
        return merge_line(base, disk, local);
    }
    let inputs = [base, disk, local];
    if inputs.iter().any(|s| {
        s.len() > 16 * 1024
            || s.contains('\r')
            || s.ends_with('\n') != base.ends_with('\n')
            || s.lines().take(129).count() > 128
    }) {
        return None;
    }
    let [old, left, right] = inputs.map(|s| s.split_inclusive('\n').collect::<Vec<_>>());
    if old.len() != left.len() || old.len() != right.len() {
        return None;
    }
    let mut positions = std::collections::HashMap::new();
    let mut result = String::new();
    for (i, ((a, b), c)) in old.into_iter().zip(left).zip(right).enumerate() {
        for line in [a, b, c] {
            let key = line.trim();
            if key.is_empty() || positions.insert(key, i).is_some_and(|prev| prev != i) {
                return None;
            }
        }
        if b == c || a == c {
            result.push_str(b);
        } else if a == b {
            result.push_str(c);
        } else {
            result.push_str(merge_line(a, b, c)?.as_str());
        }
    }
    Some(std::sync::Arc::new(result))
}

fn label(line: &str) -> String {
    line.strip_suffix('\n')
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{line}  ⟨нет перевода строки⟩"))
}

// All edits in the group use the same original coordinate system.
// Inserts at the same gap conflict. Inserts on a replacement boundary
// are kept with that replacement to avoid joining unterminated lines.
pub fn three_way(base: &str, disk: &str, local: &str) -> Comparison {
    let [base_body, disk_body, local_body] = [base, disk, local].map(body_start);
    let mut all = edits(base, disk, true);
    all.extend(edits(base, local, false));
    all.sort_by_key(|e| (e.base.start, e.base.end));
    let mut out = Comparison::default();
    let (mut original, mut d, mut l) = (0, 0, 0);
    let (mut left, mut right) = (1, 1);
    let mut pending = all.into_iter().peekable();
    while let Some(first) = pending.next() {
        let start = first.base.start;
        let mut end = first.base.end;
        let mut insert_end = first.base.is_empty();
        let mut delta = [0isize; 2];
        let mut edit = first;
        loop {
            delta[usize::from(edit.disk)] += edit.bytes as isize - edit.base.len() as isize;
            let Some(next) = pending.peek() else { break };
            if next.base.start > end
                || (next.base.start == end && !insert_end && !next.base.is_empty())
            {
                break;
            }
            edit = pending.next().unwrap();
            if edit.base.end >= end {
                end = edit.base.end;
                insert_end = edit.base.is_empty();
            }
        }
        let common = &base[original..start];
        let n = common.split_inclusive('\n').count();
        left += n;
        right += n;
        d += common.len();
        l += common.len();
        let de = (d + end - start).checked_add_signed(delta[1]).unwrap();
        let le = (l + end - start).checked_add_signed(delta[0]).unwrap();
        let a = &disk[d..de];
        let b = &local[l..le];
        let old = &base[start..end];
        if a == b {
            let count = a.split_inclusive('\n').count();
            left += count;
            right += count;
        } else {
            if !out.lines.is_empty() && n > 2 {
                out.lines.push(Line {
                    left: None,
                    right: None,
                    text: "⋯".into(),
                    block: None,
                });
            }
            for (i, line) in common
                .split_inclusive('\n')
                .enumerate()
                .skip(n.saturating_sub(2))
            {
                out.lines.push(Line {
                    left: Some(left - n + i),
                    right: Some(right - n + i),
                    text: label(line),
                    block: None,
                });
            }
            let block = Some(out.blocks.len());
            std::sync::Arc::make_mut(&mut out.blocks).push(Block {
                concurrent_insert: start == end
                    && start >= base_body
                    && d >= disk_body
                    && l >= local_body
                    && a.ends_with('\n')
                    && b.ends_with('\n'),
                inline: if a != old
                    && b != old
                    && start >= base_body
                    && d >= disk_body
                    && l >= local_body
                {
                    merge_rows(old, a, b)
                } else {
                    None
                },
                combined: None,
                local: l..le,
                disk: std::sync::Arc::new(a.to_owned()),
                chosen: b == old,
                pending: a != old && b != old,
                initial: (b == old, a != old && b != old),
            });
            for line in a.split_inclusive('\n') {
                out.lines.push(Line {
                    left: Some(left),
                    right: None,
                    text: label(line),
                    block,
                });
                left += 1;
                out.removed += 1;
            }
            for line in b.split_inclusive('\n') {
                out.lines.push(Line {
                    left: None,
                    right: Some(right),
                    text: label(line),
                    block,
                });
                right += 1;
                out.added += 1;
            }
        }
        d = de;
        l = le;
        original = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_line_edits_are_explicit_and_keep_graphemes_and_final_newline() {
        use super::super::BlockChoice;
        let base = "header\nцвет красный и 👩‍💻 готова";
        let a = "header\nцвет синий и 👩‍💻 готова";
        let b = "header\nцвет красный и 👩‍🔬 готова";
        let expected = "header\nцвет синий и 👩‍🔬 готова";
        for (disk, local) in [(a, b), (b, a)] {
            let mut review = three_way(base, disk, local);
            assert!(review.can_merge_line(0));
            assert!(!review.can_combine(0));
            assert!(review.preview(local).is_none());
            assert!(review.choose(0, BlockChoice::Inline));
            let mut touched = Vec::new();
            let text = review
                .preview_plan()
                .render_tracked(local, || false, |r| touched.push(r))
                .unwrap();
            assert_eq!(text, expected);
            assert_eq!(touched, vec!["header\n".len()..expected.len()]);
            review.reset_block(0);
            assert_eq!(review.remaining(), 1);
            assert!(review.choose(0, BlockChoice::Disk));
            assert_eq!(review.preview(local).as_deref(), Some(disk));
        }
    }

    #[test]
    fn adjacent_inline_changes_are_reviewed_together() {
        let base = "one red apple\ntwo blue pears\nshared";
        let a = "ONE red apple\nTWO blue pears\nsame";
        let b = "one red APPLE\ntwo blue PEARS\nsame";
        for (disk, local) in [(a, b), (b, a)] {
            let mut review = three_way(base, disk, local);
            assert_eq!(review.remaining(), 1);
            let proposed = review.inline_preview(0).unwrap().to_owned();
            assert!(review.pending(0));
            assert!(review.preview(local).is_none());
            assert!(review.choose(0, super::super::BlockChoice::Inline));
            assert_eq!(review.preview(local).as_deref(), Some(proposed.as_str()));
            assert_eq!(
                review.preview(local).unwrap(),
                "ONE red APPLE\nTWO blue PEARS\nsame"
            );
        }
        assert!(merge_rows(base, a, "one red APPLE\nsame").is_none());
        assert!(merge_rows(base, a, "one red APPLE\ntwo blue PEARS\nsame\n").is_none());
        assert!(merge_rows("a\nb\n", "b\na\n", "b\na\n").is_none());
        assert!(merge_rows("a b\nc d\n", "A b\nC d\n", "a B\nX d\n").is_none());
    }

    #[test]
    fn unsafe_line_merges_are_unavailable() {
        for (base, disk, local) in [
            ("aa bb", "ab bb", "ac bb"),
            ("abcd", "Abcd", "abcD"),
            ("abc def\n", "Abc def", "abc Def\n"),
            ("aa bb", "aaa bb", "aa cc"),
            (
                "---\nx: aa bb\n---\nbody",
                "---\nx: ab bb\n---\nbody",
                "---\nx: aa bc\n---\nbody",
            ),
            ("a b\nc d\n", "e f\ng h\n", "i j\nk l\n"),
        ] {
            let mut review = three_way(base, disk, local);
            assert!(!review.can_merge_line(0));
            assert!(!review.choose(0, super::super::BlockChoice::Inline));
            assert_eq!(review.remaining(), 1);
        }
    }

    #[test]
    fn adjacent_and_shared_changes() {
        let mut m = three_way("A\nB\nC\nD\nE", "А\nB\nC\nD\n👋", "A\nБ\nC\nD\n👋");
        assert_eq!(m.remaining(), 0);
        assert_eq!(m.chosen(), 1);
        assert_eq!(m.preview("A\nБ\nC\nD\n👋").unwrap(), "А\nБ\nC\nD\n👋");
        m.toggle(0);
        assert_eq!(m.chosen(), 0);
    }
    #[test]
    fn overlap_requires_an_explicit_choice() {
        let mut m = three_way("A\nB\nC\nD\nE", "X\nC\nD\nZ", "A\nY\nD\nE");
        assert_eq!(m.remaining(), 1);
        assert_eq!(m.chosen(), 1);
        assert!(m.preview("A\nY\nD\nE").is_none());
        m.keep_local(0);
        assert_eq!(m.preview("A\nY\nD\nE").unwrap(), "A\nY\nD\nZ");
        m.toggle(0);
        assert_eq!(m.preview("A\nY\nD\nE").unwrap(), "X\nC\nD\nZ");
    }
    #[test]
    fn simultaneous_inserts_and_deletions() {
        for (base, disk, local) in [
            ("", "a", "b"),
            ("a\n", "a\nx\n", "a\ny\n"),
            ("a\nb\n", "b\n", "z\nb\n"),
            ("a\n", "a", "a\nb\n"),
        ] {
            let mut m = three_way(base, disk, local);
            assert_eq!(m.remaining(), 1);
            m.toggle(0);
            assert_eq!(m.preview(local).unwrap(), disk);
        }
        assert_eq!(three_way("", "ok", "ok").preview("ok").unwrap(), "ok");
    }
    #[test]
    fn simultaneous_full_lines_keep_both_and_track_only_disk_bytes() {
        use crate::comparison::BlockChoice::*;
        let local = "A\nмой\nB\nC\n";
        let mut m = three_way("A\nB\nC\n", "A\n[[их]]\nB\nконец\n", local);
        assert!(m.can_combine(0));
        assert_eq!(m.remaining(), 1);
        for (choice, expected) in [
            (LocalThenDisk, "A\nмой\n[[их]]\nB\nконец\n"),
            (DiskThenLocal, "A\n[[их]]\nмой\nB\nконец\n"),
        ] {
            assert!(m.choose(0, choice));
            let mut ranges = Vec::new();
            let text = m
                .preview_plan()
                .render_tracked(local, || false, |r| ranges.push(r))
                .unwrap();
            assert_eq!(text, expected);
            assert_eq!(&text[ranges[0].clone()], "[[их]]\n");
            assert_eq!(&text[ranges[1].clone()], "конец\n");
            assert_eq!(m.choice(0), Some(choice));
            m.reset_block(0);
            assert_eq!(m.remaining(), 1);
            assert!(m.preview(local).is_none());
        }
    }

    #[test]
    fn prohibit_combining_properties_replacements_and_partial_lines() {
        for (base, disk, local) in [
            ("---\n---\n", "---\na: 1\n---\n", "---\na: 2\n---\n"),
            ("---\n", "---\na: 1\n", "---\na: 2\n"),
            ("title\n", "other\n", "mine\n"),
            ("", "other\n", "mine"),
        ] {
            let mut m = three_way(base, disk, local);
            assert!(!m.choose(0, crate::comparison::BlockChoice::DiskThenLocal));
            assert_eq!(m.remaining(), 1);
        }
    }

    #[test]
    fn reconstruct_either_side_and_preserve_unilateral_edits() {
        let samples = [
            "",
            "x\n",
            "x\nx\n",
            "x\ny\n",
            "\n",
            "😀\n\n",
            "y\nx\nz",
            "z\nx\ny\n",
            "x",
            "y\nx\nx\n",
            "\r\n",
            "\r",
        ];
        for base in samples {
            for disk in samples {
                for local in samples {
                    let mut m = three_way(base, disk, local);
                    if base == local || disk == local {
                        assert_eq!(m.preview(local).unwrap(), disk);
                    }
                    if base == disk {
                        assert_eq!(m.preview(local).unwrap(), local);
                    }
                    for i in 0..m.blocks.len() {
                        if !m.from_disk(i) {
                            m.toggle(i)
                        }
                    }
                    assert_eq!(m.preview(local).unwrap(), disk);
                    for i in 0..m.blocks.len() {
                        m.toggle(i)
                    }
                    assert_eq!(m.preview(local).unwrap(), local);
                }
            }
        }
    }
}
