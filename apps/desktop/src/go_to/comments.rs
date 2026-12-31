use super::*;
use serde_json::{Value, json};
use std::ops::Range;

pub(super) struct Comment {
    pub index: usize,
    pub span: Range<usize>,
    pub line: usize,
    pub end_line: usize,
    pub column: usize,
    pub search: String,
    pub flat: String,
}

pub(super) use vault::suggest::block_query as query;

pub(super) fn collect(text: &str) -> Vec<Comment> {
    let mut cursor = 0;
    let mut line = 1;
    let mut column = 1;
    vault::comment_ranges(text)
        .into_iter()
        .enumerate()
        .map(|(index, span)| {
            let gap = &text[cursor..span.start];
            line += gap.bytes().filter(|&b| b == b'\n').count();
            column = match gap.rsplit_once('\n') {
                Some((_, tail)) => 1 + tail.encode_utf16().count(),
                None => column + gap.encode_utf16().count(),
            };
            cursor = span.start;
            let body = &text[span.start + 2..span.end - 2];
            let flat = vault::suggest::flat_text(body);
            Comment {
                index,
                span,
                line,
                column,
                end_line: line + body.bytes().filter(|&b| b == b'\n').count(),
                search: flat.to_lowercase().replace('ё', "е"),
                flat,
            }
        })
        .collect()
}

#[derive(Default, Clone)]
pub(super) struct Snippet {
    pub text: String,
    pub marks: Vec<Range<usize>>,
}

pub(super) fn snippet(flat: &str, needle: &str) -> Snippet {
    let (text, mark) = vault::suggest::block_excerpt(flat, needle, 120).unwrap_or_default();
    Snippet {
        text,
        marks: mark.into_iter().collect(),
    }
}

pub(super) fn page(
    source: &Rope,
    comments: &[Comment],
    token: &str,
    args: &Value,
) -> chekakobs_mcp::Reply {
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    if let Some(value) = args.get("comment") {
        if ["query", "itemOffset", "limit"]
            .iter()
            .any(|&key| args.get(key).is_some())
        {
            return Err("Read a comment with comment and offset only");
        }
        let index = value.as_u64().ok_or("Expected comment index")? as usize;
        let c = comments.get(index).ok_or("Unknown comment")?;
        let body = c.span.start + 2..c.span.end - 2;
        if offset > body.len() {
            return Err("Offset exceeds comment length");
        }
        let start = body.start + offset;
        let limit = (start + 8192).min(body.end);
        let mut end = limit;
        let text = loop {
            if let Ok(chunk) = source.try_slice(start..end) {
                break chunk.to_string();
            }
            if end == start || limit - end >= 3 {
                return Err("Expected UTF-8 byte boundary in comment");
            }
            end -= 1;
        };
        return Ok(
            json!({"token":token,"comment":index,"offset":offset,"bytes":body.len(),
            "text":text,"nextOffset":(end < body.end).then_some(end-body.start)}),
        );
    }
    let raw = args["query"].as_str().unwrap_or("");
    let needle = query(raw);
    let matches = comments
        .iter()
        .filter(|c| c.search.contains(needle.as_str()));
    let total = matches.clone().count();
    if offset > total {
        return Err("Comment list offset out of range");
    }
    let limit = args["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
    let records = matches.skip(offset).take(limit).map(|c| {
        let start = source.byte_to_char_idx(c.span.start);
        let end = source.byte_to_char_idx(c.span.end);
        let preview = snippet(&c.flat, &needle);
        let ranges = preview
            .marks
            .iter()
            .map(|r| [r.start, r.end])
            .collect::<Vec<_>>();
        json!({"comment":c.index,"line":c.line,"columnUtf16":c.column,"endLine":c.end_line,
            "start":start,"end":end,"bodyStart":start+2,"bodyEnd":end-2,
            "bytes":c.span.len()-4,"preview":preview.text,"previewRanges":ranges})
    });
    let (items, next) = crate::mcp_session::record_page(args, offset, total, records)?;
    Ok(
        json!({"token":token,"query":raw,"offset":offset,"items":items,"total":total,"nextOffset":next}),
    )
}
