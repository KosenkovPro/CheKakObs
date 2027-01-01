use super::*;
mod range;
use crate::{
    Note,
    properties::{Action, Field, Format},
};
pub use range::{PasteArea, RangeHistory, RangeMode, RangeOutcome, RangePlan};

impl Table {
    pub fn note_key(&self, column: usize) -> Option<&str> {
        Self::editable_property(self.column_key(column)?)
    }

    pub fn kanban_key(&self) -> Option<&str> {
        if !self.kanban {
            return None;
        }
        Self::editable_property(self.group_property.as_deref()?)
    }

    fn editable_property(column: &str) -> Option<&str> {
        let key = super::property_name(column)?;
        if !key.contains('.') {
            return Self::editable_key(key);
        }
        (column.starts_with("note.")
            && key.len() <= 1024
            && key.matches('.').count() <= 16
            && key
                .split('.')
                .all(|part| Self::editable_key(part).is_some()))
        .then_some(key)
    }

    fn editable_key(name: &str) -> Option<&str> {
        (!name.is_empty()
            && name.trim() == name
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || " _-".contains(c)))
        .then_some(name)
    }
}

pub struct CellDraft {
    pub note: Note,
    pub key: String,
    pub field: Option<Field>,
    pub values_only: bool,
    pub can_remove_property: bool,
    base: String,
    revision: String,
}
impl CellDraft {
    fn scalar_text(&self) -> Option<&str> {
        let field = self.field.as_ref()?;
        let [value] = field.values.as_slice() else {
            return None;
        };
        (field.key == self.key
            && !field.read_only
            && !field.list
            && value.kind == properties::Kind::Text
            && !value.text.contains(['\n', '\r', '\0']))
        .then_some(value.text.as_str())
    }

    pub fn exact_cell_text(&self, shown: &str) -> Option<&str> {
        self.scalar_text().filter(|text| *text == shown)
    }

    /// Only offer a left-to-right replacement when the selected occurrence
    /// belongs to the non-overlapping set that will actually be replaced.
    pub fn text_repetitions(&self, span: std::ops::Range<usize>) -> Option<usize> {
        let text = self.scalar_text()?;
        let needle = text.get(span.clone()).filter(|s| !s.is_empty())?;
        let mut selected = false;
        let mut count = 0;
        for (start, _) in text.match_indices(needle) {
            selected |= start == span.start;
            count += 1;
        }
        selected.then_some(count)
    }

    pub fn repeated_text_value(
        &self,
        span: std::ops::Range<usize>,
        edited: &str,
    ) -> Result<String> {
        let count = self
            .text_repetitions(span.clone())
            .ok_or("Недоступное или пересекающееся совпадение")?;
        let text = self.scalar_text().ok_or("Нет текстового свойства")?;
        let replacement = edited
            .strip_prefix(&text[..span.start])
            .and_then(|tail| tail.strip_suffix(&text[span.end..]))
            .filter(|s| !s.contains(['\n', '\r', '\0']))
            .ok_or("Для замены всех повторов измените только выделенный фрагмент")?;
        let needle = &text[span];
        let kept = text.len() - count * needle.len();
        if kept.saturating_add(count.saturating_mul(replacement.len())) > properties::MAX_HEADER {
            return Err("Результат замены слишком велик для YAML".into());
        }
        Ok(text.replace(needle, replacement))
    }

    pub fn check_closed_note(&self, v: &Vault) -> Result<()> {
        if crate::pair::has_draft(v, &self.note.path)? {
            return Err("Для заметки есть черновик. Проверьте его перед правкой ячейки".into());
        }
        Ok(())
    }
    pub fn verify(&self, v: &Vault) -> Result<()> {
        if v.base_changed(&self.base, &self.revision) || v.changed(&self.note.path, &self.note.rev)
        {
            return Err(
                "Конфликт · база или заметка изменилась. Скопируйте ввод и обновите представление"
                    .into(),
            );
        }
        Ok(())
    }
    pub fn removal(&self, index: Option<usize>) -> Result<(std::ops::Range<usize>, String)> {
        let field = self
            .field
            .as_ref()
            .filter(|f| f.key == self.key && !f.read_only)
            .ok_or("Нет доступного свойства")?;
        if index.is_some_and(|i| !field.list || i >= field.values.len()) {
            return Err("Нет выбранного элемента списка".into());
        }
        properties::removal(&self.note.text, &self.key, index)
    }
    pub fn patch(&self, action: Action, input: &str) -> Result<(std::ops::Range<usize>, String)> {
        match (&self.field, action) {
            (None, Action::Add(_)) => {}
            (Some(f), Action::Add(_)) if !f.list && f.values.is_empty() => {}
            (Some(f), Action::Value(i)) if i < f.values.len() => {}
            (Some(f), Action::Append) if f.list || f.values.is_empty() => {}
            _ => return Err("Недоступная правка ячейки".into()),
        }
        let text = &self.note.text;
        let (span, token) = match (&self.field, action) {
            (Some(_), Action::Add(kind)) => properties::fill_blank(text, &self.key, kind, input)?,
            _ => properties::change(text, action, &self.key, input)?,
        };
        if text[span.clone()] == token {
            return Err("Значение не изменилось".into());
        }
        let mut next = text.clone();
        next.replace_range(span.clone(), &token);
        let fields = properties::panel_fields(&next)?;
        let result = fields
            .iter()
            .find(|f| f.key == self.key)
            .ok_or("Свойство не найдено после правки")?;
        let pos = match action {
            Action::Value(i) => i,
            Action::Append => self.field.as_ref().unwrap().values.len(),
            Action::Add(Format::List)
                if input.is_empty() && result.list && result.values.is_empty() =>
            {
                return Ok((span, token));
            }
            _ => 0,
        };
        if properties::body(text) != properties::body(&next)
            || result.values.get(pos).is_none_or(|v| v.text != input)
        {
            return Err("Невозможно сохранить точное значение свойства".into());
        }
        Ok((span, token))
    }
}
/// Keep only the requested cell and shared row hashes while reading a note.
pub struct CellRequest {
    base: String,
    revision: String,
    path: String,
    key: String,
    watch: std::sync::Arc<RowWatch>,
}
impl Document {
    pub fn cell_request(&self, base: &str, row: usize, column: usize) -> Result<CellRequest> {
        let revision = self.file_revision().ok_or("Откройте файл базы")?;
        self.range_request(base, revision, row, column)
    }
    pub fn kanban_request(
        &self,
        base: &str,
        row: usize,
        target: usize,
    ) -> Result<(CellRequest, Value)> {
        let revision = self.file_revision().ok_or("Откройте файл базы")?;
        let request = self.lane_request(base, revision, row, target)?;
        if request.1.is_array() {
            return Err("Для списка откройте просмотр правки диапазона".into());
        }
        Ok(request)
    }
    fn lane_request(
        &self,
        base: &str,
        revision: &str,
        row: usize,
        target: usize,
    ) -> Result<(CellRequest, Value)> {
        let table = self.table.as_ref().map_err(Clone::clone)?;
        let key = table
            .kanban_key()
            .ok_or("Колонка доступна только для чтения")?;
        let source = table
            .row_group_choice(row)
            .ok_or("Исходная группа недоступна")?;
        if source == target {
            return Err("Карточка уже в этой колонке".into());
        }
        let value = self.lane_value(target)?;
        if value.is_object() {
            return Err("Для переноса выберите простое значение свойства".into());
        }
        Ok((
            self.property_request(base, revision, row, key)?,
            value.clone(),
        ))
    }
    fn range_request(
        &self,
        base: &str,
        revision: &str,
        row: usize,
        column: usize,
    ) -> Result<CellRequest> {
        let table = self.table.as_ref().map_err(Clone::clone)?;
        let key = table
            .note_key(column)
            .ok_or("Вычисляемое поле доступно только для чтения")?;
        self.property_request(base, revision, row, key)
    }
    fn property_request(
        &self,
        base: &str,
        revision: &str,
        row: usize,
        key: &str,
    ) -> Result<CellRequest> {
        let table = self.table.as_ref().map_err(Clone::clone)?;
        let item = table.rows.get(row).ok_or("Строка недоступна")?;
        Ok(CellRequest {
            base: base.into(),
            revision: revision.into(),
            path: item.path.clone(),
            key: key.into(),
            watch: self.rows_watch.clone(),
        })
    }
}
impl Vault {
    pub(super) fn range_source_changed(&self, path: &str, revision: &str) -> bool {
        if self.contains_note(path) {
            self.changed(path, revision)
        } else {
            self.base_changed(path, revision)
        }
    }
    pub(super) fn range_revision(&self, path: &str, doc: &Document) -> Result<String> {
        if let Some(rev) = doc.file_revision() {
            if !self.is_base(path) {
                return Err("Проверьте файл базы".into());
            }
            return Ok(rev.into());
        }
        let note = self.read(path)?;
        if !live_bases(&note.text)
            .iter()
            .any(|b| matches!(b.bind(path),Embed::Block{source,..} if source.as_ref()==doc.source))
        {
            return Err("Определение базы изменилось. Обновите заметку".into());
        }
        Ok(note.rev)
    }
    pub fn base_cell(
        &self,
        base: &str,
        doc: &Document,
        row: usize,
        column: usize,
    ) -> Result<CellDraft> {
        self.read_base_cell(doc.cell_request(base, row, column)?)
    }
    pub fn read_base_cell(&self, request: CellRequest) -> Result<CellDraft> {
        let CellRequest {
            base,
            revision,
            path,
            key,
            watch,
        } = request;
        if self.range_source_changed(&base, &revision) {
            return Err("База изменилась. Обновите представление".into());
        }
        let path = path.as_str();
        if !self.contains_note(path) {
            return Err("Выберите Markdown-заметку".into());
        }
        let note = self.read(path)?;
        if !watch.matches_row(self, path) || self.changed(path, &note.rev) {
            return Err("Свойства заметки изменились. Обновите базу".into());
        }
        let fields = properties::panel_fields(&note.text)?;
        let values_only = properties::values_only(&fields);
        let can_remove_property = properties::can_delete_field(&fields, &key);
        if let Some((parent, _)) = key.rsplit_once('.') {
            let prefix = format!("{parent}.");
            if !values_only || !fields.iter().any(|f| f.key.starts_with(&prefix)) {
                return Err("В заметке нет группы для вложенного свойства".into());
            }
        }
        let field = fields.into_iter().find(|f| {
            f.key.eq_ignore_ascii_case(&key) || f.key.to_lowercase() == key.to_lowercase()
        });
        if let Some(f) = &field
            && (f.key != key || f.read_only)
        {
            return Err("Проверьте регистр ключа и разметку свойства в исходнике".into());
        }
        Ok(CellDraft {
            note,
            key,
            field,
            values_only,
            can_remove_property,
            base,
            revision,
        })
    }
}
