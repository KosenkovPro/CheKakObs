//! Render explanations independently of the outer document. A definition
//! inside an embed keeps that instance's origin and its own return links.
use super::Footnote;
use crate::{
    CodeLine, Inline, ReadingLine, defined_links::Defined, graph, markup::Markup,
    reading_layout::Structure, references, tags, web_links,
};
use pulldown_cmark::{Event, Parser};
use std::collections::BTreeSet;

fn body<'a>(
    source: &'a str,
    note: &Footnote,
    document: &Defined<'a>,
) -> (String, Defined<'a>, Vec<(usize, usize)>) {
    let mut origins = Vec::new();
    let mut text = String::new();
    let mut local = Defined::default();
    let mut index = document
        .uses
        .partition_point(|(r, ..)| r.start < note.body.start);
    for (row, raw) in source[note.body.clone()].lines().enumerate() {
        let line = if row == 0 {
            raw
        } else {
            text.push('\n');
            raw.strip_prefix("    ")
                .or_else(|| raw.strip_prefix('\t'))
                .or_else(|| raw.strip_prefix("  "))
                .unwrap_or(raw)
        };
        let start = line.as_ptr() as usize - source.as_ptr() as usize;
        while let Some((r, _, target)) = document.uses.get(index) {
            if r.start >= start + line.len() {
                break;
            }
            if r.start >= start && r.end <= start + line.len() {
                let at = text.len() + (r.start - start);
                local.uses.push((at..at + r.len(), 0, *target));
            }
            index += 1;
        }
        origins.push((start, line.len()));
        text.push_str(line);
    }
    (text, local, origins)
}

fn plain(row: &ReadingLine) -> bool {
    row.code.is_none() && !row.layout.rule && row.layout.list_depth == 0 && row.layout.quotes == 0
}

pub(crate) struct Explanation<'a> {
    pub from: &'a str,
    pub source: &'a str,
    pub document: &'a Defined<'a>,
    pub depth: usize,
}

impl Explanation<'_> {
    pub fn append(&self, rows: &mut Vec<ReadingLine>, note: &Footnote, index: usize, uses: &[u32]) {
        let first = rows.len();
        let depth = self.depth;
        let (text, defined, origins) = body(self.source, note, self.document);
        let (text, comments) = crate::delimiters::project(&text);
        let mut blocks = Vec::new();
        let visible = references::scan_code(&text, Some(&mut blocks));
        let mut links = web_links::clickable(&text, &visible, &defined).peekable();
        let mut tags = tags::visible_tags(&text, &visible).into_iter().peekable();
        let mut structure = Structure::default();
        let mut markup = Markup::parse_with_structure(&text, 0, Some(&mut structure));
        if !comments.is_empty() {
            markup.hide_comments(&text, &comments);
        }
        let mut blocks = blocks.into_iter().peekable();
        let mut block_end = 0;
        let soft: BTreeSet<_> = Parser::new(&text)
            .into_offset_iter()
            .filter_map(|(e, r)| matches!(e, Event::SoftBreak).then_some(r.end))
            .collect();
        let mut wraps = BTreeSet::new();
        for (row, line) in text.lines().enumerate() {
            if rows.len() >= 5000 {
                break;
            }
            if row < block_end {
                continue;
            }
            if let Some(block) = blocks.next_if(|b| b.start == row) {
                block_end = block.end;
                // Code is display-only, including query and base fences.
                let mut info = crate::LiveCode::from_block(&block, note.row, false, false);
                let mut lines = block.text.lines().peekable();
                let mut at = if block.text.is_empty() {
                    block.start
                } else {
                    block.content_start
                };
                loop {
                    let content = lines.next().unwrap_or("");
                    info.offset = if content.is_empty() {
                        0
                    } else {
                        content.as_ptr() as usize - block.text.as_ptr() as usize
                    };
                    let last = lines.peek().is_none();
                    info.last = last;
                    rows.push(ReadingLine {
                        source_row: at as u32,
                        depth,
                        text: content.to_owned(),
                        source_map: origins
                            .get(at)
                            .and_then(|&(start, len)| {
                                let raw = &self.source[start..start + len];
                                (!content.is_empty() && raw.ends_with(content))
                                    .then(|| vec![(0..content.len(), start + len - content.len())])
                            })
                            .unwrap_or_default(),
                        code: Some(CodeLine {
                            info: info.clone(),
                            header: None,
                            last,
                        }),
                        ..Default::default()
                    });
                    if last || rows.len() >= 5000 {
                        break;
                    }
                    info.first = false;
                    at += 1;
                }
                continue;
            }
            let start = line.as_ptr() as usize - text.as_ptr() as usize;
            if soft.contains(&start) {
                wraps.insert(row as u32);
            }
            let end = start + line.len();
            let mut tokens = Vec::new();
            while let Some((r, _, target)) = links.next_if(|(r, ..)| r.start < end) {
                if r.start < start
                    || r.end > end
                    || (target.contains(':') && crate::web::address(target).is_err())
                {
                    continue;
                }
                let label = if text[r.clone()].starts_with('[') {
                    graph::inline_label(&text[r.clone()], target)
                } else {
                    target.to_owned()
                };
                if !label.is_empty() {
                    tokens.push((
                        r,
                        label,
                        Inline::Link {
                            from: self.from.to_owned(),
                            target: target.to_owned(),
                        },
                    ));
                }
            }
            while let Some(t) = tags.next_if(|t| t.span.start < end) {
                if t.span.start >= start && t.span.end <= end {
                    tokens.push((t.span.clone(), text[t.span].to_owned(), Inline::Tag(t.name)));
                }
            }
            let output = markup.render(line, start, String::new(), tokens);
            rows.push(ReadingLine {
                source_row: row as u32,
                depth,
                text: output.text,
                source_map: output
                    .source_map
                    .into_iter()
                    .map(|(r, pos)| (r, origins[row].0 + (pos - start)))
                    .collect(),
                spans: output.spans,
                formats: output.formats,
                ..Default::default()
            });
        }
        structure.apply(&text, rows, first, depth);
        // Keep ordinary wrapped prose in one line. Structural rows and hard
        // breaks retain their boundaries and their original source numbers.
        let mut parts = rows.split_off(first);
        let separate = parts.first().is_none_or(|r| !plain(r));
        if separate {
            rows.push(ReadingLine {
                depth,
                source_row: note.row,
                text: format!("{}.", index + 1),
                ..Default::default()
            });
        }
        for (j, mut part) in parts.drain(..).enumerate() {
            if rows.len() >= 5000 {
                break;
            }
            let join = j > 0
                && (wraps.contains(&part.source_row)
                    || rows.last().is_some_and(|p| p.layout.code_break.is_some()))
                && plain(&part)
                && rows.last().is_some_and(plain);
            part.source_row += note.row;
            part.layout.fold_end = None;
            if join {
                let prev = rows.last_mut().unwrap();
                if prev.layout.code_break != Some(false) {
                    let at = prev.text.len();
                    prev.text.push(' ');
                    if prev.layout.code_break == Some(true) {
                        prev.formats.push((at..at + 1, crate::Format::Code));
                    }
                }
                prev.layout.code_break = part.layout.code_break;
                let offset = prev.text.len();
                prev.text.push_str(&part.text);
                prev.source_map.extend(
                    part.source_map
                        .into_iter()
                        .map(|(r, at)| (r.start + offset..r.end + offset, at)),
                );
                prev.layout.last_source_row = Some(part.source_row);
                for (r, action) in part.spans {
                    prev.spans.push((r.start + offset..r.end + offset, action));
                }
                for (r, f) in part.formats {
                    prev.formats.push((r.start + offset..r.end + offset, f));
                }
            } else {
                if j == 0 && !separate {
                    let prefix = format!("{}. ", index + 1);
                    part.text.insert_str(0, &prefix);
                    for r in part
                        .spans
                        .iter_mut()
                        .map(|(r, _)| r)
                        .chain(part.formats.iter_mut().map(|(r, _)| r))
                        .chain(part.source_map.iter_mut().map(|(r, _)| r))
                    {
                        r.start += prefix.len();
                        r.end += prefix.len();
                    }
                }
                rows.push(part);
            }
        }
        rows[first].layout.footnote_start = Some(index);
        if rows.last().is_some_and(|r| !plain(r)) && rows.len() < 5000 {
            rows.push(ReadingLine {
                source_row: note.end_row,
                depth,
                ..Default::default()
            });
        }
        let last = rows.last_mut().unwrap();
        if !plain(last) {
            return;
        }
        for (i, &row) in uses.iter().enumerate() {
            if !last.text.is_empty() {
                last.text.push_str("  ");
            }
            let start = last.text.len();
            last.text.push('↩');
            if uses.len() > 1 {
                last.text.push_str(&(i + 1).to_string());
            }
            last.spans
                .push((start..last.text.len(), Inline::Return(index, row)));
        }
    }
}
