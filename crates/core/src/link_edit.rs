use crate::{FormatEdit, Result, delimiters, formatting, properties, references, templates};
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::ops::Range;

pub enum LinkEdit<'a> {
    Edit,
    Remove,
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

fn intersects(r: &Range<usize>, other: &Range<usize>) -> bool {
    r.start < other.end && other.start < r.end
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
        if !self.paths.contains(from) || self.resolve(from, link).is_some() {
            return None;
        }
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
        for mut path in [local.join("/"), decoded.into_owned()] {
            if !md {
                path.push_str(".md")
            }
            if self
                .destination(&path)
                .is_ok_and(|p| matches!(p.try_exists(), Ok(false)))
            {
                return Some(path);
            }
        }
        None
    }
}
