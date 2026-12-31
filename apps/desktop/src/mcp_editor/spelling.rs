use super::*;

#[expect(
    clippy::too_many_arguments,
    reason = "GPUI window and entity contexts are passed separately from view state"
)]
pub(super) fn spelling_request(
    desk: &Desk,
    tab: &Tab,
    editor: &Entity<EditorState>,
    buffer: &str,
    name: &str,
    a: &Value,
    view: BufferView,
    w: &mut Window,
    cx: &mut App,
) -> Reply {
    let read = name == "desktop_spelling";
    if read && a["notices"] == true {
        return Ok(json!({"notices":crate::spelling::NOTICES}));
    }
    let background = matches!(view, BufferView::Before(_) | BufferView::Split(_));
    let field = editor.read(cx);
    // A normal split runs spelling on its own editor. Only linked tabs
    // receive the writer's shared results and require pointer identity.
    let linked = editor != &tab.e && (!background || desk.mirror_for(editor).is_some());
    let enabled = desk.workspace.spellcheck;
    if linked
        && enabled
        && !field
            .checked_spelling()
            .zip(tab.e.read(cx).checked_spelling())
            .is_some_and(|(a, b)| std::rc::Rc::ptr_eq(&a, &b))
    {
        return if read {
            Ok(
                json!({"enabled":true,"ready":false,"linked":true,"languages":desk.workspace.spelling_languages.key()}),
            )
        } else {
            Err("Wait for the linked editor to synchronize")
        };
    }
    let languages = desk.workspace.spelling_languages.key();
    let Some(found) = field.checked_spelling().filter(|_| enabled) else {
        return if read {
            Ok(json!({"enabled":enabled,"ready":false,"languages":languages}))
        } else {
            Err("Enable spellcheck and wait for desktop_spelling")
        };
    };
    let can_activate = background
        && (linked || tab.popout.is_none())
        && desk.split_edit_available(tab, cx)
        && !cx.has_active_drag()
        && tab
            .e
            .read(cx)
            .checked_spelling()
            .is_some_and(|ranges| ranges == found);
    let text = field.text();
    let mut hash = Sha256::new();
    hash.update(b"spelling-v3");
    // After promotion the view is a writer, but the reviewed request
    // still belongs to the original linked occurrence.
    let original_link = matches!(view, BufferView::After { linked: true, .. }) || linked;
    hash.update([u8::from(original_link)]);
    hash.update(languages);
    hash.update(desk.spelling_generation.get().to_le_bytes());
    hash.update(buffer);
    for range in found.iter() {
        hash.update(range.start.to_le_bytes());
        hash.update(range.end.to_le_bytes());
    }
    let token: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let offset = a["offset"].as_u64().unwrap_or_default() as usize;
    if (!read || offset != 0 || a.get("token").is_some() || a.get("index").is_some())
        && a["token"] != token
    {
        return Err("Spelling results changed. Restart desktop_spelling at offset zero");
    }
    let describe = |i: usize| {
        let r = found[i].clone();
        json!({"index":i,"word":text.slice(r.clone()).to_string(),
               "start":text.byte_to_char_idx(r.start),"end":text.byte_to_char_idx(r.end)})
    };
    if read && a.get("index").is_none() {
        if offset > found.len() {
            return Err("Offset exceeds spelling results");
        }
        let limit = a["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
        let end = (offset + limit).min(found.len());
        let items: Vec<_> = (offset..end).map(describe).collect();
        return Ok(
            json!({"ready":true,"enabled":true,"languages":languages,"linked":linked,"canActivate":can_activate,"token":token,"total":found.len(),
            "offset":offset,"nextOffset":(end<found.len()).then_some(end),"items":items}),
        );
    }
    let i = a["index"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|&i| i < found.len())
        .ok_or("Unknown spelling index")?;
    let item = field
        .misspelling_at(found[i].start, cx)
        .filter(|m| m.range == found[i])
        .ok_or("Refresh desktop_spelling")?;
    if read {
        let guesses: Vec<_> = item.guesses.iter().map(|s| s.as_str()).collect();
        return Ok(
            json!({"ready":true,"enabled":true,"languages":languages,"linked":linked,"canActivate":can_activate,"token":token,"item":describe(i),"guesses":guesses}),
        );
    }
    if desk.mcp_dialog_open()
        || cx.has_active_drag()
        || tab.opening
        || tab.conflict.is_some()
        || desk
            .pending_save
            .as_ref()
            .is_some_and(|p| p.contains(tab.e.entity_id()))
        || (!linked && !background && !field.is_editable())
        || desk.v.changed(&tab.n.path, &tab.n.rev)
    {
        return Err("Finish current operation and refresh the editor");
    }
    match a["operation"].as_str() {
        Some("learn") if a.get("replacement").is_none() => {
            desk.v
                .learn_spelling(&item.word)
                .map_err(|_| "Could not update personal dictionary")?;
            crate::spelling::learned(desk, cx);
        }
        Some("correct") if matches!(view, BufferView::Split(_)) => {
            return Err("Use activate=true and refresh desktop_spelling");
        }
        Some("correct") if linked && !background => {
            return Err(
                "Use desktop_execute id read to edit here, then refresh desktop_views and desktop_spelling",
            );
        }
        Some("correct") => {
            let word = a["replacement"]
                .as_str()
                .filter(|s| item.guesses.iter().any(|g| g.as_str() == *s))
                .ok_or("Choose a current spelling suggestion")?;
            if matches!(view, BufferView::Before(_)) {
                if !can_activate {
                    return Err("Wait for the writer and pane to agree on spelling");
                }
                return Ok(Value::Null);
            }
            crate::spelling::correct(desk, editor, item.range, &item.word, word, w, cx)?;
        }
        _ => return Err("Expected learn without replacement or correct with replacement"),
    }
    Ok(json!({"state":"applied"}))
}
