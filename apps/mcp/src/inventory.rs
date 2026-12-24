use serde_json::{Value, json};
use vault::VaultReader;

type Result<T> = std::result::Result<T, &'static str>;

// Leave room for the second, string-encoded copy in MCP content.
const PAGE_BYTES: usize = 64 * 1024;
struct Page {
    offset: usize,
    limit: usize,
    seen: usize,
    bytes: usize,
    rows: Vec<Value>,
    more: bool,
}
impl Page {
    fn new(offset: usize, limit: usize) -> Self {
        Self {
            offset,
            limit,
            seen: 0,
            bytes: 0,
            rows: Vec::new(),
            more: false,
        }
    }
    fn push(&mut self, make: impl FnOnce() -> Value) -> Result<()> {
        self.seen += 1;
        if self.seen <= self.offset {
            return Ok(());
        }
        if self.rows.len() == self.limit {
            self.more = true;
            return Ok(());
        }
        let row = make();
        let size = row.to_string().len() + 1;
        if size > PAGE_BYTES {
            return Err("Entry too large. Inspect the source with read_note.");
        }
        if self.bytes + size > PAGE_BYTES {
            self.more = true;
        } else {
            self.bytes += size;
            self.rows.push(row);
        }
        Ok(())
    }
    fn finish(self, key: &str) -> Value {
        let next = self.more.then_some(self.offset + self.rows.len());
        json!({(key):self.rows,"nextOffset":next})
    }

    fn tasks(
        &mut self,
        path: &str,
        body: &str,
        args: &Value,
        cancel: &impl Fn() -> bool,
    ) -> Result<()> {
        let status = args["status"].as_str().and_then(|s| s.chars().next());
        let done = args["done"].as_bool();
        let result = vault::visit_tasks(body, |line, mark, text| {
            if cancel() {
                return Err(Some("Task scan interrupted."));
            }
            let checked = matches!(mark, 'x' | 'X');
            if status.is_some_and(|s| s != mark) || done.is_some_and(|d| d != checked) {
                return Ok(());
            }
            self.push(|| {
                let preview = super::clip(text);
                json!({"path":path,"line":line,"status":mark,"done":checked,"text":preview,"truncated":preview.len()<text.len()})
            }).map_err(Some)?;
            if self.more {
                return Err(None);
            }
            Ok(())
        });
        match result {
            Err(Some(error)) => Err(error),
            Err(None) | Ok(()) => Ok(()),
        }
    }
}

pub(super) fn note(
    name: &str,
    args: &Value,
    body: &str,
    rev: &str,
    offset: usize,
    limit: usize,
    cancel: &impl Fn() -> bool,
) -> Result<Value> {
    let path = args["path"].as_str().unwrap();
    let mut page = Page::new(offset, limit);
    let mut result = if name == "note_tasks" {
        page.tasks(path, body, args, cancel)?;
        page.finish("tasks")
    } else {
        let filter = args["name"].as_str().map(str::to_lowercase);
        let properties = vault::properties::property_values(body)
            .map_err(|_| "Invalid or unsupported YAML. Inspect the source with read_note.")?;
        for (key, value) in properties {
            if cancel() {
                return Err("Property scan interrupted.");
            }
            if filter.as_ref().is_some_and(|s| *s != key.to_lowercase()) {
                continue;
            }
            page.push(|| {
                if value.to_string().len() > 16 * 1024 {
                    json!({"name":key,"omitted":true})
                } else {
                    json!({"name":key,"value":value})
                }
            })?;
            if page.more {
                break;
            }
        }
        page.finish("properties")
    };
    result["path"] = json!(path);
    result["revision"] = json!(rev);
    Ok(result)
}

pub(super) fn scan(
    v: &VaultReader,
    name: &str,
    args: &Value,
    offset: usize,
    limit: usize,
    cancel: &impl Fn() -> bool,
) -> Result<Value> {
    let path = args["path"].as_str();
    if let Some(path) = path {
        v.read(path)
            .map_err(|_| "Note unavailable. Use list_notes and an exact relative path.")?;
    }
    let mut page = Page::new(offset, limit);
    let error = "Note changed or unavailable. Restart the scan.";
    let sources: Box<dyn Iterator<Item = &str> + '_> = match (name, path) {
        ("unresolved_links", Some(source)) => Box::new(std::iter::once(source)),
        _ => Box::new(v.paths()),
    };
    for source in sources {
        if cancel() {
            return Err("Scan interrupted.");
        }
        match name {
            "note_tasks" => {
                let (body, _) = v.read(source).map_err(|_| error)?;
                page.tasks(source, &body, args, cancel)?;
            }
            "note_backlinks" => {
                let target = path.unwrap();
                if source == target {
                    continue;
                }
                if let Some(count) = v.note_links(source).map_err(|_| error)?.get(target) {
                    page.push(|| json!({"source":source,"count":count}))?;
                }
            }
            "unresolved_links" => {
                for (target, count) in v.unresolved_notes(source).map_err(|_| error)? {
                    if cancel() {
                        return Err("Scan interrupted.");
                    }
                    page.push(|| json!({"source":source,"target":target,"count":count}))?;
                    if page.more {
                        break;
                    }
                }
            }
            _ => return Err("Unknown inventory."),
        }
        if page.more {
            break;
        }
    }
    Ok(page.finish(match name {
        "note_tasks" => "tasks",
        "note_backlinks" => "backlinks",
        _ => "links",
    }))
}
