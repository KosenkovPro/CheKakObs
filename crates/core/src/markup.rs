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
    Begin(Format),
    End(Format),
    Code(String),
    Action(String, Inline),
}

#[derive(Default)]
pub(crate) struct Markup {
    edits: std::collections::VecDeque<(Range<usize>, Edit)>,
    active: Vec<Format>,
}

#[derive(Default)]
pub(crate) struct Output {
    pub text: String,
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
        if !body.contains(['*', '_', '~', '`', '='])
            && (structure.is_none() || !body.contains(['>', '-', '+', '.', ')']))
            && !(strict && body.contains('\n'))
        {
            return Self::default();
        }
        let mut edits = vec![];
        for (event, r) in
            Parser::new_ext(body, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH)
                .into_offset_iter()
        {
            let start = offset + r.start;
            let end = offset + r.end;
            if let Some(structure) = structure.as_deref_mut() {
                structure.observe(&event, start..end)
            }
            let (kind, n) = match event {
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
                Event::Code(code) if !body[r].contains('\n') => {
                    edits.push((start..end, Edit::Code(code.into_string())));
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
    fn transition(&mut self, edit: Edit) {
        match edit {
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
        edits.extend(tokens.into_iter().map(|(r, s, a)| (r, Edit::Action(s, a))));
        edits.sort_by_key(|(r, _)| r.start);
        let mut cursor = 0;
        for (span, edit) in edits {
            if span.start < base + cursor || span.end > base + source.len() {
                continue;
            }
            let i = span.start - base;
            let j = span.end - base;
            out.append(&source[cursor..i], &self.active);
            match edit {
                Edit::Separator(separator) => out.append(separator, &self.active),
                Edit::Code(code) => {
                    let from = out.text.len();
                    out.append(&code, &self.active);
                    out.formats.push((from..out.text.len(), Format::Code));
                }
                Edit::Action(label, a) => {
                    let from = out.text.len();
                    // Explicit captions have their own inline formatting. An
                    // unaliased wiki target is a filename, not Markdown.
                    let raw = &source[i..j];
                    if matches!(&a, Inline::Link { .. })
                        && raw.starts_with('[')
                        && (!raw.starts_with("[[") || raw.contains('|'))
                        && label.contains(['*', '_', '~', '\x60', '='])
                    {
                        let inner =
                            Markup::parse(&label, 0).render(&label, 0, String::new(), vec![]);
                        out.append(&inner.text, &self.active);
                        out.formats.extend(
                            inner
                                .formats
                                .into_iter()
                                .map(|(r, f)| (from + r.start..from + r.end, f)),
                        );
                    } else {
                        out.append(&label, &self.active);
                    }
                    out.spans.push((from..out.text.len(), a));
                }
                other => self.transition(other),
            }
            cursor = j;
        }
        out.append(&source[cursor..], &self.active);
        out
    }
}
impl Output {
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
    let end = base + raw.len();
    let first = comments.partition_point(|r| r.end <= base);
    let hidden = comments[first..]
        .iter()
        .take_while(|r| r.start < end)
        .map(|r| r.start.max(base) - base..r.end.min(end) - base)
        .collect::<Vec<_>>();
    if hidden.is_empty() && links.is_empty() && !raw.contains(['*', '_', '~', '\x60', '=', '\n']) {
        return raw.to_owned();
    }
    let first = links.partition_point(|(r, ..)| r.start < base);
    let tokens = links[first..]
        .iter()
        .take_while(|(r, ..)| r.start < end)
        .filter_map(|(r, _, target)| {
            let span = r.start - base..r.end - base;
            let source = raw.get(span.clone())?;
            let label = link_caption(source, target)?;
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
    let text = markup.render(raw, 0, String::new(), tokens).text;
    if raw.contains('\n') {
        text.lines().map(str::trim).collect::<Vec<_>>().join(" ")
    } else {
        text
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
