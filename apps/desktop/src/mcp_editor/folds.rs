use super::*;

// Highlighter updates and gutter clicks can change folds without changing
// text or selections. Bind requests to both the buffer and the display map.
fn snapshot(editor: &EditorState, buffer: &str, properties: &Value) -> String {
    let mut hash = Sha256::new();
    hash.update(b"folds-v2");
    hash.update(properties.to_string());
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

pub(super) enum Form<'a> {
    Writer(&'a Tab),
    Pane(live::Surface<'a>, &'a live_media::Media),
    Mirror(live::LinkedForm),
}

impl Form<'_> {
    fn media(&self) -> &live_media::Media {
        match self {
            Self::Writer(t) => &t.live.1,
            Self::Pane(_, media) => media,
            Self::Mirror(form) => &form.media,
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "GPUI window and entity contexts are passed separately from view state"
)]
pub(super) fn request(
    field: &Entity<EditorState>,
    form: Option<Form<'_>>,
    focus: bool,
    restoring: bool,
    deferred: usize,
    yaml_end: Option<usize>,
    lists: Option<std::collections::BTreeMap<usize, crate::live::IndentInfo>>,
    sections: Option<Arc<Vec<vault::SectionFold>>>,
    live: bool,
    folding: vault::Folding,
    buffer: &str,
    name: &str,
    args: &Value,
    busy: bool,
    w: &mut Window,
    cx: &mut App,
) -> Reply {
    let editor = field.read(cx);
    let properties = form.as_ref().map_or(Value::Null, |target| {
        let media = target.media();
        let rows = media.property_rows.get();
        let scroll = &media.property_scroll;
        json!({"open":rows>0,"rows":rows,"readOnly":matches!(target, Form::Mirror(_)),
            "scrollY": if rows>0 {-f32::from(scroll.offset().y)} else {0.},
            "maxScrollY":if rows>0 {f32::from(scroll.max_offset().y)} else {0.}})
    });
    let visible_start = editor.text().byte_to_char_idx(editor.visible_start());
    let hidden_prefix = visible_start != 0;
    let token = snapshot(
        editor,
        buffer,
        &json!([
            restoring,
            deferred,
            yaml_end,
            properties,
            visible_start,
            lists.is_some(),
            sections.is_some(),
            live,
            folding.headings,
            folding.indents,
            folding.tab_size
        ]),
    );
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    let read = name == "desktop_folds";
    if (!read || offset > 0 || args.get("token").is_some()) && args["token"] != token {
        return Err("Editor or folds changed. Restart desktop_folds at offset zero.");
    }
    if read {
        let ranges = editor.fold_candidates();
        let branches =
            folding::branches::targets(editor, sections.as_deref().map(Vec::as_slice), true);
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
                let heading = sections.as_ref().and_then(|items| {
                    let i = items
                        .binary_search_by_key(&r.start_line, |h| h.header_row)
                        .ok()?;
                    let h = &items[i];
                    (h.end == r.end_line && h.body_row < h.end).then_some(h)
                });
                let indent = lists
                    .as_ref()
                    .and_then(|m| m.get(&r.start_line))
                    .filter(|item| item.end == r.end_line);
                rows.push(json!({"line":r.start_line+1,"lastBodyLine":r.end_line,"level":stack.len(),
                    "cursorBranch":branches.contains_key(&r.start_line),
                    "headingLevel":heading.map(|h|h.level),
                    "headingLine":heading.map(|h|h.row + 1),
                    "firstBodyLine":heading.map(|h|h.body_row + 1),
                    "listDepth":indent.and_then(|item| item.list_depth),
                    "indentColumns":indent.and_then(|item| item.columns),
                    "liveYaml":r.start_line==0 && yaml_end==Some(r.end_line),
                    "folded":map.is_folded_at(r.start_line),"hidden":map.is_buffer_line_hidden(r.start_line)}));
            }
        }
        return Ok(
            json!({"token":token,"restorePending":restoring,"deferredCount":deferred,"liveListsReady":live && lists.is_some(),"listsReady":lists.is_some(),
            "foldHeading":folding.headings,"foldIndent":folding.indents,"tabSize":folding.tab_size,"sectionsReady":sections.is_some(),"hiddenPrefix":hidden_prefix,"visibleStart":visible_start,
            "cursorBranchCount":branches.len(),
            "offset":offset,"nextOffset":(end<ranges.len()).then_some(end),
            "inlineProperties":properties,"total":ranges.len(),"folds":rows,"cursorLine":editor.cursor_position().line+1}),
        );
    }
    if restoring || editor.is_composing() {
        return Err(
            "Wait for layout restoration or text input to finish, then refresh desktop_folds",
        );
    }
    if busy || cx.has_active_drag() {
        return Err("Finish dragging or close the current dialog first");
    }
    let action = args["action"].as_str().ok_or("Expected action")?;
    if (action != "set"
        && (args.get("line").is_some()
            || args.get("folded").is_some()
            || args.get("nested").is_some()))
        || (action != "setMany" && args.get("folds").is_some())
        || (action != "level" && args.get("level").is_some())
        || (action != "properties" && args.get("open").is_some())
        || (action != "scrollProperties" && args.get("pixels").is_some())
    {
        return Err("Unexpected field for this fold action");
    }
    if matches!(action, "properties" | "scrollProperties") {
        let target = form
            .ok_or("Focus a note in Live Preview, fold YAML at line 1 and refresh desktop_folds")?;
        if action == "properties" {
            let open = args["open"].as_bool().ok_or("Expected open")?;
            match &target {
                Form::Writer(t) => {
                    if !t.surface().set_property_form(open, cx) {
                        return Err("Refresh desktop_folds");
                    }
                }
                Form::Pane(view, _) => {
                    if !view.set_property_form(open, cx) {
                        return Err("Refresh desktop_folds");
                    }
                }
                Form::Mirror(view) => view.set_open(field, open, cx),
            }
        } else {
            if target.media().property_rows.get() == 0 {
                return Err("Open inline properties first");
            }
            let pixels = args["pixels"].as_u64().ok_or("Expected pixels")?;
            let scroll = &target.media().property_scroll;
            scroll.set_offset(point(px(0.), -px(pixels as f32).min(scroll.max_offset().y)));
        }
        w.refresh();
        return Ok(json!({"state":"applied","open":target.media().property_rows.get()>0}));
    }
    let applied = if action == "setMany" {
        let changes = args["folds"]
            .as_array()
            .filter(|v| (1..=1024).contains(&v.len()))
            .ok_or("Expected 1-1024 folds")?;
        let candidates = editor.fold_candidates();
        let mut desired = std::collections::BTreeMap::new();
        for change in changes {
            let row = change["line"]
                .as_u64()
                .and_then(|n| n.checked_sub(1))
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("Expected one-based line")?;
            let i = candidates
                .binary_search_by_key(&row, |r| r.start_line)
                .map_err(|_| "Unknown fold header")?;
            if change["lastBodyLine"].as_u64() != Some(candidates[i].end_line as u64) {
                return Err("Fold boundary changed. Refresh desktop_folds");
            }
            let closed = change["folded"]
                .as_bool()
                .ok_or("Expected folded boolean")?;
            let nested = match change.get("nested") {
                Some(value) => value.as_bool().ok_or("Expected nested boolean")?,
                None => false,
            };
            if desired.insert(row, (closed, nested)).is_some() {
                return Err("Duplicate fold header");
            }
        }
        // Validate the entire batch before changing the display or relocating carets.
        let map = editor.display_map();
        let closed = folding::branches::resolve(candidates, &desired, |row| map.is_folded_at(row));
        field.update(cx, |editor, cx| {
            editor.update_known_folds(closed, cx);
            folding::move_hidden_carets(editor, yaml_end, cx);
            if focus {
                editor.focus(w, cx);
            }
        });
        true
    } else if action == "set" {
        let row = args["line"]
            .as_u64()
            .and_then(|n| n.checked_sub(1))
            .ok_or("Expected one-based header line")? as usize;
        let closed = args["folded"].as_bool().ok_or("Expected folded")?;
        let nested = match args.get("nested") {
            None => false,
            Some(value) => value.as_bool().ok_or("Expected nested boolean")?,
        };
        if focus {
            folding::set(field, row, closed, nested, yaml_end, w, cx)
        } else {
            field.update(cx, |e, cx| {
                folding::set_current(e, row, closed, nested, yaml_end, cx)
            })
        }
    } else {
        let cmd = match action {
            "foldAll" => Cmd::FoldAll(true),
            "unfoldAll" => Cmd::FoldAll(false),
            "toggle" => Cmd::ToggleFold,
            "foldMore" => Cmd::FoldCursor(true),
            "foldLess" => Cmd::FoldCursor(false),
            "foldBranch" => Cmd::FoldBranch(true),
            "unfoldBranch" => Cmd::FoldBranch(false),
            "level" => Cmd::FoldLevel(
                args["level"]
                    .as_u64()
                    .filter(|n| (1..=6).contains(n))
                    .ok_or("Expected level 1-6")? as usize,
            ),
            _ => return Err("Unknown fold action"),
        };
        folding::apply(
            field,
            cmd,
            yaml_end,
            sections.as_deref().map(Vec::as_slice),
            focus.then_some(&mut *w),
            cx,
        )
    };
    if !applied {
        return Err("No matching foldable block");
    }
    w.refresh();
    Ok(json!({"state":"applied","foldedCount":field.read(cx).display_map().folded_ranges().len()}))
}
