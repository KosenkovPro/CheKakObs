use crate::{Format, markup, properties};
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::ops::Range;

/// Source byte ranges. Projection never changes the editable buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveStyle {
    Comment,
    Marker,
    HeadingMarker,
    Heading(usize),
    TableHeader,
    SetextUnderline {
        title_start: usize,
    },
    Task(bool),
    Bullet(char),
    OrderedMarker,
    Footnote {
        number: usize,
        body: Range<usize>,
    },
    TableRule(char),
    HorizontalRule,
    Callout {
        /// Absolute source row and innermost header, independent of wrapping.
        row: usize,
        header_row: usize,
        identifier: std::sync::Arc<str>,
        kind: &'static str,
        glyph: Option<char>,
    },
    Link(String),
    Tag(String),
    Inline(Format),
}

/// Candidates for local media, indexed by source byte and zero-based buffer line.
/// Use the same code, front matter and escaping rules as the link projection.
pub fn live_embeds(
    source: &str,
    spans: &[(Range<usize>, LiveStyle)],
) -> Vec<(usize, Range<usize>)> {
    let mut found = Vec::new();
    let mut row = 0;
    let mut offset = 0;
    for (r, style) in spans {
        if !matches!(style, LiveStyle::Link(_)) || r.start < offset {
            continue;
        }
        if source
            .get(r.clone())
            .is_some_and(|s| !crate::graph::linked_images(s).is_empty())
        {
            row += source.as_bytes()[offset..r.start]
                .iter()
                .filter(|&&b| b == b'\n')
                .count();
            offset = r.start;
            found.push((row, r.clone()));
            continue;
        }
        let Some(prefix) = source.get(..r.start).and_then(|s| s.strip_suffix('!')) else {
            continue;
        };
        if prefix.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1
            || source.get(r.clone()).is_none()
        {
            continue;
        }
        row += source.as_bytes()[offset..r.start]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
        offset = r.start;
        found.push((row, r.start - 1..r.end));
    }
    found
}

#[test]
fn live_embeds_keep_source_positions() {
    let doc = "---\nx: ![[skip.png]]\n---\nЖ ![[а.png|64]] ![б|12x8](b.jpg)\n\\![[нет.png]] \x60![[нет.png]]\x60\n![[в.svg]]";
    let rows = live_embeds(doc, &live_spans(doc));
    assert_eq!(
        rows.iter()
            .map(|(i, r)| (*i, &doc[r.clone()]))
            .collect::<Vec<_>>(),
        [
            (3, "![[а.png|64]]"),
            (3, "![б|12x8](b.jpg)"),
            (5, "![[в.svg]]")
        ]
    );
}

/// Complete frontmatter with a following line for the caret. Hiding it does
/// not imply that the property editor can safely modify the contents.
pub fn live_yaml_end(source: &str) -> Option<usize> {
    if !source.starts_with("---\n") {
        return None;
    }
    // Bound the synchronous work when opening a large note without a closing delimiter.
    let prefix = &source[..source.floor_char_boundary(64 * 1024)];
    let body = properties::body(prefix);
    let offset = prefix.len() - body.len();
    // A delimiter truncated at the byte limit may be the start of a longer line.
    (offset > 0 && offset < source.len() && prefix[..offset].ends_with('\n')).then_some(offset)
}

/// Only offer the property form when the editable parser accepts the YAML.
pub fn live_properties(source: &str) -> Option<(usize, usize)> {
    let offset = live_yaml_end(source)?;
    let fields = properties::fields(&source[..offset]).ok()?;
    (!fields.is_empty()).then_some((offset, fields.len()))
}

pub fn live_spans(source: &str) -> Vec<(Range<usize>, LiveStyle)> {
    live_model(source).0
}

/// Zero-based buffer lines. The header stays visible and end is exclusive.
#[derive(Debug, PartialEq, Eq)]
pub struct LiveFold {
    pub row: usize,
    pub end: usize,
    pub marker: usize,
    pub closed: bool,
}
type LiveSpans = Vec<(Range<usize>, LiveStyle)>;

fn navigation(body: &str, visible: &str, add: &mut impl FnMut(Range<usize>, LiveStyle)) {
    let mut tags = Vec::new();
    crate::tags::inline_tags(body, visible, 0, &mut tags);
    let mut tags = tags.into_iter().peekable();
    // Tags in a link caption or destination must never steal the link click.
    // Both iterators are in source order, including unsupported URL schemes.
    for (r, _, target) in
        crate::web_links::clickable(body, visible, &crate::defined_links::Defined::parse(body))
    {
        while let Some(t) = tags.next_if(|t| t.span.start < r.end) {
            if t.span.end <= r.start {
                add(t.span, LiveStyle::Tag(t.name));
            }
        }
        if (!target.contains(':') && !target.starts_with("//"))
            || (!body[..r.start].ends_with('!') && crate::web::address(target).is_ok())
        {
            add(r, LiveStyle::Link(crate::references::logical(target)));
        }
    }
    for t in tags {
        add(t.span, LiveStyle::Tag(t.name));
    }
}

// Do not consume the newline or project text obscured by a masked comment.
fn rule_range(source: &str, body: &str, range: Range<usize>) -> Option<Range<usize>> {
    let marker = body[range.clone()].trim_end_matches(['\r', '\n']);
    let span = range.start..range.start + marker.len();
    (!marker.is_empty() && !marker.contains('\n') && source.get(span.clone()) == Some(marker))
        .then_some(span)
}

/// Source mode has no permanent layout and can run without the link index.
/// Parse dividers only when requested, not on every edit.
pub fn horizontal_rules(source: &str) -> Vec<Range<usize>> {
    let base = source.len() - properties::body(source).len();
    if base == 0 && (source.starts_with("---\n") || source.starts_with("---\r\n")) {
        return vec![];
    }
    let (projected, _) = crate::delimiters::project(source);
    let body = &projected[base..];
    Parser::new_ext(body, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH)
        .into_offset_iter()
        .filter_map(|(event, range)| {
            if !matches!(event, Event::Rule) {
                return None;
            }
            let marker = rule_range(&source[base..], body, range)?;
            Some(base + marker.start..base + marker.end)
        })
        .collect()
}

/// Source mode needs link and tag hits, without inline rendering or block layout.
pub fn source_navigation(source: &str) -> LiveSpans {
    let base = source.len() - properties::body(source).len();
    if base == 0 && (source.starts_with("---\n") || source.starts_with("---\r\n")) {
        return vec![];
    }
    let (projected, _) = crate::delimiters::project(source);
    let body = &projected[base..];
    let mut spans = Vec::new();
    navigation(
        body,
        &crate::references::mask_code(body),
        &mut |r, style| {
            if !r.is_empty() {
                spans.push((base + r.start..base + r.end, style));
            }
        },
    );
    spans.sort_by_key(|(r, _)| r.start);
    spans
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InlineJump {
    NextLink,
    PreviousLink,
    NextTag,
    PreviousTag,
}

pub struct InlineDestination {
    pub range: Range<usize>,
    pub index: usize,
    pub total: usize,
    pub wrapped: bool,
}

/// Byte positions in one immutable editor snapshot. Store no captions or URLs.
#[derive(Default)]
pub struct InlineIndex {
    links: Vec<Range<usize>>,
    tags: Vec<Range<usize>>,
    nested_links: bool,
    continued: Vec<Range<usize>>,
    // Half-open byte ranges of blank lines between adjacent root paragraphs.
    paragraph_breaks: Vec<Range<usize>>,
}

impl InlineIndex {
    pub fn paragraph_breaks(&self) -> &[Range<usize>] {
        &self.paragraph_breaks
    }

    fn push(&mut self, source: &str, mut span: Range<usize>, style: &LiveStyle) {
        match style {
            LiveStyle::Tag(_) => self.tags.push(span),
            LiveStyle::Link(_) => {
                if source[span.clone()].starts_with('[')
                    && source[..span.start].ends_with('!')
                    && !crate::delimiters::escaped(source, span.start - 1)
                {
                    span.start -= 1;
                }
                self.nested_links |= self.links.last().is_some_and(|last| last.end > span.end);
                if source[span.clone()].contains('\n') {
                    self.continued.push(span.clone());
                }
                self.links.push(span);
            }
            _ => {}
        }
    }

    /// Include a link begun on a preceding row when scanning pointer targets.
    pub fn hit_scan_start(&self, line: usize) -> usize {
        let i = self.continued.partition_point(|r| r.start <= line);
        i.checked_sub(1)
            .and_then(|j| self.continued.get(j))
            .filter(|r| r.end > line)
            .map_or(line, |r| r.start)
    }

    /// The caller must bind the selections to the same buffer as this index.
    pub fn destination(
        &self,
        action: InlineJump,
        selections: &[(Range<usize>, bool)],
    ) -> crate::Result<InlineDestination> {
        use InlineJump::*;
        let [(selection, _)] = selections else {
            return Err("Для перехода оставьте один курсор".into());
        };
        let tags = matches!(action, NextTag | PreviousTag);
        let targets = if tags { &self.tags } else { &self.links };
        let total = targets.len();
        if total == 0 {
            return Err(if tags {
                "В тексте нет тегов"
            } else {
                "В тексте нет ссылок"
            }
            .into());
        }
        let (index, wrapped) = if matches!(action, NextTag | NextLink) {
            let i = targets.partition_point(|r| r.start < selection.end);
            (i % total, i == total)
        } else {
            // Nested links can have end offsets out of source order.
            let previous = if !tags && self.nested_links {
                targets.iter().rposition(|r| r.end <= selection.start)
            } else {
                targets
                    .partition_point(|r| r.end <= selection.start)
                    .checked_sub(1)
            };
            (previous.unwrap_or(total - 1), previous.is_none())
        };
        Ok(InlineDestination {
            range: targets[index].clone(),
            index,
            total,
            wrapped,
        })
    }
}

impl InlineJump {
    pub fn destination(
        self,
        source: &str,
        selections: &[(Range<usize>, bool)],
    ) -> crate::Result<InlineDestination> {
        let [(selection, _)] = selections else {
            return Err("Для перехода оставьте один курсор".into());
        };
        source
            .get(selection.clone())
            .ok_or("Недопустимое положение курсора")?;
        let mut index = InlineIndex::default();
        for (span, style) in source_navigation(source) {
            index.push(source, span, &style);
        }
        index.destination(self, selections)
    }
}

pub fn cursor_tag(
    source: &str,
    selections: &[(Range<usize>, bool)],
) -> crate::Result<(Range<usize>, String)> {
    let [(selection, _)] = selections else {
        return Err("Оставьте один курсор внутри тега".into());
    };
    if source.get(selection.clone()).is_none() {
        return Err("Недопустимое положение курсора".into());
    }
    source_navigation(source)
        .into_iter()
        .find_map(|(range, style)| match style {
            LiveStyle::Tag(name)
                if range.start <= selection.start && selection.end <= range.end =>
            {
                Some((range, name))
            }
            _ => None,
        })
        .ok_or_else(|| "Под курсором нет тега".into())
}

pub fn live_model(source: &str) -> (LiveSpans, Vec<LiveFold>) {
    parse_model(source, None, true, None, None)
}

pub fn live_editor_model(source: &str) -> (LiveSpans, Vec<LiveFold>, Vec<crate::EditorCode>) {
    let mut code = crate::live_code::Collector::default();
    let (spans, folds) = parse_model(source, Some(&mut code), true, None, None);
    (spans, folds, code.blocks)
}

/// Byte offsets in the original document, including the front matter.
#[derive(Clone, Debug)]
pub struct LiveListItem {
    pub marker: Range<usize>,
    pub end: usize,
    pub depth: usize,
    /// CommonMark sequence value, independent of repeated source digits.
    pub ordinal: Option<u64>,
}

pub fn editor_with_lists(
    source: &str,
    preview: bool,
) -> (
    LiveSpans,
    Vec<LiveFold>,
    Vec<crate::EditorCode>,
    Vec<LiveListItem>,
) {
    let mut code = crate::live_code::Collector::default();
    let mut items = Vec::new();
    let (spans, folds) = parse_model(source, Some(&mut code), preview, Some(&mut items), None);
    (spans, folds, code.blocks, items)
}

pub fn indexed_editor_model(
    source: &str,
    preview: bool,
) -> (
    LiveSpans,
    Vec<LiveFold>,
    Vec<crate::EditorCode>,
    Vec<LiveListItem>,
    InlineIndex,
) {
    let mut code = crate::live_code::Collector::default();
    let mut items = Vec::new();
    let mut index = InlineIndex::default();
    let (spans, folds) = parse_model(
        source,
        Some(&mut code),
        preview,
        Some(&mut items),
        Some(&mut index),
    );
    (spans, folds, code.blocks, items, index)
}

/// Keep literal delimiters and link targets in source mode. Skip preview-only
/// work such as replacement glyphs, task controls, fold ranges and footnotes.
pub fn source_editor_model(source: &str) -> (LiveSpans, Vec<crate::EditorCode>) {
    let mut code = crate::live_code::Collector::default();
    let (spans, _) = parse_model(source, Some(&mut code), false, None, None);
    (spans, code.blocks)
}

pub fn list_bullet(depth: usize) -> char {
    ['•', '◦', '▪'][depth.saturating_sub(1) % 3]
}

fn parse_model(
    source: &str,
    mut code: Option<&mut crate::live_code::Collector>,
    preview: bool,
    mut items: Option<&mut Vec<LiveListItem>>,
    mut index: Option<&mut InlineIndex>,
) -> (LiveSpans, Vec<LiveFold>) {
    let body = properties::body(source);
    if (source.starts_with("---\n") || source.starts_with("---\r\n")) && source.len() == body.len()
    {
        return Default::default();
    }
    let base = source.len() - body.len();
    let (projected, comments) = crate::delimiters::project(source);
    let body = &projected[base..];
    let mut spans = Vec::new();
    let mut add = |r: Range<usize>, style| {
        if !r.is_empty() {
            spans.push((base + r.start..base + r.end, style));
        }
    };
    // Inline content events arrive in source order. The outermost end per
    // style also covers nested instances of that same style. Use leaf ranges
    // for multiline phrases so list indentation and quote prefixes stay out.
    let mut multiline = [
        (Format::Strong, 0usize),
        (Format::Emphasis, 0),
        (Format::Strike, 0),
    ];
    let mut syntax = markup::TextSyntax::default();
    let mut counters = Vec::new();
    let mut bullets = Vec::new();
    let mut depth = 0usize;
    let mut previous_prose: Option<usize> = None;
    for (event, range) in
        Parser::new_ext(body, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH)
            .into_offset_iter()
    {
        if let Some(code) = code.as_deref_mut() {
            code.event(source, base, &event, &range);
        }
        if let Some(index) = index.as_deref_mut() {
            if depth == 0 {
                let prior = previous_prose.take();
                if matches!(&event, Event::Start(Tag::Paragraph)) {
                    let bytes = &body[range.clone()];
                    let prose = bytes.trim();
                    if !prose.is_empty() && !prose.starts_with("![") && !prose.starts_with('|') {
                        let start = base + range.start;
                        if let Some(end) = prior
                            && let Some(space) = source.get(end..start)
                            && space.trim().is_empty()
                            && let Some(first) = space.find('\n')
                            && let Some(last) = space.rfind('\n')
                            && first < last
                        {
                            index.paragraph_breaks.push(end + first + 1..end + last + 1);
                        }
                        previous_prose = Some(start + bytes.trim_end_matches(['\r', '\n']).len());
                    }
                }
            }
            match &event {
                Event::Start(_) => depth += 1,
                Event::End(_) => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        let inline = |r: Range<usize>, add: &mut dyn FnMut(Range<usize>, LiveStyle)| {
            for &(style, end) in &multiline {
                if r.start < end && r.end <= end {
                    add(r.clone(), LiveStyle::Inline(style));
                }
            }
        };
        match &event {
            Event::Text(_) | Event::InlineMath(_) | Event::InlineHtml(_) => {
                if multiline.iter().any(|&(_, end)| range.start < end)
                    && !body[range.clone()].contains('\n')
                {
                    inline(range.clone(), &mut add);
                }
            }
            Event::Code(code) => {
                let raw = &body[range.clone()];
                if raw.contains('\n') {
                    markup::multiline_code(raw, range.start, code, |whole, content, join| {
                        if whole.start == range.start {
                            add(whole.start..content.start, LiveStyle::Marker);
                        }
                        inline(content.clone(), &mut add);
                        add(content.clone(), LiveStyle::Inline(Format::Code));
                        if join.is_none() {
                            add(content.end..whole.end, LiveStyle::Marker);
                        }
                    });
                } else if let Some(n) = markup::code_delimiter(raw, code) {
                    let content = range.start + n..range.end - n;
                    add(range.start..content.start, LiveStyle::Marker);
                    inline(content.clone(), &mut add);
                    add(content.clone(), LiveStyle::Inline(Format::Code));
                    add(content.end..range.end, LiveStyle::Marker);
                }
                continue;
            }
            _ => {}
        }
        if let Some(at) = syntax.escape(body, &event, &range) {
            add(at..at + 1, LiveStyle::Marker);
            continue;
        }
        let s = &body[range.clone()];
        let (kind, n) = match event {
            Event::Start(Tag::List(first)) if preview || items.is_some() => {
                counters.push(first);
                continue;
            }
            Event::End(pulldown_cmark::TagEnd::List(_)) if preview || items.is_some() => {
                counters.pop();
                continue;
            }
            Event::Start(Tag::Item) if preview || items.is_some() => {
                let depth = counters.len();
                let ordinal = counters.last_mut().and_then(|next| {
                    let value = (*next)?;
                    *next = Some(value.saturating_add(1));
                    Some(value)
                });
                let item = s.trim_start_matches([' ', '\t']);
                let at = range.end - item.len();
                let width = if item.starts_with(['-', '+', '*'])
                    && source.as_bytes()[base + at] == item.as_bytes()[0]
                {
                    if preview {
                        bullets.push((at, list_bullet(depth)));
                    }
                    1
                } else {
                    let digits = item.bytes().take_while(u8::is_ascii_digit).take(10).count();
                    if (1..=9).contains(&digits)
                        && matches!(item.as_bytes().get(digits), Some(b'.' | b')'))
                        && source[base + at..].starts_with(&item[..=digits])
                    {
                        if preview {
                            add(at..at + digits + 1, LiveStyle::OrderedMarker);
                        }
                        digits + 1
                    } else {
                        continue;
                    }
                };
                if let Some(items) = items.as_deref_mut() {
                    let start = base + at;
                    // Ignore blank separator lines, even in a loose list. Use
                    // original bytes, so trailing comments stay inside the item.
                    let end = start
                        + source[start..base + range.end]
                            .trim_end_matches([' ', '\t', '\r', '\n'])
                            .len();
                    // A leaf row still owns its marker. It must not inherit a
                    // syntax fold spanning all its siblings.
                    items.push(LiveListItem {
                        marker: start..start + width,
                        end,
                        depth,
                        ordinal,
                    });
                }
                continue;
            }
            Event::Rule => {
                if let Some(marker) = rule_range(&source[base..], body, range) {
                    add(marker, LiveStyle::HorizontalRule);
                }
                continue;
            }
            Event::Start(Tag::Heading { level, .. }) => {
                let block = s.trim_end_matches(['\r', '\n']);
                if let Some((title, marker)) = block.rsplit_once('\n') {
                    // A Setext title can span several physical lines. Style
                    // each independently so editing one reveals its syntax.
                    let mut at = range.start;
                    for line in title.split_inclusive('\n') {
                        add(
                            at..at + line.trim_end().len(),
                            LiveStyle::Heading(level as usize),
                        );
                        at += line.len();
                    }
                    let start = range.start + block.len() - marker.len();
                    let end = start + marker.len();
                    let trimmed = marker.trim();
                    if !trimmed.is_empty()
                        && (trimmed.bytes().all(|b| b == b'=')
                            || trimmed.bytes().all(|b| b == b'-'))
                        && source.get(base + start..base + end) == Some(marker)
                    {
                        add(
                            start..end,
                            LiveStyle::SetextUnderline {
                                title_start: base + range.start,
                            },
                        );
                    }
                } else if let Some((level, title)) = crate::references::heading(block) {
                    let content = crate::references::atx_title(title);
                    let end = range.start + block.trim_end().len();
                    let title_start = range.start + block.len() - block[level..].trim_start().len();
                    add(range.start..range.start + level, LiveStyle::HeadingMarker);
                    add(
                        title_start..title_start + content.len(),
                        LiveStyle::Heading(level),
                    );
                    if content.len() < title.len() {
                        add(title_start + content.len()..end, LiveStyle::HeadingMarker);
                    }
                }
                continue;
            }
            Event::Start(Tag::Strong) => (Format::Strong, 2),
            Event::Start(Tag::Emphasis) => (Format::Emphasis, 1),
            Event::Start(Tag::Strikethrough) if s.starts_with("~~") && s.ends_with("~~") => {
                (Format::Strike, 2)
            }
            _ => continue,
        };
        if n == 0 || s.len() <= 2 * n {
            continue;
        }
        add(range.start..range.start + n, LiveStyle::Marker);
        let content = range.start + n..range.end - n;
        if s.contains('\n') {
            if let Some((_, end)) = multiline.iter_mut().find(|(style, _)| *style == kind) {
                *end = (*end).max(content.end);
            }
        } else {
            add(content, LiveStyle::Inline(kind));
        }
        add(range.end - n..range.end, LiveStyle::Marker);
    }
    for r in markup::highlights(body) {
        add(r.start..r.start + 2, LiveStyle::Marker);
        add(r.start + 2..r.end - 2, LiveStyle::Inline(Format::Highlight));
        add(r.end - 2..r.end, LiveStyle::Marker);
    }
    let visible = crate::references::mask_code(body);
    // Record source targets before preview-only footnote replacement.
    navigation(body, &visible, &mut |range, style| {
        if let Some(index) = index.as_deref_mut()
            && !range.is_empty()
        {
            index.push(source, base + range.start..base + range.end, &style);
        }
        add(range, style);
    });
    if !preview {
        spans.retain(|(_, style)| {
            !matches!(
                style,
                LiveStyle::HorizontalRule | LiveStyle::SetextUnderline { .. }
            )
        });
        spans.extend(comments.into_iter().map(|r| (r, LiveStyle::Comment)));
        spans.sort_by_key(|(r, _)| r.start);
        return (spans, Vec::new());
    }
    let tasks = crate::reading::visible_tasks(body, &visible);
    let html = crate::references::block_html_comments(&visible, 0);
    let mut bullets = bullets.into_iter().peekable();
    let mut offset = 0;
    let first = source[..base].bytes().filter(|b| *b == b'\n').count();
    let mut folds = Vec::<LiveFold>::new();
    let mut open = Vec::<(usize, Option<usize>)>::new();
    let mut quotes = crate::callouts::Quotes::default();
    let mut headers =
        std::collections::BTreeMap::<usize, (&'static str, std::sync::Arc<str>)>::new();
    for (row, line) in body.split_inclusive('\n').enumerate() {
        let raw = line.trim_end_matches(['\r', '\n']);
        let masked = &visible[offset..offset + raw.len()];
        let original = &source[base + offset..base + offset + raw.len()];
        if let Some(id) = crate::references::block_suffix(original, masked, offset, &html) {
            add(offset + id.start..offset + id.end, LiveStyle::Marker);
        }
        // Parse the real title (including inline code), but never let a
        // quoted example inside a fenced code block open a callout.
        let quote = quotes.parse(
            if masked.trim_start().starts_with('>') {
                raw
            } else {
                ""
            },
            row,
            false,
        );
        while let Some(&(parent, index)) = open.last() {
            if Some(parent) == quote.parent {
                break;
            }
            if let Some(i) = index {
                folds[i].end = first + row;
            }
            open.pop();
        }
        if quote.prefix > 0 {
            let prefix = &raw[..quote.prefix];
            let markers = prefix.split_once("[!").map_or(prefix, |(start, _)| start);
            let mut bars = markers.match_indices('>').map(|(i, _)| i).peekable();
            let parent = quote.parent.and_then(|i| headers.get(&i).cloned());
            while let Some(i) = bars.next() {
                let start = offset + i;
                if let Some(header) = &quote.header
                    && bars.peek().is_none()
                {
                    let kind = header.kind;
                    headers.insert(row, (kind, header.identifier.clone()));
                    let index = header.fold.map(|closed| {
                        folds.push(LiveFold {
                            row: first + row,
                            end: 0,
                            marker: base + start,
                            closed,
                        });
                        folds.len() - 1
                    });
                    open.push((row, index));
                    let glyph = |c| LiveStyle::Callout {
                        row: first + row,
                        header_row: first + row,
                        identifier: header.identifier.clone(),
                        kind,
                        glyph: Some(c),
                    };
                    let title = LiveStyle::Callout {
                        row: first + row,
                        header_row: first + row,
                        kind,
                        identifier: header.identifier.clone(),
                        glyph: None,
                    };
                    let end = offset + quote.prefix;
                    if quote.fallback.is_empty() {
                        let space = usize::from(prefix.ends_with([' ', '\t']));
                        add(start..end - space, glyph(crate::callout_icon(kind)));
                        add(end..offset + raw.len(), title);
                    } else if let Some(open) = prefix.find("[!") {
                        let id = offset + open + 2;
                        add(start..id - 1, glyph(crate::callout_icon(kind)));
                        add(id - 1..id, glyph(' '));
                        add(id..id + 1, glyph(quote.fallback.as_bytes()[0] as char));
                        add(id + 1..id + quote.fallback.len(), title);
                        add(id + quote.fallback.len()..end, LiveStyle::Marker);
                    }
                } else if let Some((kind, identifier)) = &parent {
                    add(
                        start..start + 1,
                        LiveStyle::Callout {
                            row: first + row,
                            header_row: first + quote.parent.unwrap_or(row),
                            kind,
                            identifier: identifier.clone(),
                            glyph: Some('│'),
                        },
                    );
                }
            }
        }
        let mut hidden_bullet = None;
        if let Some(&(col, done)) = tasks.get(&row) {
            let mark = offset + col;
            // Keep indentation, quote bars and ordered list numbers. The checkbox
            // has its own three-byte range for hit testing and undo.
            let prefix = raw[..col - 1].trim_end();
            if prefix.ends_with(['-', '*', '+']) {
                hidden_bullet = Some(offset + prefix.len() - 1);
                add(offset + prefix.len() - 1..mark - 1, LiveStyle::Marker);
            }
            add(mark - 1..mark + 2, LiveStyle::Task(done));
        }
        // Tasks already hide the list prefix and own the interactive checkbox.
        while let Some((at, glyph)) = bullets.next_if(|(at, _)| *at < offset + line.len()) {
            if Some(at) != hidden_bullet {
                add(at..at + 1, LiveStyle::Bullet(glyph));
            }
        }
        offset += line.len();
    }
    if !open.is_empty() {
        let end = first + body.lines().count();
        for (_, index) in open {
            if let Some(i) = index {
                folds[i].end = end
            }
        }
    }
    folds.retain(|fold| fold.end > fold.row + 1);
    let mut markers = vec![];
    for (index, note) in crate::footnotes::parse_from(body, &visible, 0)
        .into_iter()
        .enumerate()
    {
        let body = base + note.body.start..base + note.body.end;
        for (_, r) in note.uses {
            markers.push((
                base + r.start..base + r.end,
                LiveStyle::Footnote {
                    number: index + 1,
                    body: body.clone(),
                },
            ));
        }
    }
    if !markers.is_empty() {
        markers.sort_by_key(|(r, _)| r.start);
        // Inline footnote bodies are replaced as a single unit outside the active line.
        spans.retain(|(range, _)| {
            let i = markers.partition_point(|(m, _)| m.end <= range.start);
            markers
                .get(i)
                .is_none_or(|(m, _)| range.start < m.start || range.end > m.end)
        });
        spans.extend(markers);
    }
    spans.extend(comments.into_iter().map(|r| (r, LiveStyle::Comment)));
    spans.sort_by_key(|(r, _)| r.start);
    (spans, folds)
}

#[cfg(test)]
mod tests {
    #[test]
    fn paragraph_breaks_preserve_physical_lines_and_skip_other_blocks() {
        let src = "---\ntitle: T\n---\n\nТекст\nпродолжение\n\n \nещё\n\n- list\n\nend\n\n~~~\na\n\nb\n~~~\n\nlast";
        for preview in [false, true] {
            let (_, _, _, _, index) = indexed_editor_model(src, preview);
            let start = src.find("\n\n \n").unwrap() + 1;
            assert_eq!(
                index.paragraph_breaks(),
                std::slice::from_ref(&(start..start + 3))
            );
        }
    }

    #[test]
    fn continued_caption_has_one_destination_and_two_editable_edges() {
        let src = "---\r\nkey: yes\r\n---\r\n[первая\r\nвторая 🧭](Note.md#Topic) хвост\n#отдельно";
        let (spans, _, _, _, index) = indexed_editor_model(src, true);
        let start = src.find('[').unwrap();
        let second = src.find("вторая").unwrap();
        let end = src.find(" хвост").unwrap();
        let range = start..end;
        assert!(spans.contains(&(range.clone(), LiveStyle::Link("Note.md#Topic".into()))));
        assert_eq!(index.hit_scan_start(second), start);
        assert_eq!(index.hit_scan_start(end), end);
        let jump = index
            .destination(InlineJump::NextLink, &[(0..0, false)])
            .unwrap();
        assert_eq!(jump.total, 1);
        assert_eq!(jump.range, range);
        assert_eq!(
            InlineJump::PreviousLink
                .destination(src, &[(end..end, false)])
                .unwrap()
                .range,
            range
        );
        let projected = live_projection(src, &spans);
        assert!(projected.contains(&(start..start + 1, None)));
        assert!(projected.contains(&(src.find("](").unwrap()..end, None)));
        assert!(
            projected
                .iter()
                .all(|(r, _)| !src[r.clone()].contains(['\r', '\n']))
        );
    }

    #[test]
    fn pointer_selects_the_visible_side_of_adjacent_links() {
        let src = "---\nkey: yes\n---\n[A](one)[B](two)";
        let at = src.find("[B]").unwrap();
        let caret = [(at..at, false)];
        assert_eq!(
            crate::cursor_link_where(src, &caret, |r| r.end == at).unwrap(),
            "one"
        );
        assert_eq!(
            crate::cursor_link_where(src, &caret, |r| r.start == at).unwrap(),
            "two"
        );
        assert!(crate::cursor_link_where(src, &caret, |_| false).is_err());
        assert_eq!(crate::cursor_link(src, &caret).unwrap(), "two");
    }

    #[test]
    fn multiline_styles_keep_source_offsets_and_container_prefixes() {
        let src = "---\r\nkey: '**skip**'\r\n---\r\n> **Жирный\r\n> _курсив_ 🧭** хвост\r\n\r\n- ~~один  \r\n  два~~\r\n\r\n*раз\nдва*\n";
        for spans in [live_spans(src), source_editor_model(src).0] {
            let slices = |style| {
                spans
                    .iter()
                    .filter_map(|(r, k)| {
                        (*k == LiveStyle::Inline(style)).then_some(&src[r.clone()])
                    })
                    .collect::<Vec<_>>()
            };
            let strong = slices(Format::Strong);
            assert_eq!(strong.concat(), "Жирныйкурсив 🧭");
            assert_eq!(slices(Format::Emphasis).concat(), "курсивраздва");
            assert_eq!(slices(Format::Strike).concat(), "одиндва");
            for (r, style) in &spans {
                if matches!(style, LiveStyle::Marker | LiveStyle::Inline(_)) {
                    assert!(!src[r.clone()].contains(['\r', '\n', '>']));
                }
            }
        }
        let hidden = live_projection(src, &live_spans(src));
        for marker in ["**", "~~"] {
            let pairs: Vec<_> = hidden
                .iter()
                .filter(|(r, c)| c.is_none() && &src[r.clone()] == marker)
                .collect();
            assert_eq!(pairs.len(), 2);
        }
    }

    #[test]
    fn inline_code_padding_and_quote_continuations_are_not_content() {
        let src = "> `first\r\n> второй` end\r\n\r\n`` `inner` `` and `   `";
        let spans = live_spans(src);
        let parts: Vec<_> = spans
            .iter()
            .filter_map(|(r, k)| (*k == LiveStyle::Inline(Format::Code)).then_some(&src[r.clone()]))
            .collect();
        assert_eq!(parts, ["first", "второй", "`inner`", "   "]);
        let hidden = live_projection(src, &spans);
        assert!(
            hidden
                .iter()
                .any(|(r, c)| c.is_none() && &src[r.clone()] == "`` ")
        );
        assert!(
            hidden
                .iter()
                .any(|(r, c)| c.is_none() && &src[r.clone()] == " ``")
        );
    }

    #[test]
    fn inline_tag_ranges_exclude_yaml_code_links_and_comments() {
        let text = r#"---
tags: [ignored]
---
# Заголовок #Путь/Ёж
📍 (#Край) [клик #скрыт](цель.md) [[Цель|#метка]] [#подпись](mailto:test)
`#код` #123 #опыт-1 %% #тайна %% <!-- #скрыто --> \#escape
~~~md
#код
~~~
#🌍/南"#;
        let spans = live_spans(text);
        let tokens = spans
            .iter()
            .filter_map(|(r, k)| match k {
                LiveStyle::Tag(name) => {
                    assert_eq!(&text[r.clone()], format!("#{name}"));
                    Some(name.as_str())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(tokens, ["Путь/Ёж", "Край", "опыт-1", "🌍/南"]);
    }

    use super::*;
    #[test]
    fn callout_folds_track_nested_bounds_and_eof() {
        let src = "---\nx: 1\n---\nЖ\n> [!note]- A\n> один\n> > [!tip]+\n> > два\n> три\n\n> [!bug]- пусто\n\n~~~\n> [!tip]- код\n> ничего\n~~~\n> [!done]-\n> конец";
        for suffix in ["", "\n"] {
            let (_, folds) = live_model(&format!("{src}{suffix}"));
            assert_eq!(
                folds
                    .iter()
                    .map(|f| (f.row, f.end, f.closed))
                    .collect::<Vec<_>>(),
                [(4, 9, true), (6, 8, false), (16, 18, true)]
            );
            for f in folds {
                assert!(src[f.marker..].starts_with("> [!"))
            }
        }
    }
    #[test]
    fn link_and_task_actions_outside_properties_and_code() {
        let src = "---\nx: [[hidden]]\n---\n🌱 [[А#раз|имя]] и [Б](./Б.md) [web](https://example.org)\n> 3. [X] пример\n- [ ] ещё\n- [!] нет\n`[[код]]`\n~~~\n- [ ] [[А]]\n~~~";
        let actions: Vec<_> = live_spans(src)
            .into_iter()
            .filter(|(_, s)| matches!(s, LiveStyle::Task(_) | LiveStyle::Link(_)))
            .map(|(r, s)| (&src[r], s))
            .collect();
        assert_eq!(
            actions,
            vec![
                ("[[А#раз|имя]]", LiveStyle::Link("А#раз|имя".into())),
                ("[Б](./Б.md)", LiveStyle::Link("./Б.md".into())),
                (
                    "[web](https://example.org)",
                    LiveStyle::Link("https://example.org".into())
                ),
                ("[X]", LiveStyle::Task(true)),
                ("[ ]", LiveStyle::Task(false))
            ]
        );
    }
    #[test]
    fn heading_markers_are_distinct_from_inline_syntax() {
        let src = "## **Север** ##\n";
        let spans = live_spans(src);
        let markers = spans
            .iter()
            .filter(|(_, style)| matches!(style, LiveStyle::HeadingMarker))
            .map(|(range, _)| src[range.clone()].trim())
            .collect::<Vec<_>>();
        assert_eq!(markers, ["##", "##"]);
        let projection = live_projection(src, &spans);
        assert!(
            projection
                .iter()
                .any(|(range, glyph)| glyph.is_none() && &src[range.clone()] == "## ")
        );
    }

    #[test]
    fn preview_coordinates_exclude_properties_and_fences() {
        let src = "---\nx: '**test**'\n---\n# Журнал\n🌱 ***лист*** ==цвет== ~~старое~~ ``a`b``\n~~~\n**нет**\n~~~";
        let spans = live_spans(src);
        let markers: Vec<_> = spans
            .iter()
            .filter(|(_, s)| matches!(s, LiveStyle::Marker | LiveStyle::HeadingMarker))
            .map(|(r, _)| &src[r.clone()])
            .collect();
        assert_eq!(
            markers,
            [
                "#", "*", "**", "**", "*", "==", "==", "~~", "~~", "``", "``"
            ]
        );
        assert!(
            spans
                .iter()
                .any(|(r, s)| *s == LiveStyle::Inline(Format::Strong) && &src[r.clone()] == "лист")
        );
        assert!(live_spans("---\ntitle: **a**").is_empty());
    }
}

/// Non-overlapping source spans to omit or replace with one glyph in inactive rows.
pub fn live_projection(
    source: &str,
    spans: &[(Range<usize>, LiveStyle)],
) -> Vec<(Range<usize>, Option<char>)> {
    let mut parts = Vec::new();
    for (r, kind) in spans {
        let Some(raw) = source.get(r.clone()) else {
            continue;
        };
        match kind {
            LiveStyle::Comment => {
                // Leave line endings intact so each view can reveal its own active rows.
                let mut at = r.start;
                for line in raw.split_inclusive('\n') {
                    let end = at + line.trim_end_matches(['\r', '\n']).len();
                    if at < end {
                        parts.push((at..end, None));
                    }
                    at += line.len();
                }
            }
            LiveStyle::Footnote { number, .. } => {
                let digits = number.to_string();
                let mut chars = raw.char_indices();
                if raw.chars().take(digits.len()).count() < digits.len() {
                    continue;
                }
                let mut start = r.start;
                for (i, d) in digits.bytes().enumerate() {
                    let Some((at, ch)) = chars.next() else {
                        break;
                    };
                    let end = if i + 1 == digits.len() {
                        r.end
                    } else {
                        r.start + at + ch.len_utf8()
                    };
                    let glyph =
                        ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'][(d - b'0') as usize];
                    parts.push((start..end, Some(glyph)));
                    start = end;
                }
            }
            LiveStyle::Bullet(c) | LiveStyle::TableRule(c) => parts.push((r.clone(), Some(*c))),
            // Keep a shaped position for the inline painter and pointer hits.
            LiveStyle::HorizontalRule => parts.push((r.clone(), Some(' '))),
            LiveStyle::Marker | LiveStyle::HeadingMarker => {
                let space = usize::from(raw.starts_with('#') && source[r.end..].starts_with(' '));
                parts.push((r.start..r.end + space, None));
            }
            LiveStyle::Task(done) => parts.push((r.clone(), Some(if *done { '☑' } else { '☐' }))),
            LiveStyle::Callout { glyph: Some(c), .. } => parts.push((r.clone(), Some(*c))),
            LiveStyle::Link(target) => {
                let prefix = &source[..r.start];
                let embed = prefix
                    .strip_suffix('!')
                    .is_some_and(|s| s.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 0);
                let label = if raw == target {
                    continue;
                } else if raw.starts_with('<') && raw.ends_with('>') {
                    1..raw.len() - 1
                } else if let Some(inner) =
                    raw.strip_prefix("[[").and_then(|s| s.strip_suffix("]]"))
                {
                    if let Some((_, caption)) = inner.split_once('|')
                        && embed
                        && let Some(title) = crate::pictures::sized_caption(caption)
                    {
                        if title.is_empty() {
                            2..2 + crate::references::address(inner).len()
                        } else {
                            let start = raw.len() - 2 - caption.len();
                            start..start + title.len()
                        }
                    } else {
                        let start = inner.find('|').map_or(0, |i| i + 1);
                        2 + start..raw.len() - 2
                    }
                } else if let Some((inner, at, image)) = crate::graph::linked_image(raw) {
                    let Some(alt) = crate::graph::inline_caption(&raw[inner.clone()]) else {
                        continue;
                    };
                    let start = inner.start + alt.start;
                    let label = &raw[start..inner.start + alt.end];
                    let title = crate::pictures::sized_caption(label).unwrap_or(label);
                    if title.trim().is_empty() {
                        at..at + image.len()
                    } else {
                        start..start + title.len()
                    }
                } else if embed && let Some(label) = crate::defined_links::caption(raw) {
                    if let Some(title) = crate::pictures::sized_caption(&raw[label.clone()])
                        && !title.is_empty()
                    {
                        label.start..label.start + title.len()
                    } else {
                        label
                    }
                } else if let Some(label) = crate::graph::caption_range(raw) {
                    for (inner, address) in crate::graph::linked_images(raw) {
                        // Resolved reference pictures replace their entire source span.
                        let Some((at, image)) = address else { continue };
                        let Some(alt) = crate::graph::caption_range(&raw[inner.clone()]) else {
                            continue;
                        };
                        let start = inner.start + alt.start;
                        let text = &raw[start..inner.start + alt.end];
                        let title = crate::pictures::sized_caption(text).unwrap_or(text);
                        let shown = if title.trim().is_empty() {
                            at..at + image.len()
                        } else {
                            start..start + title.len()
                        };
                        parts.push((r.start + inner.start - 1..r.start + shown.start, None));
                        parts.push((r.start + shown.end..r.start + inner.end, None));
                    }
                    let end = label.end;
                    let caption = &raw[label.clone()];
                    let title = if embed && let Some(alt) = crate::pictures::sized_caption(caption)
                    {
                        alt
                    } else {
                        caption
                    };
                    if embed
                        && (title.trim().is_empty() || crate::pictures::dimensions(title).is_some())
                    {
                        let Some(i) = raw[end + 2..].find(target) else {
                            continue;
                        };
                        let start = end + 2 + i;
                        start..start + target.len()
                    } else {
                        1..1 + title.len()
                    }
                } else {
                    continue;
                };
                if label.is_empty() || raw[label.clone()].trim().is_empty() {
                    continue;
                }
                let playable = embed
                    && (crate::playback::audio_link(target).is_some()
                        || crate::pictures::video_link(target).is_some());
                if playable {
                    parts.push((r.start - 1..r.start, Some('▶')));
                }
                parts.push((
                    r.start - usize::from(embed && !playable)..r.start + label.start,
                    None,
                ));
                parts.push((r.start + label.end..r.end, None));
            }
            _ => {}
        }
    }
    parts.sort_by_key(|(r, _)| r.start);
    let mut result: Vec<(Range<usize>, Option<char>)> = vec![];
    for (r, kind) in parts {
        if let Some((prev, k)) = result.last_mut()
            && prev.end > r.start
        {
            prev.end = prev.end.max(r.end);
            *k = None;
        } else {
            result.push((r, kind))
        }
    }
    result
}

#[cfg(test)]
mod projection_tests {
    use super::*;
    #[test]
    fn callout_titles_nesting_and_controls_keep_source_offsets() {
        let src = "---\na: 1\n---\n# Старт\n> [!caution|meta]+ **Важно** [[Цель|сюда]]\n> - [ ] шаг\n> > [!tip]-\n> > Детали\n> Возврат\n\n> [!custom]\n\n> цитата\n> [!info] обычный текст\n~~~\n> [!note] код\n~~~";
        let spans = live_spans(src);
        let mut rendered = src.to_owned();
        for (r, glyph) in live_projection(src, &spans).into_iter().rev() {
            rendered.replace_range(r, &glyph.map(|c| c.to_string()).unwrap_or_default());
        }
        assert_eq!(
            rendered,
            "---\na: 1\n---\nСтарт\n⚠ Важно сюда\n│ ☐ шаг\n│ ✦ Tip\n│ │ Детали\n│ Возврат\n\n✎ Custom\n\n> цитата\n> [!info] обычный текст\n~~~\n> [!note] код\n~~~"
        );
        assert!(spans.iter().any(|(r,k)| matches!(k,LiveStyle::Link(_)) && &src[r.clone()]=="[[Цель|сюда]]"));
        assert!(
            spans
                .iter()
                .any(|(r, k)| matches!(k, LiveStyle::Task(false)) && &src[r.clone()] == "[ ]")
        );
        let excluded = "---\ntitle: |\n  > [!note] свойство\n---\n    > [!info] код\n\n> [!неверно] пропуск\n\n\\> [!tip] текст";
        assert!(
            !live_spans(excluded)
                .iter()
                .any(|(_, s)| matches!(s, LiveStyle::Callout { .. }))
        );
    }
    #[test]
    fn embedded_dimensions_are_not_link_labels() {
        let src = "![[образец.svg|64]] ![[🌿.png|200x80]] ![[Заметка#Цель]] [[Статья|64]] ![Карта|80](map.png) ![](рисунок.svg) ![|32](test.jpg) ![[Заметка|Обзор]]";
        let mut shown = src.to_owned();
        for (r, _) in live_projection(src, &live_spans(src)).into_iter().rev() {
            shown.replace_range(r, "")
        }
        assert_eq!(
            shown,
            "образец.svg 🌿.png Заметка#Цель 64 Карта рисунок.svg test.jpg Обзор"
        );
        assert!(
            live_spans(src)
                .iter()
                .any(|(_, kind)| matches!(kind,LiveStyle::Link(s) if s=="образец.svg|64"))
        );
    }
    #[test]
    fn checked_properties_boundary() {
        let header = "---\ntags: [полевые, север]\ndate: 2026-09-11\n...\n";
        assert_eq!(
            live_properties(&format!("{header}# 🌱")),
            Some((header.len(), 2))
        );
        for src in [
            header,
            "---\n---\nbody",
            "---\nx: [1\n---\nbody",
            "---\nx: 1\nX: 2\n---\nbody",
            "---\nx: 1\nbody",
            "---\nmap:\n  sub: 1\n---\nbody",
            "a\n---\nx: 1\n---\nbody",
        ] {
            assert_eq!(live_properties(src), None, "{src}");
        }
    }

    #[test]
    fn task_bullets_preserve_quotes_order_code_and_source_offsets() {
        let src = "---\nx: '- [ ]'\n---\n🌱\n- [X] раз\n  +   [ ] два\n* [x] три\n> - [ ] шаг\n3. [ ] четвёртая\n4) [X] пятая\n- [!] нет\n~~~\n- [ ] код\n~~~";
        let spans = live_spans(src);
        let mut shown = src.to_owned();
        for (r, glyph) in live_projection(src, &spans).into_iter().rev() {
            shown.replace_range(r, &glyph.map(|c| c.to_string()).unwrap_or_default());
        }
        assert_eq!(
            shown,
            "---\nx: '- [ ]'\n---\n🌱\n☑ раз\n  ☐ два\n☑ три\n> ☐ шаг\n3. ☐ четвёртая\n4) ☑ пятая\n• [!] нет\n~~~\n- [ ] код\n~~~"
        );
        assert_eq!(
            spans
                .iter()
                .filter_map(|(r, s)| matches!(s, LiveStyle::Task(_)).then_some(&src[r.clone()]))
                .collect::<Vec<_>>(),
            ["[X]", "[ ]", "[x]", "[ ]", "[ ]", "[X]"]
        );
    }

    #[test]
    fn labels_and_marker_ranges() {
        let src = "# Итоги\n- [ ] **ёж** [[Журнал#День|итоги смены]] [запись](Журнал.md)\n- [x] [[🧭]] и ``x`y``\n`[[код]]` [веб](https://example.org)";
        let mut rendered = src.to_string();
        for (r, replace) in live_projection(src, &live_spans(src)).into_iter().rev() {
            rendered.replace_range(r, &replace.map(|c| c.to_string()).unwrap_or_default());
        }
        assert_eq!(
            rendered,
            "Итоги\n☐ ёж итоги смены запись\n☑ 🧭 и x`y\n[[код]] веб"
        );
    }
}
