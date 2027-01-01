//! A range journal stores one reversible span per property. Compose the
//! existing YAML token edits and retain the smallest enclosing source span.
use super::*;

pub(super) fn list_patch(
    src: &str,
    key: &str,
    field: Option<&Field>,
    input: &str,
    append: bool,
    values_only: bool,
) -> Result<Option<(std::ops::Range<usize>, String)>> {
    let trimmed = input.trim();
    let items = if append
        && !trimmed.is_empty()
        && (!trimmed.starts_with('[') || trimmed.starts_with("[[") && trimmed.ends_with("]]"))
    {
        vec![input.to_owned()]
    } else {
        serde_json::from_str::<Vec<String>>(input)
            .map_err(|_| "Для списка нужен JSON-массив строк, например [\"один\",\"два\"]")?
    };
    if items.iter().any(|s| s.chars().any(char::is_control)) {
        return Err("Элементы списка должны быть однострочными".into());
    }
    if append && items.is_empty() {
        return Err("Нет элементов для добавления".into());
    }
    let old = field.map_or(&[][..], |f| f.values.as_slice());
    let existing = field.is_some_and(|f| f.list);
    if field.is_some_and(|f| f.read_only || (!f.list && !f.values.is_empty())) {
        return Err("Свойство не является редактируемым списком".into());
    }
    if items.len() > 128 || old.len() > 128 || append && items.len() + old.len() > 128 {
        return Err("В списке допускается до 128 элементов для массовой правки".into());
    }
    if !append && old.iter().any(|v| v.kind != properties::Kind::Text) {
        return Err("Замена поддерживает только текстовые списки".into());
    }
    // Existing fields can be edited in the header alone. Repeated changes
    // must not copy a large Markdown body once for each list element.
    let src = if field.is_some() {
        &src[..src.len() - properties::body(src).len()]
    } else {
        src
    };
    let mut next = src.to_owned();
    if values_only && existing && !append && items.len() == old.len() {
        if old
            .iter()
            .zip(&items)
            .all(|(value, item)| value.text == *item)
        {
            return Ok(None);
        }
        // Keep the journal entry inside this list, even for block sequences
        // with comments between the tokens.
        let start = old.first().ok_or("Пустой список")?.span.start;
        let end = old.last().ok_or("Пустой список")?.span.end;
        let suffix = src.len() - end;
        properties::replace_leaf_list(&mut next, key, &items)?;
        let stop = next
            .len()
            .checked_sub(suffix)
            .ok_or("Неверная граница списка")?;
        let token = next.get(start..stop).ok_or("Неверная граница списка")?;
        if next[..start] != src[..start] || next[stop..] != src[end..] {
            return Err("Изменения за границами списка".into());
        }
        return Ok(Some((start..end, token.to_owned())));
    }
    let mut start = src.len();
    let mut tail = src.len();
    let mut apply = |s: &mut String, (span, value): (std::ops::Range<usize>, String)| {
        start = start.min(span.start);
        tail = tail.min(s.len() - span.end);
        s.replace_range(span, &value);
    };
    if !existing {
        let patch = if field.is_none() {
            properties::change_staged(&next, Action::Add(Format::List), key, "", &items)?
        } else {
            properties::fill_blank(&next, key, Format::List, "")?
        };
        apply(&mut next, patch);
    }
    if existing && !append {
        for (i, (value, input)) in old.iter().zip(&items).enumerate() {
            if value.text != *input {
                let patch = properties::edit(&next, key, i, input)?;
                apply(&mut next, patch);
            }
        }
        for i in (items.len()..old.len()).rev() {
            let patch = properties::removal(&next, key, Some(i))?;
            apply(&mut next, patch);
        }
    }
    let skip = if append {
        0
    } else {
        old.len().min(items.len())
    };
    if field.is_some() && skip < items.len() {
        let patch = properties::change_staged(&next, Action::Append, key, "", &items[skip..])?;
        apply(&mut next, patch);
    }
    if src == next {
        return Ok(None);
    }
    let result = properties::panel_fields(&next)?
        .into_iter()
        .find(|f| f.key == key && f.list && !f.read_only)
        .ok_or("Список не распознан после правки")?;
    let keep = if append { old.len() } else { 0 };
    if properties::body(src) != properties::body(&next)
        || result.values.len() != keep + items.len()
        || old
            .iter()
            .take(keep)
            .zip(&result.values)
            .any(|(a, b)| a.kind != b.kind || a.text != b.text)
        || result.values[keep..]
            .iter()
            .zip(&items)
            .any(|(a, b)| a.text != *b || a.kind != properties::Kind::Text)
    {
        return Err("Не удалось сохранить точные значения списка".into());
    }
    Ok(Some((
        start..src.len() - tail,
        next[start..next.len() - tail].to_owned(),
    )))
}

impl Vault {
    /// Preserve item boundaries instead of trying to split rendered text.
    pub fn clipboard_base_lists(
        &self,
        base: &str,
        doc: &Document,
        rows: &[usize],
        columns: std::ops::RangeInclusive<usize>,
    ) -> Result<String> {
        let revision = self.range_revision(base, doc)?;
        let table = doc.table.as_ref().map_err(Clone::clone)?;
        if rows.is_empty()
            || rows.len() > 128
            || rows.windows(2).any(|p| p[0] >= p[1])
            || columns.is_empty()
            || *columns.end() >= table.headers.len()
            || columns.clone().count() > 64
            || rows.len() * columns.clone().count() > 1024
        {
            return Err("Выберите до 128 строк и 1024 ячеек".into());
        }
        let mut output = String::new();
        let single = rows.len() == 1 && columns.start() == columns.end();
        for (i, &row) in rows.iter().enumerate() {
            let draft =
                self.read_base_cell(doc.range_request(base, &revision, row, *columns.start())?)?;
            let fields = properties::panel_fields(&draft.note.text)?;
            if i != 0 {
                output.push_str("\r\n")
            }
            for (j, col) in columns.clone().enumerate() {
                let key = table.note_key(col).ok_or("Выберите столбцы списков")?;
                let field = fields
                    .iter()
                    .find(|f| f.key == key && f.list && !f.read_only)
                    .ok_or_else(|| format!("Требуется список · {} · {key}", draft.note.path))?;
                if field.values.len() > 128
                    || field.values.iter().any(|v| {
                        v.kind != properties::Kind::Text || v.text.chars().any(char::is_control)
                    })
                {
                    return Err("Выберите списки до 128 однострочных текстовых элементов".into());
                }
                let items = field.values.iter().map(|v| &v.text).collect::<Vec<_>>();
                let json = serde_json::to_string(&items).map_err(crate::err)?;
                if json.len() > 8192 {
                    return Err("Список превышает 8192 байта".into());
                }
                if j != 0 {
                    output.push('\t')
                }
                if single {
                    output.push_str(&json)
                } else {
                    output.push('"');
                    output.push_str(&json.replace('"', "\"\""));
                    output.push('"');
                }
                if output.len() > 4 * 1024 * 1024 {
                    return Err("Выделение превышает 4 МиБ".into());
                }
            }
        }
        Ok(output)
    }
}
