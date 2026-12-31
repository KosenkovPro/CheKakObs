//! Structural checks shared by the picker, CLI and the active renderer.
//! No expression evaluation, plugin calls, or opening files for inactive views.
use super::{BTreeMap, Presentation, Value, View, views};

#[derive(Debug, serde::Serialize)]
pub struct ViewIssue {
    pub code: &'static str,
    pub message: String,
}

impl ViewIssue {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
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

fn parse(value: &Value) -> Result<Settings, ViewIssue> {
    let Some(kind) = value.get("type").and_then(Value::as_str) else {
        return Err(ViewIssue::new("invalidType", "Укажите строковое поле type"));
    };
    if !matches!(kind, "table" | "list" | "cards") {
        return Err(ViewIssue::new(
            "unsupportedType",
            format!("Не поддерживается вид {kind}"),
        ));
    }
    if value["name"].as_str().is_none() {
        return Err(ViewIssue::new("invalidName", "Укажите строковое поле name"));
    }
    let view =
        View::deserialize(value).map_err(|e| ViewIssue::new("invalidSettings", e.to_string()))?;
    let presentation = view
        .presentation()
        .map_err(|e| ViewIssue::new("presentation", e))?;
    let ranks = views::ranks(&view).map_err(|e| ViewIssue::new("groupOrder", e))?;
    if view.sort.len() > 16 || view.separator.as_ref().is_some_and(|s| s.len() > 128) {
        return Err(ViewIssue::new(
            "settingsLimit",
            "Превышен лимит настроек представления",
        ));
    }
    if view.kind != "table" && !view.summaries.is_empty() {
        return Err(ViewIssue::new(
            "summaries",
            "Сводки поддерживаются в таблицах",
        ));
    }
    if view.order.len() > 64 {
        return Err(ViewIssue::new("columnLimit", "Больше 64 столбцов"));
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
        let issue = match parse(value) {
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
