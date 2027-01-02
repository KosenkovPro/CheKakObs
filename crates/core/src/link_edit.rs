use crate::{FormatEdit, Result, delimiters, formatting, graph, properties, references, templates};
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageSize {
    Select,
    Reset,
    Set(u32, Option<u32>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlineToken {
    Wiki,
    Embed,
    Tag,
}

pub enum LinkEdit<'a> {
    Insert(InlineToken),
    Edit,
    Remove,
    ToggleEmbed,
    Select,
    RemoveAlias,
    ImageSize(ImageSize),
    Caption,
    Paste(&'a str),
}

// Preserve the spelling of the URL (including signed query strings). Escape
// delimiters that can terminate a Markdown destination or split a table cell.
pub fn web_destination(value: &str) -> Option<String> {
    let value = value.trim();
    if !value
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
        && !value
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
    {
        return None;
    }
    if value.contains(|c: char| c.is_whitespace() || c.is_control())
        || value.contains(['<', '>', '\\', '"'])
        || crate::web::address(value).is_err()
    {
        return None;
    }
    Some(
        value
            .replace('(', "%28")
            .replace(')', "%29")
            .replace('|', "%7C"),
    )
}

/// Prepare a single atomic replacement in the normalized editor buffer.
/// Bind fragments to document positions, retaining the editor's primary-first order.
pub fn paste_fragments(
    src: &str,
    selections: &[(Range<usize>, bool)],
    fragments: &[&str],
) -> Result<FormatEdit> {
    if fragments.iter().any(|part| part.is_empty()) {
        return Err("Для вставки нужен непустой текст".into());
    }
    paste_parts(src, selections, fragments)
}

/// Match GPUI's plain clipboard distribution, including blank interior lines.
/// Explicit paste-plain still repeats the payload at every cursor.
pub fn paste_clipboard_text(
    src: &str,
    selections: &[(Range<usize>, bool)],
    text: &str,
) -> Result<FormatEdit> {
    if text.is_empty() || text.len() > 16 * 1024 * 1024 || selections.len() > 4096 {
        return Err("Для вставки нужен текст до 16 МиБ и не более 4096 позиций".into());
    }
    if selections.len() > 1 {
        let lines = text
            .split_terminator('\n')
            .take(selections.len() + 1)
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .collect::<Vec<_>>();
        if lines.len() == selections.len() {
            return paste_parts(src, selections, &lines);
        }
    }
    paste_note_text(src, selections, text, false)
}

fn paste_parts(
    src: &str,
    selections: &[(Range<usize>, bool)],
    fragments: &[&str],
) -> Result<FormatEdit> {
    if !(2..=4096).contains(&selections.len()) || selections.len() != fragments.len() {
        return Err("Для каждой позиции нужен отдельный фрагмент".into());
    }
    let mut positions: Vec<_> = selections.iter().enumerate().collect();
    positions.sort_unstable_by_key(|(_, (range, _))| range.start);
    let mut edits = Vec::with_capacity(positions.len());
    let mut remaining = 16 * 1024 * 1024usize;
    for ((index, (range, _)), value) in positions.into_iter().zip(fragments) {
        src.get(range.clone()).ok_or("Недопустимое выделение")?;
        if value.contains('\0') {
            return Err("Для вставки нужен непустой текст".into());
        }
        remaining = remaining
            .checked_sub(value.len())
            .ok_or("Размер вставки превышает 16 МиБ")?;
        let text = value.replace("\r\n", "\n").replace('\r', "\n");
        let end = text.len();
        edits.push((range.clone(), text, end..end, index));
    }
    let edit = formatting::combine(src, selections, edits)?;
    if !edit.body_only(src) {
        return Err("Вставка затрагивает свойства заметки".into());
    }
    Ok(edit)
}

/// Literal paste replicates the same payload at each selection. Markdown
/// link paste refuses unsupported targets instead of falling back to text.
pub fn paste_note_text(
    src: &str,
    selections: &[(Range<usize>, bool)],
    value: &str,
    as_link: bool,
) -> Result<FormatEdit> {
    if value.is_empty() || value.contains('\0') || selections.is_empty() {
        return Err("Для вставки нужен непустой текст и курсор".into());
    }
    if value.len().saturating_mul(selections.len()) > 16 * 1024 * 1024 {
        return Err("Суммарный размер вставки превышает 16 МиБ".into());
    }
    let edit = if as_link {
        let url = web_destination(value).ok_or("Для ссылки нужен один адрес HTTP или HTTPS")?;
        edit_link(src, selections, LinkEdit::Paste(&url))?
    } else {
        let value = value.replace("\r\n", "\n").replace('\r', "\n");
        let end = value.len();
        let mut edits = Vec::with_capacity(selections.len());
        for (index, (range, _)) in selections.iter().enumerate() {
            src.get(range.clone()).ok_or("Недопустимое выделение")?;
            edits.push((range.clone(), value.clone(), end..end, index));
        }
        formatting::combine(src, selections, edits)?
    };
    if (!edit.range.is_empty() || !edit.text.is_empty()) && !edit.body_only(src) {
        return Err("Вставка затрагивает свойства заметки".into());
    }
    Ok(edit)
}

fn intersects(r: &Range<usize>, other: &Range<usize>) -> bool {
    r.start < other.end && other.start < r.end
}

// Work only on the caption suffix. Escaped table separators belong to
// the size, while every byte of the address and optional title stays intact.
fn size_edit(
    mut source: String,
    caption: Range<usize>,
    wiki: bool,
    in_cell: bool,
    action: ImageSize,
) -> Result<(String, Range<usize>)> {
    let raw = &source[caption.clone()];
    let (label, tail) = raw.rsplit_once('|').unwrap_or(("", raw));
    let size = tail.trim();
    let has_size = crate::pictures::dimensions(size).is_some();
    let end = caption.end;
    let separator = if in_cell { "\\|" } else { "|" };
    if action == ImageSize::Reset {
        if !has_size {
            return Ok((source, end..end));
        }
        let start = if raw.contains('|') {
            caption.start + label.strip_suffix('\\').unwrap_or(label).len()
        } else if wiki {
            let prefix = &source[..caption.start];
            prefix
                .strip_suffix("\\|")
                .or_else(|| prefix.strip_suffix('|'))
                .ok_or("Не найден разделитель размера")?
                .len()
        } else {
            caption.start
        };
        source.replace_range(start..end, "");
        return Ok((source, start..start));
    }
    let dimensions = match action {
        ImageSize::Select if has_size => {
            let start = end - tail.trim_start().len();
            let finish = start + size.len();
            return Ok((source, start..finish));
        }
        ImageSize::Select => "480".to_owned(),
        ImageSize::Set(width, height) => {
            if !(1..=16384).contains(&width) || height.is_some_and(|h| !(1..=16384).contains(&h)) {
                return Err("Размер изображения должен быть от 1 до 16384 пикселей".into());
            }
            height.map_or_else(|| width.to_string(), |h| format!("{width}x{h}"))
        }
        ImageSize::Reset => unreachable!(),
    };
    let start = if has_size {
        let start = end - tail.trim_start().len();
        source.replace_range(start..start + size.len(), &dimensions);
        start
    } else {
        // A separate suffix also keeps an intentionally empty caption intact.
        if source[..end].ends_with('\\') {
            return Err("Проверьте конец подписи изображения".into());
        }
        source.insert_str(end, &format!("{separator}{dimensions}"));
        end + separator.len()
    };
    let finish = start + dimensions.len();
    Ok((
        source,
        if action == ImageSize::Select {
            start..finish
        } else {
            finish..finish
        },
    ))
}

fn caption_edit(
    mut source: String,
    caption: Range<usize>,
    embed: bool,
    in_cell: bool,
) -> (String, Range<usize>) {
    if embed && let Some(title) = crate::pictures::sized_caption(&source[caption.clone()]) {
        let end = caption.start + title.len();
        if title.is_empty() && !source[caption.clone()].contains('|') {
            source.insert_str(caption.start, if in_cell { "\\|" } else { "|" });
        }
        return (source, caption.start..end);
    }
    (source, caption)
}

pub fn edit_link(
    src: &str,
    selections: &[(Range<usize>, bool)],
    action: LinkEdit<'_>,
) -> Result<FormatEdit> {
    let body = properties::body(src);
    let base = src.len() - body.len();
    let visible = references::mask_code(src);
    let mut protected = delimiters::comments(&visible, base);
    let defined = crate::defined_links::Defined::parse(src);
    let mut links = defined.merge(src, &visible, false);
    protected.extend(defined.definitions.iter().cloned());
    let mut markup = Vec::new();
    for (event, span) in Parser::new_ext(
        body,
        Options::ENABLE_TABLES | Options::ENABLE_MATH | Options::ENABLE_FOOTNOTES,
    )
    .into_offset_iter()
    {
        let span = base + span.start..base + span.end;
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock)
            | Event::Code(_)
            | Event::InlineHtml(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
            | Event::FootnoteReference(_) => protected.push(span),
            Event::Start(Tag::Link { link_type, .. } | Tag::Image { link_type, .. }) => {
                let span = crate::defined_links::reference_span(src, link_type, span);
                let raw = &src[span.clone()];
                if raw.ends_with("]()") && !raw.contains('\n') {
                    let start = span.start + usize::from(raw.starts_with('!'));
                    links.push((start..span.end, span.end - 1, ""));
                }
                markup.push(span)
            }
            _ => {}
        }
    }
    let tables = crate::markdown_rows(src);
    let mut edits = Vec::new();
    for (i, (range, _)) in selections.iter().enumerate() {
        let raw = src.get(range.clone()).ok_or("Недопустимое выделение")?;
        templates::check_body_position(src, range.start)?;
        let at = tables.partition_point(|row| row.source.end < range.start);
        if let Some(row) = tables.get(at)
            && row.source.start <= range.end
            && !row.contains_span(range)
        {
            return Err("Для ссылки выберите текст одной ячейки".into());
        }
        if !raw.is_empty() && raw.trim().is_empty() {
            return Err("Выделите текст ссылки".into());
        }
        let start = range.start + raw.len() - raw.trim_start().len();
        let label = raw.trim();
        let target = start..start + label.len();
        if raw.contains(['\n', '\r'])
            && (!matches!(
                action,
                LinkEdit::Select
                    | LinkEdit::Edit
                    | LinkEdit::Remove
                    | LinkEdit::Caption
                    | LinkEdit::Paste(_)
            ) || !links.iter().any(|(r, ..)| {
                r.start <= target.start && target.end <= r.end && src[r.clone()].contains('\n')
            }))
        {
            return Err("Выберите подпись одной ссылки или текст в одной строке".into());
        }
        if matches!(action, LinkEdit::Edit)
            && selections.len() == 1
            && let Some((address, ..)) = defined
                .addresses
                .iter()
                .find(|(r, ..)| r.start <= target.start && target.end <= r.end)
        {
            return Ok(FormatEdit {
                range: 0..0,
                text: String::new(),
                selections: vec![(address.clone(), false)],
            });
        }
        if protected.iter().any(|r| intersects(&target, r)) {
            return Err("Выберите текст вне кода, комментария или формулы".into());
        }
        if matches!(
            action,
            LinkEdit::Select
                | LinkEdit::RemoveAlias
                | LinkEdit::ToggleEmbed
                | LinkEdit::Caption
                | LinkEdit::ImageSize(_)
        ) {
            // The link scanner reports the square brackets, excluding the
            // optional embed marker. At a shared boundary prefer the next use.
            let span =
                |r: &Range<usize>| r.start - usize::from(src[..r.start].ends_with('!'))..r.end;
            let (outer, pos, dest) = links
                .iter()
                .find(|(r, ..)| {
                    let full = span(r);
                    full.contains(&target.start) && target.end <= full.end
                })
                .or_else(|| {
                    links
                        .iter()
                        .find(|(r, ..)| target.is_empty() && target.start == r.end)
                })
                .ok_or("Поместите курсор внутри одной ссылки")?;
            let full = span(outer);
            let embed = full.start != outer.start;
            let source = &src[outer.clone()];
            let wiki = source.starts_with("[[");
            if source.contains('\n')
                && matches!(action, LinkEdit::ToggleEmbed | LinkEdit::ImageSize(_))
            {
                return Err("Для вложения нужна однострочная подпись".into());
            }
            let in_cell = tables.get(at).is_some_and(|row| row.contains_span(&full));
            if src[..full.start].ends_with(['\\', '!'])
                || protected.iter().any(|r| intersects(&full, r))
                || markup.iter().any(|r| intersects(&full, r) && *r != full)
                || (!wiki && !markup.contains(&full))
                || tables
                    .get(at)
                    .is_some_and(|row| row.source.start < full.end && !in_cell)
            {
                return Err("Выберите отдельную ссылку вне защищённой разметки".into());
            }
            if matches!(action, LinkEdit::Select) {
                edits.push((full.clone(), src[full.clone()].to_owned(), 0..full.len(), i));
                continue;
            }
            if matches!(action, LinkEdit::RemoveAlias) {
                if !wiki
                    || *pos != outer.start + 2
                    || source.get(2..source.len().saturating_sub(2)) != Some(*dest)
                {
                    return Err("Для снятия псевдонима выберите вики-ссылку".into());
                }
                let pipe = dest.find('|').ok_or("У вики-ссылки нет псевдонима")?;
                let separator = *pos - outer.start + pipe;
                let close = source.len() - 2;
                let head = source
                    .get(..separator)
                    .ok_or("Проверьте адрес вики-ссылки")?;
                let address = head.strip_suffix('\\').unwrap_or(head);
                if address[2..].trim().is_empty() || address.ends_with('\\') || separator >= close {
                    return Err("Проверьте адрес вики-ссылки".into());
                }
                let label = &source[separator + 1..close];
                let mut replacement = address.to_owned();
                if embed && crate::pictures::sized_caption(label).is_some() {
                    let (_, size) = label
                        .rsplit_once('|')
                        .ok_or("У вложения указан только размер")?;
                    replacement.push_str(&source[address.len()..=separator]);
                    replacement.push_str(size);
                }
                let cursor = address.len();
                replacement.push_str("]]");
                edits.push((outer.clone(), replacement, cursor..cursor, i));
                continue;
            }
            if let LinkEdit::ImageSize(size) = action {
                let name = references::path_part(dest).trim();
                let decoded = percent_encoding::percent_decode_str(name).decode_utf8_lossy();
                if !embed
                    || name.contains(':')
                    || name.starts_with('/')
                    || !crate::pictures::is_image(&decoded)
                {
                    return Err("Поставьте курсор во вложение локального изображения".into());
                }
                if wiki {
                    let close = source.len() - 2;
                    let start = dest.find('|').map_or(close, |p| *pos - outer.start + p + 1);
                    let (replacement, selection) =
                        size_edit(source.to_owned(), start..close, true, in_cell, size)?;
                    edits.push((outer.clone(), replacement, selection, i));
                    continue;
                }
            }
            if matches!(action, LinkEdit::ToggleEmbed) {
                let replacement = if embed {
                    source.to_owned()
                } else {
                    format!("!{source}")
                };
                let relative = |p: usize| p.saturating_sub(outer.start) + usize::from(!embed);
                let selected = if target == full {
                    0..replacement.len()
                } else {
                    relative(target.start)..relative(target.end)
                };
                edits.push((full, replacement, selected, i));
            } else if wiki {
                let close = source.len() - 2;
                if let Some(pipe) = dest.find('|') {
                    let start = *pos - outer.start + pipe + 1;
                    let (replacement, caption) =
                        caption_edit(source.to_owned(), start..close, embed, in_cell);
                    edits.push((outer.clone(), replacement, caption, i));
                } else {
                    if dest.ends_with('\\') || dest.trim().is_empty() {
                        return Err("Проверьте адрес внутренней ссылки".into());
                    }
                    let mut replacement = source.to_owned();
                    let separator = if in_cell { "\\|" } else { "|" };
                    replacement.insert_str(close, separator);
                    let cursor = close + separator.len();
                    edits.push((outer.clone(), replacement, cursor..cursor, i));
                }
            } else {
                let mut replacement = source.to_owned();
                let caption = if *pos < outer.start || *pos > outer.end {
                    let caption = crate::defined_links::caption(source)
                        .ok_or("Не удалось определить подпись")?;
                    // A shortcut or collapsed reference derives its key from
                    // its caption. Make the key explicit before editing it.
                    if matches!(&source[caption.end + 1..], "" | "[]")
                        && !matches!(action, LinkEdit::ImageSize(ImageSize::Reset) if crate::pictures::sized_caption(&source[caption.clone()]).is_none())
                    {
                        replacement.truncate(caption.end + 1);
                        if source.contains('\n') {
                            replacement.push_str(
                                defined
                                    .explicit_key(src, *pos)
                                    .ok_or("Проверьте ключ общего определения ссылки")?,
                            );
                        } else {
                            replacement.push_str(&source[..caption.end + 1]);
                        }
                    }
                    caption
                } else {
                    graph::inline_caption(source).ok_or("Не удалось определить подпись")?
                };
                let (replacement, caption) = if let LinkEdit::ImageSize(size) = action {
                    size_edit(replacement, caption, false, in_cell, size)?
                } else {
                    caption_edit(replacement, caption, embed, in_cell)
                };
                edits.push((outer.clone(), replacement, caption, i));
            }
            continue;
        }
        if let Some((outer, pos, dest)) = links
            .iter()
            .find(|(r, ..)| intersects(&target, r) || *r == target)
        {
            let embed = src[..outer.start].ends_with('!');
            let full = outer.start - usize::from(embed)..outer.end;
            if target != full && (target.start < outer.start || target.end > outer.end) {
                return Err("Выберите одну ссылку целиком".into());
            }
            let wiki = src[outer.clone()].starts_with("[[");
            let dest_end = if wiki {
                references::address(dest).len()
            } else {
                dest.len()
            };
            let address = *pos..*pos + dest_end;
            let shared = address.start < outer.start || address.end > outer.end;
            match action {
                LinkEdit::Select
                | LinkEdit::RemoveAlias
                | LinkEdit::ToggleEmbed
                | LinkEdit::Caption
                | LinkEdit::ImageSize(_) => {
                    unreachable!()
                }
                LinkEdit::Insert(_) => return Err("Выберите текст вне другой ссылки".into()),
                LinkEdit::Edit if shared => {
                    if selections.len() != 1 {
                        return Err("Выберите одну ссылку с общим определением".into());
                    }
                    return Ok(FormatEdit {
                        range: 0..0,
                        text: String::new(),
                        selections: vec![(address, false)],
                    });
                }
                LinkEdit::Paste(_) if shared => {
                    return Err("Используйте Ctrl+K для изменения общего адреса".into());
                }
                LinkEdit::Edit => edits.push((
                    outer.clone(),
                    src[outer.clone()].to_owned(),
                    address.start - outer.start..address.end - outer.start,
                    i,
                )),
                LinkEdit::Remove => {
                    let caption = if shared {
                        let source = &src[outer.clone()];
                        &source[crate::defined_links::caption(source)
                            .ok_or("Не удалось определить подпись")?]
                    } else if wiki {
                        dest.split_once('|').map_or(&src[address], |(_, s)| s)
                    } else {
                        let source = &src[outer.clone()];
                        &source[graph::inline_caption(source)
                            .ok_or("Не удалось определить подпись")?]
                    };
                    let replacement = if caption.is_empty() { *dest } else { caption };
                    edits.push((
                        outer.start - usize::from(embed)..outer.end,
                        replacement.into(),
                        0..replacement.len(),
                        i,
                    ));
                }
                LinkEdit::Paste(url) => {
                    let selected_caption = !wiki
                        && graph::inline_caption(&src[outer.clone()]).is_some_and(|caption| {
                            target == (outer.start + caption.start..outer.start + caption.end)
                        });
                    if wiki || embed || (*outer != target && target != address && !selected_caption)
                    {
                        return Err("Для смены адреса используйте Ctrl+K".into());
                    }
                    edits.push((address, url.into(), url.len()..url.len(), i));
                }
            }
            continue;
        }
        if markup.iter().any(|r| intersects(&target, r))
            || label.contains(['[', ']'])
            || src[..start].ends_with(['!', '\\', '['])
            || src[target.end..].starts_with(']')
            || label.ends_with('\\')
        {
            return Err("Выберите текст вне другой ссылки".into());
        }
        if matches!(action, LinkEdit::Remove) {
            return Err("Поставьте курсор внутри ссылки".into());
        }
        let (replacement, selected) = match action {
            LinkEdit::Insert(InlineToken::Tag) => {
                if !label.is_empty() && crate::tags::property_tag("tags", label) != Some(label) {
                    return Err("Выделите одно имя тега без решётки".into());
                }
                (format!("#{label}"), 1..1 + label.len())
            }
            LinkEdit::Insert(kind) => {
                if label.contains('|') {
                    return Err(
                        "Для адреса вики-ссылки выберите текст без вертикальной черты".into(),
                    );
                }
                let open = if kind == InlineToken::Embed {
                    "![["
                } else {
                    "[["
                };
                (
                    format!("{open}{label}]]"),
                    open.len()..open.len() + label.len(),
                )
            }
            LinkEdit::Paste(url) if !label.is_empty() => {
                let text = format!("[{label}]({url})");
                let end = text.len();
                (text, end..end)
            }
            LinkEdit::Paste(_) => return Err("Выделите подпись ссылки".into()),
            _ => {
                if let Some(url) = web_destination(label) {
                    (format!("[]({url})"), 1..1)
                } else {
                    let cursor = if label.is_empty() { 1 } else { label.len() + 3 };
                    (format!("[{label}]()"), cursor..cursor)
                }
            }
        };
        edits.push((target, replacement, selected, i));
    }
    let mut edit = formatting::combine(src, selections, edits)?;
    if matches!(action, LinkEdit::Insert(InlineToken::Tag)) {
        verify_inserted_tags(src, &edit)?;
    }
    if src[edit.range.clone()] == edit.text {
        edit.range = 0..0;
        edit.text.clear();
    }
    delimiters::safe_result(src, edit)
}

// Match the actual index grammar, including adjacent tokens and markup.
// Use a temporary letter for an empty tag so completion cannot swallow
// existing text to the right of a cursor. Validate all cursors in one scan.
fn verify_inserted_tags(src: &str, edit: &FormatEdit) -> Result<()> {
    let mut result = src.to_owned();
    result.replace_range(edit.range.clone(), &edit.text);
    let mut ranges: Vec<_> = edit.selections.iter().map(|(r, _)| r.clone()).collect();
    ranges.sort_by_key(|r| r.start);
    let mut probe = String::with_capacity(result.len() + ranges.len());
    let mut copied = 0;
    for range in &mut ranges {
        probe.push_str(&result[copied..range.start]);
        let start = probe.len() - 1;
        if range.start == range.end {
            probe.push('x');
        } else {
            probe.push_str(&result[range.clone()]);
        }
        copied = range.end;
        *range = start..probe.len();
    }
    probe.push_str(&result[copied..]);
    let found = crate::tags::occurrences(&probe);
    let mut tags = found.iter();
    for span in ranges {
        if !tags.any(|tag| tag.span == span) {
            return Err("Отделите тег от соседнего текста и выберите место вне разметки".into());
        }
    }
    Ok(())
}

/// Resolve against the live buffer. Do not follow a link hidden by code,
/// frontmatter or an Obsidian comment.
pub fn cursor_link(src: &str, selections: &[(Range<usize>, bool)]) -> Result<String> {
    cursor_link_where(src, selections, |_| true)
}

/// Pointer callers can reject a clamped caret or disambiguate adjacent
/// captions using the actual visible fragments of each absolute byte range.
pub fn cursor_link_where(
    src: &str,
    selections: &[(Range<usize>, bool)],
    accept: impl Fn(Range<usize>) -> bool,
) -> Result<String> {
    let [(range, _)] = selections else {
        return Err("Выберите одну ссылку".into());
    };
    let body = properties::body(src);
    let base = src.len() - body.len();
    templates::check_body_position(src, range.start)?;
    if range.start < base || src.get(range.clone()).is_none() {
        return Err("Недопустимое положение курсора".into());
    }
    let selection = range.start - base..range.end - base;
    let contains = |r: &Range<usize>| {
        r.start <= selection.start && selection.end <= r.end && accept(base + r.start..base + r.end)
    };
    let visible = references::mask_code(body);
    if delimiters::comments(&visible, 0)
        .iter()
        .any(|r| intersects(r, &selection))
    {
        return Err("Ссылка внутри комментария".into());
    }
    let defined = crate::defined_links::Defined::parse(body);
    if let Some((_, _, dest)) = defined.addresses.iter().find(|(r, ..)| contains(r)) {
        return Ok((*dest).into());
    }
    let mut previous = None;
    for (mut span, _, dest) in crate::web_links::clickable(body, &visible, &defined) {
        if body[..span.start].ends_with('!') {
            span.start -= 1;
        }
        if !contains(&span) {
            continue;
        }
        if selection.start == span.end {
            previous = Some(dest);
            continue;
        }
        return Ok(references::logical(dest));
    }
    if let Some(dest) = previous {
        return Ok(references::logical(dest));
    }
    for (event, span) in
        Parser::new_ext(body, Options::ENABLE_TABLES | Options::ENABLE_MATH).into_offset_iter()
    {
        if let Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) = event
            && !dest_url.is_empty()
            && contains(&span)
        {
            return Ok(dest_url.to_string());
        }
    }
    Err("Поставьте курсор на ссылку".into())
}

impl crate::Vault {
    /// Insert indexed vault links at a drop point, never replacing the
    /// previous selection. All paths must resolve before any edit is returned.
    pub fn drop_document_links(
        &self,
        from: &str,
        source: &str,
        at: usize,
        paths: &[&str],
        format: crate::LinkFormat,
        embed: bool,
    ) -> Result<FormatEdit> {
        if paths.is_empty() || paths.len() > 256 || !source.is_char_boundary(at) {
            return Err("Выберите от 1 до 256 файлов и место вставки".into());
        }
        templates::check_body_position(source, at)?;
        if source.contains('[')
            && crate::defined_links::outgoing_markup(source)
                .into_iter()
                .any(|(span, ..)| {
                    (span.start < at && at < span.end)
                        || (at == span.start && source[..at].ends_with('!'))
                })
        {
            return Err("Вставьте документы за пределами существующей ссылки".into());
        }
        let rows = if source.contains('|') {
            crate::markdown_rows(source)
        } else {
            Vec::new()
        };
        let cell = crate::in_cell(&rows, at);
        if !cell && rows.iter().any(|r| r.source.contains(&at)) {
            return Err("Выберите место внутри ячейки или вне таблицы".into());
        }
        let mut text = String::new();
        let mut expected = std::collections::BTreeSet::new();
        let mut unique = std::collections::BTreeSet::new();
        for &path in paths {
            if self.document_kind_at(path).is_none() || !unique.insert(path) {
                return Err("Выберите разные документы из дерева файлов".into());
            }
            self.explorer_target(path)?;
            let link = self.new_link(from, path, "", None, format)?;
            if !text.is_empty() {
                text.push(if cell { ' ' } else { '\n' });
            }
            if embed {
                text.push('!');
            }
            let start = at + text.len();
            text.push_str(&link);
            expected.insert((start, at + text.len()));
        }
        let ranges = [(at..at, false)];
        let edit = if cell {
            crate::paste_live_cells(source, &ranges, crate::CellPaste::Repeat(&text))?
                .ok_or("Недоступная ячейка")?
        } else {
            paste_note_text(source, &ranges, &text, false)?
        };
        if edit.range != (at..at) || edit.text != text || !edit.body_only(source) {
            return Err("Вставка изменит границы документа".into());
        }
        let mut next = source.to_owned();
        next.insert_str(at, &text);
        for (span, ..) in crate::defined_links::occurrences(&next) {
            expected.remove(&(span.start, span.end));
        }
        if !expected.is_empty() {
            return Err("В этом месте разметка не образует отдельные ссылки".into());
        }
        Ok(edit)
    }

    /// A suggestion only. The normal create command rechecks the destination.
    pub fn missing_note_path(&self, from: &str, link: &str) -> Option<String> {
        if !self.paths.contains(from) {
            return None;
        }
        self.missing_markdown_target(from, link)
    }

    pub(crate) fn missing_markdown_target(&self, from: &str, link: &str) -> Option<String> {
        self.missing_candidates(from, link)?
            .into_iter()
            .find(|path| {
                self.destination(path)
                    .is_ok_and(|p| matches!(p.try_exists(), Ok(false)))
            })
    }

    pub(crate) fn missing_candidates(&self, from: &str, link: &str) -> Option<[String; 2]> {
        let paths = self.unresolved_paths(from, link)?;
        self.resolve(from, link).is_none().then_some(paths)
    }

    pub(crate) fn unresolved_paths(&self, from: &str, link: &str) -> Option<[String; 2]> {
        let raw = crate::references::path_part(link);
        let decoded = percent_encoding::percent_decode_str(raw)
            .decode_utf8()
            .ok()?;
        if decoded.is_empty()
            || decoded.trim() != decoded
            || decoded.contains(['#', '|', ':', '\\', '?'])
            || decoded.starts_with('/')
        {
            return None;
        }
        let name = decoded.rsplit('/').next()?;
        let md = name.to_ascii_lowercase().ends_with(".md");
        if name.is_empty() || (!md && name.contains('.')) {
            return None;
        }
        let mut local = from.split('/').collect::<Vec<_>>();
        local.pop();
        for part in decoded.split('/') {
            match part {
                "." => {}
                ".." => {
                    local.pop()?;
                }
                "" => return None,
                s => local.push(s),
            }
        }
        let mut paths = [local.join("/"), decoded.into_owned()];
        if !md {
            for path in &mut paths {
                path.push_str(".md");
            }
        }
        Some(paths)
    }
}
