use crate::{FormatEdit, Result, properties, templates};
use pulldown_cmark::{Event, Parser, Tag};
use std::{collections::BTreeSet, ops::Range, sync::LazyLock};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineStyle {
    ClearHeading,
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
            r"^([ \t]*)((?:>[ \t]*)*)(#{1,6}(?:[ \t]|$)|(?:[-+*]|[0-9]{1,9}[.)])(?:[ \t]+|$))?(\[[^]\n]\](?:[ \t]|$))?"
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

/// Keep the underline for levels 1 and 2. Level zero removes the
/// heading. Preserve row numbers and the original final newline.
pub(super) fn setext_changes(
    src: &str,
    offsets: &[usize],
    heading: &crate::Heading,
    level: usize,
    changes: &mut Vec<(Range<usize>, String)>,
) -> Result<()> {
    let row = heading.underline.ok_or("Нет подчёркивания заголовка")?;
    let start = offsets[row];
    let end = offsets.get(row + 1).copied().unwrap_or(src.len());
    let raw = src[start..end].trim_end_matches(['\r', '\n']);
    let trimmed = raw.trim_start_matches(' ');
    let marker = trimmed.trim_end_matches([' ', '\t']);
    let expected = if heading.level == 1 { '=' } else { '-' };
    if marker.is_empty() || !marker.chars().all(|c| c == expected) {
        return Err("Не удалось однозначно определить подчёркивание".into());
    }
    if matches!(level, 1 | 2) {
        let at = start + raw.len() - trimmed.len();
        let symbol = if level == 1 { "=" } else { "-" };
        changes.push((at..at + marker.len(), symbol.repeat(marker.len())));
        return Ok(());
    }
    let title = offsets[heading.row];
    let line = &src[title..start];
    if level > 2 {
        if row != heading.row + 1 {
            return Err("Для уровня 3–6 сначала объедините строки заголовка".into());
        }
        let insert = title + line.len() - line.trim_start_matches(' ').len();
        changes.push((insert..insert, format!("{} ", "#".repeat(level))));
    }
    let remove_from = if start + raw.len() == src.len() {
        title + line.trim_end_matches(['\r', '\n']).len()
    } else {
        start
    };
    changes.push((remove_from..start + raw.len(), String::new()));
    Ok(())
}

/// Remove only Markdown delimiters. A trailing hash in C# or an escaped
/// hash belongs to the title. Keep edits separate so cursors inside it
/// retain their original UTF-8 positions and selection direction.
fn strip_atx(
    line: &str,
    start: usize,
    level: usize,
    replacement: String,
    changes: &mut Vec<(Range<usize>, String)>,
) -> Result<()> {
    let line = line.trim_end_matches(['\r', '\n']);
    let (actual, _) = crate::references::heading(line).ok_or("Не найден маркер заголовка")?;
    if level != actual {
        return Err("Уровень заголовка изменился".into());
    }
    let rest = line[level..].trim_start_matches([' ', '\t']);
    let title_start = start + line.len() - rest.len();
    changes.push((start..title_start, replacement));
    let title = rest.trim_end_matches([' ', '\t']);
    let content = crate::references::atx_title(title);
    if content.len() < title.len() {
        changes.push((
            title_start + content.len()..title_start + title.len(),
            String::new(),
        ));
    }
    Ok(())
}

fn clear_headings(
    src: &str,
    offsets: &[usize],
    selected: &BTreeSet<usize>,
    selections: &[(Range<usize>, bool)],
) -> Result<FormatEdit> {
    let headings = crate::outline(src);
    let mut changes = Vec::new();
    let mut retained = Vec::new();
    for h in &headings {
        let last = h.underline.unwrap_or(h.row);
        if selected.range(h.row..=last).next().is_none() {
            retained.push(h);
            continue;
        }
        if h.underline.is_some() {
            setext_changes(src, offsets, h, 0, &mut changes)?;
        } else {
            let from = offsets[h.row];
            let end = offsets.get(h.row + 1).copied().unwrap_or(src.len());
            let line = src[from..end].trim_start_matches(' ');
            strip_atx(line, end - line.len(), h.level, String::new(), &mut changes)?;
        }
    }
    if changes.is_empty() {
        return Err("В выделении нет заголовков оглавления".into());
    }
    let edit = apply_prefixes(src, selections, changes, true)?;
    if !edit.body_only(src) {
        return Err("Правка затрагивает свойства заметки".into());
    }
    // A former heading can join an adjacent Setext title, become a new
    // heading, or open a fence that absorbs later sections.
    let mut next = src.to_owned();
    next.replace_range(edit.range.clone(), &edit.text);
    let after = crate::outline(&next);
    if retained.len() != after.len()
        || retained.iter().zip(&after).any(|(old, new)| {
            old.row != new.row
                || old.underline != new.underline
                || old.level != new.level
                || old.title != new.title
                || old.source_title != new.source_title
        })
    {
        return Err(
            "Снятие оформления изменит другие заголовки. Проверьте разделители абзацев".into(),
        );
    }
    Ok(edit)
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
    if style == LineStyle::ClearHeading {
        return clear_headings(src, &offsets, &selected, selections);
    }
    let body = properties::body(src);
    let base = src.len() - body.len();
    let mut blocked = BTreeSet::new();
    // Comments are masked by outline(), so the unmasked scan can miss a
    // heading in their presence. Otherwise avoid an extra outline pass
    // when the selection contains only ordinary lines.
    let mut possible_setext = body.contains("%%");
    for (event, span) in Parser::new(body).into_offset_iter() {
        let lo = line_at(base + span.start);
        let hi = line_at(base + span.end.saturating_sub(1));
        match event {
            Event::Start(Tag::Heading { .. }) if lo < hi => {
                possible_setext |= selected.range(lo..=hi).next().is_some();
            }
            Event::Start(Tag::CodeBlock(_)) => blocked.extend(lo..=hi),
            Event::Code(_) if lo < hi => blocked.extend(lo..=hi),
            _ => {}
        }
    }
    let multiple = selected.len() > 1;
    let line = |row: usize| {
        src[offsets[row]..offsets.get(row + 1).copied().unwrap_or(src.len())]
            .trim_end_matches(['\r', '\n'])
    };
    let mut layout = if matches!(
        style,
        LineStyle::Bullet | LineStyle::Numbered | LineStyle::Task
    ) {
        if selected.iter().any(|row| blocked.contains(row)) {
            return Err("Выделение затрагивает блок кода".into());
        }
        Some(crate::list_edit::conversion::Layout::new(
            src,
            base,
            &offsets,
            &mut selected,
            line,
        )?)
    } else {
        None
    };
    let mut setext = Vec::new();
    if matches!(
        style,
        LineStyle::H1
            | LineStyle::H2
            | LineStyle::H3
            | LineStyle::H4
            | LineStyle::H5
            | LineStyle::H6
    ) && possible_setext
    {
        for h in crate::outline(src) {
            let Some(end) = h.underline else { continue };
            if selected.range(h.row..=end).next().is_none() {
                continue;
            }
            if blocked.range(h.row..=end).next().is_some() {
                return Err("Выделение затрагивает блок кода".into());
            }
            for row in h.row..=end {
                selected.remove(&row);
            }
            setext.push(h);
        }
    }
    let mut rows = Vec::new();
    for &i in &selected {
        let start = offsets[i];
        let end = offsets.get(i + 1).map_or(src.len(), |p| p - 1);
        let text = src[start..end]
            .strip_suffix('\r')
            .unwrap_or(&src[start..end]);
        if multiple && text.trim().is_empty() {
            continue;
        }
        if blocked.contains(&i) {
            return Err("Выделение затрагивает блок кода".into());
        }
        rows.push(Row::parse(i, start, text));
    }
    if rows.is_empty() && setext.is_empty() {
        return Err("Нет строк для оформления".into());
    }
    let remove = rows.iter().all(|r| r.matches(style))
        && (setext.is_empty() || setext.iter().all(|h| h.level == style.heading().len()));
    let mut changes = Vec::new();
    for heading in &setext {
        let level = if remove { 0 } else { style.heading().len() };
        setext_changes(src, &offsets, heading, level, &mut changes)?;
    }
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
                    let depth = src[row.start..pos].matches('>').count();
                    let count = layout
                        .as_mut()
                        .ok_or("Нет структуры списка")?
                        .number(row.number, depth);
                    format!("{count}. ")
                }
                LineStyle::Bullet => "- ".into(),
                _ => format!("{} ", style.heading()),
            }
        };
        if let Some(layout) = &mut layout
            && let Some(change) = layout.change_marker(row.number, row.start, &prefix, line)
        {
            changes.push(change);
        } else if row.marker.starts_with('#') {
            let level = row.marker.trim_end().len();
            if remove || matches!(style, LineStyle::Bullet | LineStyle::Numbered) {
                let end = offsets.get(row.number + 1).copied().unwrap_or(src.len());
                strip_atx(&src[pos..end], pos, level, prefix, &mut changes)?;
            } else {
                // A level change should only replace the opening hash run.
                // Keep tabs, extra spaces, empty titles and closing hashes.
                changes.push((pos..pos + level, style.heading().to_owned()));
            }
        } else {
            changes.push((pos..marker_end, prefix));
        }
    }
    if let Some(mut layout) = layout {
        layout.finish(&offsets, line, &mut changes)?;
        let edit = apply_prefixes(src, selections, changes, first == 0 && remove)?;
        if !edit.body_only(src) {
            return Err("Правка затрагивает свойства заметки".into());
        }
        layout.validate(src, &edit)?;
        return Ok(edit);
    }
    if setext.is_empty() {
        return apply_prefixes(src, selections, changes, first == 0 && remove);
    }
    changes.sort_by_key(|(r, _)| r.start);
    let edit = apply_prefixes(src, selections, changes, first == 0 && remove)?;
    if !edit.body_only(src) {
        return Err("Правка затрагивает свойства заметки".into());
    }
    let mut updated = src.to_owned();
    updated.replace_range(edit.range.clone(), &edit.text);
    let parsed = crate::outline(&updated);
    let level = style.heading().len();
    for old in setext {
        let index = parsed.partition_point(|h| h.row < old.row);
        let next = parsed.get(index).filter(|h| h.row == old.row);
        let valid = if remove {
            next.is_none()
        } else {
            next.is_some_and(|h| {
                h.level == level
                    && h.title == old.title
                    && h.source_title == old.source_title
                    && h.underline == old.underline.filter(|_| level <= 2)
            })
        };
        if !valid {
            return Err("После изменения нарушается разметка заголовка".into());
        }
    }
    Ok(edit)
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
