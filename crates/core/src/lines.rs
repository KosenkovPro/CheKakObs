use crate::{FormatEdit, Result, properties, templates};
use pulldown_cmark::{Event, Parser, Tag};
use std::{collections::BTreeSet, ops::Range, sync::LazyLock};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineStyle {
    H1,
    H2,
    H3,
    H4,
    H5,
    H6,
    Bullet,
    Numbered,
    Quote,
    Task,
}

struct Row<'a> {
    number: usize,
    start: usize,
    indent: usize,
    quoted: usize,
    marker: &'a str,
    task: Option<&'a str>,
}

impl<'a> Row<'a> {
    fn parse(number: usize, start: usize, text: &'a str) -> Self {
        static PREFIX: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(
            r"^([ \t]*)((?:>[ \t]*)*)((?:#{1,6}|[-+*]|[0-9]{1,9}[.)])(?:[ \t]|$))?(\[[^]\n]\](?:[ \t]|$))?"
        ).unwrap()
        });
        let c = PREFIX.captures(text).unwrap();
        Self {
            number,
            start,
            indent: c[1].len(),
            quoted: c[2].len(),
            marker: c.get(3).map_or("", |m| m.as_str()),
            task: c.get(4).map(|m| m.as_str()),
        }
    }
    fn matches(&self, style: LineStyle) -> bool {
        match style {
            LineStyle::Quote => self.quoted != 0,
            LineStyle::Bullet => self.marker.starts_with(['-', '+', '*']),
            LineStyle::Numbered => self
                .marker
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_digit),
            LineStyle::Task => self.task.is_some(),
            _ => self.marker.trim_end() == style.heading(),
        }
    }
}

impl LineStyle {
    fn heading(self) -> &'static str {
        match self {
            Self::H1 => "#",
            Self::H2 => "##",
            Self::H3 => "###",
            Self::H4 => "####",
            Self::H5 => "#####",
            Self::H6 => "######",
            _ => unreachable!(),
        }
    }
}

pub fn format_lines(
    src: &str,
    selections: &[(Range<usize>, bool)],
    style: LineStyle,
) -> Result<FormatEdit> {
    let offsets: Vec<_> = std::iter::once(0)
        .chain(src.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let line_at = |pos| offsets.partition_point(|i| *i <= pos) - 1;
    let mut selected = BTreeSet::new();
    for (r, _) in selections {
        src.get(r.clone()).ok_or("Недопустимое выделение")?;
        // Ending a selection at the next line's start leaves that line alone.
        selected.extend(line_at(r.start)..=line_at(if r.is_empty() { r.start } else { r.end - 1 }));
    }
    let first = *selected.first().ok_or("Нет курсора")?;
    templates::check_body_position(src, offsets[first])?;
    let body = properties::body(src);
    let base = src.len() - body.len();
    let mut blocked = BTreeSet::new();
    for (event, span) in Parser::new(body).into_offset_iter() {
        let lo = line_at(base + span.start);
        let hi = line_at(base + span.end.saturating_sub(1));
        match event {
            Event::Start(Tag::CodeBlock(_)) => blocked.extend(lo..=hi),
            Event::Code(_) if lo < hi => blocked.extend(lo..=hi),
            _ => {}
        }
    }
    let mut rows = Vec::new();
    for &i in &selected {
        let start = offsets[i];
        let end = offsets.get(i + 1).map_or(src.len(), |p| p - 1);
        let text = &src[start..end];
        if selected.len() > 1 && text.trim().is_empty() {
            continue;
        }
        if blocked.contains(&i) {
            return Err("Выделение затрагивает блок кода".into());
        }
        rows.push(Row::parse(i, start, text));
    }
    if rows.is_empty() {
        return Err("Нет строк для оформления".into());
    }
    let remove = rows.iter().all(|r| r.matches(style));
    let mut changes = Vec::new();
    let mut last = None;
    let mut count = 0;
    for row in rows {
        let mut pos = row.start + row.indent;
        if style == LineStyle::Quote {
            if remove {
                let len = 1 + usize::from(src[pos + 1..].starts_with(' '));
                changes.push((pos..pos + len, String::new()));
            } else if row.quoted == 0 {
                changes.push((pos..pos, "> ".into()));
            }
            continue;
        }
        pos += row.quoted;
        let marker_end = pos + row.marker.len();
        if style == LineStyle::Task {
            let list = !row.marker.is_empty() && !row.marker.starts_with('#');
            if list && let Some(task) = row.task {
                let state = match task.trim_end() {
                    "[ ]" => "x",
                    "[X]" | "[x]" => " ",
                    _ => return Err("Неизвестный статус задачи".into()),
                };
                changes.push((marker_end + 1..marker_end + 2, state.into()));
            } else if list {
                let prefix = if row.marker.ends_with(char::is_whitespace) {
                    "[ ] "
                } else {
                    " [ ] "
                };
                changes.push((marker_end..marker_end, prefix.into()));
            } else {
                changes.push((pos..pos, "- [ ] ".into()));
            }
            continue;
        }
        // Do not discard an existing checkbox or change its status implicitly.
        if row.task.is_some()
            && !row.marker.is_empty()
            && !row.marker.starts_with('#')
            && (remove || !matches!(style, LineStyle::Numbered | LineStyle::Bullet))
        {
            return Err("Сначала уберите отметку задачи в исходнике".into());
        }
        let prefix = if remove {
            String::new()
        } else {
            match style {
                LineStyle::Numbered => {
                    if last != row.number.checked_sub(1) {
                        count = 0;
                    }
                    last = Some(row.number);
                    count += 1;
                    format!("{count}. ")
                }
                LineStyle::Bullet => "- ".into(),
                _ => format!("{} ", style.heading()),
            }
        };
        changes.push((pos..marker_end, prefix));
    }
    apply_prefixes(src, selections, changes, first == 0 && remove)
}

/// Apply ordered, disjoint Markdown marker edits as one undoable change.
pub(super) fn apply_prefixes(
    src: &str,
    selections: &[(Range<usize>, bool)],
    changes: Vec<(Range<usize>, String)>,
    check_frontmatter: bool,
) -> Result<FormatEdit> {
    let start = changes.first().ok_or("Нет изменений")?.0.start;
    let mut cursor = start;
    let mut text = String::new();
    let mut mapping = Vec::new();
    for (range, replacement) in changes {
        text.push_str(&src[cursor..range.start]);
        text.push_str(&replacement);
        cursor = range.end;
        mapping.push((range, text.len() + start));
    }
    if check_frontmatter {
        let line = src[..start]
            .chars()
            .chain(text.chars())
            .chain(src[cursor..].chars())
            .take_while(|c| *c != '\n')
            .collect::<String>();
        if line.trim_end() == "---" {
            return Err("Снятие оформления создаст границу свойств".into());
        }
    }
    let map = |pos: usize, end: bool| {
        let i = mapping.partition_point(|(r, _)| r.start < pos || (!end && r.start == pos));
        if i == 0 {
            return pos;
        }
        let (r, to) = &mapping[i - 1];
        to + pos.saturating_sub(r.end)
    };
    let selections = selections
        .iter()
        .map(|(r, rev)| (map(r.start, false)..map(r.end, !r.is_empty()), *rev))
        .collect();
    Ok(FormatEdit {
        range: start..cursor,
        text,
        selections,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use LineStyle::*;
    fn apply(src: &str, edit: &FormatEdit) -> String {
        let mut s = src.to_owned();
        s.replace_range(edit.range.clone(), &edit.text);
        s
    }
    fn all(src: &str, style: LineStyle) -> String {
        apply(
            src,
            &format_lines(src, &[(0..src.len(), true)], style).unwrap(),
        )
    }
    #[test]
    fn headings_quotes_and_lists() {
        assert_eq!(all("# A\nB\n", H2), "## A\n## B\n");
        assert_eq!(all("## A\n## B\n", H2), "A\nB\n");
        assert_eq!(all(" A\n B", Quote), " > A\n > B");
        assert_eq!(all("> > A\n> B", Quote), "> A\nB");
        assert_eq!(all("A\n- B\n\nC\n", Numbered), "1. A\n2. B\n\n1. C\n");
        assert_eq!(all("1. A\n2. B", Bullet), "- A\n- B");
        assert_eq!(all("> - A\n> + B", Bullet), "> A\n> B");
    }
    #[test]
    fn checkbox_and_custom_status() {
        assert_eq!(all("а\n- б\n> 1. в", Task), "- [ ] а\n- [ ] б\n> 1. [ ] в");
        assert_eq!(all("- [ ] а\n> 1. [X] б", Task), "- [x] а\n> 1. [ ] б");
        assert!(format_lines("- [?] а", &[(0..0, false)], Task).is_err());
        assert_eq!(all("", Task), "- [ ] ");
        assert_eq!(all("-", Task), "- [ ] ");
        assert!(format_lines("# ---\nслово", &[(0..0, false)], H1).is_err());
    }
    #[test]
    fn one_change_per_row_preserves_utf8_selections() {
        let src = "ёж\nзелёный\nмир";
        let e = format_lines(src, &[(5..9, true), (0..5, false), (9..9, false)], Numbered).unwrap();
        let output = apply(src, &e);
        assert_eq!(output, "1. ёж\n2. зелёный\nмир");
        assert_eq!(&output[e.selections[0].0.clone()], "зе");
        assert!(e.selections[0].1);
        assert_eq!(&output[e.selections[1].0.clone()], "ёж\n");
    }
    #[test]
    fn guard_whole_selection() {
        let src = "---\nid: 007\n---\nобычный\n~~~\nкод\n~~~";
        assert!(format_lines(src, &[(4..4, false)], Task).is_err());
        assert!(
            format_lines(
                src,
                &[(src.find("обычный").unwrap()..src.len(), false)],
                Quote
            )
            .is_err()
        );
        assert!(format_lines("`a\nb`", &[(3..3, false)], Bullet).is_err());
    }
}
