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
        Ok(RenamePlan {
            remap: None,
            path: path.into(),
            rev: rev.clone(),
            original: raw.clone(),
            replacement,
            extra,
            old: previous.map_or_else(
                || "Новая формула".to_owned(),
                |old| format!("{key} = {old}"),
            ),
            new: format!("{key} = {expression}{suffix}"),
        })
    }
}
