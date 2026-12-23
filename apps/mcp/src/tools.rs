use serde_json::{Value, json};
use vault::VaultReader;

fn tool(name: &str, description: &str, required: &[&str], properties: Value) -> Value {
    json!({"name":name,"description":description,
        "annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},
        "inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}})
}
pub fn catalog() -> Vec<Value> {
    let offset = json!({"type":"integer","minimum":0,"maximum":100000000,"description":"Zero-based offset, use nextOffset from the previous result."});
    let limit = json!({"type":"integer","minimum":1,"maximum":100,"default":25});
    let path = json!({"type":"string","minLength":1,"maxLength":4096,"description":"Exact vault-relative Markdown path using /."});
    let revision = json!({"type":"string","minLength":64,"maxLength":64,"description":"Required when continuing a note or outline."});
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
    if matches!(name, "read_note" | "note_outline") {
        v.select(a["path"].as_str().unwrap())
            .map_err(|_| "Note unavailable. Use list_notes and an exact relative path.")?;
    } else {
        v.refresh(cancel)
            .map_err(|_| "Vault unavailable. Check the original folder.")?;
    }
    match name {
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
