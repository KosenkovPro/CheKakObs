use super::*;
use serde_json::{Value, json};

enum Cached {
    Headings(headings::Index),
    Blocks(blocks::Index),
    Code(Vec<vault::CodeSection>),
    Comments(Vec<comments::Comment>),
}

fn code_page(
    source: &Rope,
    blocks: &[vault::CodeSection],
    token: &str,
    args: &Value,
) -> chekakobs_mcp::Reply {
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    if let Some(value) = args.get("block") {
        if args.get("itemOffset").is_some()
            || args.get("limit").is_some()
            || args.get("language").is_some()
        {
            return Err("Use only block and offset to read code");
        }
        let index = value.as_u64().ok_or("Expected block index")? as usize;
        let block = blocks.get(index).ok_or("Unknown code block")?;
        let text = &block.contents;
        if !text.is_char_boundary(offset) {
            return Err("Expected a UTF-8 byte boundary in the extracted code");
        }
        let mut end = (offset + 8192).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        return Ok(
            json!({"token":token,"block":index,"offset":offset,"bytes":text.len(),
            "text":&text[offset..end],"nextOffset":(end < text.len()).then_some(end)}),
        );
    }
    let limit = args["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
    let filter = args["language"].as_str();
    let matches = blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| filter.is_none_or(|f| f.eq_ignore_ascii_case(&b.language)));
    let total = matches.clone().count();
    if offset > total {
        return Err("Code list offset out of range");
    }
    let records = matches.skip(offset).take(limit).map(|(index, block)| {
        let start = block.range.start;
        let end = block.range.end;
        let position = |n| source.byte_to_char_idx(n);
        let line = |n| source.byte_to_line_idx(n, LineType::LF) + 1;
        let last = source.char_to_byte_idx(position(end).saturating_sub(1));
        json!({"block":index,"start":position(start),"end":position(end),
            "line":line(start),"endLine":line(last),"language":block.language,
            "languageRange":block.field.as_ref().map(|r| [position(r.start),position(r.end)]),
            "fenced":block.fenced,"bytes":block.contents.len()})
    });
    let (items, next) = crate::mcp_session::record_page(args, offset, total, records)?;
    Ok(json!({"token":token,"offset":offset,"items":items,"total":total,"nextOffset":next}))
}

// One immutable text snapshot per MCP session. The index and its most
// recent query move to the worker, never into another client's picker.
#[derive(Default)]
pub(crate) struct EditorIndexSession {
    pending: Option<(WeakEntity<EditorState>, Rope, String)>,
    cached: Option<(WeakEntity<EditorState>, Rope, Cached)>,
}

impl EditorIndexSession {
    pub(crate) fn prepare(&mut self, editor: &Entity<EditorState>, source: &Rope, token: String) {
        self.pending = Some((editor.downgrade(), source.clone(), token));
    }

    pub(crate) async fn finish(
        &mut self,
        name: &str,
        args: &Value,
        executor: &BackgroundExecutor,
    ) -> chekakobs_mcp::Reply {
        let (editor, source, token) = self.pending.take().ok_or("Missing editor snapshot")?;
        let cached = self
            .cached
            .take()
            .filter(|(old, text, _)| old == &editor && ropes_are_instances(text, &source))
            .map(|(_, _, index)| index);
        enum Kind {
            Blocks,
            Comments,
            Code,
            Headings,
        }
        let kind = match name {
            "desktop_editor_blocks" => Kind::Blocks,
            "desktop_editor_comments" => Kind::Comments,
            "desktop_editor_code" => Kind::Code,
            "desktop_editor_headings" => Kind::Headings,
            _ => return Err("Unknown editor index"),
        };
        let args = args.clone();
        let (source, index, reply) = executor
            .spawn(async move {
                let index = match (kind, cached) {
                    (Kind::Blocks, Some(old @ Cached::Blocks(_)))
                    | (Kind::Comments, Some(old @ Cached::Comments(_)))
                    | (Kind::Code, Some(old @ Cached::Code(_)))
                    | (Kind::Headings, Some(old @ Cached::Headings(_))) => old,
                    (Kind::Blocks, _) => Cached::Blocks(blocks::Index::named(&source.to_string())),
                    (Kind::Comments, _) => Cached::Comments(comments::collect(&source.to_string())),
                    (Kind::Code, _) => Cached::Code(vault::code_sections(&source.to_string())),
                    (Kind::Headings, _) => {
                        Cached::Headings(headings::Index::new(&source.to_string()))
                    }
                };
                let reply = match &index {
                    Cached::Blocks(index) => blocks::page(index, &source, &token, &args),
                    Cached::Comments(items) => comments::page(&source, items, &token, &args),
                    Cached::Code(blocks) => code_page(&source, blocks, &token, &args),
                    Cached::Headings(index) => headings::page(index, &source, &token, &args),
                };
                (source, index, reply)
            })
            .await;
        self.cached = Some((editor, source, index));
        reply
    }

    pub(crate) fn current(&self, cx: &App) -> bool {
        self.cached.as_ref().is_some_and(|(editor, source, _)| {
            editor.upgrade().is_some_and(|e| {
                let state = e.read(cx);
                !state.is_composing() && ropes_are_instances(source, state.text())
            })
        })
    }
}
