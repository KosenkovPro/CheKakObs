//! Read-only change navigation. Offsets refer to untouched UTF-8 revisions.
use similar::{ChangeTag, TextDiff};
use std::{ops::Range, time::Duration};

#[derive(Debug)]
pub struct ChangeRegion {
    pub before: Range<usize>,
    pub after: Range<usize>,
    pub before_line: usize,
    pub after_line: usize,
}

impl ChangeRegion {
    fn trim(&mut self, before: &str, after: &str) {
        let a = &before[self.before.clone()];
        let b = &after[self.after.clone()];
        let prefix: usize = a
            .chars()
            .zip(b.chars())
            .take_while(|(x, y)| x == y)
            .map(|(x, _)| x.len_utf8())
            .sum();
        let suffix: usize = a[prefix..]
            .chars()
            .rev()
            .zip(b[prefix..].chars().rev())
            .take_while(|(x, y)| x == y)
            .map(|(x, _)| x.len_utf8())
            .sum();
        let lines = a[..prefix].bytes().filter(|&b| b == b'\n').count();
        self.before_line += lines;
        self.after_line += lines;
        self.before.start += prefix;
        self.after.start += prefix;
        self.before.end -= suffix;
        self.after.end -= suffix;
    }
}

/// Keep adjacent changed lines together. Never discard changes when there
/// are too many lines for the diff engine: show one complete replacement.
pub fn change_regions(before: &str, after: &str) -> Vec<ChangeRegion> {
    if before == after {
        return Vec::new();
    }
    if before.is_empty()
        || after.is_empty()
        || [before, after]
            .iter()
            .any(|s| s.split_inclusive('\n').nth(200_000).is_some())
    {
        let mut region = ChangeRegion {
            before: 0..before.len(),
            after: 0..after.len(),
            before_line: 1,
            after_line: 1,
        };
        region.trim(before, after);
        return vec![region];
    }
    let mut regions = Vec::new();
    let (mut a, mut b, mut left, mut right) = (0, 0, 1, 1);
    let mut current: Option<ChangeRegion> = None;
    for change in TextDiff::configure()
        .timeout(Duration::from_millis(250))
        .diff_lines(before, after)
        .iter_all_changes()
    {
        let size = change.value().len();
        let lines = change.value().bytes().filter(|&b| b == b'\n').count();
        if change.tag() == ChangeTag::Equal {
            if let Some(region) = current.take() {
                regions.push(region)
            }
            a += size;
            b += size;
            left += lines;
            right += lines;
            continue;
        }
        let region = current.get_or_insert_with(|| ChangeRegion {
            before: a..a,
            after: b..b,
            before_line: left,
            after_line: right,
        });
        if change.tag() == ChangeTag::Delete {
            a += size;
            left += lines;
            region.before.end = a;
        } else {
            b += size;
            right += lines;
            region.after.end = b;
        }
    }
    regions.extend(current);
    for region in &mut regions {
        region.trim(before, after)
    }
    regions.retain(|r| !r.before.is_empty() || !r.after.is_empty());
    regions
}
