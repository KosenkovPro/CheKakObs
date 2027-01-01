//! Markdown delimiters shared by source editing, Live Preview and reading.
use crate::{FormatEdit, Result, formatting, properties, references, templates};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag};
use std::{borrow::Cow, ops::Range};

pub(crate) fn escaped(src: &str, at: usize) -> bool {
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

/// Complete Markdown comments in source order, as UTF-8 byte ranges including delimiters.
pub fn comment_ranges(src: &str) -> Vec<Range<usize>> {
    if !src.contains("%%") {
        return Vec::new();
    }
    comments(
        &references::mask_code(src),
        src.len() - properties::body(src).len(),
    )
}

/// Preserve both UTF-8 byte positions and physical line numbers.
pub fn project(src: &str) -> (Cow<'_, str>, Vec<Range<usize>>) {
    let spans = comment_ranges(src);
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
pub(crate) fn protected(src: &str) -> Vec<Range<usize>> {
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
pub(super) fn safe_result(src: &str, edit: FormatEdit) -> Result<FormatEdit> {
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
fn code_fence(text: &str) -> String {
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
    "`".repeat(width)
}

fn block_containers(src: &str) -> Vec<Range<usize>> {
    let body_src = properties::body(src);
    let base = src.len() - body_src.len();
    Parser::new_ext(body_src, Options::ENABLE_TABLES)
        .into_offset_iter()
        .filter_map(|(event, span)| {
            matches!(
                event,
                Event::Start(
                    Tag::Heading { .. }
                        | Tag::Table(_)
                        | Tag::List(_)
                        | Tag::BlockQuote(_)
                        | Tag::HtmlBlock
                )
            )
            .then_some(base + span.start..base + span.end)
        })
        .collect()
}

/// Select the raw diagram inside a fence, or create one around each selection.
/// Keep trailing line breaks outside new fences so following paragraphs stay put.
pub fn insert_mermaid(src: &str, selections: &[(Range<usize>, bool)]) -> Result<FormatEdit> {
    insert_fenced(src, selections, Fence::Mermaid)
}

#[derive(Clone, Copy, PartialEq)]
enum Fence {
    Mermaid,
    Query,
    Base,
}

pub fn insert_base_block(src: &str, selections: &[(Range<usize>, bool)]) -> Result<FormatEdit> {
    insert_fenced(src, selections, Fence::Base)
}

pub fn insert_query(src: &str, selections: &[(Range<usize>, bool)]) -> Result<FormatEdit> {
    insert_fenced(src, selections, Fence::Query)
}

/// Copy the definition, never the evaluated cells. A file BOM belongs to
/// the outer document and must not become part of the inline YAML.
pub fn base_markdown(source: &str) -> Result<String> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    crate::bases::check_inline_source(source)?;
    let fence = code_fence(source);
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let end = if source.ends_with('\n') { "" } else { newline };
    let text = format!("{fence}base{newline}{source}{end}{fence}");
    let bases = crate::bases::live_bases(&text);
    if bases.len() != 1 || !bases[0].is_inline() || bases[0].range != (0..text.len()) {
        return Err("Не удалось распознать встроенную базу".into());
    }
    Ok(text)
}

fn check_query(term: &str) -> Result<()> {
    if term.trim().len() > 4096 || term.contains('\0') {
        return Err("Проверьте содержимое запроса и предел в 4096 байт".into());
    }
    crate::search::NoteQuery::parse(term, false)?;
    Ok(())
}

/// Embedded and URI searches default to case-insensitive. Scope alternatives
/// together without changing explicit inner case modifiers.
pub(crate) fn portable_query(term: &str, case: bool) -> Result<String> {
    let term = term.trim();
    check_query(term)?;
    let term = if case {
        format!("match-case:({term})")
    } else {
        term.to_owned()
    };
    check_query(&term)?;
    Ok(term)
}

pub fn query_markdown(term: &str, case: bool) -> Result<String> {
    let term = portable_query(term, case)?;
    let fence = code_fence(&term);
    let text = format!("{fence}query\n{term}\n{fence}");
    let (_, queries) = crate::bases::live_blocks(&text);
    if queries.len() != 1 || queries[0].code.contents.trim() != term {
        return Err("Не удалось сохранить запрос в блоке Markdown".into());
    }
    Ok(text)
}

fn insert_fenced(
    src: &str,
    selections: &[(Range<usize>, bool)],
    kind: Fence,
) -> Result<FormatEdit> {
    use crate::FigureKind::Mermaid;
    let (projected, hidden) = project(src);
    let mut base_count = 0;
    let (language, example, known): (_, _, Vec<Range<usize>>) = match kind {
        Fence::Mermaid => (
            "mermaid",
            "flowchart LR\n    A --> B",
            crate::figures(&projected)
                .into_iter()
                .filter(|f| f.figure.kind == Mermaid)
                .map(|f| f.range)
                .collect(),
        ),
        Fence::Base => {
            let blocks = crate::bases::live_bases(src);
            base_count = blocks.len();
            (
                "base",
                crate::bases::TABLE_TEMPLATE.trim_end(),
                blocks
                    .into_iter()
                    .filter(|b| b.is_inline())
                    .map(|b| b.range)
                    .collect(),
            )
        }
        Fence::Query => (
            "query",
            "tag:#todo",
            crate::bases::live_blocks(src)
                .1
                .into_iter()
                .map(|q| q.range)
                .collect(),
        ),
    };
    let blocked = protected(src);
    let containers = block_containers(src);
    let visible = references::mask_code(src);
    let links: Vec<_> = crate::graph::visible_links(src, &visible)
        .map(|(r, _, _)| r)
        .collect();
    let newline = if src.contains("\r\n") { "\r\n" } else { "\n" };
    let mut edits = Vec::new();
    let mut padding = Vec::new();
    let mut inserted = 0;
    for (i, (r, _)) in selections.iter().enumerate() {
        let selected = src.get(r.clone()).ok_or("Недопустимое выделение")?;
        templates::check_body_position(src, r.start)?;
        let text = selected
            .strip_suffix("\r\n")
            .or_else(|| selected.strip_suffix('\n'))
            .unwrap_or(selected);
        let end = r.start + text.len();
        if let Some(f) = known.iter().find(|f| f.start <= r.start && end <= f.end) {
            let raw = &src[f.clone()];
            let start = raw.find('\n').ok_or("Нет начала блока")? + 1;
            let end = raw[..raw.rfind('\n').ok_or("Нет конца блока")?]
                .trim_end_matches('\r')
                .len();
            padding.push((start, raw.len() - end));
            if start > end {
                return Err("Нет строки содержимого блока".into());
            }
            edits.push((f.clone(), raw.to_owned(), start..end, i));
            continue;
        }
        let range = r.start..end;
        if blocked
            .iter()
            .chain(&hidden)
            .chain(&links)
            // A standalone YAML definition typically contains Markdown list
            // items. Allow only containers fully covered by the selection.
            .chain(containers.iter().filter(|s| {
                kind != Fence::Base
                    || range.is_empty()
                    || range.start > s.start
                    || r.end < s.start + src[s.start..s.end].trim_end_matches(['\r', '\n']).len()
            }))
            .any(|s| {
                touches(&range, s)
                    || (range.is_empty()
                        && (s.contains(&range.start)
                            || (range.start == s.end && !src[..range.start].ends_with('\n'))))
            })
        {
            return Err("Вставьте блок в отдельный абзац вне ссылок, комментариев и кода".into());
        }
        let sample = example.replace('\n', newline);
        let body = if r.is_empty() { sample.as_str() } else { text };
        if kind == Fence::Query {
            inserted += 1;
            if known.len() + inserted > crate::bases::LiveQuery::MAX_BLOCKS {
                return Err(format!(
                    "В заметке доступно до {} блоков поиска",
                    crate::bases::LiveQuery::MAX_BLOCKS
                ));
            }
            check_query(body)?;
        } else if kind == Fence::Base {
            inserted += 1;
            if base_count + inserted > crate::bases::LiveBase::MAX_BLOCKS {
                return Err(
                    "В заметке доступно до 8 встроенных баз, включая ссылки на файлы".into(),
                );
            }
            crate::bases::check_inline_source(body)?;
        } else if body.trim().is_empty() || body.len() > 16384 {
            return Err("Проверьте содержимое и размер диаграммы".into());
        }
        let fence = code_fence(body);
        let left = if range.start == 0 || src[..range.start].ends_with('\n') {
            ""
        } else {
            newline
        };
        let right = if end == src.len() || src[end..].starts_with(['\n', '\r']) {
            ""
        } else {
            newline
        };
        let header = format!("{fence}{language}{newline}");
        let start = left.len() + header.len();
        padding.push((header.len(), newline.len() + fence.len()));
        edits.push((
            range,
            format!("{left}{header}{body}{newline}{fence}{right}"),
            start..start + body.len(),
            i,
        ));
    }
    let edit = safe_result(src, formatting::combine(src, selections, edits)?)?;
    if kind == Fence::Mermaid {
        return validate_figures(src, edit, padding, Mermaid);
    }
    let mut candidate = src.to_owned();
    candidate.replace_range(edit.range.clone(), &edit.text);
    let (bases, queries) = crate::bases::live_blocks(&candidate);
    if kind == Fence::Base && bases.len() != base_count + inserted {
        return Err("Вставка изменит границы других встроенных баз".into());
    }
    if kind == Fence::Query && queries.len() != known.len() + inserted {
        return Err("Вставка изменит границы других блоков поиска".into());
    }
    for ((inner, _), (left, right)) in edit.selections.iter().zip(padding) {
        let expected = inner.start - left..inner.end + right;
        if kind == Fence::Base {
            if !bases.iter().any(|b| b.is_inline() && b.range == expected) {
                return Err("Редактор не распознал встроенную базу в этом месте".into());
            }
        } else if !queries.iter().any(|q| q.range == expected) {
            return Err(format!(
                "Не удалось распознать запрос среди первых {} блоков поиска",
                crate::bases::LiveQuery::MAX_BLOCKS
            ));
        }
    }
    if src == candidate {
        return Ok(FormatEdit {
            range: 0..0,
            text: String::new(),
            selections: edit.selections,
        });
    }
    Ok(edit)
}

/// Insert a formula or change its presentation when the cursor is already inside.
/// Validate the combined edit with the same parser that locates rendered figures.
pub fn insert_math(
    src: &str,
    selections: &[(Range<usize>, bool)],
    display: bool,
) -> Result<FormatEdit> {
    use crate::FigureKind::{Display, Inline, Mermaid};
    let kind = if display { Display } else { Inline };
    let (projected, hidden) = project(src);
    let known = crate::figures(&projected);
    let blocked = protected(src);
    let visible = references::mask_code(src);
    let links: Vec<_> = crate::graph::visible_links(src, &visible)
        .map(|(r, _, _)| r)
        .collect();
    let mut edits = Vec::new();
    let mut padding = Vec::new();
    let structures = block_containers(src);
    for (i, (selection, _)) in selections.iter().enumerate() {
        let selected = src.get(selection.clone()).ok_or("Недопустимое выделение")?;
        templates::check_body_position(src, selection.start)?;
        let existing = known.iter().find(|f| {
            f.figure.kind != Mermaid
                && (f.range == *selection
                    || (f.range.start < selection.start && selection.end < f.range.end))
        });
        let (r, body) = if let Some(f) = existing {
            let width = if f.figure.kind == Inline { 1 } else { 2 };
            let raw = &src[f.range.start + width..f.range.end - width];
            if f.figure.kind == kind {
                let content = raw.trim();
                let start = width + raw.len() - raw.trim_start().len();
                let end = start + content.len();
                padding.push((start, f.range.len() - end));
                edits.push((f.range.clone(), src[f.range.clone()].into(), start..end, i));
                continue;
            }
            let inner = raw
                .strip_prefix('\n')
                .and_then(|s| s.strip_suffix('\n'))
                .unwrap_or(raw);
            (f.range.clone(), inner)
        } else {
            if blocked.iter().any(|s| touches(selection, s)) {
                return Err("Выделение пересекает код или формулу".into());
            }
            (
                selection.clone(),
                if selected.is_empty() { "x" } else { selected },
            )
        };
        if display
            && structures.iter().any(|s| {
                touches(&r, s)
                    || (r.is_empty()
                        && (r.start == s.start
                            || (r.end == s.end && !src[..r.end].ends_with('\n'))))
            })
        {
            return Err("Вставьте блок формулы в отдельный абзац".into());
        }
        if hidden.iter().chain(&links).any(|s| touches(&r, s))
            || body.trim().is_empty()
            || body.contains("%%")
            || escaped(src, r.start)
            || (!display && body.contains(['\n', '\r']))
        {
            return Err("Проверьте границы и содержимое формулы".into());
        }
        let (prefix, suffix) = if display {
            let before = src[..r.start].rsplit('\n').next().unwrap();
            let after = src[r.end..].split('\n').next().unwrap();
            let left = if before.is_empty() { "$$\n" } else { "\n$$\n" };
            let right = if after.is_empty() { "\n$$" } else { "\n$$\n" };
            (left, right)
        } else {
            ("$", "$")
        };
        let pad = if display { 3 } else { 1 };
        padding.push((pad, pad));
        let inner = prefix.len()..prefix.len() + body.len();
        edits.push((r, format!("{prefix}{body}{suffix}"), inner, i));
    }
    let edit = safe_result(src, formatting::combine(src, selections, edits)?)?;
    validate_figures(src, edit, padding, kind)
}

fn validate_figures(
    src: &str,
    edit: FormatEdit,
    padding: Vec<(usize, usize)>,
    kind: crate::FigureKind,
) -> Result<FormatEdit> {
    let mut candidate = src.to_owned();
    candidate.replace_range(edit.range.clone(), &edit.text);
    let (projected, _) = project(&candidate);
    let parsed = crate::figures(&projected);
    for ((inner, _), (left, right)) in edit.selections.iter().zip(padding) {
        let expected = inner.start - left..inner.end + right;
        if !parsed
            .iter()
            .any(|f| f.figure.kind == kind && f.range == expected)
        {
            return Err(if kind == crate::FigureKind::Mermaid {
                "Редактор не распознал блок Mermaid в этом месте"
            } else {
                "Редактор не распознал формулу в этом месте"
            }
            .into());
        }
    }
    if candidate == src {
        return Ok(FormatEdit {
            range: 0..0,
            text: String::new(),
            selections: edit.selections,
        });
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
pub(crate) fn language_field(src: &str, start: usize) -> Option<Range<usize>> {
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
    Some(field..field + size)
}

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
            let field = language_field(src, start)?;
            let span = start..base + r.end;
            if comments.iter().any(|c| touches(&span, c)) {
                return None;
            }
            Some((span, field))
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
            let fence = code_fence(text);
            let width = fence.len();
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
