//! Physical indentation within ordinary Markdown paragraphs. Offsets in the
//! original document are never rewritten to expand tabs or remove prefixes.
use pulldown_cmark::{Event, Options, Parser, Tag};

#[derive(Clone, Copy, Debug)]
pub struct IndentRow {
    pub row: usize,
    pub columns: usize,
    /// Visible ancestor columns. Deep indentation is capped in the reader only.
    pub guides: u64,
    /// Exclusive physical line, row + 1 for a leaf.
    pub end: usize,
}

pub fn indent_rows(source: &str, tab_size: u8) -> Vec<IndentRow> {
    let (text, _) = crate::delimiters::project(source);
    projected(&text, source, tab_size)
}

pub(crate) fn projected(text: &str, original: &str, tab_size: u8) -> Vec<IndentRow> {
    let body = crate::properties::body(text);
    if (!body.contains("\n ") && !body.contains("\n\t"))
        || (body.len() == text.len() && (text.starts_with("---\n") || text.starts_with("---\r\n")))
    {
        return Vec::new();
    }
    let base = text.len() - body.len();
    let first = text[..base].bytes().filter(|&b| b == b'\n').count();
    let options = Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES | Options::ENABLE_MATH;
    let mut nesting = 0usize;
    let mut paragraphs = Vec::new();
    let mut protected = Vec::new();
    for (event, span) in Parser::new_ext(body, options).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if nesting == 0 && matches!(tag, Tag::Paragraph) {
                    paragraphs.push(span);
                }
                nesting += 1;
            }
            Event::End(_) => nesting = nesting.saturating_sub(1),
            Event::Code(_) | Event::InlineMath(_) | Event::DisplayMath(_) | Event::Html(_)
                if body[span.clone()].contains('\n') =>
            {
                protected.push(span)
            }
            _ => {}
        }
    }

    if paragraphs.is_empty() {
        return Vec::new();
    }
    let mut paragraphs = paragraphs.into_iter().peekable();
    let mut protected = protected.into_iter().peekable();
    let mut rows = Vec::<IndentRow>::new();
    let mut open = Vec::<usize>::new();
    let mut offset = 0;
    let mut last = 0;
    for (index, line) in body.split_inclusive('\n').enumerate() {
        let start = offset;
        offset += line.len();
        let content = line.trim_start_matches([' ', '\t']);
        if content.trim_end().is_empty() {
            continue;
        }
        let prefix = line.len() - content.len();
        let at = start + prefix;
        while paragraphs.next_if(|p| p.end <= at).is_some() {}
        while protected.next_if(|p| p.end <= start).is_some() {}
        // Masked comments must not count as indentation. An embed can expand
        // into a different note, whose folding tree is independent.
        let plain = paragraphs.peek().is_some_and(|p| p.contains(&at))
            && !protected.peek().is_some_and(|p| p.start < offset)
            && original.as_bytes()[base + start..base + at] == line.as_bytes()[..prefix]
            && !content.starts_with("![");
        let columns = crate::list_edit::width(&line[..prefix], usize::from(tab_size.clamp(1, 8)));
        while let Some(&i) = open.last() {
            if plain && rows[i].columns < columns {
                break;
            }
            rows[i].end = last + 1;
            open.pop();
            if open.is_empty() && rows[i].row == last {
                // A flat paragraph contributes no fold or guide metadata.
                rows.pop();
            }
        }
        if plain {
            last = first + index;
            let guides = open.last().map_or(0, |&i| {
                let p = rows[i];
                p.guides | if p.columns < 48 { 1u64 << p.columns } else { 0 }
            });
            open.push(rows.len());
            rows.push(IndentRow {
                row: last,
                columns,
                guides,
                end: last + 1,
            });
        }
    }
    if open.len() == 1 && rows[open[0]].row == last {
        rows.pop();
    } else {
        for i in open {
            rows[i].end = last + 1;
        }
    }
    rows
}
