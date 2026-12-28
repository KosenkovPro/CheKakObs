use crate::{FormatEdit, Result, delimiters, formatting, properties, references, templates};
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageSize {
    Select,
    Reset,
    Set(u32, Option<u32>),
}

pub enum LinkEdit<'a> {
    Edit,
    Remove,
    ToggleEmbed,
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
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) => {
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
        if raw.contains(['\n', '\r']) || (!raw.is_empty() && raw.trim().is_empty()) {
            return Err("Выделите текст в одной строке".into());
        }
        let start = range.start + raw.len() - raw.trim_start().len();
        let label = raw.trim();
        let target = start..start + label.len();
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
            LinkEdit::ToggleEmbed | LinkEdit::Caption | LinkEdit::ImageSize(_)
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
                        replacement.push_str(&source[..caption.end + 1]);
                    }
                    caption
                } else {
                    let prefix = &src[outer.start + 1..*pos];
                    let label = prefix
                        .strip_suffix("](<")
                        .or_else(|| prefix.strip_suffix("]("))
                        .ok_or("Не удалось определить подпись")?;
                    1..1 + label.len()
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
                LinkEdit::ToggleEmbed | LinkEdit::Caption | LinkEdit::ImageSize(_) => {
                    unreachable!()
                }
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
                        let head = &src[outer.start + 1..*pos];
                        head.strip_suffix("](<")
                            .or_else(|| head.strip_suffix("]("))
                            .ok_or("Не удалось определить подпись")?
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
                    let selected_caption = target.start == outer.start + 1
                        && target.end <= *pos
                        && matches!(&src[target.end..*pos], "](" | "](<");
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
    if src[edit.range.clone()] == edit.text {
        edit.range = 0..0;
        edit.text.clear();
    }
    Ok(edit)
}

/// Resolve against the live buffer. Do not follow a link hidden by code,
/// frontmatter or an Obsidian comment.
pub fn cursor_link(src: &str, selections: &[(Range<usize>, bool)]) -> Result<String> {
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
    let contains = |r: &Range<usize>| r.start <= selection.start && selection.end <= r.end;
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
        if contains(&span)
            && let Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) = event
            && !dest_url.is_empty()
        {
            return Ok(dest_url.to_string());
        }
    }
    Err("Поставьте курсор на ссылку".into())
}

impl crate::Vault {
    /// A suggestion only. The normal create command rechecks the destination.
    pub fn missing_note_path(&self, from: &str, link: &str) -> Option<String> {
        if !self.paths.contains(from) {
            return None;
        }
        self.missing_markdown_target(from, link)
    }

    pub(crate) fn missing_markdown_target(&self, from: &str, link: &str) -> Option<String> {
        self.missing_candidates(from, link)?.into_iter().find(|path| {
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
