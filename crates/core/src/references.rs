use super::*;
use std::borrow::Cow;
mod navigation;
pub use navigation::{NavigationHeading, navigation_outline};

#[derive(Clone, Debug)]
pub struct Backlink {
    pub path: String,
    pub count: usize,
    pub canvas: bool,
}

/// In a table the backslash before the alias pipe belongs to the
/// delimiter. Keep the path a slice of the source for byte-exact edits.
pub(crate) fn address(link: &str) -> &str {
    match link.split_once('|') {
        Some((head, _)) => head.strip_suffix('\\').unwrap_or(head),
        None => link,
    }
}
pub(crate) fn path_part(link: &str) -> &str {
    let addr = address(link);
    addr.split_once('#').map_or(addr, |(path, _)| path)
}
/// Classify the spelling that actually resolved. A literal filename with
/// "%2F" takes precedence over decoding the same bytes as a directory separator.
pub(crate) fn qualified(raw: &str, resolved: &str) -> bool {
    if raw.contains('/') {
        return true;
    }
    if !raw
        .as_bytes()
        .windows(3)
        .any(|s| s.eq_ignore_ascii_case(b"%2f"))
    {
        return false;
    }
    let file = resolved.rsplit('/').next().unwrap_or(resolved);
    let file = crate::file_paths::key(file);
    let raw = crate::file_paths::key(raw);
    file != raw && file.strip_suffix(".md") != Some(raw.as_ref())
}

pub(crate) fn logical(link: &str) -> String {
    link.replace("\\|", "|")
}

pub fn link_label(link: &str) -> String {
    wiki_label(link, true)
}

pub(crate) fn wiki_label(link: &str, embedded: bool) -> String {
    let path = address(link);
    let alias = link.split_once('|').map_or("", |(_, s)| s);
    let alias = if embedded && !alias.is_empty() && {
        let name = path_part(link);
        crate::pictures::is_image(name)
            || (name.contains('%')
                && percent_encoding::percent_decode_str(name)
                    .decode_utf8()
                    .is_ok_and(|decoded| crate::pictures::is_image(&decoded)))
    } {
        crate::pictures::sized_caption(alias).unwrap_or(alias)
    } else {
        alias
    };
    if !alias.is_empty() {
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

#[derive(Debug, PartialEq, Eq)]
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
    let (source, comments) = crate::delimiters::project(text);
    let mut headings = outline_projected(&source, &comments, None);
    if !comments.is_empty() {
        // Keep literal spellings for old fragment links. The reader uses the
        // projected lengths instead, since its source has masked comments.
        let mut lines = text.lines().enumerate().peekable();
        for h in &mut headings {
            while lines.peek().is_some_and(|(row, _)| *row < h.row) {
                lines.next();
            }
            if let Some(end) = h.underline {
                h.source_title = lines
                    .by_ref()
                    .take(end - h.row)
                    .map(|(_, line)| line.trim())
                    .collect::<Vec<_>>()
                    .join(" ");
            } else if let Some((_, line)) = lines.next()
                && let Some((_, title)) = heading(line.trim_start())
            {
                h.source_title = atx_title(title).to_owned();
            }
        }
    }
    headings
}

struct HeadingBlock<'a> {
    row: usize,
    end: usize,
    level: usize,
    depth: usize,
    title: &'a str,
    underline: Option<usize>,
}

// One hierarchy for outline, section actions, reading and editor folding.
// Folding does not resolve links or allocate rendered titles.
fn heading_blocks(text: &str) -> Vec<HeadingBlock<'_>> {
    use pulldown_cmark::{Event, Options, Parser, Tag};
    let body = properties::body(text);
    let offset = text[..text.len() - body.len()].lines().count();
    let mut headings: Vec<HeadingBlock<'_>> = vec![];
    let mut stack: Vec<usize> = vec![];
    let mut nesting = 0usize;
    let mut pos = 0;
    let mut row = offset;
    for (event, span) in
        Parser::new_ext(body, Options::ENABLE_MATH | Options::ENABLE_FOOTNOTES).into_offset_iter()
    {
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
            (title, Some(row + title.lines().count()))
        };
        while let Some(&i) = stack.last()
            && headings[i].level >= level
        {
            headings[i].end = row;
            stack.pop();
        }
        headings.push(HeadingBlock {
            row,
            end: 0,
            level,
            depth: stack.len(),
            title,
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

/// Zero-based physical lines. A fold keeps the entire title through
/// header_row visible, with end exclusive. Empty sections still reserve
/// their title lines so the syntax highlighter cannot hide the next title.
#[derive(Clone, Copy, Debug)]
pub struct SectionFold {
    pub row: usize,
    pub header_row: usize,
    pub body_row: usize,
    pub level: usize,
    pub end: usize,
}

pub fn section_folds(text: &str) -> Vec<SectionFold> {
    if !text.contains(['#', '=', '-']) {
        return Vec::new();
    }
    let body = properties::body(text);
    if text.starts_with("---")
        && body.len() == text.len()
        && (text.starts_with("---\n") || text.starts_with("---\r\n"))
    {
        return Vec::new();
    }
    let (projected, _) = crate::delimiters::project(text);
    let headings = heading_blocks(&projected);
    if headings.is_empty() {
        return Vec::new();
    }
    let blank: Vec<_> = text.lines().map(|line| line.trim().is_empty()).collect();
    headings
        .into_iter()
        .map(|h| {
            let body_row = h.underline.unwrap_or(h.row) + 1;
            let mut end = h.end;
            while end > body_row && blank.get(end - 1) == Some(&true) {
                end -= 1;
            }
            SectionFold {
                row: h.row,
                level: h.level,
                end,
                body_row,
                header_row: h.underline.map_or(h.row, |line| line - 1),
            }
        })
        .collect()
}

pub(crate) fn outline_projected<'a>(
    text: &'a str,
    comments: &[std::ops::Range<usize>],
    known: Option<&[crate::defined_links::Link<'a>]>,
) -> Vec<Heading> {
    let links = std::cell::OnceCell::new();
    heading_blocks(text)
        .into_iter()
        .map(|h| {
            let HeadingBlock {
                row,
                end,
                level,
                depth,
                title,
                underline,
            } = h;
            let start = if title.is_empty() {
                0
            } else {
                title.as_ptr() as usize - text.as_ptr() as usize
            };
            let refs = if title.contains(['[', '<']) {
                known.unwrap_or_else(|| {
                    links
                        .get_or_init(|| {
                            let defined = crate::defined_links::Defined::parse(text);
                            crate::web_links::clickable(text, &mask_code(text), &defined)
                                .collect::<Vec<_>>()
                        })
                        .as_slice()
                })
            } else {
                &[]
            };
            Heading {
                row,
                end,
                level,
                depth,
                title: markup::plain_title(title, start, comments, refs),
                source_title: if underline.is_some() {
                    title.lines().map(str::trim).collect::<Vec<_>>().join(" ")
                } else {
                    title.to_owned()
                },
                underline,
            }
        })
        .collect()
}

pub(super) fn atx_title(title: &str) -> &str {
    let stripped = title.trim_end_matches('#');
    if stripped.is_empty() || stripped.ends_with([' ', '\t']) {
        stripped.trim_end()
    } else {
        title
    }
}
pub(super) fn block_id(line: &str) -> Option<&str> {
    let id = line.split_whitespace().next_back()?;
    let name = id.strip_prefix('^')?;
    (!name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')).then_some(id)
}

pub(super) fn block_html_comments(visible: &str, base: usize) -> Vec<std::ops::Range<usize>> {
    if !visible[base..].contains('^') {
        return Vec::new();
    }
    html_comments(visible, base)
}

pub(super) fn html_comments(visible: &str, base: usize) -> Vec<std::ops::Range<usize>> {
    let mut html = vec![];
    let mut pos = base;
    while let Some(open) = visible[pos..].find("<!--") {
        let start = pos + open;
        pos = visible[start + 4..]
            .find("-->")
            .map_or(visible.len(), |n| start + 4 + n + 3);
        html.push(start..pos);
    }
    html
}

/// Return only the marker's byte range within this line. Never infer a
/// suffix from whitespace inserted by the code or comment masks.
pub(super) fn block_suffix(
    raw: &str,
    masked: &str,
    at: usize,
    html: &[std::ops::Range<usize>],
) -> Option<std::ops::Range<usize>> {
    if !raw.contains('^') {
        return None;
    }
    let id = block_id(raw)?;
    let end = raw.trim_end().len();
    let range = end - id.len()..end;
    let byte = at + range.start;
    if masked.get(range.clone()) != Some(id)
        || html
            .get(html.partition_point(|r| r.end <= byte))
            .is_some_and(|r| r.contains(&byte))
    {
        return None;
    }
    Some(range)
}

pub(super) struct BlockTarget<'a> {
    pub id: &'a str,
    pub marker: usize,
    pub rows: std::ops::Range<usize>,
}

// Resolve all markers in source order for completion and publishing, or just
// one id for navigation. Duplicate ids are not addressable within a note.
pub(super) fn block_targets<'a>(text: &'a str, only: Option<&str>) -> Vec<BlockTarget<'a>> {
    indexed_blocks(text, only, &mut Default::default())
}

pub(super) fn indexed_blocks<'a>(
    text: &'a str,
    only: Option<&str>,
    counts: &mut std::collections::HashMap<&'a str, usize>,
) -> Vec<BlockTarget<'a>> {
    scan_blocks(text, only, counts, |_, _| {})
}

/// All visible block IDs in source order, including unaddressable ones.
/// Never synthesize an anchor when browsing the document.
pub struct BlockMarker<'a> {
    pub id: &'a str,
    pub row: usize,
    pub start: Option<usize>,
    /// Exclusive physical row, absent for duplicates and orphans.
    pub end: Option<usize>,
    pub duplicate: bool,
}

pub fn block_markers(text: &str) -> Vec<BlockMarker<'_>> {
    let mut markers = Vec::new();
    let mut counts = std::collections::HashMap::new();
    let targets = scan_blocks(text, None, &mut counts, |id, row| {
        markers.push(BlockMarker {
            id,
            row,
            start: None,
            end: None,
            duplicate: false,
        });
    });
    let mut targets = targets.into_iter().peekable();
    for marker in &mut markers {
        marker.duplicate = counts[marker.id] > 1;
        if let Some(target) = targets.next_if(|t| t.marker == marker.row) {
            marker.start = Some(target.rows.start);
            marker.end = Some(target.rows.end);
        }
    }
    markers
}

fn scan_blocks<'a>(
    text: &'a str,
    only: Option<&str>,
    counts: &mut std::collections::HashMap<&'a str, usize>,
    mut marker: impl FnMut(&'a str, usize),
) -> Vec<BlockTarget<'a>> {
    let body = properties::body(text);
    if !body.contains('^') || only.is_some_and(|id| !body.contains(id)) {
        return vec![];
    }
    let base = text.len() - body.len();
    let first = text[..base].lines().count();
    let mut code = vec![];
    let visible = scan_code(text, Some(&mut code));
    let comments = crate::delimiters::comments(&visible, base);
    let html = block_html_comments(&visible, base);
    let mut markers = vec![];
    let mut last_marker = None;
    let mut previous = None;
    let mut start = base;
    for (index, line) in body.split_inclusive('\n').enumerate() {
        let row = first + index;
        let at = start;
        start += line.len();
        let raw = line.trim_end_matches(['\r', '\n']);
        if raw.trim().is_empty() {
            continue;
        }
        let prior = previous.replace(row);
        let Some(suffix) = block_suffix(raw, &visible[at..start], at, &html) else {
            continue;
        };
        let byte = at + suffix.start;
        if comments
            .get(comments.partition_point(|r| r.end <= byte))
            .is_some_and(|r| r.contains(&byte))
        {
            continue;
        }
        let id = &raw[suffix];
        let separate = raw.trim() == id;
        let preceding = last_marker.replace((row, separate));
        if only.is_some_and(|wanted| wanted != id) {
            continue;
        }
        marker(id, row);
        *counts.entry(id).or_insert(0usize) += 1;
        let end = if separate {
            let Some(prior) = prior else { continue };
            if preceding == Some((prior, true)) {
                continue;
            }
            prior + 1
        } else {
            row + 1
        };
        let boundary = preceding.map_or(first, |(row, _)| row + 1);
        markers.push((id, row, end, separate, boundary));
    }
    markers.retain(|(id, ..)| counts[id] == 1);
    if markers.is_empty() {
        return vec![];
    }

    let roots = crate::block_links::marked_roots(text);
    let lines = visible.lines().collect::<Vec<_>>();
    let mut headings = None;
    static LIST: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^\s*(?:[-*+]|\d+[.)])\s").unwrap());
    let mut out = Vec::new();
    for (id, marker, end, separate, boundary) in markers {
        let mut start = end - 1;
        let block = code.get(code.partition_point(|b| b.end < end));
        let root = roots.get(roots.partition_point(|(rows, _)| rows.end < end));
        if separate && let Some(b) = block.filter(|b| b.end == end) {
            start = b.start;
        } else if let Some((rows, _)) =
            root.filter(|(rows, whole)| rows.end == end && (separate || !whole))
        {
            start = rows.start;
        } else if separate || !LIST.is_match(lines[start]) {
            let outline = headings.get_or_insert_with(|| outline(text));
            let n = outline.partition_point(|h| h.row <= start);
            let heading = outline[..n].last();
            // The underline is part of the preceding Setext heading. A
            // standalone block ID targets the title, not a row of dashes.
            if separate && let Some(h) = heading.filter(|h| h.underline == Some(start)) {
                start = h.row;
            }
            let boundary = heading.map_or(first, |h| h.underline.unwrap_or(h.row) + 1);
            while start > boundary {
                let prior = lines[start - 1];
                if prior.trim().is_empty() || block_id(prior).is_some() {
                    break;
                }
                start -= 1;
                // Include the parent bullet for a continuation, never its sibling.
                if !separate && LIST.is_match(prior) {
                    break;
                }
            }
        }
        // Two inline markers may be in the same CommonMark paragraph. A
        // standalone marker for a whole list can still contain item markers.
        if !separate {
            start = start.max(boundary);
        }
        out.push(BlockTarget {
            id,
            marker,
            rows: start..end,
        });
    }
    out
}

// Ranges use the original file's zero-based row numbers, including front matter.
pub(super) fn fragment_range(text: &str, link: &str) -> Option<std::ops::Range<usize>> {
    match resolve_fragment(text, link) {
        FragmentResolution::Found { rows, .. } => Some(rows),
        _ => None,
    }
}

/// Source rows are zero-based, including YAML. A standalone marker can be
/// outside the half-open range of the block that it identifies.
#[derive(Debug, PartialEq, Eq)]
pub enum FragmentResolution {
    Found {
        rows: std::ops::Range<usize>,
        marker: Option<usize>,
    },
    DuplicateBlock(Vec<usize>),
    OrphanBlock(usize),
    Missing,
    Invalid,
}

impl FragmentResolution {
    pub fn into_range(self, lang: UiLanguage) -> Result<std::ops::Range<usize>> {
        use FragmentResolution::*;
        let reason = match self {
            Found { rows, .. } => return Ok(rows),
            DuplicateBlock(rows) => {
                let mut numbers = rows
                    .iter()
                    .take(5)
                    .map(|row| (row + 1).to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                if rows.len() > 5 {
                    numbers.push_str(", …");
                }
                format!(
                    "{} {numbers}",
                    lang.text(
                        "Идентификатор блока повторяется в строках",
                        "Duplicate block ID on lines"
                    )
                )
            }
            OrphanBlock(row) => format!(
                "{} {}",
                lang.text(
                    "Нет блока для идентификатора в строке",
                    "No block for ID on line"
                ),
                row + 1
            ),
            Invalid => lang
                .text("Некорректный фрагмент", "Invalid fragment")
                .to_owned(),
            Missing => lang
                .text("Фрагмент не найден", "Fragment not found")
                .to_owned(),
        };
        Err(reason)
    }
}

pub fn resolve_fragment(text: &str, link: &str) -> FragmentResolution {
    use FragmentResolution::*;
    let Some((_, fragment)) = address(link).split_once('#') else {
        return Invalid;
    };
    let Ok(needle) = percent_encoding::percent_decode_str(fragment).decode_utf8() else {
        return Invalid;
    };
    if needle.starts_with('^') {
        if block_id(&needle) != Some(needle.as_ref()) {
            return Invalid;
        }
        let mut positions = Vec::new();
        let targets = scan_blocks(text, Some(&needle), &mut Default::default(), |_, row| {
            positions.push(row)
        });
        return match positions.as_slice() {
            [] => Missing,
            [row] => targets
                .into_iter()
                .next()
                .map_or(OrphanBlock(*row), |t| Found {
                    rows: t.rows,
                    marker: Some(t.marker),
                }),
            _ => DuplicateBlock(positions),
        };
    }
    if needle.trim().is_empty() {
        return Invalid;
    }
    let roots = outline(text);
    // Keep existing root destinations even when an earlier quote has the same title.
    heading_range(&roots, fragment)
        .or_else(|| {
            let count = roots.len();
            let all = navigation::with_roots(text, roots);
            if all.len() == count {
                return None;
            }
            navigation_match(&all, fragment)
        })
        .map_or(Missing, |rows| Found { rows, marker: None })
}

/// Comparison only. Preserve original titles in links, source offsets and edits.
pub fn heading_key(title: &str) -> String {
    crate::file_paths::key(title).into_owned()
}

/// Decode the title components of a local heading path. Split before
/// decoding to distinguish a literal %23 from a level separator.
pub fn heading_fragment_parts(fragment: &str) -> Option<Vec<String>> {
    // Heading levels restart inside containers. Keep an overflow part
    // so a long address can never accidentally resolve to its prefix.
    fragment
        .splitn(65, '#')
        .map(|part| {
            percent_encoding::percent_decode_str(part)
                .decode_utf8()
                .ok()
                .map(|part| heading_key(part.trim()))
        })
        .collect()
}

// '#' separates headings. A literal '%' in the title is encoded as %25.
pub(super) fn heading_range(
    headings: &[Heading],
    fragment: &str,
) -> Option<std::ops::Range<usize>> {
    range_in(headings.iter(), fragment)
}

fn navigation_match(
    headings: &[NavigationHeading],
    fragment: &str,
) -> Option<std::ops::Range<usize>> {
    range_in(headings.iter().map(|h| &**h), fragment)
}

pub(crate) fn navigation_range(
    headings: &[NavigationHeading],
    fragment: &str,
) -> Option<std::ops::Range<usize>> {
    range_in(
        headings.iter().filter(|h| !h.nested).map(|h| &**h),
        fragment,
    )
    .or_else(|| navigation_match(headings, fragment))
}

fn range_in<'a>(
    headings: impl Iterator<Item = &'a Heading> + Clone,
    fragment: &str,
) -> Option<std::ops::Range<usize>> {
    let parts = heading_fragment_parts(fragment)?;
    if parts.len() <= 64
        && let Some(rows) = matching_trails(headings.clone(), &parts).next()
    {
        return Some(rows);
    }
    if parts.len() < 2 {
        return None;
    }
    // A handwritten link such as [[#C#]] can contain a literal hash.
    let title = percent_encoding::percent_decode_str(fragment)
        .decode_utf8()
        .ok()?;
    matching_trails(headings, &[heading_key(title.trim())]).next()
}

fn matching_trails<'a: 'p, 'p>(
    headings: impl Iterator<Item = &'a Heading> + 'p,
    parts: &'p [String],
) -> impl Iterator<Item = std::ops::Range<usize>> + 'p {
    let valid = !parts.is_empty() && !parts.iter().any(String::is_empty);
    let mut ancestors = vec![];
    headings.filter_map(move |h| {
        ancestors.truncate(h.depth);
        ancestors.push((heading_key(&h.title), heading_key(&h.source_title)));
        (valid
            && ancestors.len() >= parts.len()
            && ancestors
                .iter()
                .rev()
                .zip(parts.iter().rev())
                .all(|((title, source), part)| part == title || part == source))
        .then_some(h.row..h.end)
    })
}

/// Imported fragments may contain a literal hash or percent sequence. Avoid
/// saving a permanent bookmark if those readings would point to different rows.
pub(crate) fn unique_navigation_row(
    headings: &[NavigationHeading],
    fragment: &str,
) -> Option<usize> {
    let headings = headings.iter().map(|h| &**h);
    let mut variants = vec![vec![heading_key(fragment.trim())]];
    if let Some(parts) = heading_fragment_parts(fragment) {
        variants.push(parts);
    }
    if fragment.contains('%') && fragment.contains('#') {
        variants.push(
            fragment
                .splitn(65, '#')
                .map(|p| heading_key(p.trim()))
                .collect(),
        );
        if let Ok(title) = percent_encoding::percent_decode_str(fragment).decode_utf8() {
            variants.push(vec![heading_key(title.trim())]);
        }
    }
    variants.sort_unstable();
    variants.dedup();
    let mut found = None;
    for parts in variants {
        if parts.len() > 64 {
            continue;
        }
        for rows in matching_trails(headings.clone(), &parts) {
            if found.is_some_and(|row| row != rows.start) {
                return None;
            }
            found = Some(rows.start);
        }
    }
    found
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

pub(super) fn scan_code<'a>(text: &'a str, blocks: Option<&mut Vec<Block>>) -> Cow<'a, str> {
    scan_code_and_lists(text, blocks, None)
}

pub(super) fn scan_code_and_lists<'a>(
    text: &'a str,
    mut blocks: Option<&mut Vec<Block>>,
    mut lists: Option<&mut crate::reading_layout::Structure>,
) -> Cow<'a, str> {
    use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd};
    if !text.contains(['`', '\t', '$'])
        && !text.contains("~~~")
        && !text.contains("    ")
        && (lists.is_none() || !text.contains(['-', '+', '*', '.', ')']))
    {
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
        if let Some(structure) = lists.as_deref_mut()
            && matches!(
                &event,
                Event::Start(Tag::List(_) | Tag::Item) | Event::End(TagEnd::List(_))
            )
        {
            structure.observe(&event, offset + span.start..offset + span.end);
        }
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

#[derive(Debug, PartialEq, Clone, Copy)]
pub(crate) enum LinkSyntax {
    Wiki,
    Inline,
    Reference,
}

#[derive(Debug, PartialEq)]
struct Occurrence {
    row: u32,
    span: std::ops::Range<usize>,
    embedded: bool,
    syntax: LinkSyntax,
}

#[derive(Debug, PartialEq)]
pub struct Outgoing {
    pub target: String,
    pub label: String,
    pub count: usize,
    revision: blake3::Hash,
    locations: Vec<Occurrence>,
    pub embed_count: usize,
}

impl Outgoing {
    pub fn embedded(&self, index: usize) -> Option<bool> {
        self.locations.get(index).map(|item| item.embedded)
    }

    pub(crate) fn has_syntax(&self, syntax: LinkSyntax) -> bool {
        self.locations.iter().any(|item| item.syntax == syntax)
    }

    /// Return the original markup, including any alias and fragment, only for
    /// the editor snapshot that supplied this occurrence.
    pub fn spelling<'a>(&self, text: &'a str, index: usize) -> Option<&'a str> {
        let span = &self.locations.get(index)?.span;
        if blake3::hash(text.as_bytes()) != self.revision {
            return None;
        }
        text.get(span.clone())
    }

    pub(crate) fn context<'a>(&self, text: &'a str, index: usize) -> Option<(&'a str, &'a str)> {
        let span = &self.locations.get(index)?.span;
        let left = text.get(..span.start)?;
        let right = text.get(span.end..)?;
        let start = left
            .char_indices()
            .rev()
            .take(28)
            .take_while(|(_, c)| !matches!(c, '\r' | '\n'))
            .last()
            .map_or(left.len(), |(i, _)| i);
        let end = right
            .char_indices()
            .take(38)
            .take_while(|(_, c)| !matches!(c, '\r' | '\n'))
            .last()
            .map_or(0, |(i, c)| i + c.len_utf8());
        Some((&left[start..], &right[..end]))
    }

    /// Build only the visible page of excerpts. Navigation still checks the
    /// full source revision and selects the entire original spelling.
    pub fn location(&self, text: &str, index: usize) -> Option<crate::SearchHit> {
        let Occurrence { row, span, .. } = self.locations.get(index)?;
        let raw = text.get(span.clone())?;
        let (before, after) = self.context(text, index)?;
        let mut matched: String = raw.chars().take(64).collect();
        if matched.len() < raw.len() {
            matched.push('…');
        }
        Some(crate::SearchHit {
            line_offset: 0,
            span: span.clone(),
            row: *row,
            revision: self.revision,
            canvas_raw_span: None,
            canvas: None,
            before: before.to_owned(),
            matched,
            after: after.to_owned(),
        })
    }
}

/// Keep source order and preserve the original target for fragment navigation.
pub fn outgoing(text: &str) -> Vec<Outgoing> {
    let mut found = std::collections::HashMap::new();
    let mut rows: Vec<Outgoing> = vec![];
    let revision = blake3::hash(text.as_bytes());
    let mut cursor = 0;
    let mut row = 0u32;
    for (mut range, destination, target) in crate::defined_links::outgoing_markup(text) {
        let syntax = if !range.contains(&destination) {
            LinkSyntax::Reference
        } else if text[range.clone()].starts_with("[[") {
            LinkSyntax::Wiki
        } else {
            LinkSyntax::Inline
        };
        if range.start < cursor {
            cursor = 0;
            row = 0;
        }
        row += text[cursor..range.start]
            .bytes()
            .filter(|&b| b == b'\n')
            .count() as u32;
        cursor = range.start;
        let embedded = range.start > 0
            && text.as_bytes()[range.start - 1] == b'!'
            && !crate::delimiters::escaped(text, range.start - 1);
        let caption = if embedded && syntax == LinkSyntax::Wiki {
            link_label(target)
        } else {
            crate::graph::inline_label(&text[range.clone()], target)
        };
        let label = if caption.trim().is_empty() {
            link_label(target)
        } else {
            caption
        };
        let label = logical(&label);
        let key = (address(target), label.clone());
        let index = *found.entry(key).or_insert_with(|| {
            rows.push(Outgoing {
                target: logical(target),
                label,
                count: 0,
                revision,
                locations: Vec::new(),
                embed_count: 0,
            });
            rows.len() - 1
        });
        if embedded {
            range.start -= 1;
            rows[index].embed_count += 1;
        }
        rows[index].locations.push(Occurrence {
            row,
            span: range,
            embedded,
            syntax,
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

#[test]
fn numeric_image_alias_is_only_a_dimension_for_embeds() {
    let rows = outgoing("[[Рис.png|64]] ![[Рис.png|64]] ![[Рис%2Epng|План|40x20]]");
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].label, "64");
    assert_eq!(rows[1].label, "Рис.png");
    assert_eq!(rows[2].label, "План");
}

#[test]
fn outgoing_spelling_checks_revision_and_preserves_full_markup() {
    let wiki = format!("[[А#^id|{}]]", "🦀Маяк".repeat(32));
    let markdown = "[Пробел](Ёж%2042.md)";
    let text = format!("До {wiki}\n{markdown}\n{wiki}");
    let rows = outgoing(&text);
    assert_eq!(rows[0].count, 2);
    assert_eq!(rows[0].spelling(&text, 1), Some(wiki.as_str()));
    assert_eq!(rows[1].spelling(&text, 0), Some(markdown));
    assert_ne!(rows[0].location(&text, 1).unwrap().matched, wiki);
    assert!(rows[0].spelling(&text, 2).is_none());
    assert!(rows[0].spelling(&format!("{text}!"), 1).is_none());
}
