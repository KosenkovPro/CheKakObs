use super::Action;
use vault::{TableCopy, UiLanguage};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Output {
    Select,
    Tsv,
    Html,
}
use Output::*;

pub(crate) const OUTPUTS: [Output; 3] = [Select, Tsv, Html];
pub(crate) const PARTS: [(&str, TableCopy, Output); 9] = [
    ("selectRow", TableCopy::Row, Select),
    ("selectColumn", TableCopy::Column, Select),
    ("selectTable", TableCopy::Table, Select),
    ("copyRow", TableCopy::Row, Tsv),
    ("copyColumn", TableCopy::Column, Tsv),
    ("copyTable", TableCopy::Table, Tsv),
    ("copyRowHtml", TableCopy::Row, Html),
    ("copyColumnHtml", TableCopy::Column, Html),
    ("copyTableHtml", TableCopy::Table, Html),
];

pub(crate) fn actions(t: &vault::ReadingRow) -> impl Iterator<Item = &'static str> {
    let complete = t.original.complete() && !t.cells.is_empty();
    ["cell", "copyCell"]
        .into_iter()
        .chain(PARTS.into_iter().filter(move |_| complete).map(|p| p.0))
}

pub(crate) fn part_action(
    t: &vault::ReadingRow,
    key: &str,
    column: Option<usize>,
) -> Option<Action> {
    let (_, scope, copy) = PARTS.into_iter().find(|p| p.0 == key)?;
    if !t.original.complete() || (scope == TableCopy::Column) != column.is_some() {
        return None;
    }
    let x = column.unwrap_or(0);
    t.cells.get(x)?;
    let c = t.original.cells.get(x)?;
    Some(Action::TablePart(c.start, c.end, scope, copy))
}

pub(crate) fn title(lang: UiLanguage, copy: Output) -> &'static str {
    if copy == Html {
        lang.text(
            "Копировать из исходной таблицы (HTML)",
            "Copy from source table (HTML)",
        )
    } else if copy == Tsv {
        lang.text(
            "Копировать из исходной таблицы (TSV)",
            "Copy from source table (TSV)",
        )
    } else {
        lang.text("Выделить в исходной таблице", "Select in source table")
    }
}

pub(crate) fn label(lang: UiLanguage, scope: TableCopy) -> &'static str {
    match scope {
        TableCopy::Row => lang.text("Строку", "Row"),
        TableCopy::Table => lang.text("Всю таблицу", "Entire table"),
        TableCopy::Column => lang.text("Столбец", "Column"),
        TableCopy::Range => lang.text("Ячейку", "Cell"),
    }
}
