//! Markdown delimiters shared by source editing, Live Preview and reading.
use crate::{FormatEdit, Result, formatting, properties, references, templates};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag};
use std::{borrow::Cow, ops::Range};

fn escaped(src: &str, at: usize) -> bool {
    src[..at].bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1
}
// An escaped percent may be followed by a real delimiter, e.g. \%%%.
// Reading pairs complete spans. While typing, an unmatched opener also
// suppresses slash commands until the user finishes the comment.
pub(crate) fn comment_markers(visible: &str, base: usize) -> impl Iterator<Item = usize> + '_ {
    let mut cursor = base;
    std::iter::from_fn(move || {
        loop {
            let at = cursor + visible[cursor..].find("%%")?;
            if escaped(visible, at) {
                cursor = at + 1;
                continue;
            }
            cursor = at + 2;
            return Some(at);
        }
    })
}

pub(crate) fn comments(visible: &str, base: usize) -> Vec<Range<usize>> {
    let mut markers = comment_markers(visible, base);
    std::iter::from_fn(|| Some(markers.next()?..markers.next()? + 2)).collect()
}

/// Preserve both UTF-8 byte positions and physical line numbers.
pub(crate) fn project(src: &str) -> (Cow<'_, str>, Vec<Range<usize>>) {
    if !src.contains("%%") {
        return (Cow::Borrowed(src), vec![]);
    }
    let spans = comments(
        &references::mask_code(src),
        src.len() - properties::body(src).len(),
    );
    if spans.is_empty() {
        return (Cow::Borrowed(src), spans);
    }
    let mut bytes = src.as_bytes().to_vec();
    for span in &spans {
        let mut at = span.start;
        for part in src[span.clone()].split_inclusive('\n') {
            let len = part.trim_end_matches(['\r', '\n']).len();
            bytes[at..at + len].fill(b' ');
            // Four ASCII spaces at the start of a line would turn its
            // remaining prose into an indented CommonMark code block.
            if len >= 2
                && src.as_bytes()[at.saturating_sub(4)..at]
                    .iter()
                    .rev()
                    .take_while(|&&b| b != b'\n')
                    .all(|&b| b == b' ')
            {
                bytes[at..at + 2].copy_from_slice("\u{a0}".as_bytes());
            }
            at += part.len();
        }
    }
    (
        Cow::Owned(String::from_utf8(bytes).expect("complete comment ranges")),
        spans,
    )
}

fn touches(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}
fn protected(src: &str) -> Vec<Range<usize>> {
    let body = properties::body(src);
    let base = src.len() - body.len();
    Parser::new_ext(body, Options::ENABLE_MATH)
        .into_offset_iter()
        .filter_map(|(event, r)| {
            matches!(
                event,
                Event::Code(_)
                    | Event::Start(Tag::CodeBlock(_))
                    | Event::InlineMath(_)
                    | Event::DisplayMath(_)
            )
            .then_some(base + r.start..base + r.end)
        })
        .collect()
}
fn safe_result(src: &str, edit: FormatEdit) -> Result<FormatEdit> {
    if edit.range.start < src.find('\n').unwrap_or(src.len()).saturating_add(1) {
        let first = src[..edit.range.start]
            .chars()
            .chain(edit.text.chars())
            .chain(src[edit.range.end..].chars())
            .take_while(|&c| c != '\n')
            .collect::<String>();
        if first.trim_end() == "---" && src.lines().next() != Some("---") {
            return Err("Изменение создаст границу свойств".into());
        }
    }
    Ok(edit)
}
pub fn toggle_comments(src: &str, selections: &[(Range<usize>, bool)]) -> Result<FormatEdit> {
    let visible = references::mask_code(src);
    let spans = comments(&visible, src.len() - properties::body(src).len());
    let code = protected(src);
    let links: Vec<_> = crate::graph::visible_links(src, &visible)
        .map(|(r, _, _)| r)
        .collect();
    let mut edits = vec![];
    for (i, (r, _)) in selections.iter().enumerate() {
        let text = src.get(r.clone()).ok_or("Недопустимое выделение")?;
        templates::check_body_position(src, r.start)?;
        if let Some(span) = spans
            .iter()
            .find(|s| **s == *r || (s.start + 2 <= r.start && r.end <= s.end - 2))
        {
            let inner = span.start + 2..span.end - 2;
            let selected = if *span == *r {
                0..inner.len()
            } else {
                r.start - inner.start..r.end - inner.start
            };
            edits.push((span.clone(), src[inner].to_owned(), selected, i));
            continue;
        }
        if spans.iter().any(|s| touches(r, s))
            || text.contains("%%")
            || text.starts_with('%')
            || text.ends_with('%')
            || src[..r.start].ends_with('%')
            || src[r.end..].starts_with('%')
            || escaped(src, r.start)
            || escaped(src, r.end)
        {
            return Err("Проверьте границы комментария".into());
        }
        if code.iter().any(|s| touches(r, s)) {
            return Err("Комментарий пересекает код или формулу".into());
        }
        if links
            .iter()
            .any(|s| touches(r, s) && (r.start > s.start || r.end < s.end))
        {
            return Err("Выделите ссылку целиком".into());
        }
        edits.push((r.clone(), format!("%%{text}%%"), 2..2 + text.len(), i));
    }
    safe_result(src, formatting::combine(src, selections, edits)?)
}

/// Select the first info-string field, keeping whitespace and later metadata.
pub fn code_language(src: &str, selections: &[(Range<usize>, bool)]) -> Result<FormatEdit> {
    let body = properties::body(src);
    let base = src.len() - body.len();
    let comments = comments(&references::mask_code(src), base);
    let blocks = Parser::new_ext(body, Options::ENABLE_MATH)
        .into_offset_iter()
        .filter_map(|(event, r)| {
            if !matches!(
                event,
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_)))
            ) {
                return None;
            }
            let start = base + r.start;
            let line = src[start..].lines().next()?;
            let text = line.trim_start_matches(' ');
            let delim = text.chars().next()?;
            if !matches!(delim, '~' | '`') {
                return None;
            }
            let tail = text
                .trim_start_matches(delim)
                .trim_start_matches([' ', '\t']);
            let field = start + line.len() - tail.len();
            let size = tail.split_whitespace().next().unwrap_or("").len();
            let span = start..base + r.end;
            if comments.iter().any(|c| touches(&span, c)) {
                return None;
            }
            Some((span, field..field + size))
        })
        .collect::<Vec<_>>();
    let mut ids = Vec::new();
    for (r, _) in selections {
        src.get(r.clone()).ok_or("Недопустимое выделение")?;
        templates::check_body_position(src, r.start)?;
        let i = blocks.partition_point(|(span, _)| span.start <= r.start);
        let (_, field) = i
            .checked_sub(1)
            .and_then(|i| blocks.get(i))
            .filter(|(span, _)| r.end <= span.end)
            .ok_or("Поместите курсор в блок кода с ограждением")?;
        ids.push((field.clone(), false));
    }
    ids.sort_by_key(|(r, _)| r.start);
    ids.dedup();
    if ids.is_empty() {
        return Err("Нет курсора".into());
    }
    Ok(FormatEdit {
        range: 0..0,
        text: String::new(),
        selections: ids,
    })
}

pub fn toggle_code_blocks(src: &str, selections: &[(Range<usize>, bool)]) -> Result<FormatEdit> {
    let body = properties::body(src);
    let base = src.len() - body.len();
    let comments = comments(&references::mask_code(src), base);
    let mut blocks = vec![];
    for (event, r) in Parser::new_ext(body, Options::ENABLE_MATH).into_offset_iter() {
        if let Event::Start(Tag::CodeBlock(kind)) = event {
            blocks.push((
                base + r.start..base + r.end,
                matches!(kind, CodeBlockKind::Fenced(_)),
            ));
        }
    }
    let mut edits = vec![];
    for (i, (r, _)) in selections.iter().enumerate() {
        src.get(r.clone()).ok_or("Недопустимое выделение")?;
        templates::check_body_position(src, r.start)?;
        let start = src[..r.start].rfind('\n').map_or(0, |p| p + 1);
        let end = if !r.is_empty() && src[..r.end].ends_with('\n') {
            r.end - 1
        } else {
            r.end + src[r.end..].find('\n').unwrap_or(src.len() - r.end)
        };
        let lines = start..end;
        if comments.iter().any(|s| touches(&lines, s)) {
            return Err("Блок пересекает комментарий".into());
        }
        let existing = blocks
            .iter()
            .find(|(b, _)| touches(&lines, b) || b.contains(&r.start));
        if let Some((block, fenced)) = existing {
            let raw = src[block.clone()].trim_end_matches(['\n', '\r']);
            let invalid = "Выберите один закрытый блок кода без вложения в список или цитату";
            if !fenced
                || block.start < base
                || (block.start != 0 && !src[..block.start].ends_with('\n'))
                || start < block.start
                || end > block.start + raw.len()
            {
                return Err(invalid.into());
            }
            let (opening, rest) = raw.split_once('\n').ok_or(invalid)?;
            let delimiter = opening.chars().next().ok_or(invalid)?;
            let n = opening.chars().take_while(|&c| c == delimiter).count();
            let last = rest.rsplit('\n').next().unwrap();
            let closing = last.trim();
            let indentation = last.len() - last.trim_start_matches(' ').len();
            if !matches!(delimiter, '~' | '`')
                || n < 3
                || indentation > 3
                || !last[indentation..].starts_with(delimiter)
                || closing.len() < n
                || !closing.chars().all(|c| c == delimiter)
            {
                return Err(invalid.into());
            }
            let content = rest
                .rsplit_once('\n')
                .map_or("", |(v, _)| v.trim_end_matches('\r'));
            let pos = block.start + opening.len() + 1;
            let offset = |p: usize| p.saturating_sub(pos).min(content.len());
            edits.push((
                block.start..block.start + raw.len(),
                content.to_owned(),
                offset(r.start)..offset(r.end),
                i,
            ));
        } else {
            let text = &src[lines.clone()];
            let mut run = 0usize;
            let mut width = 3;
            for b in text.bytes() {
                if b == b'`' {
                    run += 1;
                    width = width.max(run + 1)
                } else {
                    run = 0
                }
            }
            let fence = "`".repeat(width);
            let newline = if src.contains("\r\n") { "\r\n" } else { "\n" };
            let pos = width + newline.len();
            let selected = pos + r.start - start..pos + r.end.min(end) - start;
            edits.push((
                lines,
                format!("{fence}{newline}{text}{newline}{fence}"),
                selected,
                i,
            ));
        }
    }
    safe_result(src, formatting::combine(src, selections, edits)?)
}
