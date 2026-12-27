use super::*;

// Highlighter updates and gutter clicks can change folds without changing
// text or selections. Bind requests to both the buffer and the display map.
fn snapshot(editor: &EditorState, buffer: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(b"folds-v1");
    hash.update(buffer);
    for ranges in [
        editor.fold_candidates(),
        editor.display_map().folded_ranges(),
    ] {
        hash.update(ranges.len().to_le_bytes());
        for r in ranges {
            hash.update(r.start_line.to_le_bytes());
            hash.update(r.end_line.to_le_bytes());
        }
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn request(
    field: &Entity<EditorState>,
    buffer: &str,
    name: &str,
    args: &Value,
    busy: bool,
    w: &mut Window,
    cx: &mut App,
) -> Reply {
    let editor = field.read(cx);
    let token = snapshot(editor, buffer);
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    let read = name == "desktop_folds";
    if (!read || offset > 0 || args.get("token").is_some()) && args["token"] != token {
        return Err("Editor or folds changed. Restart desktop_folds at offset zero.");
    }
    if read {
        let ranges = editor.fold_candidates();
        if offset > ranges.len() {
            return Err("Offset exceeds fold count");
        }
        let limit = args["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
        let end = (offset + limit).min(ranges.len());
        let map = editor.display_map();
        let mut rows = Vec::new();
        // Keep the same nesting rule as EditorState::fold_at_level.
        let mut stack = Vec::new();
        for (i, r) in ranges[..end].iter().enumerate() {
            while stack.last().is_some_and(|&n| n < r.end_line) {
                stack.pop();
            }
            stack.push(r.end_line);
            if i >= offset {
                rows.push(json!({"line":r.start_line+1,"lastBodyLine":r.end_line,"level":stack.len(),
                    "folded":map.is_folded_at(r.start_line),"hidden":map.is_buffer_line_hidden(r.start_line)}));
            }
        }
        return Ok(
            json!({"token":token,"offset":offset,"nextOffset":(end<ranges.len()).then_some(end),
            "total":ranges.len(),"folds":rows,"cursorLine":editor.cursor_position().line+1}),
        );
    }
    if busy || cx.has_active_drag() {
        return Err("Finish dragging or close the current dialog first");
    }
    let action = args["action"].as_str().ok_or("Expected action")?;
    if (action != "set" && (args.get("line").is_some() || args.get("folded").is_some()))
        || (action != "level" && args.get("level").is_some())
    {
        return Err("Unexpected field for this fold action");
    }
    let applied = if action == "set" {
        let row = args["line"]
            .as_u64()
            .and_then(|n| n.checked_sub(1))
            .ok_or("Expected one-based header line")? as usize;
        let closed = args["folded"].as_bool().ok_or("Expected folded")?;
        folding::set(field, row, closed, w, cx)
    } else {
        let cmd = match action {
            "foldAll" => Cmd::FoldAll(true),
            "unfoldAll" => Cmd::FoldAll(false),
            "toggle" => Cmd::ToggleFold,
            "level" => Cmd::FoldLevel(
                args["level"]
                    .as_u64()
                    .filter(|n| (1..=6).contains(n))
                    .ok_or("Expected level 1-6")? as usize,
            ),
            _ => return Err("Unknown fold action"),
        };
        folding::apply(field, cmd, w, cx)
    };
    if !applied {
        return Err("No matching foldable block");
    }
    w.refresh();
    Ok(json!({"state":"applied","foldedCount":field.read(cx).display_map().folded_ranges().len()}))
}
