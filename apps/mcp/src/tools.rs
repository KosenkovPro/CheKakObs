use serde_json::{Value, json};
use vault::VaultReader;

#[path = "inventory.rs"]
mod inventory;

fn tool(name: &str, description: &str, required: &[&str], properties: Value) -> Value {
    json!({"name":name,"description":description,
        "annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},
        "inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}})
}
pub fn catalog() -> Vec<Value> {
    let offset = json!({"type":"integer","minimum":0,"maximum":100000000,"description":"Zero-based offset, use nextOffset from the previous result."});
    let limit = json!({"type":"integer","minimum":1,"maximum":100,"default":25});
    let path = json!({"type":"string","minLength":1,"maxLength":4096,"description":"Exact vault-relative Markdown path using /."});
    let revision = json!({"type":"string","minLength":64,"maxLength":64,"description":"Required when continuing a single-note result."});
    vec![
        tool(
            "list_notes",
            "List visible Markdown paths in this vault. Optional case-insensitive path substring.",
            &[],
            json!({"filter":{"type":"string","maxLength":512},"offset":offset,"limit":limit}),
        ),
        tool(
            "read_note",
            "Read a Markdown note as UTF-8 with LF, including YAML. Offsets and limits count Unicode scalar values. Return the revision on the next page.",
            &["path"],
            json!({"path":path,"revision":revision,"offset":offset,"limit":{"type":"integer","minimum":1,"maximum":32000,"default":12000}}),
        ),
        tool(
            "search_notes",
            "Search Markdown. Space means AND, quotes mean phrase. Use OR, -exclude, groups, /regex/, file:, path:, line:, section:, task-todo:, tag: or [status:open]. Results grouped by note, one-based line numbers.",
            &["query"],
            json!({"query":{"type":"string","minLength":1,"maxLength":512},"caseSensitive":{"type":"boolean","default":false},"offset":offset,"limit":limit}),
        ),
        tool(
            "propose_edit",
            "Prepare one replacement for manual review in the desktop app. No writes. Copy the complete JSON result to the clipboard. Use the exact read_note revision, zero-based Unicode scalar offset and exact original text. LF only, no frontmatter.",
            &["path", "revision", "offset", "before", "after"],
            json!({"path":path,"revision":revision,"offset":offset,"before":{"type":"string","minLength":1,"maxLength":4096},"after":{"type":"string","maxLength":4096}}),
        ),
        tool(
            "note_tasks",
            "List Markdown tasks across the vault or at an exact path. Filter by done (x/X) or a single status character. Lines start at 1. Text previews stop at 240 characters. Use revision only with path.",
            &[],
            json!({"path":path,"revision":revision,"done":{"type":"boolean"},"status":{"type":"string","minLength":1,"maxLength":1},"offset":offset,"limit":limit}),
        ),
        tool(
            "note_properties",
            "Read typed YAML properties of a note. Optional exact name ignores case. Values over 16 KiB are omitted and marked, use read_note for source text.",
            &["path"],
            json!({"path":path,"revision":revision,"name":{"type":"string","minLength":1,"maxLength":512},"offset":offset,"limit":limit}),
        ),
        tool(
            "note_backlinks",
            "List other Markdown notes linking to the exact target path, with occurrence counts. Live index, no snapshot.",
            &["path"],
            json!({"path":path,"offset":offset,"limit":limit}),
        ),
        tool(
            "unresolved_links",
            "List missing Markdown note names and occurrence counts by source. Optional path restricts the source. Excludes attachments and does not check heading or block existence. Live index.",
            &[],
            json!({"path":path,"offset":offset,"limit":limit}),
        ),
        tool(
            "note_outline",
            "List Markdown headings with level and one-based line numbers. Offset counts headings.",
            &["path"],
            json!({"path":path,"revision":revision,"offset":offset,"limit":limit}),
        ),
    ]
}
fn valid(schema: &Value, args: &Value) -> bool {
    let Some(args) = args.as_object() else {
        return false;
    };
    schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .all(|key| args.contains_key(key.as_str().unwrap()))
        && args.iter().all(|(key, value)| {
            let field = &schema["properties"][key];
            match field["type"].as_str() {
                Some("string") => value.as_str().is_some_and(|s| {
                    (field["minLength"].as_u64().unwrap_or(0)
                        ..=field["maxLength"].as_u64().unwrap())
                        .contains(&(s.chars().count() as u64))
                }),
                Some("integer") => value.as_u64().is_some_and(|i| {
                    i >= field["minimum"].as_u64().unwrap()
                        && i <= field["maximum"].as_u64().unwrap()
                }),
                Some("boolean") => value.is_boolean(),
                _ => false,
            }
        })
}
fn next(start: usize, count: usize, total: usize) -> Option<usize> {
    (count > 0 && start + count < total).then_some(start + count)
}
fn clip(text: &str) -> String {
    text.chars().take(240).collect()
}
fn execute(
    v: &mut VaultReader,
    name: &str,
    a: &Value,
    cancel: &impl Fn() -> bool,
) -> Result<Value, &'static str> {
    let offset = a["offset"].as_u64().unwrap_or(0) as usize;
    let limit = a["limit"]
        .as_u64()
        .unwrap_or(if name == "read_note" { 12000 } else { 25 }) as usize;
    if name == "note_tasks" {
        if a.get("status").is_some() && a.get("done").is_some() {
            return Err("Choose either done or status.");
        }
        if a.get("path").is_none() && a.get("revision").is_some() {
            return Err("Revision requires an exact note path.");
        }
    }
    if matches!(
        name,
        "read_note" | "note_outline" | "note_properties" | "propose_edit"
    ) || (name == "note_tasks" && a.get("path").is_some())
    {
        v.select(a["path"].as_str().unwrap())
            .map_err(|_| "Note unavailable. Use list_notes and an exact relative path.")?;
    } else {
        v.refresh(cancel)
            .map_err(|_| "Vault unavailable. Check the original folder.")?;
    }
    match name {
        "note_backlinks" | "unresolved_links" | "note_tasks"
            if name != "note_tasks" || a.get("path").is_none() =>
        {
            inventory::scan(v, name, a, offset, limit, cancel)
        }
        "list_notes" => {
            let filter = a["filter"].as_str().unwrap_or("").to_lowercase();
            let paths: Vec<_> = v
                .paths()
                .take_while(|_| !cancel())
                .filter(|s| s.to_lowercase().contains(&filter))
                .skip(offset)
                .take(limit + 1)
                .collect();
            let more = (paths.len() > limit).then_some(offset + limit);
            Ok(json!({"paths":paths.into_iter().take(limit).collect::<Vec<_>>(),"nextOffset":more}))
        }
        "search_notes" => {
            let query = a["query"].as_str().unwrap();
            if query.trim().is_empty() {
                return Err("Specify a non-empty search query.");
            }
            let hits = v.search(
                query,
                offset,
                a["caseSensitive"].as_bool().unwrap_or(false),
                cancel,
            );
            if let Some(error) = hits.error {
                return Err(error);
            }
            let groups:Vec<_>=hits.groups.into_iter().take(limit).map(|g|{
                let lines:Vec<_>=g.lines.iter().map(|h|json!({"line":h.row+1,"text":clip(&format!("{}{}{}",h.before,h.matched,h.after))})).collect();
                json!({"path":g.path,"count":g.count,"lines":lines})
            }).collect();
            Ok(
                json!({"files":hits.files,"matches":hits.total,"groups":groups,"nextOffset":next(offset,groups.len(),hits.files)}),
            )
        }
        _ => {
            let path = a["path"].as_str().unwrap();
            let (body, rev) = v
                .read(path)
                .map_err(|_| "Note unavailable. Use list_notes and an exact relative path.")?;
            if (offset > 0 || a.get("revision").is_some()) && a["revision"] != rev {
                return Err("Missing or stale revision. Restart from offset 0.");
            }
            if matches!(name, "note_properties" | "note_tasks") {
                return inventory::note(name, a, &body, &rev, offset, limit, cancel);
            }
            if name == "propose_edit" {
                let edit = vault::proposal::Proposal {
                    format: vault::proposal::Proposal::FORMAT.into(),
                    path: path.into(),
                    revision: rev.clone(),
                    offset,
                    before: a["before"].as_str().unwrap().into(),
                    after: a["after"].as_str().unwrap().into(),
                };
                edit.range(path, &rev, &body).map_err(
                    |_| "Check the original fragment and offset. Only body text can be changed.",
                )?;
                return serde_json::to_value(edit).map_err(|_| "Cannot encode proposal");
            }
            if name == "read_note" {
                let text: String = body.chars().skip(offset).take(limit).collect();
                let total = body.chars().count();
                Ok(
                    json!({"path":path,"revision":rev,"text":text,"characters":total,"nextOffset":next(offset,text.chars().count(),total)}),
                )
            } else {
                let headings = vault::outline(&body);
                let items: Vec<_> = headings
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|h| json!({"title":clip(&h.title),"level":h.level,"line":h.row+1}))
                    .collect();
                Ok(
                    json!({"path":path,"revision":rev,"headings":items,"nextOffset":next(offset,items.len(),headings.len())}),
                )
            }
        }
    }
}
pub fn call(
    v: &mut VaultReader,
    p: &Value,
    cancel: &impl Fn() -> bool,
) -> Result<Value, &'static str> {
    let name = p["name"].as_str().ok_or("Missing tool name")?;
    let tool = catalog()
        .into_iter()
        .find(|t| t["name"] == name)
        .ok_or("Unknown tool")?;
    let empty = json!({});
    let args = p.get("arguments").unwrap_or(&empty);
    if !valid(&tool["inputSchema"], args) {
        return Err("Invalid tool arguments");
    }
    Ok(match execute(v, name, args, cancel) {
        Ok(answer) => {
            json!({"content":[{"type":"text","text":answer.to_string()}],"structuredContent":answer,"isError":false})
        }
        Err(e) => json!({"content":[{"type":"text","text":e}],"isError":true}),
    })
}
