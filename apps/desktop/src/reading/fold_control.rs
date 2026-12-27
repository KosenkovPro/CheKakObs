use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

impl Desk {
    pub(crate) fn reading_folds(
        &mut self,
        name: &str,
        a: &Value,
        hit: Option<&tab_search::Hit>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if self.mcp_dialog_open() || cx.has_active_drag() {
            return Err("Finish dragging or close dialogs first");
        }
        if let Some((handle, id)) = hit.and_then(|h| h.popout_editor()) {
            return handle
                .update(cx, |_, other, cx| {
                    popout::reading_folds(self, other, cx, id, name, a)
                })
                .map_err(|_| "Reading window closed")?;
        }
        let tab = self.tabs.get(self.active).ok_or("No active note")?;
        let id = tab.e.entity_id();
        if self.special_view()
            || self.graph.is_some()
            || !self.preview()
            || tab.opening
            || tab.popout.is_some()
            || hit.is_some_and(|h| !h.main_editor(id))
            || !self.embeds.media_ready(tab, cx)
        {
            return Err("Focus the reading view and wait for rendering");
        }
        let result = request(id, &self.embeds.sources, &mut self.page, name, a)?;
        if name == "desktop_reading_fold_control" {
            cx.notify();
            w.refresh();
        }
        Ok(result)
    }
}

// Rendered indices distinguish repeated embeds even when their source lines match.
pub(crate) fn request(
    id: EntityId,
    sources: &Arc<vault::ReadingSources>,
    rows: &mut [vault::ReadingLine],
    name: &str,
    a: &Value,
) -> Reply {
    let read = name == "desktop_reading_folds";
    let offset = a["offset"].as_u64().unwrap_or(0) as usize;
    let limit = a["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
    let mut hash = Sha256::new();
    hash.update(format!(
        "reading-folds/{id:?}/{:p}/{}",
        Arc::as_ptr(sources),
        rows.len()
    ));
    let mut total = 0;
    let mut page = Vec::new();
    let mut hidden = vec![false; rows.len()];
    let mut until = 0;
    for (i, row) in rows.iter().enumerate() {
        hidden[i] = i < until
            || row.parent_callout.is_some_and(|p| {
                hidden[p] || rows[p].callout.as_ref().and_then(|c| c.fold) == Some(true)
            });
        if !hidden[i]
            && row.layout.folded
            && let Some(end) = row.layout.fold_end
        {
            until = end;
        }
        for (kind, state) in [
            ("block", row.layout.fold_end.map(|_| row.layout.folded)),
            ("callout", row.callout.as_ref().and_then(|c| c.fold)),
        ] {
            let Some(closed) = state else {
                continue;
            };
            hash.update(format!(
                "/{i}/{kind}/{closed}/{:?}/{:?}/{}/{}",
                row.layout.fold_end,
                row.parent_callout,
                row.source_row,
                row.text.len()
            ));
            hash.update(row.text.as_bytes());
            if let Some(origin) = &row.origin {
                hash.update(origin.path.as_bytes());
                hash.update([0]);
                hash.update(origin.revision.as_bytes());
            }
            if read && (offset..offset + limit).contains(&total) {
                page.push(
                    json!({"index":i,"kind":kind,"folded":closed,"hidden":hidden[i],
                "label":row.text.chars().take(120).collect::<String>(),
                "origin":row.origin.as_ref().map(|o|o.path.chars().take(180).collect::<String>()),
                "sourceLine":u64::from(row.source_row)+1}),
                );
            }
            total += 1;
        }
    }
    let token: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if (!read || offset > 0 || a.get("token").is_some()) && a["token"] != token {
        return Err("Reading view changed. Restart desktop_reading_folds at offset zero");
    }
    if read {
        if offset > total {
            return Err("Offset exceeds fold count");
        }
        let end = offset + page.len();
        return Ok(
            json!({"folds":page,"total":total,"offset":offset,"nextOffset":(end<total).then_some(end),"token":token}),
        );
    }
    let closed = a["folded"].as_bool().ok_or("Expected folded")?;
    match (a["index"].as_u64(), a["kind"].as_str()) {
        (None, None)
            if a.get("nested").is_none() && a.get("index").is_none() && a.get("kind").is_none() =>
        {
            lists::set_all(rows, closed)
        }
        (Some(i), Some("block"))
            if rows
                .get(i as usize)
                .is_some_and(|r| r.layout.fold_end.is_some()) =>
        {
            lists::set_block(rows, i as usize, a["nested"] == true, closed);
        }
        (Some(i), Some("callout")) if a.get("nested").is_none() => {
            let value = rows
                .get_mut(i as usize)
                .and_then(|r| r.callout.as_mut())
                .and_then(|c| c.fold.as_mut())
                .ok_or("No foldable callout here")?;
            *value = closed;
        }
        _ => return Err("Expected a foldable index and kind or omit both for all rows"),
    }
    Ok(json!({"state":"applied","folded":closed}))
}
