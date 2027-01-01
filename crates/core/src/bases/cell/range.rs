use super::*;
mod lists;
mod recovery;
mod typed;
pub use recovery::RangeHistory;

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RangeMode {
    Values,
    RepeatValues,
    TypedValues,
    FillDown,
    FillUp,
    FillRight,
    FillLeft,
    AppendLists,
    ReplaceLists,
    DeleteProperties,
    ToggleCheckbox,
    EditCursor,
}
impl RangeMode {
    pub fn takes_selection_only(self) -> bool {
        matches!(
            self,
            Self::DeleteProperties
                | Self::ToggleCheckbox
                | Self::FillDown
                | Self::FillUp
                | Self::FillRight
                | Self::FillLeft
        )
    }
    fn source_column(self, count: usize) -> Option<usize> {
        match self {
            Self::FillRight => Some(0),
            Self::FillLeft => count.checked_sub(1),
            _ => None,
        }
    }
}

use crate::{Claims, Workspace};
use recovery::{Recovery, Undo};
use std::collections::BTreeSet;

struct RowPatch {
    path: String,
    rev: String,
    next_rev: String,
    original: String,
    next: String,
    review: Vec<serde_json::Value>,
    undo: Vec<Undo>,
}

#[derive(Default)]
pub struct RangeOutcome {
    pub changed: usize,
    pub archived: bool,
    pub unresolved: Vec<String>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasteArea {
    pub source_rows: usize,
    pub source_columns: usize,
    pub rows: Vec<usize>,
    pub row_paths: Vec<String>,
    pub first_column: usize,
    pub column_keys: Vec<String>,
    pub expanded: bool,
}

pub struct RangePlan {
    paste_area: Option<PasteArea>,
    definition: Option<String>,
    owners: std::collections::BTreeMap<String, String>,
    mode: RangeMode,
    recovery: Option<Recovery>,
    base: String,
    revision: String,
    keys: Vec<(String, Option<Format>)>,
    unchanged: Vec<(String, String)>,
    rows: Vec<RowPatch>,
}

fn fill_value(
    fields: &[Field],
    key: &str,
    declared: Option<Format>,
    path: &str,
) -> Result<(String, Option<Format>)> {
    let folded = key.to_lowercase();
    let mut candidates = fields.iter().filter(|f| f.key.to_lowercase() == folded);
    let field = candidates
        .next()
        .filter(|f| f.key == key && !f.read_only && f.format().is_some())
        .ok_or_else(|| format!("Проверьте исходное значение · {path} · {key}"))?;
    if candidates.next().is_some() {
        return Err(format!("Неоднозначное свойство · {key}"));
    }
    editable_value(Some(field), declared).map_err(|e| format!("{path} · {key} · {e}"))
}

fn editable_value(
    field: Option<&Field>,
    declared: Option<Format>,
) -> Result<(String, Option<Format>)> {
    let actual = field.and_then(Field::format);
    if actual.zip(declared).is_some_and(|(a, b)| a != b) {
        return Err("Проверьте назначенный тип свойства".into());
    }
    let values = field.map_or(&[][..], |f| f.values.as_slice());
    let kind = actual.or(declared);
    let text = if kind == Some(Format::List) {
        if values.len() > 128
            || values
                .iter()
                .any(|v| v.kind != properties::Kind::Text || v.text.chars().any(char::is_control))
        {
            return Err("Поддерживаются только однострочные текстовые элементы списка".into());
        }
        serde_json::to_string(&values.iter().map(|v| &v.text).collect::<Vec<_>>())
            .map_err(crate::err)?
    } else {
        values.first().map(|v| v.text.clone()).unwrap_or_default()
    };
    if text.len() > 8192 || text.chars().any(char::is_control) {
        return Err("Для одной ячейки нужна одна строка до 8192 байт".into());
    }
    Ok((text, kind))
}

impl Vault {
    /// Reuse range review, journal and owner checks even for a hidden grouping key.
    pub fn plan_kanban_move(
        &self,
        base: &str,
        doc: &Document,
        row: usize,
        choice: usize,
        workspace: &Workspace,
    ) -> Result<RangePlan> {
        let revision = self.range_revision(base, doc)?;
        let (request, target) = doc.lane_request(base, &revision, row, choice)?;
        let draft = self.read_base_cell(request)?;
        draft.check_closed_note(self)?;
        let declared = workspace.property_type(&draft.key);
        let list = draft.field.as_ref().is_some_and(|field| field.list);
        let (span, token, mode) = if target.is_array() {
            if declared.is_some_and(|kind| kind != Format::List) {
                return Err("Проверьте назначенный тип списка".into());
            }
            let (span, token) = lists::list_patch(
                &draft.note.text,
                &draft.key,
                draft.field.as_ref(),
                &target.to_string(),
                false,
                draft.values_only,
            )?
            .ok_or("Список не изменился")?;
            (span, token, RangeMode::ReplaceLists)
        } else if target.is_null() && list {
            if declared.is_some_and(|kind| kind != Format::List)
                || draft
                    .field
                    .as_ref()
                    .is_some_and(|f| f.values.iter().any(|v| v.kind != properties::Kind::Text))
            {
                return Err("Проверьте типы элементов списка".into());
            }
            let (span, token) = draft.removal(None)?;
            (span, token, RangeMode::DeleteProperties)
        } else {
            match lane_edit(&draft, target, declared)? {
                Some((action, input)) => {
                    let (span, token) = draft.patch(action, &input)?;
                    (span, token, RangeMode::Values)
                }
                None => {
                    let (span, token) = draft.removal(None)?;
                    (span, token, RangeMode::DeleteProperties)
                }
            }
        };
        let mut next = draft.note.text.clone();
        let old = next[span.clone()].to_owned();
        let start = span.start;
        next.replace_range(span, &token);
        if next.len() + draft.note.text.len() > 32 * 1024 * 1024
            || properties::body(&next) != properties::body(&draft.note.text)
        {
            return Err("Проверьте размер и текст заметки".into());
        }
        let next_rev = self.revision(&draft.note.path, draft.note.encoded(&next)?.as_bytes());
        let review = serde_json::json!({"key":draft.key,"before":old,"after":token});
        let undo = Undo {
            key: draft.key.clone(),
            start,
            old,
            length: token.len(),
        };
        Ok(RangePlan {
            paste_area: None,
            definition: doc.origin.is_none().then(|| doc.revision.clone()),
            owners: doc
                .file_revision()
                .is_none()
                .then(|| (base.to_owned(), revision.clone()))
                .into_iter()
                .collect(),
            mode,
            recovery: None,
            base: base.into(),
            revision,
            keys: vec![(draft.key, declared)],
            unchanged: vec![],
            rows: vec![RowPatch {
                path: draft.note.path,
                rev: draft.note.rev,
                next_rev,
                original: draft.note.text,
                next,
                review: vec![review],
                undo: vec![undo],
            }],
        })
    }

    /// Obtain the editable representation from the saved Markdown, never
    /// from a formatted table label or a clipboard export.
    pub fn base_cursor_text(
        &self,
        base: &str,
        doc: &Document,
        row: usize,
        column: usize,
        workspace: &Workspace,
    ) -> Result<CellDraft> {
        let revision = self.range_revision(base, doc)?;
        let draft = self.read_base_cell(doc.range_request(base, &revision, row, column)?)?;
        draft.check_closed_note(self)?;
        let shown = doc
            .table
            .as_ref()
            .map_err(Clone::clone)?
            .rows
            .get(row)
            .and_then(|r| r.cells.get(column))
            .ok_or("Ячейка недоступна")?;
        if draft.exact_cell_text(shown).is_none()
            || workspace
                .property_type(&draft.key)
                .is_some_and(|kind| kind != Format::Text)
        {
            return Err("Выберите текстовое свойство без преобразования значения".into());
        }
        Ok(draft)
    }

    pub fn base_cursor_value(
        &self,
        base: &str,
        doc: &Document,
        row: usize,
        column: usize,
        workspace: &Workspace,
    ) -> Result<(String, String, String, Option<Format>)> {
        let revision = self.range_revision(base, doc)?;
        let draft = self.read_base_cell(doc.range_request(base, &revision, row, column)?)?;
        draft.check_closed_note(self)?;
        let declared = workspace.property_type(&draft.key);
        let (text, kind) = editable_value(draft.field.as_ref(), declared)?;
        Ok((draft.note.path, draft.note.rev, text, kind))
    }

    /// Each row is staged against one snapshot. Applying the YAML patches
    /// in sequence lets later keys see offsets after earlier substitutions.
    pub fn plan_base_range(
        &self,
        base: &str,
        doc: &Document,
        rows: &[usize],
        columns: std::ops::RangeInclusive<usize>,
        tsv: &str,
        workspace: &Workspace,
    ) -> Result<RangePlan> {
        self.plan_base_range_mode(base, doc, rows, columns, tsv, workspace, RangeMode::Values)
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep the document snapshot, target coordinates and edit parameters separate in the Bases API"
    )]
    pub fn plan_base_range_mode(
        &self,
        base: &str,
        doc: &Document,
        rows: &[usize],
        columns: std::ops::RangeInclusive<usize>,
        tsv: &str,
        workspace: &Workspace,
        mode: RangeMode,
    ) -> Result<RangePlan> {
        // Callers without a visible-order snapshot may only write their
        // explicitly supplied rows and columns.
        self.plan_visible_range(base, doc, rows, columns, tsv, workspace, mode, None)
    }

    /// The continuation starts immediately after a single selected cell in
    /// expanded result order. It may cross pages, never collapsed groups.
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep the document snapshot, target coordinates and edit parameters separate in the Bases API"
    )]
    pub fn plan_visible_range(
        &self,
        base: &str,
        doc: &Document,
        rows: &[usize],
        columns: std::ops::RangeInclusive<usize>,
        tsv: &str,
        workspace: &Workspace,
        mode: RangeMode,
        following: Option<&mut dyn Iterator<Item = usize>>,
    ) -> Result<RangePlan> {
        if self.pending_base_range()? {
            return Err("Проверьте прерванную правку диапазона в Bases".into());
        }
        let table = doc.table.as_ref().map_err(Clone::clone)?;
        if rows.is_empty()
            || rows.len() > 128
            || rows.windows(2).any(|p| p[0] >= p[1])
            || columns.is_empty()
            || *columns.end() >= table.headers.len()
        {
            return Err("Выберите от 1 до 128 строк и доступные столбцы".into());
        }
        let revision = self.range_revision(base, doc)?;
        if columns.end() - columns.start() >= 64 {
            return Err("За один раз выберите не более 64 столбцов".into());
        }
        let mut formats = Vec::new();
        let data = if mode == RangeMode::TypedValues {
            let (cells, types) = typed::parse(tsv)?;
            formats = types;
            Some(cells)
        } else if mode == RangeMode::EditCursor {
            if rows.len() != 1
                || columns.start() != columns.end()
                || tsv.len() > 8192
                || tsv.chars().any(char::is_control)
            {
                return Err("Для одной ячейки нужна одна строка до 8192 байт".into());
            }
            Some(vec![vec![tsv.to_owned()]])
        } else if mode.takes_selection_only() {
            if mode == RangeMode::ToggleCheckbox
                && (rows.len() != 1 || columns.start() != columns.end())
            {
                return Err("Выберите один флажок".into());
            }
            if !tsv.is_empty() {
                return Err("Эта операция не принимает данные для вставки".into());
            }
            None
        } else {
            Some(crate::table_edit::parse_properties(tsv)?)
        };
        let mut expanded_rows = Vec::new();
        let mut columns = columns;
        if let (Some(next), Some(cells)) = (following, &data)
            && mode != RangeMode::RepeatValues
            && rows.len() == 1
            && columns.start() == columns.end()
            && (cells.len() > 1 || cells[0].len() > 1)
        {
            let first = *columns.start();
            let end = first + cells[0].len() - 1;
            if end >= table.headers.len() {
                return Err("Для вставки не хватает столбцов справа".into());
            }
            columns = first..=end;
            expanded_rows.push(rows[0]);
            for _ in 1..cells.len() {
                let row = next
                    .next()
                    .ok_or("Для вставки не хватает раскрытых строк ниже")?;
                if row <= *expanded_rows.last().unwrap() || row >= table.rows.len() {
                    return Err("Изменился порядок строк. Обновите таблицу".into());
                }
                expanded_rows.push(row);
            }
        }
        let expanded = !expanded_rows.is_empty();
        let rows = if expanded {
            expanded_rows.as_slice()
        } else {
            rows
        };
        let mut keys = Vec::new();
        let mut unique = BTreeSet::new();
        for col in columns.clone() {
            let key = table
                .note_key(col)
                .ok_or("Выберите только свойства заметок, без формул и файловых столбцов")?;
            if !unique.insert(key.to_lowercase()) {
                return Err("Столбцы ссылаются на одно и то же свойство".into());
            }
            keys.push((key.to_owned(), workspace.property_type(key)));
        }
        if mode == RangeMode::RepeatValues {
            let cells = data.as_ref().ok_or("Нет образца для заполнения")?;
            if rows.len() % cells.len() != 0 || keys.len() % cells[0].len() != 0 {
                return Err("Размеры выделения должны быть кратны размерам образца".into());
            }
        } else if let Some(data) = &data
            && !(data.len() == 1 && data[0].len() == 1)
            && (data.len() != rows.len() || data[0].len() != keys.len())
        {
            return Err(format!(
                "Для выделения {} × {} вставьте одно значение или таблицу такого же размера",
                rows.len(),
                keys.len()
            ));
        }
        if keys.len() * rows.len() > 1024 {
            return Err("За один раз можно изменить до 1024 ячеек".into());
        }
        let mut staged = Vec::new();
        let mut unchanged = Vec::new();
        let mut paths = BTreeSet::new();
        let mut size = 0usize;
        let source = match mode {
            RangeMode::FillDown => rows.first().copied(),
            RangeMode::FillUp => rows.last().copied(),
            _ => None,
        };
        let source_column = mode.source_column(keys.len());
        if source_column.is_some() && keys.len() < 2 {
            return Err("Для заполнения выберите не менее двух столбцов свойств".into());
        }
        let mut values = Vec::new();
        if let Some(row) = source {
            if rows.len() < 2 {
                return Err("Для заполнения выберите не менее двух раскрытых строк".into());
            }
            let draft =
                self.read_base_cell(doc.range_request(base, &revision, row, *columns.start())?)?;
            draft.check_closed_note(self)?;
            let fields = properties::panel_fields(&draft.note.text)?;
            for (key, declared) in &keys {
                values.push(fill_value(&fields, key, *declared, &draft.note.path)?);
            }
            paths.insert(draft.note.path.clone());
            unchanged.push((draft.note.path, draft.note.rev));
        }
        for (i, &row) in rows.iter().enumerate() {
            if Some(row) == source {
                continue;
            }
            let mut draft =
                self.read_base_cell(doc.range_request(base, &revision, row, *columns.start())?)?;
            draft.check_closed_note(self)?;
            let path = draft.note.path.clone();
            if !paths.insert(path.clone()) {
                return Err(format!("Повторная строка · {path}"));
            }
            let original = draft.note.text.clone();
            // Read the edge property once, before staging any edit to this note.
            let across = source_column
                .map(|col| {
                    let (key, declared) = &keys[col];
                    fill_value(&properties::panel_fields(&original)?, key, *declared, &path)
                })
                .transpose()?;
            let mut review = Vec::new();
            let mut undo = Vec::new();
            for (j, (key, expected)) in keys.iter().enumerate() {
                if source_column == Some(j) {
                    continue;
                }
                if let Some((_, kind)) = &across
                    && expected.is_some()
                    && expected != kind
                {
                    return Err(format!(
                        "{path} · {key} · Типы исходного и целевого свойств различаются"
                    ));
                }
                let input = match &data {
                    None => "",
                    // Only a scalar, exact rectangle or an explicitly
                    // requested whole number of tiles passed the checks above.
                    Some(data) => &data[i % data.len()][j % data[0].len()],
                };
                let typed = formats
                    .get(i)
                    .or_else(|| formats.first())
                    .and_then(|row| row.get(j).or_else(|| row.first()))
                    .copied();
                if let Some(kind) = typed
                    && expected.is_some_and(|t| t != kind)
                {
                    return Err(format!(
                        "{path} · {key} · Типы исходного и целевого свойств различаются"
                    ));
                }
                let (input, kind, edit_mode) = match across.as_ref().or_else(|| values.get(j)) {
                    _ if typed.is_some() => (input, typed, RangeMode::Values),
                    Some((text, kind)) => (text.as_str(), *kind, RangeMode::Values),
                    None if mode == RangeMode::RepeatValues => {
                        (input, *expected, RangeMode::Values)
                    }
                    None => (input, *expected, mode),
                };
                let patch = draft
                    .stage(key, kind, input, edit_mode)
                    .map_err(|e| format!("{path} · {key} · {e}"))?;
                if let Some((start, before, after)) = patch {
                    undo.push(Undo {
                        start,
                        old: before.clone(),
                        length: after.len(),
                        key: key.clone(),
                    });
                    let mut change = serde_json::json!({"key":key,"before":before,"after":after});
                    if let Some(format) = typed {
                        change["type"] = serde_json::json!(format);
                    }
                    review.push(change);
                }
            }
            // Re-read the complete staged row. Later YAML edits must not
            // alter the source column or any previously filled destination.
            if mode == RangeMode::TypedValues {
                let fields = properties::panel_fields(&draft.note.text)?;
                let cells = data.as_ref().ok_or("Нет данных")?;
                let r = i % cells.len();
                for (j, (key, declared)) in keys.iter().enumerate() {
                    let col = j % cells[0].len();
                    let (value, kind) = fill_value(&fields, key, *declared, &path)?;
                    if value != cells[r][col] || kind != Some(formats[r][col]) {
                        return Err(format!(
                            "{path} · {key} · Значение или тип изменились при вставке"
                        ));
                    }
                }
            }
            if across.is_some() || !values.is_empty() {
                let fields = properties::panel_fields(&draft.note.text)?;
                for (j, (key, declared)) in keys.iter().enumerate() {
                    let wanted = across.as_ref().unwrap_or_else(|| &values[j]);
                    if &fill_value(&fields, key, *declared, &path)? != wanted {
                        return Err(format!(
                            "{path} · {key} · Значение или тип изменились при заполнении"
                        ));
                    }
                }
            }
            if properties::body(&original) != properties::body(&draft.note.text) {
                return Err("Изменилось тело заметки".into());
            }
            if review.is_empty() {
                unchanged.push((path, draft.note.rev));
                continue;
            }
            size += original.len() + draft.note.text.len();
            if size > 32 * 1024 * 1024 {
                return Err(
                    "Для просмотра выберите меньше заметок (до 32 МиБ с учётом изменений)".into(),
                );
            }
            let next_rev = self.revision(&path, draft.note.encoded(&draft.note.text)?.as_bytes());
            staged.push(RowPatch {
                path,
                rev: draft.note.rev,
                next_rev,
                original,
                next: draft.note.text,
                review,
                undo,
            });
        }
        if staged.is_empty() {
            return Err("Значения не изменились".into());
        }
        // If a fenced Base includes its own host note, write it last so
        // earlier writes can still validate the source revision.
        if doc.file_revision().is_none() {
            staged.sort_by_key(|r| r.path == base)
        }
        let paste_area = data
            .as_ref()
            .filter(|_| mode != RangeMode::EditCursor)
            .map(|cells| PasteArea {
                source_rows: cells.len(),
                source_columns: cells[0].len(),
                rows: rows.to_vec(),
                // Keep display order even when owners are committed last.
                row_paths: rows.iter().map(|&i| table.rows[i].path.clone()).collect(),
                first_column: *columns.start(),
                column_keys: keys.iter().map(|(key, _)| key.clone()).collect(),
                expanded,
            });
        Ok(RangePlan {
            paste_area,
            definition: doc.origin.is_none().then(|| doc.revision.clone()),
            owners: doc
                .file_revision()
                .is_none()
                .then(|| (base.to_owned(), revision.clone()))
                .into_iter()
                .collect(),
            mode,
            recovery: None,
            base: base.into(),
            revision,
            keys,
            unchanged,
            rows: staged,
        })
    }
}

impl CellDraft {
    fn stage(
        &mut self,
        key: &str,
        expected: Option<Format>,
        input: &str,
        mode: RangeMode,
    ) -> Result<Option<(usize, String, String)>> {
        let fields = properties::panel_fields(&self.note.text)?;
        self.values_only = properties::values_only(&fields);
        self.can_remove_property = properties::can_delete_field(&fields, key);
        let mut matching = fields
            .into_iter()
            .filter(|f| f.key.to_lowercase() == key.to_lowercase());
        self.field = matching.next();
        self.key = key.to_owned();
        if matching.next().is_some()
            || self
                .field
                .as_ref()
                .is_some_and(|f| f.key != key || f.read_only)
        {
            return Err("Проверьте регистр и разметку свойства".into());
        }
        let actual = self.field.as_ref().and_then(Field::format);
        if actual.zip(expected).is_some_and(|(a, b)| a != b) {
            return Err("Проверьте назначенный тип свойства".into());
        }
        let kind = actual.or(expected);
        if key.contains('.') && !self.values_only {
            return Err("В заметке нет группы для вложенного свойства".into());
        }
        let (span, token) = if mode == RangeMode::ToggleCheckbox {
            if kind != Some(Format::Boolean) {
                return Err("Выберите логическое свойство".into());
            }
            if let Some(value) = self.field.as_ref().and_then(|f| f.values.first()) {
                let next = if value.text.eq_ignore_ascii_case("true") {
                    "false"
                } else if value.text.eq_ignore_ascii_case("false") {
                    "true"
                } else {
                    return Err("Проверьте значение флажка".into());
                };
                self.patch(Action::Value(0), next)?
            } else {
                self.patch(Action::Add(Format::Boolean), "true")?
            }
        } else if mode == RangeMode::DeleteProperties {
            if self.field.is_none() {
                return Ok(None);
            }
            properties::change(&self.note.text, Action::Delete, key, "")?
        } else if !matches!(mode, RangeMode::Values | RangeMode::EditCursor)
            || kind == Some(Format::List)
        {
            if kind.is_some_and(|k| k != Format::List) {
                return Err("Выберите только списки".into());
            }
            let Some(patch) = lists::list_patch(
                &self.note.text,
                key,
                self.field.as_ref(),
                input,
                mode == RangeMode::AppendLists,
                self.values_only,
            )?
            else {
                return Ok(None);
            };
            patch
        } else {
            let action = if actual.is_some() {
                if self
                    .field
                    .as_ref()
                    .and_then(|f| f.values.first())
                    .is_some_and(|v| v.text == input)
                {
                    return Ok(None);
                }
                Action::Value(0)
            } else {
                Action::Add(expected.unwrap_or(Format::Text))
            };
            self.patch(action, input)?
        };
        let before = self.note.text[span.clone()].to_owned();
        let start = span.start;
        self.note.text.replace_range(span, &token);
        Ok(Some((start, before, token)))
    }
}

impl RangePlan {
    /// Protect each Markdown note on the route to a Base for the whole write.
    pub fn bind_owner(&mut self, path: &str, rev: &str) -> Result<()> {
        if self.recovery.is_some()
            || self.owners.get(path).is_some_and(|r| r != rev)
            || self.selected_notes().any(|(p, r)| p == path && r != rev)
        {
            return Err("Изменилась заметка с блоком базы".into());
        }
        self.owners.insert(path.to_owned(), rev.to_owned());
        self.rows
            .sort_by_key(|r| (r.path == self.base, self.owners.contains_key(&r.path)));
        Ok(())
    }

    pub fn mode(&self) -> Option<RangeMode> {
        self.recovery.is_none().then_some(self.mode)
    }
    pub fn paste_area(&self) -> Option<&PasteArea> {
        self.paste_area.as_ref()
    }
    pub fn fill_source_key(&self) -> Option<&str> {
        let i = self.mode()?.source_column(self.keys.len())?;
        self.keys.get(i).map(|(key, _)| key.as_str())
    }
    pub fn fill_source(&self) -> Option<(&str, &str)> {
        if !matches!(self.mode(), Some(RangeMode::FillDown | RangeMode::FillUp)) {
            return None;
        }
        self.unchanged
            .first()
            .map(|(p, r)| (p.as_str(), r.as_str()))
    }
    pub fn targets(&self) -> impl Iterator<Item = (&str, &str)> {
        self.rows.iter().map(|r| (r.path.as_str(), r.rev.as_str()))
    }
    pub fn selected_notes(&self) -> impl Iterator<Item = (&str, &str)> {
        self.targets()
            .chain(self.unchanged.iter().map(|(p, r)| (p.as_str(), r.as_str())))
    }
    pub fn change_count(&self) -> usize {
        self.rows.iter().map(|r| r.review.len()).sum()
    }
    pub fn changes(&self) -> impl Iterator<Item = (&str, &[serde_json::Value])> {
        self.rows
            .iter()
            .map(|r| (r.path.as_str(), r.review.as_slice()))
    }
    pub fn review(&self) -> serde_json::Value {
        serde_json::json!({"mode":self.mode(),"changeCount":self.change_count(),"targetCount":self.rows.len(),"pasteArea":self.paste_area(),"fillSourceKey":self.fill_source_key(),"fillSource":self.fill_source().map(|(path,revision)|serde_json::json!({"path":path,"revision":revision})),"recovery":self.recovery_info().map(|(_,keep,states)|serde_json::json!({"action":if keep{"keep"}else{"restore"},"states":states})),"base":self.base,"revision":self.revision,"unchanged":self.unchanged,"notes":self.rows.iter().map(|r|serde_json::json!({
            "path":r.path,"revision":r.rev,"changes":r.review
        })).collect::<Vec<_>>()})
    }
    pub fn apply(&self, v: &Vault, workspace: &Workspace) -> Result<RangeOutcome> {
        let _guard = Vault::writer(&v.property_journal()?.join("operation"))?;
        if v.pending_property_rename()?.is_some() {
            return Err("Сначала завершите восстановление свойств".into());
        }
        if let Some(recovery) = &self.recovery {
            return self.recover(v, recovery);
        }
        if v.pending_tag_rename()?.is_some() {
            return Err("Сначала завершите восстановление тегов".into());
        }
        if v.pending_base_range()? {
            return Err("Проверьте прерванную правку диапазона в Bases".into());
        }
        let persisted = v.workspace()?;
        if self.keys.iter().any(|(key, kind)| {
            workspace.property_type(key) != *kind || persisted.property_type(key) != *kind
        }) {
            return Err("Изменились типы свойств".into());
        }
        let mut claims = Claims::new();
        v.claim_notes(
            self.rows
                .iter()
                .map(|r| &r.path)
                .chain(self.unchanged.iter().map(|(p, _)| p))
                .chain(self.owners.keys())
                .collect(),
            &mut claims,
        )?;
        for (path, rev) in self.selected_notes() {
            if v.changed(path, rev) || crate::pair::has_draft(v, path)? {
                return Err(format!("Заметка изменилась или есть черновик · {path}"));
            }
        }
        for row in &self.rows {
            crate::access::writable(&v.checked(&row.path)?)?;
        }
        let mut owners = self.owners.clone();
        for (p, r) in &owners {
            if v.changed(p, r) || crate::pair::has_draft(v, p)? {
                return Err(format!("Проверьте заметку с блоком базы · {p}"));
            }
        }
        let journal = self.write_intent(v)?;
        for (i, row) in self.rows.iter().enumerate() {
            let mut uncertain = false;
            let result = (|| -> Result<()> {
                if v.range_source_changed(&self.base, &self.revision)
                    || owners
                        .iter()
                        .any(|(p, r)| p != &self.base && v.changed(p, r))
                {
                    return Err("База изменилась".into());
                }
                if let Some((path, rev)) = self.fill_source()
                    && (v.changed(path, rev) || crate::pair::has_draft(v, path)?)
                {
                    return Err("Исходная строка изменилась".into());
                }
                let lock = claims.get_mut(&row.path).ok_or("Нет блокировки заметки")?;
                v.save_journaled(&row.path, &row.rev, &row.next, lock, &mut uncertain)?;
                if let Some(rev) = owners.get_mut(&row.path) {
                    rev.clone_from(&row.next_rev);
                }
                Ok(())
            })();
            if let Err(e) = result {
                let mut failed = Vec::new();
                if uncertain {
                    failed.push(row.path.as_str());
                }
                for prior in self.rows[..i].iter().rev() {
                    let Some(lock) = claims.get_mut(&prior.path) else {
                        failed.push(prior.path.as_str());
                        continue;
                    };
                    if v.save_journaled(
                        &prior.path,
                        &prior.next_rev,
                        &prior.original,
                        lock,
                        &mut false,
                    )
                    .is_err()
                    {
                        failed.push(prior.path.as_str());
                    }
                }
                if !failed.is_empty() {
                    return Err(format!(
                        "{e} · Проверьте журнал Bases. Возврат не подтверждён · {}",
                        failed.join(", ")
                    ));
                }
                Self::clear_intent(v, journal)?;
                return Err(format!("{} · {e}", row.path));
            }
        }
        Self::clear_intent(v, journal)?;
        Ok(RangeOutcome {
            changed: self.rows.len(),
            ..Default::default()
        })
    }
}
