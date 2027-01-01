//! Tab-separated JSON cells for explicit typed copy and paste.
//! No path, formula, YAML syntax or destination key comes from the clipboard.
type CellMatrix = (Vec<Vec<String>>, Vec<Vec<Format>>);

use super::*;
use serde::{Deserialize, Serialize};

const LIMIT: usize = 4 * 1024 * 1024;
const INVALID: &str = "Скопируйте значения вместе с типами свойств";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cell {
    #[serde(rename = "type")]
    kind: Format,
    value: Payload,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Payload {
    Scalar(String),
    List(Vec<String>),
}

pub(super) fn parse(text: &str) -> Result<CellMatrix> {
    if text.is_empty() || text.len() > LIMIT {
        return Err(INVALID.into());
    }
    let mut values: Vec<Vec<String>> = Vec::new();
    let mut formats = Vec::new();
    for line in text.lines() {
        let mut row = Vec::new();
        let mut types = Vec::new();
        for token in line.split('\t') {
            if row.len() >= 64 || values.len() >= 128 || (values.len() + 1) * (row.len() + 1) > 1024
            {
                return Err("Выберите до 128 строк, 64 столбцов и 1024 ячеек".into());
            }
            if token.len() > 65536 || !token.trim_start().starts_with('{') {
                return Err(INVALID.into());
            }
            let cell: Cell = serde_json::from_str(token).map_err(|_| INVALID)?;
            let value = match (cell.kind, cell.value) {
                (Format::List, Payload::List(items))
                    if items.len() <= 128
                        && items.iter().all(|s| !s.chars().any(char::is_control)) =>
                {
                    serde_json::to_string(&items).map_err(crate::err)?
                }
                (Format::List, _) => return Err(INVALID.into()),
                (_, Payload::Scalar(value)) if !value.chars().any(char::is_control) => value,
                _ => return Err(INVALID.into()),
            };
            if value.len() > 8192 {
                return Err("Значение превышает 8192 байта".into());
            }
            row.push(value);
            types.push(cell.kind);
        }
        if values.first().is_some_and(|first| first.len() != row.len()) {
            return Err("В строках разное число свойств".into());
        }
        values.push(row);
        formats.push(types);
    }
    if values.is_empty() {
        return Err(INVALID.into());
    }
    Ok((values, formats))
}

impl Vault {
    pub fn clipboard_base_typed(
        &self,
        base: &str,
        doc: &Document,
        rows: &[usize],
        columns: std::ops::RangeInclusive<usize>,
        workspace: &Workspace,
    ) -> Result<String> {
        let table = doc.table.as_ref().map_err(Clone::clone)?;
        if rows.is_empty()
            || rows.len() > 128
            || rows.windows(2).any(|p| p[0] >= p[1])
            || columns.is_empty()
            || *columns.end() >= table.headers.len()
            || columns.clone().count() > 64
            || rows.len() * columns.clone().count() > 1024
        {
            return Err("Выберите до 128 строк, 64 столбцов и 1024 ячеек".into());
        }
        let revision = self.range_revision(base, doc)?;
        let mut keys = Vec::new();
        for col in columns.clone() {
            let key = table
                .note_key(col)
                .ok_or("Выберите только свойства заметок")?;
            keys.push((key, workspace.property_type(key)));
        }
        let mut output = String::new();
        for (i, &row) in rows.iter().enumerate() {
            let draft =
                self.read_base_cell(doc.range_request(base, &revision, row, *columns.start())?)?;
            let fields = properties::panel_fields(&draft.note.text)?;
            if i > 0 {
                output.push_str("\r\n");
            }
            for (j, (key, declared)) in keys.iter().enumerate() {
                let (value, kind) = fill_value(&fields, key, *declared, &draft.note.path)?;
                let kind = kind.ok_or(INVALID)?;
                let value = if kind == Format::List {
                    Payload::List(serde_json::from_str(&value).map_err(crate::err)?)
                } else {
                    Payload::Scalar(value)
                };
                if j > 0 {
                    output.push('\t');
                }
                output.push_str(&serde_json::to_string(&Cell { kind, value }).map_err(crate::err)?);
                if output.len() > LIMIT {
                    return Err("Выделение превышает 4 МиБ".into());
                }
            }
        }
        Ok(output)
    }
}
