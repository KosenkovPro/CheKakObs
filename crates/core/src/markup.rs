use crate::{Inline, graph};
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Strong,
    Emphasis,
    Strike,
    Highlight,
    Code,
}

enum Edit {
    Separator(&'static str),
    Escape,
    Entity(String),
    Begin(Format),
    End(Format),
    Code(String),
    CodePart(Range<usize>),
    Action(String, Inline),
    Caption(Box<Output>),
    OpenLink(usize, Box<Inline>),
    CloseLink,
}

// pulldown-cmark excludes the escaping backslash from the following
// Text range. Do not remove a slash already emitted by the previous event
// (notably the second character of a doubled backslash).
#[derive(Default)]
pub(crate) struct TextSyntax {
    consumed: usize,
    code_end: usize,
}

impl TextSyntax {
    pub(crate) fn escape(
        &mut self,
        body: &str,
        event: &Event<'_>,
        span: &Range<usize>,
    ) -> Option<usize> {
        match event {
            Event::Start(Tag::CodeBlock(_)) => self.code_end = span.end,
            Event::Text(_) if span.start >= self.code_end => {
                let previous = self.consumed;
                self.consumed = span.end;
                if span.start > previous
                    && body.as_bytes()[span.start - 1] == b'\\'
                    && body
                        .as_bytes()
                        .get(span.start)
                        .is_some_and(u8::is_ascii_punctuation)
                {
                    return Some(span.start - 1);
                }
            }
            Event::HardBreak if body[span.clone()].starts_with('\\') => return Some(span.start),
            _ => {}
        }
        None
    }
}

#[derive(Default)]
pub(crate) struct Markup {
    edits: std::collections::VecDeque<(Range<usize>, Edit)>,
    active: Vec<Format>,
    continued: Option<(usize, Box<Inline>)>,
}

#[derive(Default)]
pub(crate) struct Output {
    pub text: String,
    pub source_map: Vec<(Range<usize>, usize)>,
    pub spans: Vec<(Range<usize>, Inline)>,
    pub formats: Vec<(Range<usize>, Format)>,
}

// Decode only table separators, never arbitrary HTML, escaped text or code.
pub(crate) fn cell_separators(source: &str) -> Vec<(Range<usize>, &'static str)> {
    if !source.contains('<') && !source.contains("&#9;") {
        return vec![];
    }
    let mut result = Vec::new();
    for (event, span) in Parser::new_ext(source, Options::ENABLE_MATH).into_offset_iter() {
        let raw = &source[span.clone()];
        match event {
            Event::InlineHtml(_) | Event::Html(_)
                if ["<br>", "<br/>", "<br />"]
                    .iter()
                    .any(|tag| raw.eq_ignore_ascii_case(tag)) =>
            {
                result.push((span, "\n"));
            }
            Event::Text(_) if raw == "&#9;" => result.push((span, "\t")),
            _ => {}
        }
    }
    result
}

pub(crate) fn spreadsheet_text(source: &str) -> std::borrow::Cow<'_, str> {
    let separators = cell_separators(source);
    if separators.is_empty() {
        return source.into();
    }
    let mut text = String::new();
    let mut at = 0;
    for (span, s) in separators {
        text.push_str(&source[at..span.start]);
        text.push_str(s);
        at = span.end;
    }
    text.push_str(&source[at..]);
    text.into()
}
// Padding is syntax only when removing exactly one space on each side
// reproduces the parser's value. Whitespace-only code retains all spaces.
pub(crate) fn code_delimiter(raw: &str, value: &str) -> Option<usize> {
    let ticks = raw.bytes().take_while(|&b| b == b'\x60').count();
    if ticks == 0 || raw.contains('\n') {
        return None;
    }
    let inner = raw[ticks..].strip_suffix(&raw[..ticks])?;
    if inner == value {
        Some(ticks)
    } else if inner.strip_prefix(' ')?.strip_suffix(' ')? == value {
        Some(ticks + 1)
    } else {
        None
    }
}

// The Markdown parser gives us the normalized code, but reading rows are
// rendered separately. Only split a span when the literal bytes plus the
// synthetic spaces reproduce that value exactly. Keep those spaces out of
// the editable source map.
pub(crate) fn multiline_code(
    raw: &str,
    base: usize,
    value: &str,
    mut emit: impl FnMut(Range<usize>, Range<usize>, Option<bool>),
) {
    let ticks = raw.bytes().take_while(|&b| b == b'\x60').count();
    if ticks == 0 || !raw.ends_with(&raw[..ticks]) {
        return;
    }
    let mut parts = Vec::new();
    let mut offset = 0;
    for line in raw.split_inclusive('\n') {
        let end = offset + line.trim_end_matches(['\r', '\n']).len();
        let start = if offset == 0 { ticks } else { offset };
        let stop = if offset + line.len() == raw.len() {
            end - ticks
        } else {
            end
        };
        if start > stop {
            return;
        }
        parts.push((offset..end, start..stop));
        offset += line.len();
    }
    // Container prefixes are outside the inline span. Try literal text first
    // so a real '>' or indentation in the code is never silently discarded.
    for mode in 0..3 {
        let mut normalized = String::new();
        let mut spans = Vec::with_capacity(parts.len());
        for (i, (_, inner)) in parts.iter().enumerate() {
            let mut s = &raw[inner.clone()];
            if i != 0 {
                // pulldown-cmark replaces both bytes of CRLF with spaces in
                // inline code. Preserve that width when matching source spans.
                if raw[..inner.start].ends_with("\r\n") {
                    normalized.push(' ');
                }
                normalized.push(' ');
                if mode == 1 {
                    s = s.trim_start_matches([' ', '\t']);
                } else if mode == 2 {
                    while let Some(tail) = s.trim_start_matches([' ', '\t']).strip_prefix('>') {
                        s = tail.strip_prefix(' ').unwrap_or(tail);
                    }
                }
            }
            let at = normalized.len();
            normalized.push_str(s);
            spans.push((at, inner.end - s.len()..inner.end));
        }
        let pad = if normalized == value {
            0
        } else if normalized
            .strip_prefix(' ')
            .and_then(|s| s.strip_suffix(' '))
            == Some(value)
        {
            1
        } else {
            continue;
        };
        let limit = normalized.len() - pad;
        for ((whole, _), (at, inner)) in parts.iter().zip(spans) {
            let lo = pad.saturating_sub(at).min(inner.len());
            let hi = limit.saturating_sub(at).min(inner.len());
            let start = base + inner.start;
            // Keep quote markers outside the edit. The reading renderer
            // may already have consumed them for a callout.
            let from = if mode == 2 && whole.start != 0 {
                start
            } else {
                base + whole.start
            };
            let join = at + inner.len();
            emit(
                from..base + whole.end,
                start + lo..start + hi,
                (whole.end < raw.len()).then_some(join >= pad && join < limit),
            );
        }
        return;
    }
}

impl Markup {
    pub fn parse(body: &str, offset: usize) -> Self {
        Self::parse_with_structure(body, offset, None)
    }
    pub fn parse_with_structure(
        body: &str,
        offset: usize,
        mut structure: Option<&mut crate::reading_layout::Structure>,
    ) -> Self {
        let strict = structure.as_ref().is_some_and(|s| s.strict_line_breaks());
        if !body.contains(['*', '_', '~', '\x60', '=', '\\', '&'])
            && (structure.is_none() || !body.contains(['>', '-', '+', '.', ')']))
            && !(strict && body.contains('\n'))
        {
            return Self::default();
        }
        let mut edits = vec![];
        let mut syntax = TextSyntax::default();
        for (event, r) in
            Parser::new_ext(body, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH)
                .into_offset_iter()
        {
            let start = offset + r.start;
            let end = offset + r.end;
            if let Some(structure) = structure.as_deref_mut() {
                structure.observe(&event, start..end)
            }
            if let Some(at) = syntax.escape(body, &event, &r) {
                edits.push((offset + at..offset + at + 1, Edit::Escape));
                continue;
            }
            let (kind, n) = match event {
                // Use only character references decoded by the parser. The
                // result is display text, never new markup or a source range.
                Event::Text(value) if r.start >= syntax.code_end => {
                    let raw = &body[r];
                    if raw.starts_with('&')
                        && raw.ends_with(';')
                        && raw != value.as_ref()
                        && !value.chars().any(char::is_control)
                    {
                        edits.push((start..end, Edit::Entity(value.into_string())));
                    }
                    continue;
                }
                Event::HardBreak if strict => {
                    let marker = body[r.clone()].trim_end_matches(['\r', '\n']);
                    if !marker.is_empty() && (marker == "\\" || marker.bytes().all(|b| b == b' ')) {
                        edits.push((start..start + marker.len(), Edit::Escape));
                    }
                    continue;
                }
                Event::Start(Tag::Strong) => (Format::Strong, 2),
                Event::Start(Tag::Emphasis) => (Format::Emphasis, 1),
                Event::Start(Tag::Strikethrough) if body[r.clone()].starts_with("~~") => {
                    (Format::Strike, 2)
                }
                Event::Code(code) => {
                    let raw = &body[r];
                    if raw.contains('\n')
                        && let Some(layout) = structure.as_deref_mut()
                    {
                        multiline_code(raw, start, &code, |whole, content, join| {
                            if let Some(space) = join {
                                layout.code_break(whole.end, space);
                            }
                            edits.push((whole, Edit::CodePart(content)));
                        });
                    } else {
                        edits.push((start..end, Edit::Code(code.into_string())));
                    }
                    continue;
                }
                _ => continue,
            };
            edits.push((start..start + n, Edit::Begin(kind)));
            edits.push((end - n..end, Edit::End(kind)));
        }
        for r in highlights(body) {
            edits.push((
                offset + r.start..offset + r.start + 2,
                Edit::Begin(Format::Highlight),
            ));
            edits.push((
                offset + r.end - 2..offset + r.end,
                Edit::End(Format::Highlight),
            ));
        }
        edits.sort_by_key(|(r, _)| r.start);
        Self {
            edits: edits.into(),
            active: vec![],
            continued: None,
        }
    }

    pub(crate) fn hide_comments(&mut self, src: &str, spans: &[Range<usize>]) {
        for r in spans {
            let mut at = r.start;
            for part in src[r.clone()].split_inclusive('\n') {
                let end = at + part.trim_end_matches(['\r', '\n']).len();
                if end > at {
                    self.edits.push_back((at..end, Edit::Escape));
                }
                at += part.len();
            }
        }
        self.edits.make_contiguous().sort_by_key(|(r, _)| r.start);
    }
    /// Keep the address out of the display while allowing ordinary Markdown
    /// edits inside each caption row to retain their absolute source map.
    pub(crate) fn continued_links(
        &mut self,
        src: &str,
        base: usize,
        path: &str,
        links: &[crate::defined_links::Link<'_>],
    ) {
        let mut budget = 4 * 1024 * 1024usize;
        let mut added = false;
        for (r, _, target) in links {
            if r.start < base {
                continue;
            }
            let raw = &src[r.clone()];
            if !raw.contains('\n') || link_caption(raw, target).is_none() {
                continue;
            }
            let Some(label) = graph::caption_range(raw) else {
                continue;
            };
            if raw[label.end..].contains(['\r', '\n']) {
                continue;
            }
            let size = path.len() + target.len() + std::mem::size_of::<Inline>();
            let Some(left) = budget.checked_sub(size.saturating_mul(raw.lines().count())) else {
                continue;
            };
            budget = left;
            let link = Inline::Link {
                from: path.to_owned(),
                target: (*target).into(),
            };
            let end = r.start + label.end;
            self.edits.push_back((
                r.start..r.start + label.start,
                Edit::OpenLink(end, Box::new(link)),
            ));
            self.edits.push_back((end..r.end, Edit::CloseLink));
            added = true;
        }
        if added {
            self.edits.make_contiguous().sort_by_key(|(r, _)| r.start);
        }
    }

    pub(crate) fn link_continues(&self, end: usize) -> bool {
        self.continued
            .as_ref()
            .is_some_and(|(until, _)| *until >= end)
    }

    fn transition(&mut self, edit: Edit) {
        match edit {
            Edit::OpenLink(end, link) => self.continued = Some((end, link)),
            Edit::CloseLink => self.continued = None,
            Edit::Begin(f) => self.active.push(f),
            Edit::End(f) => {
                if let Some(i) = self.active.iter().rposition(|v| *v == f) {
                    self.active.remove(i);
                }
            }
            _ => {}
        }
    }

    pub fn render_cell(
        mut self,
        source: &str,
        base: usize,
        tokens: Vec<(Range<usize>, String, Inline)>,
    ) -> Output {
        for (_, edit) in &mut self.edits {
            if let Edit::Code(code) = edit {
                *code = code.replace("\\|", "|");
            }
        }
        for (i, _) in source.match_indices("\\|") {
            self.edits.push_back((base + i..base + i + 1, Edit::Escape));
        }
        for (span, separator) in cell_separators(source) {
            self.edits.push_back((
                base + span.start..base + span.end,
                Edit::Separator(separator),
            ));
        }
        self.render(source, base, String::new(), tokens)
    }

    // Incoming offsets are source bytes. Output ranges refer to the displayed UTF-8 string.
    pub fn render(
        &mut self,
        source: &str,
        base: usize,
        prefix: String,
        tokens: Vec<(Range<usize>, String, Inline)>,
    ) -> Output {
        let mut out = Output {
            text: prefix,
            ..Default::default()
        };
        let mut edits = vec![];
        while self
            .edits
            .front()
            .is_some_and(|(r, _)| r.start < base + source.len())
        {
            let (r, e) = self.edits.pop_front().unwrap();
            if r.start < base {
                self.transition(e)
            } else {
                edits.push((r, e))
            }
        }
        if self.continued.as_ref().is_some_and(|(end, _)| *end < base) {
            self.continued = None;
        }
        let mut link_start = out.text.len();
        let finish_link = |out: &mut Output, start: usize, link: &Option<(usize, Box<Inline>)>| {
            if start < out.text.len()
                && let Some((_, action)) = link
            {
                out.spans.push((start..out.text.len(), (**action).clone()));
            }
        };
        let mut pictures = std::collections::BTreeMap::new();
        for (r, s, a) in tokens {
            if matches!(&a, Inline::Picture(pic) if pic.link.is_some()) {
                pictures.insert(r.start, (r, s, a));
            } else {
                edits.push((r, Edit::Action(s, a)));
            }
        }
        for (r, edit) in &mut edits {
            let Edit::Action(_, link @ Inline::Link { .. }) = edit else {
                continue;
            };
            if r.start < base || r.end > base + source.len() {
                continue;
            }
            let Some(raw) = source.get(r.start - base..r.end - base) else {
                continue;
            };
            if let Some(inner) = render_caption(raw, r.start, link, &mut pictures) {
                *edit = Edit::Caption(Box::new(inner));
            }
        }
        edits.extend(
            pictures
                .into_values()
                .map(|(r, s, a)| (r, Edit::Action(s, a))),
        );
        edits.sort_by_key(|(r, _)| r.start);
        let mut cursor = 0;
        for (span, edit) in edits {
            if span.start < base + cursor || span.end > base + source.len() {
                continue;
            }
            let i = span.start - base;
            let j = span.end - base;
            out.literal(&source[cursor..i], base + cursor, &self.active);
            match edit {
                Edit::Separator(separator) => out.append(separator, &self.active),
                Edit::Entity(value) => out.append(&value, &self.active),
                Edit::CodePart(inner) => {
                    if !inner.is_empty() {
                        let from = out.text.len();
                        out.literal(
                            &source[inner.start - base..inner.end - base],
                            inner.start,
                            &self.active,
                        );
                        out.formats.push((from..out.text.len(), Format::Code));
                    }
                }
                Edit::Code(code) => {
                    let from = out.text.len();
                    let raw = &source[i..j];
                    // An isolated backtick inside a longer delimiter must map
                    // to the content, never to the opening delimiter.
                    let ticks = raw.bytes().take_while(|&b| b == b'\x60').count();
                    if let Some(at) = raw
                        .get(ticks..raw.len().saturating_sub(ticks))
                        .and_then(|inner| inner.find(&code))
                    {
                        out.literal(&code, base + i + ticks + at, &self.active);
                    } else {
                        out.append(&code, &self.active);
                    }
                    if from < out.text.len() {
                        out.formats.push((from..out.text.len(), Format::Code));
                    }
                }
                Edit::Caption(inner) => {
                    let from = out.text.len();
                    out.append(&inner.text, &self.active);
                    let shift = |r: Range<usize>| from + r.start..from + r.end;
                    out.spans
                        .extend(inner.spans.into_iter().map(|(r, a)| (shift(r), a)));
                    out.formats
                        .extend(inner.formats.into_iter().map(|(r, f)| (shift(r), f)));
                    out.source_map
                        .extend(inner.source_map.into_iter().map(|(r, p)| (shift(r), p)));
                }
                Edit::Action(label, a) => {
                    let from = out.text.len();
                    // Explicit captions have their own inline formatting. An
                    // unaliased wiki target is a filename, not Markdown.
                    let raw = &source[i..j];
                    let location = if matches!(&a, Inline::Link { .. }) {
                        caption_offset(raw, &label)
                    } else {
                        (raw == label).then_some(0)
                    };
                    if matches!(&a, Inline::Link { .. })
                        && raw.starts_with('[')
                        && (!raw.starts_with("[[") || raw.contains('|'))
                        && label.contains(['*', '_', '~', '\x60', '=', '\\', '&'])
                    {
                        let inner =
                            Markup::parse(&label, 0).render(&label, 0, String::new(), vec![]);
                        out.append(&inner.text, &self.active);
                        if let Some(at) = location {
                            out.source_map
                                .extend(inner.source_map.into_iter().map(|(r, pos)| {
                                    (from + r.start..from + r.end, base + i + at + pos)
                                }));
                        }
                        out.formats.extend(
                            inner
                                .formats
                                .into_iter()
                                .map(|(r, f)| (from + r.start..from + r.end, f)),
                        );
                    } else if let Some(at) = location {
                        out.literal(&label, base + i + at, &self.active);
                    } else {
                        out.append(&label, &self.active);
                    }
                    out.spans.push((from..out.text.len(), a));
                }
                Edit::OpenLink(end, link) => {
                    link_start = out.text.len();
                    self.continued = Some((end, link));
                }
                Edit::CloseLink => {
                    finish_link(&mut out, link_start, &self.continued);
                    self.continued = None;
                }
                other => self.transition(other),
            }
            cursor = j;
        }
        out.literal(&source[cursor..], base + cursor, &self.active);
        finish_link(&mut out, link_start, &self.continued);
        out
    }
}
// Shape the caption as one Markdown fragment so emphasis can cross
// pictures. Each gap between the picture spans follows the outer link.
fn render_caption(
    raw: &str,
    base: usize,
    link: &Inline,
    pictures: &mut std::collections::BTreeMap<usize, (Range<usize>, String, Inline)>,
) -> Option<Output> {
    let images = graph::linked_images(raw);
    if images.is_empty() {
        return None;
    }
    let label = graph::caption_range(raw)?;
    let mut tokens = Vec::new();
    for (inner, address) in images {
        let span = base + inner.start - 1..base + inner.end;
        if let Some((_, label, Inline::Picture(p))) = pictures.remove(&span.start) {
            tokens.push((span, label, Inline::Picture(p)));
        } else {
            // Without a resolved picture, preserve the reference spelling.
            let Some((_, path)) = address else { continue };
            let image = &raw[inner];
            let alt = &image[graph::caption_range(image)?];
            let title = crate::pictures::sized_caption(alt).unwrap_or(alt);
            let text = if title.is_empty() { path } else { title };
            tokens.push((span, text.to_owned(), link.clone()));
        }
    }
    let at = base + label.start;
    let fragment = &raw[label];
    let mut output = Markup::parse(fragment, at).render(fragment, at, String::new(), tokens);
    let mut start = 0;
    for (r, a) in std::mem::take(&mut output.spans) {
        if start < r.start {
            output.spans.push((start..r.start, link.clone()))
        }
        start = r.end;
        output.spans.push((r, a));
    }
    if start < output.text.len() {
        output.spans.push((start..output.text.len(), link.clone()))
    }
    Some(output)
}

// Match only the caption, never a repeated string in the destination.
fn caption_offset(raw: &str, label: &str) -> Option<usize> {
    if label.is_empty() {
        return None;
    }
    if raw == label {
        return Some(0);
    }
    if let Some(wiki) = raw.strip_prefix("[[").and_then(|s| s.strip_suffix("]]")) {
        let (offset, visible) = match wiki.split_once('|') {
            Some((path, alias)) if !alias.is_empty() => (3 + path.len(), alias),
            _ => (2, wiki),
        };
        return visible.find(label).map(|p| offset + p);
    }
    if let Some(caption) = crate::defined_links::caption(raw) {
        return (&raw[caption.clone()] == label).then_some(caption.start);
    }
    let caption = graph::inline_caption(raw)?;
    (&raw[caption.clone()] == label).then_some(caption.start)
}

impl Output {
    fn literal(&mut self, text: &str, at: usize, active: &[Format]) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.append(text, active);
        if let Some((prev, pos)) = self.source_map.last_mut()
            && prev.end == start
            && *pos + prev.len() == at
        {
            prev.end = self.text.len();
        } else {
            self.source_map.push((start..self.text.len(), at));
        }
    }

    fn append(&mut self, s: &str, active: &[Format]) {
        if s.is_empty() {
            return;
        }
        let from = self.text.len();
        self.text.push_str(s);
        for f in active {
            self.formats.push((from..self.text.len(), *f))
        }
    }
}

pub(crate) fn link_caption(source: &str, target: &str) -> Option<String> {
    if (target.contains("://")
        && !crate::launch::is_uri(target)
        && crate::web::address(target).is_err())
        || target.starts_with("mailto:")
    {
        return None;
    }
    let label = if source.starts_with('[') {
        graph::inline_label(source, target)
    } else {
        target.to_owned()
    };
    (!label.is_empty()).then_some(label)
}

pub(crate) fn plain_snippet(raw: &str) -> String {
    let (source, comments) = crate::delimiters::project(raw);
    let defined = crate::defined_links::Defined::parse(&source);
    let visible = crate::references::mask_code(&source);
    let links = crate::web_links::clickable(&source, &visible, &defined);
    source
        .lines()
        .map(|line| {
            let start = line.as_ptr() as usize - source.as_ptr() as usize;
            plain_title(line, start, &comments, links.as_slice())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn plain_title(
    raw: &str,
    base: usize,
    comments: &[Range<usize>],
    links: &[crate::defined_links::Link<'_>],
) -> String {
    let text = visible_inline(raw, base, comments, links, false).text;
    if raw.contains('\n') {
        text.lines().map(str::trim).collect::<Vec<_>>().join(" ")
    } else {
        text
    }
}

pub(crate) fn visible_inline(
    raw: &str,
    base: usize,
    comments: &[Range<usize>],
    links: &[crate::defined_links::Link<'_>],
    cell: bool,
) -> Output {
    let end = base + raw.len();
    let first = comments.partition_point(|r| r.end <= base);
    let hidden = comments[first..]
        .iter()
        .take_while(|r| r.start < end)
        .map(|r| r.start.max(base) - base..r.end.min(end) - base)
        .collect::<Vec<_>>();
    let first = links.partition_point(|(r, ..)| r.start < base);
    if hidden.is_empty()
        && links.get(first).is_none_or(|(r, ..)| r.start >= end)
        && !(cell && raw.contains('<'))
        && !raw.contains(['*', '_', '~', '\x60', '=', '\n', '\\', '&'])
    {
        return Output {
            text: raw.to_owned(),
            ..Default::default()
        };
    }
    let tokens = links[first..]
        .iter()
        .take_while(|(r, ..)| r.start < end)
        .filter_map(|(r, _, target)| {
            let span = r.start - base..r.end - base;
            let source = raw.get(span.clone())?;
            let mut label = link_caption(source, target)?;
            if source.starts_with("[[")
                && span.start > 0
                && raw.as_bytes()[span.start - 1] == b'!'
                && !crate::delimiters::escaped(raw, span.start - 1)
            {
                label = crate::references::link_label(target);
            }
            let label = if cell {
                label.replace("\\|", "|")
            } else {
                label
            };
            Some((
                span,
                label,
                Inline::Link {
                    from: String::new(),
                    target: (*target).into(),
                },
            ))
        })
        .collect();
    let mut markup = Markup::parse(raw, 0);
    markup.hide_comments(raw, &hidden);
    if cell {
        markup.render_cell(raw, 0, tokens)
    } else {
        markup.render(raw, 0, String::new(), tokens)
    }
}

// Highlight markers are a CheKakObs extension to the CommonMark parser.
// Pair only isolated, unescaped delimiters on the same line.
pub(crate) fn highlights(text: &str) -> Vec<Range<usize>> {
    if !text.contains("==") {
        return vec![];
    }
    let visible = crate::references::mask_code(text);
    let links: Vec<_> = graph::visible_links(text, &visible)
        .map(|(r, _, _)| r)
        .collect();
    let mut ranges = vec![];
    let mut open = None;
    for (i, _) in visible.match_indices("==") {
        if visible[..i].ends_with('=')
            || visible[i + 2..].starts_with('=')
            || visible[..i]
                .bytes()
                .rev()
                .take_while(|b| *b == b'\\')
                .count()
                % 2
                == 1
            || links
                .get(links.partition_point(|r| r.end <= i))
                .is_some_and(|r| r.contains(&i))
        {
            continue;
        }
        if let Some(start) = open.take() {
            let inner = &text[start + 2..i];
            if !inner.contains('\n') && !inner.is_empty() && !inner.ends_with(char::is_whitespace) {
                ranges.push(start..i + 2);
                continue;
            }
        }
        if !text[i + 2..].starts_with(char::is_whitespace) {
            open = Some(i);
        }
    }
    ranges
}
