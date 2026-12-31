use crate::{FormatEdit, Result, lines, list_edit::width, templates};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IndentAction {
    Increase,
    Decrease,
    ToTabs,
    ToSpaces,
}

/// Physical rows only. List descendants are handled by the separate list commands.
pub fn indent_lines(
    src: &str,
    selections: &[(Range<usize>, bool)],
    action: IndentAction,
    tab: usize,
    hard: bool,
) -> Result<FormatEdit> {
    use IndentAction::*;
    if !(1..=8).contains(&tab) || selections.is_empty() {
        return Err("Проверьте выделение и размер отступа".into());
    }
    let starts: Vec<_> = std::iter::once(0)
        .chain(src.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let row_at = |pos| starts.partition_point(|&s| s <= pos) - 1;
    let mut blocks = Vec::with_capacity(selections.len());
    for (r, _) in selections {
        src.get(r.clone()).ok_or("Недопустимое выделение")?;
        blocks.push((row_at(r.start), row_at(r.end - usize::from(!r.is_empty()))));
    }
    blocks.sort_unstable();
    templates::check_body_position(src, starts[blocks[0].0])?;
    let mut changes = Vec::new();
    let mut next = 0;
    for (first, last) in blocks {
        if next > last {
            continue;
        }
        for &at in &starts[first.max(next)..=last] {
            let prefix = &src[at..];
            let bytes = prefix
                .bytes()
                .take_while(|b| matches!(b, b' ' | b'\t'))
                .count();
            let raw = &prefix[..bytes];
            let (removed, replacement) = match action {
                Increase => (
                    0,
                    if hard {
                        "\t".to_owned()
                    } else {
                        " ".repeat(tab)
                    },
                ),
                Decrease => {
                    // A leading tab, including any spaces before its stop, consumes one level.
                    let bytes = raw
                        .bytes()
                        .take(tab)
                        .position(|b| b == b'\t')
                        .map_or(bytes.min(tab), |i| i + 1);
                    (bytes, String::new())
                }
                ToSpaces => (bytes, " ".repeat(width(raw, tab))),
                ToTabs => {
                    let columns = width(raw, tab);
                    (
                        bytes,
                        format!(
                            "{}{}",
                            "\t".repeat(columns / tab),
                            " ".repeat(columns % tab)
                        ),
                    )
                }
            };
            if raw[..removed] != replacement {
                changes.push((at..at + removed, replacement));
            }
        }
        next = last + 1;
    }
    if changes.is_empty() {
        return Ok(FormatEdit {
            range: 0..0,
            text: String::new(),
            selections: selections.to_vec(),
        });
    }
    // A conversion replaces the entire indentation. Preserve positions within
    // it by visual column, snapping to the beginning of a newly formed tab.
    let mut inside = Vec::new();
    if matches!(action, ToTabs | ToSpaces) {
        for (i, (r, _)) in selections.iter().enumerate() {
            for (end, pos) in [(false, r.start), (true, r.end)] {
                let at = starts[row_at(pos)];
                let Ok(k) = changes.binary_search_by_key(&at, |(range, _)| range.start) else {
                    continue;
                };
                let (range, replacement) = &changes[k];
                if pos >= range.end {
                    continue;
                }
                let columns = width(&src[at..pos], tab);
                let offset = if action == ToSpaces {
                    columns
                } else {
                    let tabs = replacement.bytes().take_while(|b| *b == b'\t').count();
                    (columns / tab).min(tabs) + columns.saturating_sub(tabs * tab)
                };
                // apply_prefixes maps the end of a nonempty selection at the
                // start of a row to the point before the replacement.
                if !end || r.is_empty() || pos != at {
                    inside.push((i, end, replacement.len() - offset));
                }
            }
        }
    }
    let mut edit = lines::apply_prefixes(src, selections, changes, false)?;
    for (i, end, delta) in inside {
        let r = &mut edit.selections[i].0;
        if end {
            r.end -= delta;
        } else {
            r.start -= delta;
        }
    }
    if !edit.body_only(src) {
        return Err("Изменение отступов затрагивает свойства заметки".into());
    }
    Ok(edit)
}
