use super::*;
use crate::mcp_session::record_page;
use vault::MarkdownRow;

fn num(a: &Value, key: &str) -> Result<usize, &'static str> {
    a[key]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or("Missing or invalid table coordinate")
}

fn tables(rows: &[MarkdownRow]) -> Vec<&[MarkdownRow]> {
    rows.chunk_by(|a, b| a.header == b.header).collect()
}

pub(super) fn page(src: &str, path: &str, token: &str, editable: bool, a: &Value) -> Reply {
    let rows = vault::markdown_rows(src);
    let list = tables(&rows);
    let offset = num(a, "offset").unwrap_or(0);
    let limit = num(a, "limit").unwrap_or(25);
    let mut out = json!({"path":path,"token":token,"editable":editable,"tables":list.len()});
    let (total, (items, next)) = if a.get("table").is_some() {
        let index = num(a, "table")?;
        let table = list.get(index).ok_or("Unknown table")?;
        out["table"] = json!(index);
        out["complete"] = json!(table[0].complete());
        out["alignment"] = json!(
            table[0]
                .align
                .iter()
                .map(|alignment| match alignment {
                    vault::ColumnAlignment::Left => "left",
                    vault::ColumnAlignment::Center => "center",
                    vault::ColumnAlignment::Right => "right",
                    vault::ColumnAlignment::None => "default",
                })
                .collect::<Vec<_>>()
        );
        let total = table.len() - 1;
        let records = (offset..total).take(limit).map(|row| {
            let r = &table[row + usize::from(row > 0)];
            let cells = r
                .cells
                .iter()
                .map(|c| src[c.clone()].trim())
                .collect::<Vec<_>>();
            json!({"row":row,"line":r.row+1,"cells":cells})
        });
        (total, record_page(a, offset, total, records)?)
    } else {
        let total = list.len();
        let records=list.iter().enumerate().skip(offset).take(limit).map(|(i,table)|{
            let h=&table[0];
            json!({"table":i,"line":h.row+1,"rows":table.len()-1,"columns":h.cells.len(),"complete":h.complete(),
                "header":h.cells.iter().map(|c|src[c.clone()].trim()).collect::<Vec<_>>()})
        });
        (total, record_page(a, offset, total, records)?)
    };
    if offset > total {
        return Err("Invalid table offset");
    }
    out["total"] = json!(total);
    out["items"] = json!(items);
    out["nextOffset"] = json!(next);
    Ok(out)
}

pub(super) fn control(
    editor: &Entity<EditorState>,
    src: &str,
    a: &Value,
    editable: bool,
    w: &mut Window,
    cx: &mut App,
) -> Reply {
    let op = a["operation"].as_str().ok_or("Specify operation")?;
    let fields: &[&str] = match op {
        "select" | "copy" => &["endRow", "endColumn", "scope"],
        "export" => &["endRow", "endColumn", "scope", "itemOffset"],
        "cut" | "clear" => &["endRow", "endColumn"],
        "paste" => &["endRow", "endColumn", "tsv"],
        "moveRow" | "moveColumn" => &["to"],
        "command" => &["id"],
        _ => return Err("Unknown table operation"),
    };
    if !a.as_object().is_some_and(|obj| {
        obj.keys().all(|k| {
            matches!(
                k.as_str(),
                "token" | "operation" | "view" | "table" | "row" | "column"
            ) || fields.contains(&k.as_str())
        })
    }) {
        return Err("Unexpected table argument");
    }
    let y = num(a, "row")?;
    let x = num(a, "column")?;
    let (first, last) = {
        let rows = vault::markdown_rows(src);
        let list = tables(&rows);
        let table = list.get(num(a, "table")?).ok_or("Unknown table")?;
        if !table[0].complete() {
            return Err("Incomplete Markdown table");
        }
        let cell = |y: usize, x: usize| {
            table
                .get(
                    y.checked_add(usize::from(y > 0))
                        .ok_or("Cell outside table")?,
                )
                .and_then(|r| r.cells.get(x))
                .and_then(|r| vault::cell_content(src, r.clone()))
                .ok_or("Cell outside table")
        };
        let first = cell(y, x)?;
        let last = if a.get("endRow").is_some() || a.get("endColumn").is_some() {
            let (bottom, right) = (num(a, "endRow")?, num(a, "endColumn")?);
            if bottom < y || right < x {
                return Err("Specify top left and bottom right cells");
            }
            cell(bottom, right)?
        } else {
            first.clone()
        };
        (first, last)
    };
    let span = first.start..last.end;
    let scope = match a.get("scope").map(Value::as_str) {
        None | Some(Some("range")) => vault::TableCopy::Range,
        Some(Some("row")) => vault::TableCopy::Row,
        Some(Some("column")) => vault::TableCopy::Column,
        Some(Some("table")) => vault::TableCopy::Table,
        _ => return Err("Invalid table scope"),
    };
    if matches!(op, "copy" | "export") {
        let text = match vault::copy_table_part(src, span, scope) {
            Ok(text) => text,
            Err(message) => return Ok(json!({"state":"refused","message":message})),
        };
        if op == "copy" {
            live_table::write_cells(text, cx);
            return Ok(json!({"state":"copied"}));
        }
        let (items, _) = record_page(a, 0, 1, std::iter::once(json!({"tsv":text})))?;
        return Ok(json!({"state":"exported","items":items}));
    }
    if op == "select" {
        let span =
            vault::table_selection(src, span, scope).map_err(|_| "Cannot select table range")?;
        editor.update(cx, |field, cx| {
            field.focus(w, cx);
            field.set_selected_range(span, cx);
        });
        w.refresh();
        return Ok(json!({"state":"selected"}));
    }
    if !editable {
        return Err("Editor locked, saving or changed on disk");
    }
    let clipboard = if op == "cut" {
        match vault::copy_cells(src, span.clone()) {
            Ok(text) => Some(text),
            Err(message) => return Ok(json!({"state":"refused","message":message})),
        }
    } else {
        None
    };
    let edit = match op {
        "paste" => vault::replace_cells(
            src,
            span,
            Some(a["tsv"].as_str().ok_or("Specify TSV text")?),
        ),
        "cut" | "clear" => vault::replace_cells(src, span, None),
        _ => {
            let action = match op {
                "moveRow" => {
                    let to = num(a, "to")?
                        .checked_sub(1)
                        .ok_or("Row zero is the header")?;
                    vault::TableAction::RowTo(to)
                }
                "moveColumn" => vault::TableAction::ColumnTo(num(a, "to")?),
                "command" => match hotkeys::COMMANDS
                    .iter()
                    .find(|c| c.id == a["id"].as_str().unwrap_or(""))
                    .map(|c| c.action())
                {
                    Some(Cmd::Table(action)) if action != vault::TableAction::InsertTable => action,
                    _ => return Err("Expected a structural table command ID"),
                },
                _ => return Err("Unknown table action"),
            };
            vault::edit_table(src, &[(first, false)], action)
        }
    };
    let edit = match edit {
        Ok(e) => e,
        Err(message) => return Ok(json!({"state":"refused","message":message})),
    };
    let changed = match live_table::apply_edit(editor, src, edit, w, cx) {
        Ok(changed) => changed,
        Err(message) => return Ok(json!({"state":"refused","message":message})),
    };
    if let Some(text) = clipboard {
        live_table::write_cells(text, cx);
    }
    w.refresh();
    let state = if changed {
        "edited"
    } else if op == "command" && a["id"] == "table-next-down" {
        "selected"
    } else {
        "unchanged"
    };
    Ok(json!({"state":state}))
}
