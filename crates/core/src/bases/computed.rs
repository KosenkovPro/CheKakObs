//! Link values are private to the query. A label never determines where a click goes.
use super::{File, Result, Value};

pub(super) fn regexp(v: &Value) -> Option<&str> {
    v.get("$regexp")?.get("source")?.as_str()
}

pub(super) fn icon_name(v: &Value) -> Option<&str> {
    v.get("$icon")?.as_str()
}

pub(super) fn icon(v: &Value) -> Result<Value> {
    if v.is_null() {
        return Ok(Value::Null);
    }
    let raw = v.as_str().ok_or("icon ожидает имя значка Lucide")?;
    // Unknown names stay readable without loading assets or parsing user SVG.
    Ok(match crate::theme_colors::catalog_icon(raw) {
        Some(icon) => serde_json::json!({"$icon": icon.name()}),
        None => v.clone(),
    })
}

pub(super) fn image_source(v: &Value) -> Option<&str> {
    v.get("$image")?.as_str()
}

pub(super) fn local_image(v: &Value) -> Option<&str> {
    image_source(v).filter(|_| v.get("local").and_then(Value::as_bool) == Some(true))
}

// A gallery can interleave local paths and HTTP(S) addresses. Keep its
// original ordering and reject incomplete items instead of shifting indices.
pub(super) fn gallery_source(value: &Value) -> Option<String> {
    if let Some(path) = local_image(value) {
        return Some(path.to_owned());
    }
    crate::web::address(image_source(value)?).ok()
}

pub(super) fn image(file: &File<'_>, value: &Value) -> Result<Value> {
    if value.is_null() || value.as_str() == Some("") {
        return Ok(Value::Null);
    }
    let raw = file_path(value)
        .or_else(|| path(value))
        .or_else(|| url(value))
        .or_else(|| value.as_str())
        .ok_or("image ожидает строку, файл или ссылку")?;
    Ok(match file.vault.base_cover(file.path, raw.into()) {
        Some(super::Cover::Image(p)) => serde_json::json!({"$image":p,"local":true}),
        _ => serde_json::json!({"$image":raw,"local":false}),
    })
}

pub(super) fn file_path(v: &Value) -> Option<&str> {
    v.get("$file")?.as_str()
}

pub(super) fn url(v: &Value) -> Option<&str> {
    v.get("$url")?.as_str()
}

// The split is a byte offset from resolution, never inferred from the
// first '#' in a filename. Keep the original text for string operations.
pub(super) fn indexed(path: &str, part: &str) -> Value {
    serde_json::json!({"$address":format!("{path}{part}"),"$split":path.len()})
}

fn indexed_parts(v: &Value) -> Option<(&str, &str, &str)> {
    let raw = v.get("$address")?.as_str()?;
    let n = usize::try_from(v.get("$split")?.as_u64()?).ok()?;
    let (path, part) = raw.split_at_checked(n)?;
    (!path.is_empty() && (part.is_empty() || part.starts_with('#'))).then_some((raw, path, part))
}

pub(super) fn indexed_address(v: &Value) -> Option<&str> {
    indexed_parts(v).map(|p| p.0)
}

pub(super) fn string_ref(v: &Value) -> Option<&str> {
    v.as_str().or_else(|| url(v)).or_else(|| indexed_address(v))
}

pub(super) fn string_value(v: Value) -> Value {
    match url(&v).or_else(|| indexed_address(&v)) {
        Some(address) => address.into(),
        None => v,
    }
}

pub(super) fn path(v: &Value) -> Option<&str> {
    v.get("$link")
        .and_then(Value::as_str)
        .or_else(|| indexed_parts(v).map(|p| p.1))
}

pub(super) fn display(v: &Value) -> Option<&str> {
    if let Some(p) = file_path(v)
        .or_else(|| image_source(v))
        .or_else(|| indexed_address(v))
        .or_else(|| regexp(v))
        .or_else(|| icon_name(v))
        .or_else(|| super::html::text(v))
    {
        return Some(p);
    }
    path(v).or_else(|| url(v))?;
    v.get("display")?.as_str()
}

pub(super) fn fragment(v: &Value) -> &str {
    v.get("fragment")
        .and_then(Value::as_str)
        .or_else(|| indexed_parts(v).map(|p| p.2))
        .unwrap_or_default()
}

pub(super) fn make(file: &File<'_>, raw: Option<&str>, alias: Option<&str>) -> Result<Value> {
    let (path, fragment) = if let Some(raw) = raw {
        if let Ok(address) = crate::web::address(raw) {
            let display = alias.filter(|s| !s.is_empty()).unwrap_or(&address);
            return Ok(serde_json::json!({"$url":address,"display":display}));
        }
        let Some((path, address)) = file.target(raw) else {
            return Ok(Value::Null);
        };
        let part = address[path.len()..].to_string();
        (path, part)
    } else {
        (file.path.to_owned(), String::new())
    };
    resolved(&path, &fragment, alias)
}

pub(super) fn resolved(path: &str, fragment: &str, alias: Option<&str>) -> Result<Value> {
    if path.chars().any(char::is_control) || fragment.chars().any(char::is_control) {
        return Err("Недопустимый адрес ссылки Bases".into());
    }
    let leaf = path.rsplit('/').next().unwrap_or(path);
    let name = leaf.strip_suffix(".md").unwrap_or(leaf);
    let display = alias
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{name}{fragment}"));
    Ok(serde_json::json!({"$link":path,"display":display,"fragment":fragment}))
}

// A property must consist of one complete address. Never turn prose
// containing a URL into a clickable cell or interpret a wikilink as a URL.
fn web_property(text: &str) -> Option<String> {
    let raw = text
        .strip_prefix('<')
        .and_then(|v| v.strip_suffix('>'))
        .unwrap_or(text);
    if raw.len() > 8192
        || !raw.contains("://")
        || raw.contains(['<', '>'])
        || raw.chars().any(char::is_whitespace)
    {
        return None;
    }
    crate::web::address(raw).ok()
}

// Preserve boundaries before display joins values. Paths and captions may
// contain commas, custom list separators, percent escapes or literal '#'.
pub(super) fn cell_links(
    file: &File<'_>,
    context: Option<&File<'_>>,
    key: &str,
    value: &Value,
    bytes: &mut usize,
) -> Result<Vec<super::CellLink>> {
    let (owner, field) = match key.strip_prefix("this.") {
        Some(field) => (context.ok_or("Нет контекста базы")?, field),
        None => (file, key),
    };
    let mut links = Vec::new();
    let mut add = |path: &str, part: &str, label: &str, web: bool| -> Result<()> {
        let v = owner.vault;
        let available = web
            || v.paths.contains(path)
            || v.canvases.contains(path)
            || v.bases.contains(path)
            || v.local_media(path).is_some();
        *bytes += path.len() + part.len() + label.len() + 96;
        if *bytes > 32 * 1024 * 1024 {
            return Err("Слишком большая таблица. Уточните фильтр".into());
        }
        links.push(super::CellLink {
            web,
            available,
            path: path.into(),
            fragment: part.into(),
            label: label.into(),
        });
        Ok(())
    };
    match field {
        "file.properties" => {}
        "file.backlinks" => {
            for path in owner.incoming {
                add(path, "", "", false)?;
            }
        }
        "file.links" => {
            for (path, part) in owner.links.destinations() {
                add(path, part, "", false)?;
            }
        }
        _ => {
            let properties = !field.starts_with("formula.") && !field.starts_with("file.");
            if !value.is_array()
                && file_path(value).is_none()
                && path(value).is_none()
                && url(value).is_none()
                && !(properties && value.is_string())
            {
                return Ok(links);
            }
            let mut pending = vec![value];
            while let Some(v) = pending.pop() {
                if let Some(items) = v.as_array() {
                    pending.extend(items.iter().rev());
                } else if let Some(dest) = path(v) {
                    add(dest, fragment(v), display(v).unwrap_or_default(), false)?;
                } else if let Some(dest) = file_path(v) {
                    // asFile() has discarded the original link fragment.
                    // Preserve literal '#' and '%' in the indexed path.
                    add(dest, "", dest, false)?;
                } else if let Some(address) = url(v) {
                    if crate::web::address(address).as_deref() == Ok(address) {
                        add(address, "", display(v).unwrap_or(address), true)?;
                    }
                } else if properties && let Some(s) = v.as_str() {
                    let s = s.trim();
                    if let Some(address) = web_property(s) {
                        add(&address, "", s, true)?;
                        continue;
                    }
                    let link = s.strip_prefix('!').unwrap_or(s);
                    if link.starts_with('[')
                        && let Some((r, _, raw)) = crate::graph::visible_links(link, link).next()
                        && r == (0..link.len())
                    {
                        if !link.starts_with("[[")
                            && !s.starts_with('!')
                            && let Some(address) = web_property(raw)
                        {
                            add(&address, "", link, true)?;
                        } else if let Some((dest, full)) = owner.target(raw) {
                            add(&dest, &full[dest.len()..], link, false)?;
                        }
                    }
                }
            }
        }
    }
    Ok(links)
}
