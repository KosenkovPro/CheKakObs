use crate::LiveCode;
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

/// The source range includes the delimiters. Each body segment maps a
/// contiguous run of original bytes to its start in the parser's code text.
pub struct EditorCode {
    pub range: Range<usize>,
    pub code: Option<LiveCode>,
    pub segments: Vec<(Range<usize>, usize)>,
}

struct Pending {
    range: Range<usize>,
    language: String,
    text: String,
    segments: Vec<(Range<usize>, usize)>,
    fenced: bool,
    parse: bool,
}

#[derive(Default)]
pub(crate) struct Collector {
    pending: Option<Pending>,
    bytes: usize,
    scanned: usize,
    row: u32,
    pub blocks: Vec<EditorCode>,
}

impl Collector {
    pub fn event(&mut self, source: &str, base: usize, event: &Event<'_>, range: &Range<usize>) {
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                let language = match kind {
                    CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or(""),
                    CodeBlockKind::Indented => "",
                };
                let parse = !language.is_empty()
                    && language.len() <= 64
                    && range.len() <= 256 * 1024
                    && self.bytes + range.len() <= 1024 * 1024;
                self.pending = Some(Pending {
                    range: base + range.start..base + range.end,
                    language: if parse {
                        language.to_owned()
                    } else {
                        String::new()
                    },
                    text: String::new(),
                    segments: Vec::new(),
                    fenced: kind.is_fenced(),
                    parse,
                });
            }
            Event::Text(text) => {
                let Some(block) = self.pending.as_mut().filter(|b| b.parse) else {
                    return;
                };
                let start = block.text.len();
                block.text.push_str(text);
                // Markdown may synthesize indentation or normalize CRLF. Only
                // project verified bytes; never colour quote/list prefixes.
                let at = base + range.start;
                let literal = text.trim_end_matches(['\r', '\n']);
                if !literal.is_empty()
                    && range.len() >= literal.len()
                    && source.get(at..at + literal.len()) == Some(literal)
                {
                    block.segments.push((at..at + literal.len(), start));
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                let Some(b) = self.pending.take() else { return };
                let code = (b.parse && !b.segments.is_empty()).then(|| {
                    self.bytes += b.text.len();
                    self.row += source[self.scanned..b.range.start]
                        .bytes()
                        .filter(|&b| b == b'\n')
                        .count() as u32;
                    self.scanned = b.range.start;
                    LiveCode {
                        language: b.language.into(),
                        contents: b.text.into(),
                        identity: std::sync::Arc::new(()),
                        offset: 0,
                        editable_language: false,
                        start: self.row,
                        first: true,
                        last: true,
                        fenced: b.fenced,
                        diagram: false,
                    }
                });
                self.blocks.push(EditorCode {
                    range: b.range,
                    code,
                    segments: b.segments,
                });
            }
            _ => {}
        }
    }
}

fn scan(source: &str, mut visit: impl FnMut(usize, Event<'_>, Range<usize>)) {
    if !source.contains("~~~")
        && !source.contains("```")
        && !source.contains('\t')
        && !source.contains("    ")
    {
        return;
    }
    let base = source.len() - crate::properties::body(source).len();
    if base == 0 && (source.starts_with("---\n") || source.starts_with("---\r\n")) {
        return;
    }
    let (projected, _) = crate::delimiters::project(source);
    for (event, range) in Parser::new_ext(
        &projected[base..],
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH,
    )
    .into_offset_iter()
    {
        visit(base, event, range);
    }
}

pub fn source_code_blocks(source: &str) -> Vec<EditorCode> {
    let mut collector = Collector::default();
    scan(source, |base, event, range| {
        collector.event(source, base, &event, &range)
    });
    collector.blocks
}

/// Find the exact fence occurrence. Never extend a selection across synthetic
/// whitespace, quote prefixes or list indentation omitted by Markdown.
pub fn query_source_range(
    source: &str,
    row: usize,
    query: &str,
    span: Range<usize>,
) -> Option<Range<usize>> {
    query.get(span.clone())?;
    let at = if row == 0 {
        0
    } else {
        source.match_indices('\n').nth(row - 1)?.0 + 1
    };
    let end = at + source[at..].find('\n').unwrap_or(source.len() - at);
    let mut active = false;
    let mut opening = None;
    let mut body = String::new();
    let mut segments = Vec::new();
    scan(source, |base, event, range| match event {
        Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info)))
            if base + range.start <= end
                && at < base + range.end
                && info.split_whitespace().next() == Some("query") =>
        {
            active = true;
            opening = Some(base + range.start);
        }
        Event::Text(text) if active => {
            let start = base + range.start;
            let literal = text.trim_end_matches(['\r', '\n']);
            if !literal.is_empty()
                && range.len() >= literal.len()
                && source.get(start..start + literal.len()) == Some(literal)
            {
                segments.push((body.len()..body.len() + literal.len(), start));
            }
            body.push_str(&text);
        }
        Event::End(TagEnd::CodeBlock) => active = false,
        _ => {}
    });
    let opening = opening?;
    if body.trim() != query {
        return None;
    }
    if query.is_empty() {
        // With adjacent fences, Enter at the end of the opening line safely
        // creates a body line. With a blank body, retain any Markdown prefix.
        let line = source[opening..].split_once('\n');
        let start = if !body.is_empty() {
            opening + line?.0.len() + 1
        } else {
            opening
        };
        let pos = start
            + source[start..]
                .split('\n')
                .next()?
                .trim_end_matches('\r')
                .len();
        return Some(pos..pos);
    }
    let offset = body.len() - body.trim_start().len();
    let start = offset + span.start;
    let (run, raw) = segments
        .iter()
        .find(|(r, _)| r.contains(&start))
        .or_else(|| segments.iter().find(|(r, _)| r.end == start))?;
    let pos = raw + (start - run.start);
    let target = pos..pos + span.len();
    Some(if source.get(target.clone()) == query.get(span) {
        target
    } else {
        pos..pos
    })
}

/// Source offsets are bytes in the original draft. The extracted code is
/// Markdown text and may omit blockquote markers or normalize newlines.
pub struct CodeSection {
    pub range: Range<usize>,
    pub fenced: bool,
    pub language: String,
    pub field: Option<Range<usize>>,
    pub contents: String,
}

pub fn code_sections(source: &str) -> Vec<CodeSection> {
    let mut sections = Vec::new();
    let mut current: Option<CodeSection> = None;
    scan(source, |base, event, range| match event {
        Event::Start(Tag::CodeBlock(kind)) => {
            let start = base + range.start;
            let (language, field) = match &kind {
                CodeBlockKind::Fenced(info) => (
                    info.split_whitespace().next().unwrap_or("").to_owned(),
                    crate::delimiters::language_field(source, start),
                ),
                CodeBlockKind::Indented => (String::new(), None),
            };
            current = Some(CodeSection {
                range: start..base + range.end,
                fenced: kind.is_fenced(),
                language,
                field,
                contents: String::new(),
            });
        }
        Event::Text(text) if let Some(section) = current.as_mut() => {
            section.contents.push_str(&text)
        }
        Event::End(TagEnd::CodeBlock) if let Some(section) = current.take() => {
            sections.push(section)
        }
        _ => {}
    });
    sections
}

/// Resolve the complete set before the caller changes any selection or clipboard.
/// Multiple carets within one block keep the first selection's direction.
pub fn selected_code_sections(
    source: &str,
    selections: &[(Range<usize>, bool)],
) -> crate::Result<Vec<(CodeSection, bool)>> {
    if selections.is_empty() {
        return Err("Поместите курсор в блок кода".into());
    }
    let blocks = code_sections(source);
    let mut chosen = std::collections::BTreeMap::new();
    for (range, reversed) in selections {
        source.get(range.clone()).ok_or("Недопустимое выделение")?;
        let i = blocks.partition_point(|block| block.range.start <= range.start);
        let index = i
            .checked_sub(1)
            .filter(|&i| {
                let span = &blocks[i].range;
                range.end <= span.end
                    && (range.start < span.end || !source[..span.end].ends_with('\n'))
            })
            .ok_or("Каждый курсор или выделение должен быть внутри одного блока кода")?;
        chosen.entry(index).or_insert(*reversed);
    }
    Ok(blocks
        .into_iter()
        .enumerate()
        .filter_map(|(i, block)| chosen.remove(&i).map(|reversed| (block, reversed)))
        .collect())
}
