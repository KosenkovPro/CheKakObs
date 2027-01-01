//! One-shot searches in an explicitly launched desktop session. No picker,
// focus change, saved history or navigation state is involved.
use super::*;

pub(super) async fn run(
    req: &Request,
    guard: &VaultReader,
    desk: &WeakEntity<Desk>,
    cx: &mut gpui::AsyncWindowContext,
) -> Reply {
    let expired = req.expired.clone();
    let deadline = req.deadline;
    let cancelled = move || expired.load(Ordering::Acquire) || Instant::now() >= deadline;
    if cancelled() {
        return Err("Search expired");
    }
    let (vault, engine, session, excluded) = desk
        .read_with(cx, |d, _| {
            if !guard.matches_vault(&d.v) || !d.workspace.search_enabled {
                return Err("Vault changed or Search disabled");
            }
            Ok((
                d.v.clone(),
                d.search_index.clone(),
                d.vault_session.clone(),
                d.workspace.search.excluded.clone(),
            ))
        })
        .map_err(|_| "Workspace closed")??;
    let epoch = engine.write_epoch();
    let args = req.args.clone();
    let identity = format!("{:p}", Arc::as_ptr(&session));
    let source = vault.clone();
    let rules = excluded.clone();
    let result = cx
        .background_executor()
        .spawn(async move { search(&engine, &source, &args, &identity, &rules, cancelled) })
        .await;
    if req.expired.load(Ordering::Acquire)
        || Instant::now() >= deadline
        || !desk
            .read_with(cx, |d, _| {
                Arc::ptr_eq(&session, &d.vault_session)
                    && Arc::ptr_eq(&vault, &d.v)
                    && d.workspace.search_enabled
                    && d.workspace.search.excluded == excluded
                    && d.search_index.write_epoch() == epoch
                    && guard.matches_vault(&d.v)
            })
            .unwrap_or(false)
    {
        return Err("Search expired or vault changed. Restart the query");
    }
    result
}

fn search(
    engine: &vault::SearchIndex,
    vault: &Vault,
    args: &Value,
    identity: &str,
    excluded: &str,
    cancel: impl Fn() -> bool,
) -> Reply {
    let query = args["query"].as_str().ok_or("Missing query")?;
    if query.trim().is_empty() || query.len() > 4096 {
        return Err("Use a non-empty query up to 4096 UTF-8 bytes");
    }
    let case = args["caseSensitive"].as_bool().unwrap_or(false);
    let extended = args["extended"].as_bool().unwrap_or(false);
    let order: vault::SearchOrder = args
        .get("order")
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()
        .map_err(|_| "Unknown search order")?
        .unwrap_or_default();
    let offset = args["offset"].as_u64().unwrap_or_default() as usize;
    let hit_offset = args["hitOffset"].as_u64().unwrap_or_default() as usize;
    let limit = args["limit"].as_u64().unwrap_or(25) as usize;
    if (hit_offset > 0) != args.get("hitToken").is_some() {
        return Err("Repeat both nextHitOffset and nextHitToken");
    }
    let request = vault::SearchRequest {
        order: Some(order),
        extended,
        excluded,
        ..vault::SearchRequest::new(query, offset, case)
    };
    let results = engine.find_request(vault, request, &cancel, |_| {});
    if cancel() {
        return Err("Search expired");
    }
    if let Some(error) = results.error {
        return Err(error);
    }
    let token = digest_hex(
        &json!([
            "vault-search",
            identity,
            query,
            case,
            extended,
            order,
            excluded,
            results.path_digest,
            results.files,
            results.total
        ])
        .to_string(),
    );
    if offset > results.files
        || ((offset > 0
            || hit_offset > 0
            || args.get("token").is_some()
            || args.get("itemOffset").is_some())
            && args["token"] != token)
    {
        return Err("File list or query changed. Restart from offset zero");
    }
    let mut groups = results.groups;
    let mut first_stamp = None;
    let total = if hit_offset != 0 {
        let first = groups.first().ok_or("Missing document")?;
        let stamp = first.excerpt_stamp();
        if args["hitToken"] != continuation(&token, &first.path, &stamp, hit_offset) {
            return Err("Document or excerpt page changed. Restart from the first excerpt");
        }
        let next = first
            .excerpt_page(vault, query, case, extended, hit_offset)
            .map_err(|_| "Document changed. Restart from the first excerpt")?;
        first_stamp = Some(stamp);
        groups.truncate(1);
        groups[0] = next;
        offset + 1
    } else {
        results.files
    };
    let rows = groups.iter().take(limit).enumerate().map(|(i,g)| {
        let kind = vault.document_kind_at(&g.path).unwrap_or("other");
        let lines = g.lines.iter().map(|hit| {
            let target = match &hit.canvas {
                Some(vault::CanvasMatch::Node(id)) => json!({"node":id}),
                Some(vault::CanvasMatch::Edge(id)) => json!({"edge":id}),
                None => Value::Null,
            };
            json!({"line":hit.row + 1, "before":hit.before, "matched":hit.matched, "after":hit.after,
                "matchBytes":hit.match_bytes(), "clipped":hit.match_bytes() != hit.matched.len(), "canvas":target})
        }).collect::<Vec<_>>();
        let next = g.more_lines.then_some(g.line_offset + g.lines.len());
        let next_token = next.map(|cursor| continuation(&token, &g.path, &first_stamp.clone().unwrap_or_else(||g.excerpt_stamp()), cursor));
        json!({"index":offset+i, "path":g.path,"kind":kind,"count":g.count,"lines":lines,
            "hitOffset":g.line_offset,"nextHitOffset":next,"nextHitToken":next_token})
    });
    let (items, next) = record_page(args, offset, total, rows)?;
    Ok(
        json!({"files":results.files,"matches":results.total,"token":token,"items":items,
        "nextOffset":next,"order":order,"extended":extended,"caseSensitive":case}),
    )
}

fn continuation(token: &str, path: &str, stamp: &str, cursor: usize) -> String {
    digest_hex(&json!([token, path, stamp, cursor]).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn desktop_search_preserves_canvas_ids_and_checks_excerpt_revisions() {
        let temp = tempfile::tempdir().unwrap();
        let note = temp.path().join("A.md");
        fs::write(&note, "match\n".repeat(18)).unwrap();
        fs::write(temp.path().join("skip.md"), "match").unwrap();
        fs::write(temp.path().join("image.png"), "match").unwrap();
        fs::write(
            temp.path().join("B.canvas"),
            r#"{
            "nodes":[
                {"id":"a","type":"text","text":"match","x":0,"y":0,"width":200,"height":120},
                {"id":"b","type":"text","text":"other","x":300,"y":0,"width":200,"height":120}
            ],
            "edges":[{"id":"e","fromNode":"a","toNode":"b","label":"match"}]
        }"#,
        )
        .unwrap();
        let v = Vault::open(temp.path()).unwrap();
        let index = vault::SearchIndex::default();
        let find = |args: Value| search(&index, &v, &args, "session", "skip.md", || false);
        let first = find(json!({"query":"match","order":"Name","limit":1})).unwrap();
        assert_eq!(first["files"], 2);
        assert_eq!(first["nextOffset"], 1);
        let mut group = first["items"][0].clone();
        let mut args = json!({"query":"match","order":"Name","token":first["token"]});
        for cursor in [8, 16] {
            assert_eq!(group["nextHitOffset"], cursor);
            args["hitOffset"] = group["nextHitOffset"].clone();
            args["hitToken"] = group["nextHitToken"].clone();
            group = find(args.clone()).unwrap()["items"][0].take();
            assert_eq!(group["lines"][0]["line"], cursor + 1);
        }
        assert!(group["nextHitOffset"].is_null());
        let second =
            find(json!({"query":"match","order":"Name","token":first["token"],"offset":1}))
                .unwrap();
        let board = &second["items"][0];
        assert_eq!(board["lines"][0]["canvas"]["node"], "a");
        assert_eq!(board["lines"][1]["canvas"]["edge"], "e");
        let files = find(json!({"query":"file:.png"})).unwrap();
        assert_eq!(files["items"][0]["kind"], "image");
        assert_eq!(files["items"][0]["lines"], json!([]));
        fs::write(&note, "prefix\n".to_owned() + &"match\n".repeat(18)).unwrap();
        assert!(find(args).is_err());
    }
}
