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
        Self::formula_update(path, doc, name, expression, create, show, rev, index)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Keep the document snapshot, target coordinates and edit parameters separate in the Bases API"
    )]
    fn formula_update(
        path: &str,
        doc: &Document,
        name: &str,
        expression: &str,
        create: bool,
        show: bool,
        rev: &str,
        index: &usize,
    ) -> Result<RenamePlan> {
        let raw = &doc.source;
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
        let mut order = if show || doc.origin.is_some() {
            doc.columns_at(index)?.order
        } else {
            Vec::new()
        };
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
            rev: rev.to_owned(),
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

#[derive(Clone, Copy)]
pub enum FormulaChange<'a> {
    Create(&'a str),
    Edit(&'a str),
    Rename(&'a str),
    Remove,
}

/// An embedded definition update is bound to the exact chain of Markdown revisions.
pub struct EmbeddedEdit {
    plan: RenamePlan,
    route: Vec<(String, String)>,
    note: Option<String>,
    previous_rows: Option<Vec<String>>,
}

impl EmbeddedEdit {
    pub fn path(&self) -> &str {
        &self.plan.path
    }
    pub fn revision(&self) -> &str {
        &self.plan.rev
    }
    pub fn link_check(&self) -> Option<BaseLinkCheck> {
        if self.note.is_some() {
            return None;
        }
        self.plan.link_check()
    }
    pub fn review(&self) -> &RenamePlan {
        &self.plan
    }
    /// Re-evaluate the selected and dependent views in the embedded reader's context.
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep the document snapshot, target coordinates and edit parameters separate in the Bases API"
    )]
    pub fn preview_definition(
        &self,
        v: &Vault,
        index: usize,
        shared: Option<&str>,
        selected_path: Option<&str>,
        column: &str,
        mut inspect: impl FnMut(&super::super::Table),
        cancelled: impl Fn() -> bool,
    ) -> Result<String> {
        let (origin, _) = self.route.last().ok_or("Нет заметки с блоком")?;
        let source = self.plan.preview();
        let root: Definition = parse(source.trim_start_matches('\u{feff}'))?;
        if index >= root.views.len() {
            return Err("Нет выбранного представления".into());
        }
        let changed = || {
            self.route.iter().any(|(path, rev)| v.changed(path, rev))
                || self.note.is_none() && v.base_changed(self.path(), self.revision())
        };
        if changed() {
            return Err("Обновите блок и заметку".into());
        }
        let mut lines = Vec::new();
        for (i, view) in root.views.iter().enumerate() {
            let affected = match &self.plan.remap {
                Some(PositionChange::Filters { common, .. }) => *common,
                Some(PositionChange::FormulaViews(indices)) => indices.contains(&i),
                Some(PositionChange::FormulaColumns(mappings)) => mappings.contains_key(&i),
                _ => shared.is_some_and(|name| summaries::uses(view, name)),
            };
            if i != index && !affected {
                continue;
            }
            if cancelled() {
                return Err("Отменено".into());
            }
            let title = view["name"].as_str().unwrap_or("Без названия");
            let table = v
                .source_in(source.to_owned(), i, Some(origin), &cancelled)
                .and_then(|d| d.table)
                .map_err(|e| format!("Представление {} · {title} · {e}", i + 1))?;
            lines.push(format!(
                "{} · {title} · строк {} · итогов {}",
                i + 1,
                table.rows.len(),
                table.summaries.len()
            ));
            if table.random_sample.is_some() {
                lines.push(
                    "random() · При загрузке значения и состав строк могут измениться".into(),
                );
            }
            if table.skipped + table.incomplete_yaml + table.incomplete_backlinks > 0 {
                lines.push(format!(
                    "Пропущено {} · неполный YAML {} · неполные обратные ссылки {}",
                    table.skipped, table.incomplete_yaml, table.incomplete_backlinks
                ));
            }
            if i == index {
                inspect(&table);
            }
            if let Some(PositionChange::Width(col)) = &self.plan.remap {
                if table.column_key(*col) != Some(column) {
                    return Err("Столбец изменился".into());
                }
                let width = table.widths.get(*col).ok_or("Нет ширины столбца")?;
                lines.push(format!("{column} · {width} px"));
                for row in table.rows.iter().take(3) {
                    if let Some(value) = row.cells.get(*col) {
                        lines.push(value.chars().take(128).collect());
                    }
                }
                continue;
            }
            if let Some(previous) = &self.previous_rows {
                if i != index {
                    continue;
                }
                let before: std::collections::BTreeSet<_> =
                    previous.iter().map(String::as_str).collect();
                let after: std::collections::BTreeSet<_> =
                    table.rows.iter().map(|r| r.path.as_str()).collect();
                lines.push(format!("Строк до изменения · {}", previous.len()));
                for (title, source, other) in [
                    ("Появятся", &after, &before),
                    ("Исчезнут из представления", &before, &after),
                ] {
                    let paths = source.difference(other);
                    lines.push(format!("{title} · {}", paths.clone().count()));
                    for path in paths.take(5) {
                        lines.push(format!("  {path}"));
                    }
                }
            }
            if matches!(
                self.plan.remap,
                Some(
                    PositionChange::Filters { .. }
                        | PositionChange::Columns(..)
                        | PositionChange::Titles
                        | PositionChange::Rename
                        | PositionChange::AssignedName
                        | PositionChange::Remove { .. }
                        | PositionChange::Views { .. }
                        | PositionChange::Added
                        | PositionChange::Sort(_)
                        | PositionChange::FirstPage(_)
                )
            ) {
                if let Some(label) = &table.group_label {
                    let mut groups = 0;
                    let mut start = 0;
                    while start < table.rows.len() {
                        if cancelled() {
                            return Err("Отменено".into());
                        }
                        let range = table.group_range(start).ok_or("Нет границ группы")?;
                        if range.end <= start {
                            return Err("Неверные границы группы".into());
                        }
                        if groups < 5 {
                            let name = table.rows[start]
                                .group
                                .as_deref()
                                .filter(|s| !s.is_empty())
                                .unwrap_or("Без значения");
                            lines.push(format!(
                                "{} · {} · строк {}",
                                label,
                                name.chars().take(128).collect::<String>(),
                                range.len()
                            ));
                        }
                        start = range.end;
                        groups += 1;
                    }
                    lines.push(format!("Всего групп · {groups}"));
                }
                lines.push(table.headers.join(" · "));
                for row in table.rows.iter().take(3) {
                    lines.push(format!(
                        "{} · {}",
                        row.path,
                        row.cells
                            .iter()
                            .map(|s| s.chars().take(80).collect::<String>())
                            .collect::<Vec<_>>()
                            .join(" · ")
                    ));
                }
                continue;
            }
            if i == index
                && let Some(col) =
                    (0..table.headers.len()).find(|&c| table.column_key(c) == Some(column))
            {
                if matches!(self.plan.remap, Some(PositionChange::FormulaViews(_))) {
                    let chosen =
                        selected_path.and_then(|path| table.rows.iter().find(|r| r.path == path));
                    if let Some(path) = selected_path
                        && chosen.is_none()
                    {
                        lines.push(format!("{path} · нет в результате"));
                    }
                    for row in chosen
                        .into_iter()
                        .chain(
                            table
                                .rows
                                .iter()
                                .filter(|r| Some(r.path.as_str()) != selected_path),
                        )
                        .take(3)
                    {
                        let value = row.cells.get(col).ok_or("Нет значения формулы")?;
                        let sample = value.chars().take(512).collect::<String>();
                        let suffix = if sample.len() < value.len() {
                            "…"
                        } else {
                            ""
                        };
                        lines.push(format!("{} · {sample}{suffix}", row.path));
                    }
                    continue;
                }
                for (start, values) in table.summaries.iter().take(3) {
                    if let Some(value) = values.get(col).filter(|s| !s.is_empty()) {
                        let group = table
                            .rows
                            .get(*start)
                            .and_then(|r| r.group.as_deref())
                            .unwrap_or(column);
                        lines.push(format!(
                            "{} · {}",
                            group.chars().take(128).collect::<String>(),
                            value.chars().take(512).collect::<String>()
                        ));
                    }
                }
            }
        }
        if cancelled() || changed() {
            return Err("Обновите блок и заметку".into());
        }
        Ok(lines.join("\n"))
    }

    pub fn apply(&self, v: &Vault, reviewed: bool) -> Result<()> {
        if !reviewed {
            return Err("Проверьте определение и дополнительные поля".into());
        }
        let mut claims = crate::Claims::new();
        v.claim_notes(self.route.iter().map(|(p, _)| p).collect(), &mut claims)?;
        for (path, rev) in &self.route {
            if v.changed(path, rev) || crate::pair::has_draft(v, path)? {
                return Err(format!("Обновите заметку · {path}"));
            }
        }
        if let Some(text) = &self.note {
            let lock = claims
                .get_mut(self.path())
                .ok_or("Нет блокировки заметки")?;
            v.save_claimed(self.path(), self.revision(), text, lock)
                .map(|_| ())
        } else {
            v.apply_base_rename(&self.plan, true)
        }
    }
}

impl Vault {
    pub fn plan_embedded_formula(
        &self,
        path: &str,
        doc: &Document,
        index: usize,
        name: &str,
        change: FormulaChange<'_>,
        route: &[(String, String)],
    ) -> Result<EmbeddedEdit> {
        if doc.revision != super::super::position_revision(&doc.source, index)
            || doc.table.is_err()
            || index >= doc.views.len()
            || doc.origin.as_ref().is_some_and(|(_, i)| *i != index)
        {
            return Err("Обновите представление базы".into());
        }
        self.plan_embedded_definition(path, doc, route, |target, revision| match change {
            FormulaChange::Create(expression) | FormulaChange::Edit(expression) => {
                if expression.len() > 8192 || expression.chars().any(char::is_control) {
                    return Err("Введите одну строку до 8192 байт".into());
                }
                let create = matches!(change, FormulaChange::Create(_));
                Self::formula_update(
                    target, doc, name, expression, create, create, revision, &index,
                )
            }
            FormulaChange::Rename(new) => {
                Self::rename_formula_update(target, doc, name, new, revision)
            }
            FormulaChange::Remove => Self::remove_formula_update(target, doc, name, revision),
        })
    }

    pub(super) fn plan_embedded_definition(
        &self,
        path: &str,
        doc: &Document,
        route: &[(String, String)],
        build: impl FnOnce(&str, &String) -> Result<RenamePlan>,
    ) -> Result<EmbeddedEdit> {
        let (origin, revision) = route.last().ok_or("Нет заметки с блоком")?;
        let (plan, note) = if let Some((rev, _)) = &doc.origin {
            if self.base_changed(path, rev) {
                return Err("Обновите файл базы".into());
            }
            if !self.is_base(path) || self.revision(path, doc.source.as_bytes()) != *rev {
                return Err("Обновите файл базы".into());
            }
            (build(path, rev)?, None)
        } else {
            let note = self.read(origin)?;
            if &note.rev != revision {
                return Err("Обновите заметку с блоком".into());
            }
            let mut blocks = Vec::new();
            let _ = crate::references::scan_code(&note.text, Some(&mut blocks));
            let mut matches = blocks
                .iter()
                .filter(|b| b.language == "base" && b.text == doc.source);
            let block = matches.next().ok_or("Блок базы изменился")?;
            if matches.next().is_some() {
                return Err("В заметке несколько одинаковых блоков базы".into());
            }
            let start: usize = note
                .text
                .split_inclusive('\n')
                .take(block.content_start)
                .map(str::len)
                .sum();
            let end = start + doc.source.len();
            if note.text.get(start..end) != Some(doc.source.as_str())
                || !doc.source.ends_with('\n')
                || block.end != block.content_start + doc.source.lines().count() + 1
            {
                return Err("Нужен закрытый блок базы без изменения отступов".into());
            }
            let plan = build(origin, revision)?;
            if !plan.preview().ends_with('\n') {
                return Err("Невозможно сохранить границу блока".into());
            }
            let mut next = note.text.clone();
            next.replace_range(start..end, plan.preview());
            let mut after = Vec::new();
            let _ = crate::references::scan_code(&next, Some(&mut after));
            if after.len() != blocks.len()
                || !after.iter().any(|b| {
                    b.start == block.start
                        && b.end == block.content_start + plan.preview().lines().count() + 1
                        && b.language == "base"
                        && b.text == plan.preview()
                })
            {
                return Err("Изменились границы блока базы".into());
            }
            note.encoded(&next)?;
            (plan, Some(next))
        };
        let previous_rows = if matches!(plan.remap, Some(PositionChange::Filters { .. })) {
            Some(
                doc.table
                    .as_ref()
                    .map_err(Clone::clone)?
                    .rows
                    .iter()
                    .map(|r| r.path.clone())
                    .collect(),
            )
        } else {
            None
        };
        Ok(EmbeddedEdit {
            previous_rows,
            plan,
            note,
            route: route.to_vec(),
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
        Self::remove_formula_update(path, doc, name, rev)
    }

    pub(super) fn remove_formula_update(
        path: &str,
        doc: &Document,
        name: &str,
        rev: &str,
    ) -> Result<RenamePlan> {
        let raw = &doc.source;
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
            rev: rev.to_owned(),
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
