use super::super::label;
use super::*;
use serde_saphyr::Spanned;
use std::collections::BTreeMap;

impl Columns {
    pub fn default_title(key: &str) -> &str {
        label(key)
    }
}
#[derive(Deserialize)]
struct Located {
    properties: BTreeMap<String, Property>,
}
#[derive(Deserialize)]
struct Property {
    #[serde(default, rename = "displayName")]
    title: Option<Spanned<String>>,
}
const BAD: &str = "Нельзя однозначно изменить подпись свойства в этом YAML";

pub(super) fn update(
    src: &str,
    root: &mut Value,
    edits: &BTreeMap<String, String>,
    before: &mut String,
    after: &mut String,
) -> Result<String> {
    let old = &root["properties"];
    if root.get("properties").is_some() && !old.is_object() {
        return Err(BAD.into());
    }
    let mut props = old.as_object().cloned().unwrap_or_default();
    let mut additions = Vec::new();
    let mut replace = Vec::new();
    let mut reshape = false;
    for (key, title) in edits {
        if key.trim().is_empty()
            || key.trim() != key
            || key.len() > 1024
            || key.chars().any(char::is_control)
            || title.trim() != title
            || title.chars().count() > 128 || title.chars().any(|c| {
            c.is_control()
                || matches!(c,'\u{2028}'|'\u{2029}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        }) {
            return Err(format!(
                "Проверьте ключ и подпись · {key}. Допустимо до 128 символов в одну строку"
            ));
        }
        let current = old.get(key);
        if current.is_some_and(|p| !p.is_object()) {
            return Err(format!("Неизвестный формат свойства · {key}"));
        }
        let prior = current
            .and_then(|p| p.get("displayName"))
            .map(|v| v.as_str().ok_or(BAD))
            .transpose()?;
        let next = (!title.is_empty()).then_some(title.as_str());
        if prior == next {
            continue;
        }
        let default = label(key);
        before.push_str(&format!("\n{key} · {}", prior.unwrap_or(default)));
        after.push_str(&format!(
            "\n{key} · {}{}",
            next.unwrap_or(default),
            if next.is_none() {
                " (по умолчанию)"
            } else {
                ""
            }
        ));
        if let Some(value) = next {
            let property = props
                .entry(key.clone())
                .or_insert_with(|| serde_json::json!({}));
            property["displayName"] = value.into();
            if let Some(previous) = prior {
                replace.push((key, previous, value))
            } else if current.is_none() {
                additions.push(key)
            } else {
                reshape = true
            }
        } else {
            let fields = props
                .get_mut(key)
                .and_then(Value::as_object_mut)
                .ok_or(BAD)?;
            fields.remove("displayName");
            if fields.is_empty() {
                props.remove(key);
            }
            reshape = true;
        }
    }
    if !reshape && additions.is_empty() && replace.is_empty() {
        return Ok(src.to_owned());
    }
    let next = if props.is_empty() {
        Value::Null
    } else {
        Value::Object(props)
    };
    let mut changed = src.to_owned();
    if reshape {
        changed = patch::patch("properties", src, None, old, &next)?;
    } else {
        if !replace.is_empty() {
            let located: Located = parse(src)?;
            let mut ranges = Vec::new();
            for (key, previous, value) in replace {
                let span = located
                    .properties
                    .get(key)
                    .and_then(|v| v.title.as_ref())
                    .ok_or(BAD)?
                    .defined
                    .span();
                let start = span.byte_offset().ok_or(BAD)? as usize;
                let end = start + span.byte_len().ok_or(BAD)? as usize;
                let token = src.get(start..end).ok_or(BAD)?;
                if token.contains(['\r', '\n'])
                    || token.starts_with(['!', '&', '*', '|', '>'])
                    || parse::<Value>(token)? != previous
                {
                    return Err(BAD.into());
                }
                ranges.push((start, end, serde_json::to_string(value).map_err(err)?));
            }
            ranges.sort_unstable_by_key(|r| r.0);
            let mut limit = src.len();
            for (start, end, value) in ranges.into_iter().rev() {
                if end > limit {
                    return Err(BAD.into());
                }
                changed.replace_range(start..end, &value);
                limit = start;
            }
        }
        if (old.is_null() || old.as_object().is_some_and(|p| p.is_empty())) && !additions.is_empty()
        {
            changed = patch::patch("properties", &changed, None, old, &next)?;
        } else {
            for key in additions.into_iter().rev() {
                changed = patch::insert_entry("properties", &changed, key, &next[key], old, &next)?;
            }
        }
    }
    if next.is_null() {
        root.as_object_mut().ok_or(BAD)?.remove("properties");
    } else {
        root["properties"] = next;
    }
    Ok(changed)
}
