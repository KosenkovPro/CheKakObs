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

// Keep theme metadata outside paged records. Changing the palette must not
// change fragment offsets for Markdown read from the same buffer.
pub(super) fn styles(light: bool, colors: &vault::theme_colors::Colors) -> Value {
    use crate::reading::colors::TablePalette;
    let css = |name: &str| colors.get(light, name).map(gpui::rgba);
    let hex = |color: Option<gpui::Rgba>| color.map(|c| format!("#{:08x}", u32::from(c)));
    let row = |header, alternate| {
        let p = TablePalette::resolve(header, alternate, css);
        json!({
            "text": hex(p.text),
            "border": hex(p.border),
            "background": hex(p.cell(0)),
            "alternateColumnBackground": hex(p.cell(1)),
            "hover": hex(p.hover),
        })
    };
    json!({
        "theme": if light { "light" } else { "dark" },
        "header": row(true, false),
        "body": row(false, false),
        "alternateBody": row(false, true),
        "selection": hex(css("--table-selection")),
        "selectionBorder": hex(css("--table-selection-border-color")),
        "gridHoverAlphaLimit": TablePalette::GRID_HOVER_ALPHA,
        "gridSelectionAlphaLimit": TablePalette::GRID_SELECTION_ALPHA,
    })
}

pub(super) fn page(
    src: &str,
    path: &str,
    token: &str,
    editable: bool,
    selection: Option<&(std::ops::Range<usize>, bool)>,
    a: &Value,
) -> Reply {
    let rows = vault::markdown_rows(src);
    let list = tables(&rows);
    let offset = num(a, "offset").unwrap_or(0);
    let limit = num(a, "limit").unwrap_or(25);
    let mut out = json!({"path":path,"token":token,"editable":editable,"tables":list.len()});
    out["selection"] = Value::Null;
    if let Some((sel, reversed)) = selection
        && let Some((lines, columns)) = vault::table_selection_bounds(&rows, sel)
    {
        let table = list.partition_point(|t| t[0].row <= lines.start) - 1;
        let header = list[table][0].row;
        // The delimiter occupies a physical source row but has no MCP row.
        let logical = |physical: usize| (physical - header).saturating_sub(1);
        let whole = crate::live::grips::whole_selection(list[table], &lines, &columns, sel, |r| {
            vault::cell_content(src, r.clone())
        });
        out["selection"] = json!({
            "table":table,"row":logical(lines.start),"endRow":logical(lines.end-1),
            "column":columns.start,"endColumn":columns.end-1,
            "caret":sel.is_empty(),"wholeCells":whole,"reversed":reversed
        });
    }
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
    linked: bool,
    focus: bool,
    transfer: Option<(&Desk, WeakEntity<Desk>)>,
    w: &mut Window,
    cx: &mut App,
) -> Reply {
    let op = a["operation"].as_str().ok_or("Specify operation")?;
    let fields: &[&str] = match op {
        "nextCell" | "previousCell" | "tab" | "shiftTab" => &[],
        "select" => &["endRow", "endColumn", "scope", "reversed"],
        "copy" => &["endRow", "endColumn", "scope"],
        "export" => &["endRow", "endColumn", "scope", "itemOffset"],
        "cut" | "clear" => &["endRow", "endColumn"],
        "paste" => &["endRow", "endColumn", "tsv"],
        "pasteHtml" => &["endRow", "endColumn", "html"],
        "moveRow" | "moveColumn" => &["to", "dropOn", "endRow", "endColumn"],
        "command" => &["id", "endRow", "endColumn"],
        "appendRows" | "appendColumns" => &["count"],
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
    let (y, x) = if matches!(op, "appendRows" | "appendColumns") {
        if a.get("row").is_some() || a.get("column").is_some() {
            return Err("Append uses only table and optional count");
        }
        (0, 0)
    } else {
        (num(a, "row")?, num(a, "column")?)
    };
    let (first, last, data_rows, columns) = {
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
        if matches!(op, "nextCell" | "previousCell" | "tab" | "shiftTab") {
            let back = matches!(op, "previousCell" | "shiftTab");
            let step = if (!linked || transfer.is_some()) && matches!(op, "tab" | "shiftTab") {
                live_table::next(editor.read(cx).text(), table, first.clone(), back)
            } else {
                vault::adjacent_cell(src, table, first.clone(), back).map(live_table::Step::Select)
            };
            match step {
                None => return Ok(json!({"state":"boundary"})),
                Some(live_table::Step::Select(target)) => {
                    editor.update(cx, |field, cx| {
                        groups::reveal_selection(field, &target, cx);
                        if focus { field.focus(w, cx); }
                        field.set_selected_range(target, cx);
                    });
                    w.refresh();
                    return Ok(json!({"state":"selected"}));
                }
                Some(live_table::Step::Append)
                    if op == "tab" && (!linked || transfer.is_some()) => {}
                _ => return Err("Unexpected table navigation"),
            }
        }
        let last = if a.get("endRow").is_some() || a.get("endColumn").is_some() {
            let (bottom, right) = (num(a, "endRow")?, num(a, "endColumn")?);
            if bottom < y || right < x {
                return Err("Specify top left and bottom right cells");
            }
            cell(bottom, right)?
        } else {
            first.clone()
        };
        (
            first,
            last,
            table.len().saturating_sub(2),
            table[0].cells.len(),
        )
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
        let reversed = match a.get("reversed") {
            Some(v) => v.as_bool().ok_or("Expected boolean reversed")?,
            None => false,
        };
        let span =
            vault::table_selection(src, span, scope).map_err(|_| "Cannot select table range")?;
        editor.update(cx, |field, cx| {
            groups::reveal_selection(field, &span, cx);
            if focus { field.focus(w, cx); }
            field.set_selected_range_with_direction(span, reversed, cx);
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
        "pasteHtml" => {
            let html = a["html"].as_str().ok_or("Specify HTML text")?;
            vault::web::html_to_markdown(html).and_then(|paste| {
                let tsv = paste
                    .table_tsv
                    .ok_or("Выберите одну таблицу без сопроводительного текста")?;
                vault::replace_cells(src, span, Some(&tsv))
            })
        }
        "paste" => vault::replace_cells(
            src,
            span,
            Some(a["tsv"].as_str().ok_or("Specify TSV text")?),
        ),
        "cut" | "clear" => vault::replace_cells(src, span, None),
        _ => {
            let action = match op {
                "tab" => vault::TableAction::AppendRow,
                "appendRows" | "appendColumns" => {
                    let count = if a.get("count").is_some() {
                        num(a, "count")?
                    } else {
                        1
                    };
                    if op == "appendRows" {
                        vault::TableAction::ExtendRows(count)
                    } else {
                        vault::TableAction::ExtendColumns(count)
                    }
                }
                "moveRow" | "moveColumn" => {
                    if a.get("to").is_some() == a.get("dropOn").is_some() {
                        return Err("Supply exactly one of to or dropOn");
                    }
                    let row = op == "moveRow";
                    let slot = |n: usize| {
                        n.checked_sub(usize::from(row))
                            .ok_or("Row zero is the header")
                    };
                    let to = if a.get("dropOn").is_some() {
                        let (start, end, count) = if row {
                            (y, num(a, "endRow").unwrap_or(y), data_rows)
                        } else {
                            (x, num(a, "endColumn").unwrap_or(x), columns)
                        };
                        crate::live::grips::drop_index(
                            slot(start)?..slot(end)? + 1,
                            slot(num(a, "dropOn")?)?,
                            count,
                        )
                        .ok_or("Drop outside the selected block on a valid handle")?
                    } else {
                        slot(num(a, "to")?)?
                    };
                    if row {
                        vault::TableAction::RowTo(to)
                    } else {
                        vault::TableAction::ColumnTo(to)
                    }
                }
                "command" => match hotkeys::COMMANDS
                    .iter()
                    .find(|c| c.id == a["id"].as_str().unwrap_or(""))
                    .map(|c| c.action())
                {
                    Some(Cmd::Table(action))
                        if !matches!(
                            action,
                            vault::TableAction::InsertTable | vault::TableAction::InsertSized(..)
                        ) =>
                    {
                        action
                    }
                    _ => return Err("Expected a structural table command ID"),
                },
                _ => return Err("Unknown table action"),
            };
            vault::edit_table(src, &[(span, false)], action)
        }
    };
    let edit = match edit {
        Ok(e) => e,
        Err(message) => return Ok(json!({"state":"refused","message":message})),
    };
    if linked {
        if edit.range.is_empty() && edit.text.is_empty() {
            editor.update(cx, |field, cx| {
                field.focus(w, cx);
                field.set_selections(edit.selections, cx);
            });
            w.refresh();
            return Ok(json!({"state":"selected"}));
        }
        if clipboard.is_none() && src.get(edit.range.clone()) == Some(edit.text.as_str()) {
            return Ok(json!({"state":"unchanged"}));
        }
        let (desk, owner) = transfer.ok_or("Linked editor unavailable")?;
        if !desk.queue_link_table(owner, editor, edit, clipboard, w, cx) {
            return Err("Cannot transfer this table. Refresh desktop_table");
        }
        return Ok(json!({"state":"queued","linked":true,"dispatched":true}));
    }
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
