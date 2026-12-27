use super::super::{Definition, Expr, Plan};
use super::*;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Located {
    formulas: BTreeMap<String, serde_saphyr::Spanned<String>>,
}
impl Document {
    pub fn base_formulas(&self) -> Result<BTreeMap<String, String>> {
        let def: Definition = parse(self.source.trim_start_matches('\u{feff}'))?;
        def.formulas
            .into_iter()
            .map(|(name, v)| {
                let expression = v
                    .as_str()
                    .ok_or_else(|| format!("Нестандартное значение формулы · {name}"))?;
                Ok((name, expression.to_owned()))
            })
            .collect()
    }
}

fn replace_expression(source: &str, name: &str, old: &str, next: &str) -> Result<String> {
    let error = "Нельзя однозначно заменить выражение без изменения разметки YAML";
    let located: Located = parse(source)?;
    let span = located.formulas.get(name).ok_or(error)?.defined.span();
    replace_scalar(
        source,
        span.byte_offset().ok_or(error)? as usize,
        span.byte_len().ok_or(error)? as usize,
        old,
        next,
    )
}

pub(super) fn replace_scalar(
    source: &str,
    start: usize,
    len: usize,
    old: &str,
    next: &str,
) -> Result<String> {
    let error = "Нельзя однозначно заменить выражение без изменения разметки YAML";
    let end = start.checked_add(len).ok_or(error)?;
    let token = source.get(start..end).ok_or(error)?;
    if token.contains(['\n', '\r'])
        || token.starts_with(['!', '&', '*', '|', '>'])
        || parse::<Value>(token)? != old
    {
        return Err(error.into());
    }
    let mut result = source.to_owned();
    result.replace_range(start..end, &serde_json::to_string(next).map_err(err)?);
    Ok(result)
}

impl Vault {
    pub fn plan_base_formula(
        &self,
        path: &str,
        doc: &Document,
        name: &str,
        expression: &str,
        create: bool,
        show: bool,
    ) -> Result<RenamePlan> {
        let (rev, index) = doc.origin.as_ref().ok_or("Откройте файл базы")?;
        let raw = &doc.source;
        if !self.is_base(path) || self.revision(path, raw.as_bytes()) != *rev || doc.table.is_err()
        {
            return Err("Обновите базу и откройте поддерживаемое представление".into());
        }
        if name.trim().is_empty()
            || name.trim() != name
            || name.chars().any(char::is_control)
            || (create && (name.chars().count() > 128 || name.starts_with("formula.")))
        {
            return Err("Укажите имя до 128 символов без префикса formula.".into());
        }
        if expression.trim().is_empty() || expression.contains(['\r', '\n', '\0']) {
            return Err("Введите выражение в одну строку".into());
        }
        if raw.replace("\r\n", "\n").contains(['\r', '\0'])
            || (raw.contains("\r\n") && raw.matches('\n').count() != raw.matches("\r\n").count())
        {
            return Err("Для записи нужны единые окончания строк".into());
        }
        let source = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let mut expected: Value = parse(source)?;
        let extra = fields(&expected);
        let mut formulas = doc.base_formulas()?;
        let previous = formulas.get(name).cloned();
        if create
            && formulas
                .keys()
                .any(|k| k.to_lowercase() == name.to_lowercase())
        {
            return Err("Формула уже есть. Выберите её в списке для изменения".into());
        }
        if !create && previous.is_none() {
            return Err("Формула отсутствует".into());
        }
        let key = format!("formula.{name}");
        let mut order = doc.columns()?.order;
        let append = show && !order.contains(&key);
        if append && order.len() >= 64 {
            return Err(
                "В представлении уже 64 столбца. Снимите отметку добавления столбца".into(),
            );
        }
        if !append && previous.as_deref() == Some(expression) {
            return Err("Формула не изменилась".into());
        }
        formulas.insert(name.into(), expression.into());
        let next = serde_json::to_value(formulas).map_err(err)?;
        let defs: BTreeMap<String, Value> = serde_json::from_value(next.clone()).map_err(err)?;
        Plan::default().check(&Expr::Key(key.clone()), &defs, 0)?;
        let mut changed = match &previous {
            Some(old) if old == expression => source.to_owned(),
            Some(old) => replace_expression(source, name, old, expression)?,
            None => patch::insert_entry(
                "formulas",
                source,
                name,
                &next[name],
                &expected["formulas"],
                &next,
            )?,
        };
        expected["formulas"] = next;
        if append {
            order.push(key.clone());
            let view = &mut expected["views"][*index];
            changed = columns::patch(&changed, *index, &order, view.get("order").is_some())?;
            view["order"] = serde_json::to_value(order).map_err(err)?;
        }
        let replacement = format!("{}{}", &raw[..raw.len() - source.len()], changed);
        if replacement.len() > 1_048_576 || parse::<Value>(&changed)? != expected {
            return Err("Не удалось сохранить остальные поля YAML или превышен лимит 1 МиБ".into());
        }
        let suffix = if append {
            " · добавить столбец"
        } else {
            ""
        };
        let affected = if previous.as_deref() == Some(expression) {
            vec![*index]
        } else {
            FormulaCatalog::read(&expected)?.affected(name)
        };
        let report = affected
            .iter()
            .map(|i| format!("{} · {}", i + 1, doc.views[*i]))
            .collect::<Vec<_>>()
            .join(", ");
        let mut description = format!("{key} = {expression}{suffix}");
        if !report.is_empty() {
            description.push_str(&format!("\nЗатронутые представления · {report}"));
        }
        Ok(RenamePlan {
            remap: Some(PositionChange::FormulaViews(affected)),
            path: path.into(),
            rev: rev.clone(),
            original: raw.clone(),
            replacement,
            extra,
            old: previous.map_or_else(
                || "Новая формула".to_owned(),
                |old| format!("{key} = {old}"),
            ),
            new: description,
        })
    }
}

// Resolve references through the same parser as the evaluator. Literal strings
// such as "formula.cost" are data, not references.
fn references(expr: &Expr, key: &str) -> bool {
    match expr {
        Expr::Key(name) => name == key,
        Expr::Call(_, args) => args.iter().any(|e| references(e, key)),
        _ => false,
    }
}

fn check_filter(filter: &Value, key: &str, place: &str) -> Result<()> {
    let parsed = Expr::filter(filter, 0).map_err(|e| format!("Проверьте {place} · {e}"))?;
    if references(&parsed, key) {
        return Err(format!("Сначала измените {place} · используется {key}"));
    }
    Ok(())
}

fn contains_key(value: &Value, key: &str) -> bool {
    match value {
        Value::Array(values) => values.iter().any(|v| contains_key(v, key)),
        Value::Object(map) => map.iter().any(|(k, v)| k == key || contains_key(v, key)),
        Value::String(s) => s == key,
        _ => false,
    }
}

// For a block mapping remove just the chosen line. Keep any trailing comment
// as its own comment. In flow syntax remove a single entry and one comma.
fn remove_definition(source: &str, name: &str, old: &Value, next: &Value) -> Result<String> {
    let error = "Не удалось безопасно удалить определение формулы";
    let located: Located = parse(source)?;
    let span = located.formulas.get(name).ok_or(error)?.defined.span();
    let at = span.byte_offset().ok_or(error)? as usize;
    let end = at
        .checked_add(span.byte_len().ok_or(error)? as usize)
        .ok_or(error)?;
    let token = source.get(at..end).ok_or(error)?;
    if token.contains(['\n', '\r'])
        || token.starts_with(['!', '&', '*', '|', '>'])
        || parse::<Value>(token)? != old[name]
    {
        return Err(error.into());
    }
    let start = source[..at].rfind('\n').map_or(0, |p| p + 1);
    let prefix = &source[start..at];
    if next.as_object().is_some_and(|m| m.is_empty()) {
        return patch::patch("formulas", source, None, old, next);
    }
    let flow = prefix.split_once(':').and_then(|(label, rest)| {
        (label.trim().trim_matches(['\'', '"']) == "formulas" && rest.trim_start().starts_with('{'))
            .then(|| start + prefix.len() - rest.trim_start().len() + 1)
    });
    if let Some(first) = flow {
        let line_end = source[first..]
            .find(['\r', '\n'])
            .map_or(source.len(), |i| first + i);
        let mut previous = None;
        for value in located.formulas.values() {
            let item = value.defined.span();
            let from = item.byte_offset().ok_or(error)? as usize;
            let to = from
                .checked_add(item.byte_len().ok_or(error)? as usize)
                .ok_or(error)?;
            if from < first || to > line_end || !source.is_char_boundary(to) {
                return Err(error.into());
            }
            if to <= at {
                previous = Some(previous.unwrap_or(first).max(to));
            }
        }
        let mut result = source.to_owned();
        if let Some(prev) = previous {
            if !source[prev..at].trim_start().starts_with(',') {
                return Err(error.into());
            }
            result.replace_range(prev..end, "");
        } else {
            let rest = source[end..]
                .trim_start_matches([' ', '\t'])
                .strip_prefix(',')
                .ok_or(error)?
                .trim_start_matches([' ', '\t']);
            result.replace_range(first..source.len() - rest.len(), "");
        }
        return Ok(result);
    }
    let key = prefix.trim_end().strip_suffix(':').ok_or(error)?.trim();
    if parse::<Value>(key)? != name {
        return Err(error.into());
    }
    let mut result = source.to_owned();
    let line_end = source[end..]
        .find(['\r', '\n'])
        .map_or(source.len(), |i| end + i);
    let tail = source[end..line_end].trim_start();
    if tail.is_empty() {
        let until = source[line_end..]
            .find('\n')
            .map_or(line_end, |n| line_end + n + 1);
        result.replace_range(start..until, "");
    } else if tail.starts_with('#') {
        result.replace_range(
            start + prefix.len() - prefix.trim_start().len()..line_end - tail.len(),
            "",
        );
    } else {
        return Err(error.into());
    }
    Ok(result)
}

impl Vault {
    pub fn plan_base_remove_formula(
        &self,
        path: &str,
        doc: &Document,
        name: &str,
    ) -> Result<RenamePlan> {
        let (rev, _) = doc.origin.as_ref().ok_or("Откройте файл базы")?;
        let raw = &doc.source;
        if !self.is_base(path) || self.revision(path, raw.as_bytes()) != *rev || doc.table.is_err()
        {
            return Err("Обновите базу и откройте поддерживаемое представление".into());
        }
        let source = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        if source.replace("\r\n", "\n").contains(['\r', '\0'])
            || (source.contains("\r\n")
                && source.matches('\n').count() != source.matches("\r\n").count())
        {
            return Err("Для записи нужны единые окончания строк".into());
        }
        let mut expected: Value = parse(source)?;
        let extra = fields(&expected);
        let key = format!("formula.{name}");
        let definitions = doc.base_formulas()?;
        let old = definitions.get(name).ok_or("Формула отсутствует")?;
        for (other, expression) in &definitions {
            if other != name {
                check_filter(
                    &Value::String(expression.clone()),
                    &key,
                    &format!("формулу {other}"),
                )?;
            }
        }
        check_filter(&expected["filters"], &key, "общий фильтр")?;
        for (field, val) in expected.as_object().ok_or("Ожидалась база")? {
            if !matches!(field.as_str(), "views" | "filters" | "formulas")
                && (field == &key || contains_key(val, &key))
            {
                return Err(format!("Сначала удалите ссылку {key} из {field}"));
            }
        }
        let before = expected["formulas"].clone();
        expected["formulas"]
            .as_object_mut()
            .ok_or("Нет формул")?
            .remove(name);
        let mut changed = remove_definition(source, name, &before, &expected["formulas"])?;
        let mut mappings = std::collections::BTreeMap::new();
        let mut touched = Vec::new();
        for (i, view) in expected["views"]
            .as_array_mut()
            .ok_or("Нет представлений")?
            .iter_mut()
            .enumerate()
        {
            let label = format!("{} · {}", i + 1, view["name"].as_str().unwrap_or("?"));
            check_filter(
                &view["filters"],
                &key,
                &format!("фильтр представления {label}"),
            )?;
            for (field, val) in view.as_object().ok_or("Неизвестный формат представления")?
            {
                if !matches!(field.as_str(), "filters" | "order" | "name")
                    && (field == &key || contains_key(val, &key))
                {
                    return Err(format!("{label} · сначала удалите ссылку {key} из {field}"));
                }
            }
            let Some(order) = view.get("order") else {
                continue;
            };
            let mut keys: Vec<String> = serde_json::from_value(order.clone()).map_err(err)?;
            if !keys.contains(&key) {
                continue;
            }
            if mappings.len() >= 64 {
                return Err("Затронуто более 64 представлений".into());
            }
            let mut next = 0;
            let map = keys
                .iter()
                .map(|k| {
                    if k == &key {
                        None
                    } else {
                        next += 1;
                        Some(next - 1)
                    }
                })
                .collect();
            keys.retain(|k| k != &key);
            if keys.is_empty() {
                keys.push("file.name".into());
                touched.push(format!("{label} → file.name"));
            } else {
                touched.push(label);
            }
            changed = columns::patch(&changed, i, &keys, true)?;
            view["order"] = serde_json::to_value(keys).map_err(err)?;
            mappings.insert(i, map);
        }
        let replacement = format!("{}{}", &raw[..raw.len() - source.len()], changed);
        if replacement.len() > 1_048_576 || parse::<Value>(&changed)? != expected {
            return Err("Не удалось сохранить остальные поля YAML или превышен лимит 1 МиБ".into());
        }
        let summary = if touched.is_empty() {
            "Скрытая формула".to_owned()
        } else {
            format!("Убрать столбец · {}", touched.join(", "))
        };
        Ok(RenamePlan {
            remap: Some(PositionChange::FormulaColumns(mappings)),
            path: path.into(),
            rev: rev.clone(),
            original: raw.clone(),
            replacement,
            extra,
            old: format!("{key} = {old}"),
            new: format!("Удалить {key} · {summary}"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn remove_formula_preserves_other_scalars_comments_and_view_order() {
        let tmp = tempfile::tempdir().unwrap();
        let path = "A.base";
        let file = tmp.path().join(path);
        for (definitions, retained) in [
            (
                "formulas:\n  x: '1' # keep\n  y: '2'",
                "formulas:\n  # keep\n  y: '2'",
            ),
            (
                "formulas: {x: '1', y: '2'} # keep",
                "formulas: {y: '2'} # keep",
            ),
            (
                "formulas: {y: '2', x: '1'} # keep",
                "formulas: {y: '2'} # keep",
            ),
        ] {
            let raw=format!("\u{feff}{definitions}\nextra: keep\nviews:\n  - type: table\n    name: A\n    order: [formula.x, formula.y]\n  - type: table\n    name: B\n    order: [formula.x]\n").replace('\n',"\r\n");
            fs::write(&file, &raw).unwrap();
            let v = Vault::open(tmp.path()).unwrap();
            let doc = v.base(path, 0, || false).unwrap();
            let plan = v.plan_base_remove_formula(path, &doc, "x").unwrap();
            assert!(
                plan.preview()
                    .starts_with(&format!("\u{feff}{}", retained.replace('\n', "\r\n")))
            );
            assert!(plan.preview().contains("order: [formula.y]"));
            let parsed: Value = parse(plan.preview().trim_start_matches('\u{feff}')).unwrap();
            assert_eq!(parsed["views"][1]["order"][0], "file.name");
            assert!(plan.fields().iter().any(|f| f == "extra"));
            assert!(v.apply_base_rename(&plan, false).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), raw);
        }
    }

    #[test]
    fn references_are_expressions_not_substrings() {
        for expression in ["formula.x + 1", "formula[\"x\"]"] {
            assert!(check_filter(&Value::String(expression.into()), "formula.x", "test").is_err());
        }
        for expression in ["formula.xy", "\"formula.x\""] {
            assert!(check_filter(&Value::String(expression.into()), "formula.x", "test").is_ok());
        }
    }
}
