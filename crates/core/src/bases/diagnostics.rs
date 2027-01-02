//! Structural checks shared by the picker, CLI and the active renderer.
//! No expression evaluation, plugin calls, or opening files for inactive views.
use super::{BTreeMap, Presentation, Value, View, views};

#[derive(Clone, Debug, serde::Serialize)]
pub struct ViewIssue {
    pub code: &'static str,
    pub message: String,
    pub path: String,
}

impl ViewIssue {
    pub(super) fn new(path: String, code: &'static str, message: impl Into<String>) -> Self {
        let message = message.into();
        let mut text = String::new();
        for c in message.chars() {
            if text.len() >= 512 {
                text.push('…');
                break;
            }
            text.push(if c.is_control() { ' ' } else { c });
        }
        Self {
            code,
            path,
            message: text,
        }
    }
}

pub struct ViewInfo {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub issue: Option<ViewIssue>,
}

pub(super) type Settings = (View, Presentation, Option<BTreeMap<String, usize>>);

fn member(parent: &str, key: &str) -> String {
    if key.len() > 256 {
        return parent.to_owned();
    }
    if key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        format!("{parent}.{key}")
    } else {
        format!("{parent}[{}]", Value::from(key))
    }
}

fn group_error(parent: String, group: &Value) -> String {
    let Some(map) = group.as_object() else {
        return parent;
    };
    if !group["property"].is_string() {
        return member(&parent, "property");
    }
    if let Some(key) = map
        .keys()
        .find(|k| !matches!(k.as_str(), "property" | "direction"))
    {
        return member(&parent, key);
    }
    member(&parent, "direction")
}

// On a failed parse, isolate one option at a time against the real View
// schema. Borrow its JSON value so diagnostics never copy large filters.
fn settings_error(root: &str, value: &Value) -> (String, String) {
    use serde::de::value::MapDeserializer;
    if let Some(map) = value.as_object() {
        if map.contains_key("columnSize") && map.contains_key("column_size") {
            return (
                member(root, "columnSize"),
                "Duplicate columnSize and column_size".into(),
            );
        }
        for (key, field) in map {
            if matches!(key.as_str(), "type" | "name") {
                continue;
            }
            let unnamed = Value::String(String::new());
            let entries = [
                ("type", &value["type"]),
                ("name", value.get("name").unwrap_or(&unnamed)),
                (key.as_str(), field),
            ];
            let probe = MapDeserializer::<_, serde_json::Error>::new(entries.into_iter());
            let Err(error) = View::deserialize(probe) else {
                continue;
            };
            let mut path = member(root, key);
            match key.as_str() {
                "groupBy" => path = group_error(path, field),
                "sort" | "order" => {
                    if let Some(items) = field.as_array()
                        && let Some(i) = items.iter().position(|v| {
                            if key == "sort" {
                                super::Group::deserialize(v).is_err()
                            } else {
                                !v.is_string()
                            }
                        })
                    {
                        path = format!("{path}[{i}]");
                        if key == "sort" {
                            path = group_error(path, &items[i]);
                        }
                    }
                }
                "summaries" => {
                    if let Some(map) = field.as_object()
                        && let Some((key, _)) = map.iter().find(|(_, v)| !v.is_string())
                    {
                        path = member(&path, key);
                    }
                }
                _ => {}
            }
            return (path, error.to_string());
        }
    }
    (root.to_owned(), "Invalid view settings".into())
}

fn parse(index: usize, value: &Value) -> Result<Settings, ViewIssue> {
    let root = format!("views[{index}]");
    let Some(kind) = value.get("type").and_then(Value::as_str) else {
        return Err(ViewIssue::new(
            member(&root, "type"),
            "invalidType",
            "Укажите строковое поле type",
        ));
    };
    if !matches!(kind, "table" | "list" | "cards" | "kanban") {
        return Err(ViewIssue::new(
            member(&root, "type"),
            "unsupportedType",
            format!("Не поддерживается вид {kind}"),
        ));
    }
    if value.get("name").is_some_and(|name| !name.is_string()) {
        return Err(ViewIssue::new(
            member(&root, "name"),
            "invalidName",
            "Укажите строковое поле name",
        ));
    }
    let view = View::deserialize(value).map_err(|_| {
        let (path, message) = settings_error(&root, value);
        ViewIssue::new(path, "invalidSettings", message)
    })?;
    let presentation = view
        .checked_presentation()
        .map_err(|(key, e)| ViewIssue::new(member(&root, key), "presentation", e))?;
    let ranks = views::checked_ranks(&view).map_err(|(position, e)| {
        let path = match position {
            Some(i) => format!("{root}.groupOrder[{i}]"),
            None => member(&root, "groupOrder"),
        };
        ViewIssue::new(path, "groupOrder", e)
    })?;
    if view.sort.len() > 16 || view.separator.as_ref().is_some_and(|s| s.len() > 128) {
        let key = if view.sort.len() > 16 {
            "sort"
        } else {
            "separator"
        };
        return Err(ViewIssue::new(
            member(&root, key),
            "settingsLimit",
            "Превышен лимит настроек представления",
        ));
    }
    if view.kind != "table" && !view.summaries.is_empty() {
        return Err(ViewIssue::new(
            member(&root, "summaries"),
            "summaries",
            "Сводки поддерживаются в таблицах",
        ));
    }
    if view.order.len() > 64 {
        return Err(ViewIssue::new(
            member(&root, "order"),
            "columnLimit",
            "Больше 64 столбцов",
        ));
    }
    Ok((view, presentation, ranks))
}

use serde::Deserialize;

pub(super) fn inspect(
    values: &[Value],
    selected: Option<usize>,
) -> (Vec<ViewInfo>, Option<Settings>) {
    let mut active = None;
    let mut entries = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        let issue = match parse(index, value) {
            Ok(settings) => {
                if selected == Some(index) {
                    active = Some(settings);
                }
                None
            }
            Err(issue) => Some(issue),
        };
        entries.push(ViewInfo {
            name: value.get("name").and_then(Value::as_str).map(str::to_owned),
            kind: value.get("type").and_then(Value::as_str).map(str::to_owned),
            issue,
        });
    }
    (entries, active)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catalog_points_to_invalid_settings_without_evaluating_views() {
        let values = [
            json!({"type":"table","name":"A","sort":[{"property":"a"},{"property":"b","direction":"wrong"}]}),
            json!({"type":"table","name":"B","groupBy":{"property":"a"},"groupOrder":["a","a"]}),
            json!({"type":"table","name":"C","summaries":{"note.price":false}}),
            json!({"type":"cards","name":"D","imageAspectRatio":0}),
            json!({"type":"list","name":"E","markers":"mystery"}),
            json!({"type":"table","name":"F","order":["file.name",22]}),
            json!({"type":"table","name":"G","groupBy":{"direction":"ASC"}}),
            json!({"type":"table","name":"H","unknown.option":{"preserve":true}}),
            json!({"type":"table","name":"I","sort":[{"property":"a"}]}),
        ];
        let before = values.clone();
        let (items, active) = inspect(&values, Some(8));
        assert!(active.is_some());
        assert_eq!(values, before);
        let paths: Vec<_> = items
            .iter()
            .filter_map(|v| v.issue.as_ref().map(|e| e.path.as_str()))
            .collect();
        assert_eq!(
            paths,
            [
                "views[0].sort[1].direction",
                "views[1].groupOrder[1]",
                r#"views[2].summaries["note.price"]"#,
                "views[3].imageAspectRatio",
                "views[4].markers",
                "views[5].order[1]",
                "views[6].groupBy.property",
                r#"views[7]["unknown.option"]"#,
            ]
        );
    }

    #[test]
    fn catalog_isolates_incompatible_neighbors_and_keeps_raw_values() {
        let values = [
            json!({"type":"map","name":"Map","plugin":{"zoom":12}}),
            json!({"type":"table","name":"Shared","groupOrder":["a"]}),
            json!({"type":"cards","name":"Cards","cardSize":-1}),
            json!({"type":"table","name":"Shared","columnSize":{"file.name":150}}),
            json!({"type":"list","name":"List","pluginOption":true}),
            Value::Null,
        ];
        let before = values.clone();
        let (items, active) = inspect(&values, Some(3));
        assert_eq!(values, before);
        assert!(matches!(active, Some((_, Presentation::Table, _))));
        let codes: Vec<_> = items
            .iter()
            .map(|i| i.issue.as_ref().map(|e| e.code))
            .collect();
        assert_eq!(
            codes,
            [
                Some("unsupportedType"),
                Some("groupOrder"),
                Some("presentation"),
                None,
                Some("invalidSettings"),
                Some("invalidType")
            ]
        );
    }
}
