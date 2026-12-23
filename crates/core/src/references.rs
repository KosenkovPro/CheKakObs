use super::*;
use std::borrow::Cow;

#[derive(Clone, Debug)]
pub struct Backlink {
    pub path: String,
    pub count: usize,
    pub canvas: bool,
}

pub fn link_label(link: &str) -> String {
    let (path, alias) = link.split_once('|').unwrap_or((link, ""));
    let image = path.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg"
        )
    });
    if !alias.is_empty() && !(image && alias.split('x').all(|v| v.parse::<usize>().is_ok())) {
        return alias.to_string();
    }
    percent_encoding::percent_decode_str(path)
        .decode_utf8_lossy()
        .into_owned()
}

pub fn fragment_row(text: &str, link: &str) -> Option<u32> {
    fragment_range(text, link).map(|range| range.start as u32)
}

pub(super) fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    let tail = &line[level..];
    ((1..=6).contains(&level) && (tail.is_empty() || tail.starts_with([' ', '\t'])))
        .then(|| (level, tail.trim()))
}

#[derive(Debug)]
pub struct Heading {
    pub row: usize,
    pub end: usize,
    pub level: usize,
    pub depth: usize,
    pub title: String,
    pub source_title: String,
    pub underline: Option<usize>,
}

// The block parser supplies source ranges, including Setext underlines.
// Only root blocks may divide a document into movable sections.
pub fn outline(text: &str) -> Vec<Heading> {
    use pulldown_cmark::{Event, Parser, Tag};
    let body = properties::body(text);
    let offset = text[..text.len() - body.len()].lines().count();
    let mut headings: Vec<Heading> = vec![];
    let mut stack: Vec<usize> = vec![];
    let mut nesting = 0usize;
    let mut pos = 0;
    let mut row = offset;
    for (event, span) in Parser::new(body).into_offset_iter() {
        let level = match event {
            Event::Start(tag) => {
                nesting += 1;
                let Tag::Heading { level, .. } = tag else {
                    continue;
                };
                if nesting != 1 {
                    continue;
                }
                level as usize
            }
            Event::End(_) => {
                nesting -= 1;
                continue;
            }
            _ => continue,
        };
        row += body[pos..span.start]
            .bytes()
            .filter(|&b| b == b'\n')
            .count();
        pos = span.start;
        let block = body[span].trim_end_matches(['\n', '\r']);
        let (title, underline) = if !block.contains('\n')
            && let Some((_, title)) = heading(block.trim_start())
        {
            (atx_title(title), None)
        } else {
            let Some((title, _)) = block.rsplit_once('\n') else {
                continue;
            };
            (
                title.lines().map(str::trim).collect::<Vec<_>>().join(" "),
                Some(row + title.lines().count()),
            )
        };
        while let Some(&i) = stack.last()
            && headings[i].level >= level
        {
            headings[i].end = row;
            stack.pop();
        }
        headings.push(Heading {
            row,
            end: 0,
            level,
            depth: stack.len(),
            title: markup::plain_title(&title),
            source_title: title,
            underline,
        });
        stack.push(headings.len() - 1);
    }
    let end = offset + body.lines().count();
    for i in stack {
        headings[i].end = end
    }
    headings
}

fn atx_title(title: &str) -> String {
    let stripped = title.trim_end_matches('#');
    if stripped.is_empty() || stripped.ends_with([' ', '\t']) {
        stripped.trim_end().to_owned()
    } else {
        title.to_owned()
    }
}
pub(super) fn block_id(line: &str) -> Option<&str> {
    let id = line.split_whitespace().next_back()?;
    let name = id.strip_prefix('^')?;
    (!name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')).then_some(id)
}

// Ranges use the original file's zero-based row numbers, including front matter.
pub(super) fn fragment_range(text: &str, link: &str) -> Option<std::ops::Range<usize>> {
    let fragment = link.split('|').next()?.split_once('#')?.1;
    let needle = percent_encoding::percent_decode_str(fragment)
        .decode_utf8()
        .ok()?;
    if needle.starts_with('^') {
        let body = properties::body(text);
        let offset = text[..text.len() - body.len()].lines().count();
        let mut blocks = Vec::new();
        let visible = scan_code(body, Some(&mut blocks));
        let lines = visible.lines().collect::<Vec<_>>();
        let marker = lines
            .iter()
            .position(|line| block_id(line) == Some(needle.as_ref()))?;
        let separate = lines[marker].trim() == needle;
        let mut end = marker + 1;
        if separate {
            end = marker;
            // Masked code looks blank. Only skip physically empty lines here.
            let original = body.lines().take(marker).collect::<Vec<_>>();
            while end > 0 && original[end - 1].trim().is_empty() {
                end -= 1;
            }
            if let Some(b) = blocks.iter().find(|b| b.end == end) {
                return Some(offset + b.start..offset + b.end);
            }
        }
        if let Some(rows) = crate::block_links::marked_rows(text, offset + end, separate) {
            return Some(rows);
        }
        let mut start = end.checked_sub(1)?;
        static LIST: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r"^\s*(?:[-*+]|\d+[.)])\s").unwrap());
        let headings = outline(body);
        let boundary = headings
            .iter()
            .rev()
            .find(|h| h.row <= start)
            .map_or(0, |h| h.underline.unwrap_or(h.row) + 1);
        if separate || !LIST.is_match(lines[start]) {
            while start > boundary {
                let prior = lines[start - 1];
                if prior.trim().is_empty()
                    || block_id(prior).is_some()
                    || (!separate && LIST.is_match(prior))
                {
                    break;
                }
                start -= 1;
            }
        }
        return Some(offset + start..offset + end);
    }
    let parts = needle
        .split('#')
        .map(|s| s.trim().to_lowercase())
        .collect::<Vec<_>>();
    if parts.iter().any(String::is_empty) {
        return None;
    }
    let mut ancestors = vec![];
    for h in outline(text) {
        ancestors.truncate(h.depth);
        ancestors.push((h.title.to_lowercase(), h.source_title.to_lowercase()));
        if ancestors.len() >= parts.len()
            && ancestors
                .iter()
                .rev()
                .zip(parts.iter().rev())
                .all(|((title, source), part)| part == title || part == source)
        {
            return Some(h.row..h.end);
        }
    }
    None
}

pub(crate) fn mask_code(text: &str) -> Cow<'_, str> {
    scan_code(text, None)
}

#[derive(Default)]
pub(super) struct Block {
    pub start: usize,
    pub end: usize,
    pub content_start: usize,
    pub language: String,
    pub text: String,
}

pub(super) fn scan_code<'a>(text: &'a str, mut blocks: Option<&mut Vec<Block>>) -> Cow<'a, str> {
    use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd};
    if !text.contains(['`', '\t', '$']) && !text.contains("~~~") && !text.contains("    ") {
        return Cow::Borrowed(text);
    }
    let body = properties::body(text);
    let offset = text.len() - body.len();
    let mut bytes = None;
    let mut previous = 0;
    let mut row = 0;
    let mut current: Option<Block> = None;
    for (event, span) in
        Parser::new_ext(body, pulldown_cmark::Options::ENABLE_MATH).into_offset_iter()
    {
        if let Some(list) = blocks.as_mut() {
            match &event {
                Event::Start(Tag::CodeBlock(kind)) => {
                    let start = offset + span.start;
                    row += text[previous..start]
                        .bytes()
                        .filter(|&b| b == b'\n')
                        .count();
                    previous = start;
                    let language = match kind {
                        CodeBlockKind::Fenced(info) => {
                            info.split_whitespace().next().unwrap_or("").to_string()
                        }
                        CodeBlockKind::Indented => String::new(),
                    };
                    current = Some(Block {
                        start: row,
                        end: row + body[span.clone()].lines().count().max(1),
                        content_start: row + usize::from(kind.is_fenced()),
                        language,
                        text: String::new(),
                    });
                }
                Event::Text(s) if let Some(b) = current.as_mut() => b.text.push_str(s),
                Event::End(TagEnd::CodeBlock) if let Some(b) = current.take() => list.push(b),
                _ => {}
            }
        }
        if matches!(
            event,
            Event::Code(_)
                | Event::InlineMath(_)
                | Event::DisplayMath(_)
                | Event::Start(Tag::CodeBlock(_))
        ) {
            let buffer = bytes.get_or_insert_with(|| text.as_bytes().to_vec());
            // Keep UTF-8 byte positions and physical line boundaries intact.
            for b in &mut buffer[offset + span.start..offset + span.end] {
                if !matches!(*b, b'\r' | b'\n') {
                    *b = b' '
                }
            }
        }
    }
    bytes.map_or(Cow::Borrowed(text), |v| {
        Cow::Owned(String::from_utf8(v).expect("whole code ranges"))
    })
}
impl Vault {
    pub fn backlinks(&self, target: &str) -> Result<Vec<Backlink>> {
        if !self.paths.contains(target) {
            return Err("Нет такой заметки".into());
        }
        Ok(self.link_index()?.backlinks(target))
    }
}

#[derive(Debug, PartialEq)]
pub struct Outgoing {
    pub target: String,
    pub label: String,
    pub count: usize,
}

/// Keep source order and preserve the original target for fragment navigation.
pub fn outgoing(text: &str) -> Vec<Outgoing> {
    let mut found = std::collections::HashMap::new();
    let mut rows: Vec<Outgoing> = vec![];
    for (range, _, target) in crate::graph::inline_links(text) {
        let caption = crate::graph::inline_label(&text[range], target);
        let label = if caption.trim().is_empty() {
            link_label(target)
        } else {
            caption
        };
        let key = (target.split('|').next().unwrap_or(target), label.clone());
        let index = *found.entry(key).or_insert_with(|| {
            rows.push(Outgoing {
                target: target.to_owned(),
                label,
                count: 0,
            });
            rows.len() - 1
        });
        rows[index].count += 1;
    }
    rows
}

#[test]
fn outgoing_uses_visible_captions_and_preserves_destinations() {
    let rows = outgoing(
        "[Пробел](Ёж%2042.md) [[А#^id|блок]] [[А#^id|блок]]\n\x60[[нет]]\x60 ![[образец.svg|64]] [[А#^id|ещё]]",
    );
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].label, "Пробел");
    assert_eq!(rows[0].target, "Ёж%2042.md");
    assert_eq!(rows[1].target, "А#^id|блок");
    assert_eq!(rows[1].count, 2);
    assert_eq!(rows[2].label, "образец.svg");
    assert_eq!(rows[3].label, "ещё");
}
