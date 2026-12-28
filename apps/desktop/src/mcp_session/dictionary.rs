use super::*;

pub(super) fn request(d: &Desk, name: &str, a: &Value, cx: &mut App) -> Reply {
    let words =
        d.v.spelling_dictionary()
            .map_err(|_| "Personal dictionary unavailable")?;
    let token = digest_hex(&format!(
        "personal-v1/{:p}/{}/{words:?}",
        Arc::as_ptr(&d.vault_session),
        d.spelling_generation.get()
    ));
    let read = name == "desktop_dictionary";
    let offset = a["offset"].as_u64().unwrap_or_default() as usize;
    if (!read || offset > 0 || a.get("token").is_some()) && a["token"] != token {
        return Err("Personal dictionary changed. Restart desktop_dictionary at offset zero");
    }
    if read {
        let q = a["query"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let limit = a["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
        let mut count = 0;
        let mut page = Vec::new();
        for word in &words {
            if !word.contains(&q) {
                continue;
            }
            if count >= offset && page.len() < limit {
                page.push(word);
            }
            count += 1;
        }
        if offset > count {
            return Err("Offset exceeds dictionary matches");
        }
        let end = offset + page.len();
        return Ok(
            json!({"token":token,"total":words.len(),"matches":count,"words":page,
            "offset":offset,"nextOffset":(end<count).then_some(end)}),
        );
    }
    if d.move_progress.is_some()
        || d.recovery_in_progress()
        || d.review.is_some()
        || cx.has_active_drag()
    {
        return Err("Finish the current operation first");
    }
    let raw = a["word"].as_str().ok_or("Expected one word")?;
    let word = raw.to_lowercase();
    let add = match a["operation"].as_str() {
        Some("add") if !words.contains(&word) => true,
        Some("remove") if words.contains(raw) => false,
        _ => return Err("Add a new word or remove an exact dictionary entry"),
    };
    d.v.edit_spelling_dictionary(&words,&word,add)
        .map_err(|_|"Expected a single Russian or English word of 2 or more letters up to 96 bytes. Check dictionary access and refresh.")?;
    crate::spelling::learned(d, cx);
    Ok(json!({"state":"applied","word":word,"added":add}))
}
