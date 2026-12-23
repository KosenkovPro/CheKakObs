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

impl Markup {
    pub fn parse(body: &str, offset: usize) -> Self {
        if !body.contains(['*', '_', '~', '`', '=']) {
            return Self::default();
        }
        let mut edits = vec![];
        for (event, r) in
            Parser::new_ext(body, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH)
                .into_offset_iter()
        {
            let start = offset + r.start;
            let end = offset + r.end;
            let (kind, n) = match event {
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
                Edit::Code(code) => {
                    let from = out.text.len();
                    out.append(&code, &self.active);
                    out.formats.push((from..out.text.len(), Format::Code));
                }
                Edit::Action(label, a) => {
                    let from = out.text.len();
                    out.append(&label, &self.active);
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

pub(crate) fn plain_title(raw: &str) -> String {
    if !raw.contains(['*', '_', '~', '`', '[']) {
        return raw.to_owned();
    }
    let tokens = graph::inline_links(raw)
        .filter_map(|(r, _, target)| {
            if target.contains("://") || target.starts_with("mailto:") {
                return None;
            }
            let label = graph::inline_label(&raw[r.clone()], target);
            Some((
                r,
                label,
                Inline::Link {
                    from: String::new(),
                    target: target.to_owned(),
                },
            ))
        })
        .collect();
    Markup::parse(raw, 0)
        .render(raw, 0, String::new(), tokens)
        .text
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
