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

fn label(line: &str) -> String {
    line.strip_suffix('\n')
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{line}  ⟨нет перевода строки⟩"))
}

// All edits in the group use the same original coordinate system.
// Inserts at the same gap conflict. Inserts on a replacement boundary
// are kept with that replacement to avoid joining unterminated lines.
pub fn three_way(base: &str, disk: &str, local: &str) -> Comparison {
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
