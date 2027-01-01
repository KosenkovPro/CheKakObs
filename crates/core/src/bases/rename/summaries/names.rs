use super::*;
use crate::properties::LocatedNode;
use serde_saphyr::Spanned;

type Node = LocatedNode<Spanned<String>>;
const UNSAFE: &str = "Не удалось однозначно определить позиции сводок YAML";

fn member<'a>(node: &'a Node, name: &str) -> Result<&'a Node> {
    let Node::Object(items) = node else {
        return Err(UNSAFE.into());
    };
    items
        .iter()
        .find(|(k, _)| k.value == name)
        .map(|(_, v)| &v.value)
        .ok_or_else(|| UNSAFE.into())
}

fn position<T>(src: &str, item: &Spanned<T>, old: &str) -> Result<std::ops::Range<usize>> {
    let span = item.defined.span();
    let start = span.byte_offset().ok_or(UNSAFE)? as usize;
    let end = start
        .checked_add(span.byte_len().ok_or(UNSAFE)? as usize)
        .ok_or(UNSAFE)?;
    let token = src.get(start..end).ok_or(UNSAFE)?;
    if token.starts_with(['!', '&', '*', '|', '>'])
        || token.contains(['\n', '\r'])
        || parse::<Value>(token)? != old
    {
        return Err(UNSAFE.into());
    }
    Ok(start..end)
}

// Keep the physical spelling and comments of every unrelated entry. Callers
// also compare the complete decoded document to the intended tree.
pub(super) fn patch_entries(
    src: &str,
    index: Option<usize>,
    old: &Value,
    next: &Value,
) -> Result<String> {
    if old.as_object().is_none_or(|m| m.is_empty()) || next.is_null() {
        return patch::patch("summaries", src, index, old, next);
    }
    let root: Spanned<Node> = parse(src)?;
    let parent = if let Some(i) = index {
        let Node::List(views) = member(&root.value, "views")? else {
            return Err(UNSAFE.into());
        };
        &views.get(i).ok_or(UNSAFE)?.value
    } else {
        &root.value
    };
    let Node::Object(entries) = member(parent, "summaries")? else {
        return Err(UNSAFE.into());
    };
    let (first, _) = entries.first().ok_or(UNSAFE)?;
    let start = position(src, first, &first.value)?.start;
    let line = src[..start].rfind('\n').map_or(0, |p| p + 1);
    let pad = &src[line..start];
    let opening = src[..start]
        .lines()
        .rev()
        .map(str::trim)
        .find(|s| !s.is_empty() && !s.starts_with('#'))
        .ok_or(UNSAFE)?;
    let comment = patch::comment(opening)?;
    let flow = opening[..opening.len() - comment.len()]
        .trim_end()
        .ends_with('{');
    if !flow && !pad.trim_matches(' ').is_empty() {
        return Err(UNSAFE.into());
    }
    let mut edits = Vec::new();
    let next = next.as_object().ok_or(UNSAFE)?;
    let mut added = String::new();
    for (name, value) in next {
        if old.get(name).is_some() {
            continue;
        }
        if !flow {
            added.push_str(pad);
        }
        added.push_str(&serde_json::to_string(name).map_err(err)?);
        added.push_str(": ");
        added.push_str(&value.to_string());
        if flow {
            added.push_str(", ")
        } else {
            added.push_str(if src.contains("\r\n") { "\r\n" } else { "\n" });
        }
        if added.len() > 1_048_576 {
            return Err(UNSAFE.into());
        }
    }
    if !added.is_empty() {
        let at = if flow { start } else { line };
        edits.push((at..at, added));
    }
    let last_kept = entries
        .iter()
        .rposition(|(key, _)| next.contains_key(&key.value));
    for (i, (key, value)) in entries.iter().enumerate() {
        let name = &key.value;
        let before = old.get(name).ok_or(UNSAFE)?;
        if next.get(name) == Some(before) {
            continue;
        }
        let span = position(src, value, before.as_str().ok_or(UNSAFE)?)?;
        if let Some(after) = next.get(name) {
            edits.push((span, after.to_string()));
            continue;
        }
        let key_span = position(src, key, name)?;
        if src.get(key_span.end..span.start).ok_or(UNSAFE)?.trim() != ":" {
            return Err(UNSAFE.into());
        }
        let mut range = key_span.start..span.end;
        if flow {
            // Use the preceding comma only for the final run of removed
            // entries. Adjacent deletions must never consume the same comma.
            if last_kept.is_some_and(|last| i > last) {
                let left = src[..range.start].trim_end_matches([' ', '\t']);
                if let Some(prefix) = left.strip_suffix(',') {
                    range.start = prefix.len();
                } else {
                    // A newline or comment separates the comma from this key.
                    // Remove the separator at the previous value, not the gap.
                    let (prev_key, prev) = &entries[i - 1];
                    let prev_end =
                        position(src, prev, old[&prev_key.value].as_str().ok_or(UNSAFE)?)?.end;
                    let gap = src.get(prev_end..range.start).ok_or(UNSAFE)?;
                    let tail = gap.trim_start();
                    if !tail.starts_with(',') {
                        return Err(UNSAFE.into());
                    }
                    let comma = range.start - tail.len();
                    edits.push((comma..comma + 1, String::new()));
                }
            } else {
                let tail = src[range.end..].trim_start_matches([' ', '\t']);
                if let Some(rest) = tail.strip_prefix(',') {
                    range.end = src.len() - rest.trim_start_matches([' ', '\t']).len();
                }
            }
        } else {
            let line_start = src[..range.start].rfind('\n').map_or(0, |p| p + 1);
            if &src[line_start..range.start] != pad {
                return Err(UNSAFE.into());
            }
            let tail = src[range.end..].trim_start_matches([' ', '\t']);
            if tail.starts_with('#') {
                range.end = src.len() - tail.len();
            } else if tail.is_empty() || tail.starts_with(['\n', '\r']) {
                range.start = line_start;
                range.end = src.len() - tail.len()
                    + if tail.starts_with("\r\n") {
                        2
                    } else {
                        usize::from(!tail.is_empty())
                    };
            } else {
                return Err(UNSAFE.into());
            }
        }
        edits.push((range, String::new()));
    }
    apply_edits(src, edits)
}

fn apply_edits(
    src: &str,
    edits: impl IntoIterator<Item = (std::ops::Range<usize>, impl AsRef<str>)>,
) -> Result<String> {
    let mut changed = String::new();
    let mut cursor = 0;
    for (range, text) in edits {
        changed.push_str(src.get(cursor..range.start).ok_or(UNSAFE)?);
        changed.push_str(text.as_ref());
        if changed.len() > 1_048_576 {
            return Err(UNSAFE.into());
        }
        cursor = range.end;
    }
    changed.push_str(&src[cursor..]);
    Ok(changed)
}

fn rename(src: &str, old: &str, new: &str, expected: &mut Value) -> Result<String> {
    let root: Spanned<Node> = parse(src)?;
    let Node::Object(entries) = member(&root.value, "summaries")? else {
        return Err(UNSAFE.into());
    };
    let (key, _) = entries.iter().find(|(k, _)| k.value == old).ok_or(UNSAFE)?;
    let mut edits = vec![position(src, key, old)?];
    let defs = expected["summaries"].as_object_mut().ok_or(UNSAFE)?;
    let expr = defs.remove(old).ok_or(UNSAFE)?;
    if defs.insert(new.to_owned(), expr).is_some() {
        return Err(UNSAFE.into());
    }
    let Node::List(views) = member(&root.value, "views")? else {
        return Err(UNSAFE.into());
    };
    for (i, view) in views.iter().enumerate() {
        let target = &mut expected["views"][i];
        if !uses(target, old) {
            continue;
        }
        let Node::Object(rules) = member(&view.value, "summaries")? else {
            return Err(UNSAFE.into());
        };
        for (column, item) in rules {
            let rule = &mut target["summaries"][&column.value];
            if rule.as_str() == Some(old) {
                if edits.len().saturating_mul(new.len()) > 1_048_576 {
                    return Err(UNSAFE.into());
                }
                edits.push(position(src, item, old)?);
                *rule = new.into();
            }
        }
    }
    edits.sort_by_key(|r| r.start);
    let quoted = serde_json::to_string(new).map_err(err)?;
    apply_edits(src, edits.into_iter().map(|range| (range, &quoted)))
}

impl Vault {
    /// None removes a definition only if no view references it.
    pub fn plan_base_summary_name(
        &self,
        path: &str,
        doc: &Document,
        name: &str,
        new: Option<&str>,
    ) -> Result<RenamePlan> {
        let (rev, index) = doc.origin.as_ref().ok_or("Откройте файл базы")?;
        let raw = &doc.source;
        if !self.is_base(path) || self.revision(path, raw.as_bytes()) != *rev || doc.table.is_err()
        {
            return Err("Обновите базу и выберите поддерживаемую таблицу".into());
        }
        doc.summary_options_at(*index)?;
        Self::summary_name_update(path, raw, rev, name, new)
    }

    pub fn plan_embedded_summary_name(
        &self,
        path: &str,
        doc: &Document,
        index: usize,
        name: &str,
        new: Option<&str>,
        route: &[(String, String)],
    ) -> Result<super::super::EmbeddedEdit> {
        doc.table.as_ref().map_err(Clone::clone)?;
        doc.summary_options_at(index)?;
        self.plan_embedded_definition(path, doc, route, |target, rev| {
            Self::summary_name_update(target, &doc.source, rev, name, new)
        })
    }

    fn summary_name_update(
        path: &str,
        raw: &str,
        rev: &str,
        name: &str,
        new: Option<&str>,
    ) -> Result<RenamePlan> {
        let src = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        if src.replace("\r\n", "\n").contains(['\r', '\0'])
            || (src.contains("\r\n") && src.matches('\n').count() != src.matches("\r\n").count())
        {
            return Err("Для записи нужны единые окончания строк".into());
        }
        let mut expected: Value = parse(src)?;
        let extra = fields(&expected);
        let mut root: Definition = parse(src)?;
        let expression = root
            .summaries
            .get(name)
            .and_then(Value::as_str)
            .ok_or("Нет строковой формулы сводки")?
            .to_owned();
        if let Some(next) = new {
            if next == name {
                return Err("Имя не изменилось".into());
            }
            check_name(&root.summaries, next, true, Some(name))?;
            super::super::super::Plan::default().summary(&expression)?;
        }
        let mut usage = String::new();
        for (i, view) in root.views.iter().enumerate() {
            let Some(rules) = view.get("summaries") else {
                continue;
            };
            for (key, value) in rules.as_object().ok_or(UNSAFE)? {
                let rule = value.as_str().ok_or(UNSAFE)?;
                if Some(rule) == new {
                    return Err("Новое имя уже назначено столбцу".into());
                }
                if rule == name {
                    usage.push_str(&format!(
                        "\n{} · {} · {key}",
                        i + 1,
                        view["name"].as_str().unwrap_or("Без названия")
                    ));
                    if usage.len() > 1_048_576 {
                        return Err(UNSAFE.into());
                    }
                }
            }
        }
        let (changed, after) = if let Some(next) = new {
            (
                rename(src, name, next, &mut expected)?,
                format!("{next} = {expression}{usage}"),
            )
        } else {
            if !usage.is_empty() {
                return Err(format!(
                    "Сначала снимите сводку «{name}» со столбцов{usage}"
                ));
            }
            root.summaries.remove(name);
            let next = if root.summaries.is_empty() {
                Value::Null
            } else {
                serde_json::to_value(root.summaries).map_err(err)?
            };
            let changed = patch_entries(src, None, &expected["summaries"], &next)?;
            if next.is_null() {
                expected.as_object_mut().ok_or(UNSAFE)?.remove("summaries");
            } else {
                expected["summaries"] = next;
            }
            (changed, format!("Удалить неиспользуемую сводку «{name}»"))
        };
        let replacement = format!("{}{}", &raw[..raw.len() - src.len()], changed);
        if replacement.len() > 1_048_576 || parse::<Value>(&changed)? != expected {
            return Err(UNSAFE.into());
        }
        Ok(RenamePlan {
            remap: None,
            path: path.into(),
            rev: rev.into(),
            original: raw.into(),
            replacement,
            extra,
            old: format!("{name} = {expression}{usage}"),
            new: after,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_summary_across_views_preserves_other_yaml() {
        let source = concat!(
            "\u{feff}summaries:\r\n  'Среднее': 'values.mean()' # Среднее\r\n",
            "other: Среднее\r\nviews:\r\n",
            "  - type: table\r\n    name: Среднее\r\n    order: [score]\r\n    summaries: {score: Среднее}\r\n",
            "  - type: table\r\n    name: Второе\r\n    order: [points]\r\n    summaries:\r\n      points: 'Среднее'\r\n"
        );
        let plan =
            Vault::summary_name_update("A.base", source, "rev", "Среднее", Some("Оценка: средняя"))
                .unwrap();
        assert_eq!(
            plan.replacement,
            source
                .replacen("'Среднее':", "\"Оценка: средняя\":", 1)
                .replace("score: Среднее", "score: \"Оценка: средняя\"")
                .replace("points: 'Среднее'", "points: \"Оценка: средняя\"")
        );
        assert!(Vault::summary_name_update("A.base", source, "rev", "Среднее", None).is_err());
        assert!(
            Vault::summary_name_update("A.base", source, "rev", "Среднее", Some("sum")).is_err()
        );
    }

    #[test]
    fn remove_summary_preserves_neighbors_and_comments() {
        for (before, after) in [
            (
                "summaries: {old: 'values.mean()', keep: values.sum()} # tail",
                "summaries: {keep: values.sum()} # tail",
            ),
            (
                "summaries: {keep: values.sum(), old: 'values.mean()'}",
                "summaries: {keep: values.sum()}",
            ),
            (
                "summaries: # totals\n  keep: >-\n    values.sum()\n  old: 'values.mean()' # saved",
                "summaries: # totals\n  keep: >-\n    values.sum()\n  # saved",
            ),
        ] {
            let source = format!("\u{feff}{before}\nviews:\n  - type: table\n    name: A\n")
                .replace('\n', "\r\n");
            let plan = Vault::summary_name_update("A.base", &source, "rev", "old", None).unwrap();
            assert_eq!(
                plan.replacement,
                source.replace(&before.replace('\n', "\r\n"), &after.replace('\n', "\r\n"))
            );
        }
    }

    #[test]
    fn assignments_touch_only_selected_view_and_keys() {
        for (before, after) in [
            (
                "{gone: Sum, keep: 'Unique', change: Min, tail: Max, end: Sum}",
                r#"{"new": "Sum", keep: 'Unique', change: "Max"}"#,
            ),
            (
                "\n      gone: Sum # preserve\n      keep: 'Unique'\n      change: Min # price\n      tail: Max\n      end: Sum",
                "\n      \"new\": \"Sum\"\n      # preserve\n      keep: 'Unique'\n      change: \"Max\" # price",
            ),
        ] {
            let header = "views:\n  - type: table\n    summaries: {gone: Sum}\n  - type: table\n    summaries: ";
            let source = format!("{header}{before}\n");
            let mut expected: Value = parse(&source).unwrap();
            let next = serde_json::json!({"new":"Sum","keep":"Unique","change":"Max"});
            let updated =
                patch_entries(&source, Some(1), &expected["views"][1]["summaries"], &next).unwrap();
            expected["views"][1]["summaries"] = next;
            assert_eq!(updated, format!("{header}{after}\n"));
            assert_eq!(parse::<Value>(&updated).unwrap(), expected);
        }
    }

    #[test]
    fn summary_names_detect_canonically_equivalent_collisions() {
        let definitions = BTreeMap::from([("Café".to_owned(), Value::from("values.mean()"))]);
        assert!(check_name(&definitions, "CAFE\u{301}", true, None).is_err());
        assert!(check_name(&definitions, "CAFE\u{301}", true, Some("Café")).is_ok());
    }

    #[test]
    fn remove_summary_only_when_unused() {
        let source =
            "summaries:\n  old: values.mean() # keep\nviews:\n  - type: table\n    name: A\n";
        let plan = Vault::summary_name_update("A.base", source, "rev", "old", None).unwrap();
        assert!(plan.replacement.contains("# keep"));
        let tree: Value = parse(&plan.replacement).unwrap();
        assert!(tree.get("summaries").is_none());
        assert_eq!(tree["views"][0]["name"], "A");
    }
}
