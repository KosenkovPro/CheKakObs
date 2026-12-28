use super::*;
mod lists;
mod recovery;
pub use recovery::RangeHistory;

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RangeMode {
    Values,
    AppendLists,
    ReplaceLists,
    DeleteProperties,
    ToggleCheckbox,
    EditCursor,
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

pub struct RangePlan {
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

impl Vault {
    /// Obtain the editable representation from the saved Markdown, never
    /// from a formatted table label or a clipboard export.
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
        let actual = draft.field.as_ref().and_then(Field::format);
        if actual.zip(declared).is_some_and(|(a, b)| a != b) {
            return Err("Проверьте назначенный тип свойства".into());
        }
        let values = draft
            .field
            .as_ref()
            .map_or(&[][..], |f| f.values.as_slice());
        let kind = actual.or(declared);
        let text = if kind == Some(Format::List) {
            if values.len() > 128
                || values.iter().any(|v| {
                    v.kind != properties::Kind::Text || v.text.chars().any(char::is_control)
                })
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
        let data = if mode == RangeMode::EditCursor {
            if rows.len() != 1
                || columns.start() != columns.end()
                || tsv.len() > 8192
                || tsv.chars().any(char::is_control)
            {
                return Err("Для одной ячейки нужна одна строка до 8192 байт".into());
            }
            Some(vec![vec![tsv.to_owned()]])
        } else if matches!(
            mode,
            RangeMode::DeleteProperties | RangeMode::ToggleCheckbox
        ) {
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
        if let Some(data) = &data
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
        for (i, &row) in rows.iter().enumerate() {
            let mut draft =
                self.read_base_cell(doc.range_request(base, &revision, row, *columns.start())?)?;
            draft.check_closed_note(self)?;
            let path = draft.note.path.clone();
            if !paths.insert(path.clone()) {
                return Err(format!("Повторная строка · {path}"));
            }
            let original = draft.note.text.clone();
            let mut review = Vec::new();
            let mut undo = Vec::new();
            for (j, (key, expected)) in keys.iter().enumerate() {
                let input = match &data {
                    None => "",
                    Some(data) if data.len() == 1 && data[0].len() == 1 => &data[0][0],
                    Some(data) => &data[i][j],
                };
                let patch = draft
                    .stage(key, *expected, input, mode)
                    .map_err(|e| format!("{path} · {key} · {e}"))?;
                if let Some((start, before, after)) = patch {
                    undo.push(Undo {
                        start,
                        old: before.clone(),
                        length: after.len(),
                        key: key.clone(),
                    });
                    review.push(serde_json::json!({"key":key,"before":before,"after":after}));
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
        Ok(RangePlan {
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
        let fields = properties::fields(&self.note.text)?;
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
    pub fn targets(&self) -> impl Iterator<Item = (&str, &str)> {
        self.rows.iter().map(|r| (r.path.as_str(), r.rev.as_str()))
    }
    pub fn selected_notes(&self) -> impl Iterator<Item = (&str, &str)> {
        self.targets()
            .chain(self.unchanged.iter().map(|(p, r)| (p.as_str(), r.as_str())))
    }
    pub fn changes(&self) -> impl Iterator<Item = (&str, &[serde_json::Value])> {
        self.rows
            .iter()
            .map(|r| (r.path.as_str(), r.review.as_slice()))
    }
    pub fn review(&self) -> serde_json::Value {
        serde_json::json!({"mode":self.mode(),"recovery":self.recovery_info().map(|(_,keep,states)|serde_json::json!({"action":if keep{"keep"}else{"restore"},"states":states})),"base":self.base,"revision":self.revision,"unchanged":self.unchanged,"notes":self.rows.iter().map(|r|serde_json::json!({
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
            let result = (|| -> Result<()> {
                if v.range_source_changed(&self.base, &self.revision)
                    || owners
                        .iter()
                        .any(|(p, r)| p != &self.base && v.changed(p, r))
                {
                    return Err("База изменилась".into());
                }
                let lock = claims.get_mut(&row.path).ok_or("Нет блокировки заметки")?;
                v.save_claimed(&row.path, &row.rev, &row.next, lock)?;
                if let Some(rev) = owners.get_mut(&row.path) {
                    rev.clone_from(&row.next_rev);
                }
                Ok(())
            })();
            if let Err(e) = result {
                let mut failed = Vec::new();
                for prior in self.rows[..i].iter().rev() {
                    let Some(lock) = claims.get_mut(&prior.path) else {
                        failed.push(prior.path.as_str());
                        continue;
                    };
                    if v.save_claimed(&prior.path, &prior.next_rev, &prior.original, lock)
                        .is_err()
                    {
                        failed.push(prior.path.as_str());
                    }
                }
                if !failed.is_empty() {
                    return Err(format!(
                        "{e} · Не удалось вернуть исходные версии · {}",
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
