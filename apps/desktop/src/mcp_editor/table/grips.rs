use super::*;
use crate::live::grips::{GripMenu, fills_axis};
use std::ops::Range;

pub(super) fn describe(
    lang: vault::UiLanguage,
    rows: &[MarkdownRow],
    table: usize,
    selected: Option<&(Range<usize>, Range<usize>)>,
    a: &Value,
) -> Reply {
    let (column, append) = match a["grip"].as_str() {
        Some("column") => (true, false),
        Some("row") => (false, false),
        Some("appendColumns") => (true, true),
        Some("appendRows") => (false, true),
        _ => return Err("Unknown grip"),
    };
    let data = rows.len().saturating_sub(2);
    let columns = rows[0].cells.len();
    let slot = if append {
        if a.get("gripIndex").is_some() {
            return Err("Append has no gripIndex");
        }
        0
    } else {
        num(a, "gripIndex")?
            .checked_sub(usize::from(!column))
            .filter(|&i| i < if column { columns } else { data })
            .ok_or("Grip outside table or on header")?
    };
    let mut menu = GripMenu::new(lang, rows, column, slot, selected);
    if append {
        menu = menu.into_append();
    }
    let slots = menu.slots();
    let base = usize::from(!column);
    let mut items = Vec::new();
    for (title, checked, cmd) in menu.items() {
        let mut control = operation(&cmd)?;
        control["table"] = json!(table);
        if !append {
            // Mirror the original range for multi-slot grips. Fill owns the
            // entire axis, even if the original selection was narrower.
            let (y, x, end_y, end_x) = if fills_axis(&cmd) {
                if column {
                    (0, slots.start, data, slots.end - 1)
                } else {
                    (slots.start + 1, 0, slots.end, columns - 1)
                }
            } else if slots.len() > 1 {
                let (ys, xs) = selected.ok_or("Selection changed")?;
                let row = |r: usize| (r - rows[0].row).saturating_sub(1);
                (row(ys.start), xs.start, row(ys.end - 1), xs.end - 1)
            } else if column {
                (0, slot, 0, slot)
            } else {
                (slot + 1, 0, slot + 1, 0)
            };
            control["row"] = json!(y);
            control["column"] = json!(x);
            if (y, x) != (end_y, end_x) {
                control["endRow"] = json!(end_y);
                control["endColumn"] = json!(end_x);
            }
        }
        items.push(json!({"title":title,"checked":checked,"control":control}));
    }
    Ok(
        json!({"title":menu.label(),"grip":a["grip"],"first":(!append).then_some(slots.start+base),
        "last":(!append).then_some(slots.end-1+base),"items":items}),
    )
}

fn operation(cmd: &Cmd) -> Reply {
    use live_table::Cells::*;
    use vault::TableAction::*;
    Ok(match cmd {
        Cmd::Table(ExtendColumns(n)) => json!({"operation":"appendColumns","count":n}),
        Cmd::Table(ExtendRows(n)) => json!({"operation":"appendRows","count":n}),
        Cmd::Table(_) => json!({"operation":"command","id":hotkeys::Command::lookup(cmd)
            .ok_or("Unregistered table operation")?.id}),
        Cmd::Cells(action) => {
            let scope = match action {
                SelectRow | CopyRow | CopyRowText | CopyRowHtml => "row",
                SelectColumn | CopyColumn | CopyColumnText | CopyColumnHtml => "column",
                SelectTable | CopyTable | CopyTableText | CopyTableHtml => "table",
                _ => return Err("Unknown grip scope"),
            };
            match action {
                SelectRow | SelectColumn | SelectTable => {
                    json!({"operation":"select","scope":scope})
                }
                CopyRowText | CopyColumnText | CopyTableText => {
                    json!({"operation":"copy","scope":scope,"plainText":true})
                }
                CopyRowHtml | CopyColumnHtml | CopyTableHtml => {
                    json!({"operation":"copy","scope":scope,"format":"html"})
                }
                _ => json!({"operation":"copy","scope":scope}),
            }
        }
        _ => return Err("Unknown grip action"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vault::UiLanguage::{En, Ru};

    const SOURCE: &str = "| A | B | C |\n| --- | :---: | --- |\n| a | β | c |\n| b | z | d |\n";

    #[test]
    fn column_fill_uses_data_and_preserves_header_and_other_cells() {
        let rows = vault::markdown_rows(SOURCE);
        let menu = describe(En, &rows, 0, None, &json!({"grip":"column","gripIndex":1})).unwrap();
        let items = menu["items"].as_array().unwrap();
        assert!(
            items
                .iter()
                .any(|i| i["checked"] == true && i["control"]["id"] == "table-align-center")
        );
        let fill = items
            .iter()
            .find(|i| i["control"]["id"] == "table-fill-down")
            .unwrap();
        assert_eq!(
            fill["control"],
            json!({"operation":"command","id":"table-fill-down","table":0,
            "row":0,"column":1,"endRow":2,"endColumn":1})
        );
        let at = rows[0].cells[1].start;
        let span = vault::table_selection(SOURCE, at..at, vault::TableCopy::Column).unwrap();
        let edit =
            vault::edit_table(SOURCE, &[(span, false)], vault::TableAction::FillDown).unwrap();
        let mut result = SOURCE.to_owned();
        result.replace_range(edit.range, &edit.text);
        assert_eq!(result, SOURCE.replace(" z ", " β "));
    }

    #[test]
    fn selected_rows_expand_fill_but_not_regular_cell_actions() {
        let rows = vault::markdown_rows(SOURCE);
        let selection = (2..4, 1..2);
        let menu = describe(
            Ru,
            &rows,
            3,
            Some(&selection),
            &json!({"grip":"row","gripIndex":2}),
        )
        .unwrap();
        assert_eq!(menu["first"], 1);
        assert_eq!(menu["last"], 2);
        let items = menu["items"].as_array().unwrap();
        assert!(items.iter().any(|i| i["control"]
            == json!({"operation":"command","id":"table-fill-up",
            "table":3,"row":1,"column":0,"endRow":2,"endColumn":2})));
        assert!(items.iter().any(|i| i["control"]
            == json!({"operation":"copy","scope":"row","format":"html",
            "table":3,"row":1,"column":1,"endRow":2,"endColumn":1})));
        assert!(describe(Ru, &rows, 0, None, &json!({"grip":"row","gripIndex":0})).is_err());
        assert!(
            describe(
                Ru,
                &rows,
                0,
                None,
                &json!({"grip":"appendRows","gripIndex":0})
            )
            .is_err()
        );
        let append = describe(En, &rows, 1, None, &json!({"grip":"appendColumns"})).unwrap();
        assert_eq!(
            append["items"][3]["control"],
            json!({"operation":"appendColumns","table":1,"count":10})
        );
    }
}
