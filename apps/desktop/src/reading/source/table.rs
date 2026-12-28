use super::Action;
use vault::{TableCopy, UiLanguage};

pub(crate) const PARTS: [(&str, TableCopy, bool); 6] = [
    ("selectRow", TableCopy::Row, false),
    ("selectColumn", TableCopy::Column, false),
    ("selectTable", TableCopy::Table, false),
    ("copyRow", TableCopy::Row, true),
    ("copyColumn", TableCopy::Column, true),
    ("copyTable", TableCopy::Table, true),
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

pub(crate) fn title(lang: UiLanguage, copy: bool) -> &'static str {
    if copy {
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
