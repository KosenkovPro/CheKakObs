use super::*;
use crate::mcp_session::record_page;
use vault::MarkdownRow;
mod grips;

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

struct CellBounds {
    table: usize,
    top: usize,
    left: usize,
    bottom: usize,
    right: usize,
    active: (usize, usize),
    whole: bool,
}

// Page metadata and selection-relative commands must agree on logical rows,
// including the jump across the separator below the header.
fn cell_bounds(
    src: &str,
    rows: &[MarkdownRow],
    list: &[&[MarkdownRow]],
    sel: &std::ops::Range<usize>,
    reversed: bool,
    anchor_right: bool,
) -> Option<CellBounds> {
    let (lines, columns) = vault::table_selection_bounds(rows, sel)?;
    let table = list
        .partition_point(|t| t[0].row <= lines.start)
        .checked_sub(1)?;
    let header = list[table][0].row;
    let logical = |physical: usize| (physical - header).saturating_sub(1);
    let whole = crate::live::grips::whole_selection(list[table], &lines, &columns, sel, |r| {
        vault::cell_content(src, r.clone())
    });
    let (top, bottom) = (logical(lines.start), logical(lines.end - 1));
    let (left, right) = (columns.start, columns.end - 1);
    let active = (
        if reversed { top } else { bottom },
        if anchor_right { left } else { right },
    );
    Some(CellBounds {
        table,
        top,
        left,
        bottom,
        right,
        active,
        whole,
    })
}

fn enter_command(a: &Value, op: &str) -> bool {
    op == "command"
        && matches!(
            a["id"].as_str(),
            Some("table-next-down" | "table-cell-break")
        )
}

fn selection_args(a: &Value, op: &str, bounds: CellBounds) -> Result<Value, &'static str> {
    let single = bounds.top == bounds.bottom && bounds.left == bounds.right;
    if !bounds.whole && !(single && enter_command(a, op)) {
        return Err("Select whole cells first");
    }
    if ["table", "row", "column", "endRow", "endColumn"]
        .iter()
        .any(|key| a.get(*key).is_some())
    {
        return Err("Omit all table coordinates with useSelection");
    }
    let mut args = a.clone();
    args.as_object_mut()
        .ok_or("Expected table arguments")?
        .remove("useSelection");
    args["table"] = json!(bounds.table);
    let start = match op {
        "appendRows" | "appendColumns" => return Ok(args),
        "nextCell" | "previousCell" | "cellAbove" | "cellBelow" | "tab" | "shiftTab" => {
            bounds.active
        }
        "command" if enter_command(a, op) => bounds.active,
        "extend" => (bounds.top, bounds.left),
        _ => {
            args["endRow"] = json!(bounds.bottom);
            args["endColumn"] = json!(bounds.right);
            (bounds.top, bounds.left)
        }
    };
    args["row"] = json!(start.0);
    args["column"] = json!(start.1);
    Ok(args)
}

#[expect(
    clippy::too_many_arguments,
    reason = "The request needs both source identity and the current view snapshot"
)]
pub(super) fn page(
    src: &str,
    path: &str,
    token: &str,
    editable: bool,
    selection: Option<&(std::ops::Range<usize>, bool)>,
    anchor_right: bool,
    lang: vault::UiLanguage,
    a: &Value,
) -> Reply {
    let rows = vault::markdown_rows(src);
    let list = tables(&rows);
    let offset = num(a, "offset").unwrap_or(0);
    let limit = num(a, "limit").unwrap_or(25);
    let mut out = json!({"path":path,"token":token,"editable":editable,"tables":list.len()});
    out["selection"] = Value::Null;
    if let Some((sel, reversed)) = selection
        && let Some(bounds) = cell_bounds(src, &rows, &list, sel, *reversed, anchor_right)
    {
        let CellBounds {
            table,
            top,
            left,
            bottom,
            right,
            active,
            whole,
        } = bounds;
        let count = (bottom - top + 1) * (right - left + 1);
        out["selection"] = json!({
            "rectangle":whole && count > 1,
            "cellCount":whole.then_some(count),
            "table":table,"row":top,"endRow":bottom,
            "column":left,"endColumn":right,
            "anchorRow":if *reversed {bottom} else {top},
            "anchorColumn":if anchor_right {right} else {left},
            "activeRow":active.0,"activeColumn":active.1,
            "caret":sel.is_empty(),"wholeCells":whole,"reversed":reversed
        });
    }
    if a.get("grip").is_some() {
        let index = num(a, "table")?;
        let table = list.get(index).ok_or("Unknown table")?;
        if !table[0].complete() {
            return Err("Incomplete Markdown table");
        }
        if offset != 0 || a.get("itemOffset").is_some() || a.get("limit").is_some() {
            return Err("Request grip without pagination");
        }
        let selected = selection.and_then(|(range, _)| {
            let axes = vault::table_selection_bounds(&rows, range)?;
            if axes.0.start < table[0].row || axes.0.end > table.last()?.row + 1 {
                return None;
            }
            crate::live::grips::whole_selection(table, &axes.0, &axes.1, range, |cell| {
                vault::cell_content(src, cell.clone())
            })
            .then_some(axes)
        });
        out["table"] = json!(index);
        out["gripMenu"] = grips::describe(lang, table, index, selected.as_ref(), a)?;
        return Ok(out);
    }
    if a.get("gripIndex").is_some() {
        return Err("Specify grip");
    }
    let (total, (items, next)) = if a.get("table").is_some() {
        let index = num(a, "table")?;
        let table = list.get(index).ok_or("Unknown table")?;
        out["table"] = json!(index);
        out["complete"] = json!(table[0].complete());
        out["firstLine"] = json!(table[0].row + 1);
        out["lastLine"] = json!(table[table.len() - 1].row + 1);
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
            json!({"table":i,"line":h.row+1,"lastLine":table[table.len()-1].row+1,"rows":table.len()-1,"columns":h.cells.len(),"complete":h.complete(),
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

#[expect(
    clippy::too_many_arguments,
    reason = "GPUI window and entity contexts are passed separately from view state"
)]
pub(super) fn control(
    editor: &Entity<EditorState>,
    media: Option<&live_media::Media>,
    src: &str,
    a: &Value,
    editable: bool,
    linked: bool,
    focus: bool,
    transfer: Option<(&Desk, &mut LinkedTableSlot)>,
    w: &mut Window,
    cx: &mut App,
) -> Reply {
    let op = a["operation"].as_str().ok_or("Specify operation")?;
    let fields: &[&str] = match op {
        "nextCell" | "previousCell" | "cellAbove" | "cellBelow" | "tab" | "shiftTab" => &[],
        "select" => &["endRow", "endColumn", "scope", "reversed", "anchorRight"],
        "extend" => &["direction"],
        "copy" => &["endRow", "endColumn", "scope", "plainText", "format"],
        "export" => &[
            "endRow",
            "endColumn",
            "scope",
            "itemOffset",
            "plainText",
            "format",
        ],
        "cut" | "clear" => &["endRow", "endColumn"],
        "paste" => &["endRow", "endColumn", "tsv", "repeat", "transpose"],
        "pasteText" => &["endRow", "endColumn", "text", "mode"],
        "pasteHtml" => &["endRow", "endColumn", "html", "repeat", "transpose"],
        "moveRow" | "moveColumn" => &["to", "dropOn", "endRow", "endColumn"],
        "command" => &["id", "endRow", "endColumn"],
        "appendRows" | "appendColumns" => &["count"],
        _ => return Err("Unknown table operation"),
    };
    let rows = vault::markdown_rows(src);
    let list = tables(&rows);
    let mut corner = None;
    let mut inline_span = None;
    let resolved;
    let a = match a.get("useSelection") {
        None | Some(Value::Bool(false)) => a,
        Some(Value::Bool(true)) => {
            let state = editor.read(cx);
            if state.is_composing() || state.selections().len() != 1 {
                return Err("Finish composition and select one cell range");
            }
            let reversed = state.is_selection_reversed();
            let right = media.map_or(reversed, |m| m.table_anchor.right(state));
            let bounds = cell_bounds(src, &rows, &list, &state.selected_range(), reversed, right)
                .ok_or("Select a Markdown table range first")?;
            if !matches!(op, "appendRows" | "appendColumns" | "tab" | "shiftTab") {
                corner = media.map(|m| live_table::Corner::capture(state, m));
            }
            if !bounds.whole && enter_command(a, op) {
                inline_span = Some(state.selected_range());
            }
            resolved = selection_args(a, op, bounds)?;
            &resolved
        }
        _ => return Err("Expected boolean useSelection"),
    };
    if !a.as_object().is_some_and(|obj| {
        obj.keys().all(|k| {
            matches!(
                k.as_str(),
                "token" | "operation" | "view" | "table" | "row" | "column" | "useSelection"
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
        if op == "extend" {
            let media = media.ok_or("Table selection unavailable")?;
            let arrow = match a["direction"].as_str() {
                Some("up") => vault::CellArrow::Up,
                Some("down") => vault::CellArrow::Down,
                Some("left") => vault::CellArrow::Left,
                Some("right") => vault::CellArrow::Right,
                _ => return Err("Specify up, down, left or right"),
            };
            let state = editor.read(cx);
            let current = state.selected_range();
            if state.is_composing() || state.selections().len() != 1 || current.start != first.start
            {
                return Err("Specify the top left cell of the current selection");
            }
            let (span, reversed, right) = vault::extend_cell_selection(
                table,
                &current,
                state.is_selection_reversed(),
                media.table_anchor.right(state),
                arrow,
                |cell| vault::cell_content(src, cell),
            )
            .ok_or("Select complete cells first")?;
            if span == current {
                return Ok(json!({"state":"boundary"}));
            }
            editor.update(cx, |field, cx| {
                groups::reveal_selection(field, &span, cx);
                if focus {
                    field.focus(w, cx);
                }
                field.set_selected_range_with_direction(span, reversed, cx);
                media.table_anchor.remember(field, right);
            });
            w.refresh();
            return Ok(json!({"state":"selected"}));
        }
        if matches!(
            op,
            "nextCell" | "previousCell" | "cellAbove" | "cellBelow" | "tab" | "shiftTab"
        ) {
            let back = matches!(op, "previousCell" | "shiftTab");
            let step = if matches!(op, "cellAbove" | "cellBelow") {
                vault::vertical_cell_ranges(table, first.clone(), op == "cellAbove")
                    .and_then(|(_, target)| vault::cell_content(src, target))
                    .map(live_table::Step::Select)
            } else if (!linked || transfer.is_some()) && matches!(op, "tab" | "shiftTab") {
                live_table::next(editor.read(cx).text(), table, first.clone(), back)
            } else {
                vault::adjacent_cell(src, table, first.clone(), back).map(live_table::Step::Select)
            };
            match step {
                None => return Ok(json!({"state":"boundary"})),
                Some(live_table::Step::Select(target)) => {
                    editor.update(cx, |field, cx| {
                        groups::reveal_selection(field, &target, cx);
                        if focus {
                            field.focus(w, cx);
                        }
                        field.set_selected_range(target, cx);
                        if let Some(media) = media {
                            media.table_anchor.remember(field, false);
                        }
                    });
                    w.refresh();
                    return Ok(json!({"state":"selected"}));
                }
                Some(live_table::Step::Append(_))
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
    drop(list);
    drop(rows);
    let span = inline_span.unwrap_or(first.start..last.end);
    let scope = match a.get("scope").map(Value::as_str) {
        None | Some(Some("range")) => vault::TableCopy::Range,
        Some(Some("row")) => vault::TableCopy::Row,
        Some(Some("column")) => vault::TableCopy::Column,
        Some(Some("table")) => vault::TableCopy::Table,
        _ => return Err("Invalid table scope"),
    };
    if matches!(op, "copy" | "export") {
        if a["format"] == "html" {
            if a.get("plainText").is_some() {
                return Err("HTML uses visible cell text. Omit plainText");
            }
            let data = match vault::copy_table_html(src, span, scope) {
                Ok(data) => data,
                Err(message) => return Ok(json!({"state":"refused","message":message})),
            };
            if op == "copy" {
                return match live_table::write_html_cells(data, cx) {
                    Ok(()) => Ok(json!({"state":"copied","format":"html"})),
                    Err(message) => Ok(json!({"state":"refused","message":message})),
                };
            }
            let (items, _) = record_page(a, 0, 1, std::iter::once(json!({"html":data.html})))?;
            return Ok(json!({"state":"exported","format":"html","items":items}));
        }
        if a.get("format").is_some_and(|v| v != "tsv") {
            return Err("Expected format tsv or html");
        }
        let export = match a.get("plainText").map(Value::as_bool) {
            None | Some(Some(false)) => vault::copy_table_part,
            Some(Some(true)) => vault::copy_table_text,
            _ => return Err("Expected boolean plainText"),
        };
        let text = match export(src, span, scope) {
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
        let right = match a.get("anchorRight") {
            Some(v) if media.is_some() => v.as_bool().ok_or("Expected boolean anchorRight")?,
            Some(_) => return Err("Table selection unavailable"),
            None => reversed,
        };
        let span =
            vault::table_selection(src, span, scope).map_err(|_| "Cannot select table range")?;
        editor.update(cx, |field, cx| {
            groups::reveal_selection(field, &span, cx);
            if focus {
                field.focus(w, cx);
            }
            field.set_selected_range_with_direction(span, reversed, cx);
            if let Some(media) = media {
                media.table_anchor.remember(field, right);
            }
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
    let repeat = match a.get("repeat") {
        None => false,
        Some(value) => value.as_bool().ok_or("Expected boolean repeat")?,
    };
    let transpose = match a.get("transpose") {
        None => false,
        Some(value) => value.as_bool().ok_or("Expected boolean transpose")?,
    };
    let paste = |tsv: &str| {
        if transpose {
            vault::paste_transposed(src, span.clone(), tsv, repeat)
        } else if repeat {
            vault::repeat_cells(src, span.clone(), tsv)
        } else {
            vault::replace_cells(src, span.clone(), Some(tsv))
        }
    };
    let edit = match op {
        "pasteText" => {
            let text = a["text"].as_str().ok_or("Specify cell text")?;
            let mode = match a.get("mode").map(Value::as_str) {
                None | Some(Some("replace")) => vault::CellTextMode::Replace,
                Some(Some("prepend")) => vault::CellTextMode::Prepend,
                Some(Some("append")) => vault::CellTextMode::Append,
                _ => return Err("Expected replace, prepend or append"),
            };
            vault::paste_live_cells(src, &[(span, false)], vault::CellPaste::Block(text, mode))
                .and_then(|edit| edit.ok_or_else(|| "Выберите ячейки таблицы".into()))
        }
        "pasteHtml" => {
            let html = a["html"].as_str().ok_or("Specify HTML text")?;
            vault::web::html_to_markdown(html).and_then(|converted| {
                let tsv = converted
                    .table_tsv
                    .ok_or("Выберите одну таблицу без сопроводительного текста")?;
                paste(&tsv)
            })
        }
        "paste" => paste(a["tsv"].as_str().ok_or("Specify TSV text")?),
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
            corner = corner.and_then(|c| c.after(action));
            vault::edit_table(src, &[(span, false)], action)
        }
    };
    let edit = match edit {
        Ok(e) => e,
        Err(message) => return Ok(json!({"state":"refused","message":message})),
    };
    if linked {
        if edit.range.is_empty() && edit.text.is_empty() {
            let mut edit = edit;
            if let Some(corner) = corner {
                corner.orient(&mut edit);
            }
            editor.update(cx, |field, cx| {
                field.focus(w, cx);
                field.set_selections(edit.selections, cx);
                if let (Some(media), Some(corner)) = (media, corner) {
                    corner.remember(field, media);
                }
            });
            w.refresh();
            return Ok(json!({"state":"selected"}));
        }
        if clipboard.is_none() && src.get(edit.range.clone()) == Some(edit.text.as_str()) {
            return Ok(json!({"state":"unchanged"}));
        }
        let (desk, slot) = transfer.ok_or("Linked editor unavailable")?;
        let pending = desk
            .prepare_link_table(editor, edit, clipboard, corner, cx)
            .ok_or("Cannot transfer this table. Refresh desktop_table")?;
        // Release the mirror and its window before moving the writer.
        // No success reply or staged transfer consumption until the edit finishes.
        *slot = Some((w.window_handle(), pending));
        return Ok(Value::Null);
    }
    let changed = match live_table::apply_directed(editor, src, edit, media, corner, w, cx) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_coordinates_skip_separator_and_follow_active_corner() {
        let src = "| a | b |\n| --- | --- |\n| c | d |\n\n| aa | bb | cc |\n| --- | --- | --- |\n| dd | ee | ff |\n";
        let rows = vault::markdown_rows(src);
        let list = tables(&rows);
        let span = src.find("bb").unwrap()..src.find("ff").unwrap() + 2;
        let args = json!({"useSelection":true});
        for (reversed, right, y, x) in [
            (false, false, 1, 2),
            (false, true, 1, 1),
            (true, false, 0, 2),
            (true, true, 0, 1),
        ] {
            let bounds = || cell_bounds(src, &rows, &list, &span, reversed, right).unwrap();
            assert_eq!(
                selection_args(&args, "nextCell", bounds()).unwrap(),
                json!({"table":1,"row":y,"column":x})
            );
            for id in ["table-next-down", "table-cell-break"] {
                let cmd = json!({"useSelection":true,"id":id});
                assert_eq!(
                    selection_args(&cmd, "command", bounds()).unwrap(),
                    json!({"table":1,"row":y,"column":x,"id":id})
                );
            }
            assert_eq!(
                selection_args(&args, "extend", bounds()).unwrap(),
                json!({"table":1,"row":0,"column":1})
            );
            assert_eq!(
                selection_args(&args, "clear", bounds()).unwrap(),
                json!({"table":1,"row":0,"column":1,"endRow":1,"endColumn":2})
            );
            assert!(selection_args(&json!({"table":0}), "cut", bounds()).is_err());
            for op in ["appendRows", "appendColumns"] {
                assert_eq!(
                    selection_args(&json!({"useSelection":true,"count":3}), op, bounds()).unwrap(),
                    json!({"table":1,"count":3})
                );
                assert!(
                    selection_args(&json!({"useSelection":true,"row":0}), op, bounds()).is_err()
                );
            }
        }
        let partial = span.start + 1..span.end;
        let bounds = cell_bounds(src, &rows, &list, &partial, false, false).unwrap();
        assert!(selection_args(&args, "clear", bounds).is_err());
        let cmd = json!({"useSelection":true,"id":"table-cell-break"});
        let bounds = cell_bounds(src, &rows, &list, &partial, false, false).unwrap();
        assert!(selection_args(&cmd, "command", bounds).is_err());
        let at = partial.start;
        let caret = || cell_bounds(src, &rows, &list, &(at..at), false, false).unwrap();
        assert_eq!(
            selection_args(&cmd, "command", caret()).unwrap(),
            json!({"id":"table-cell-break","table":1,"row":0,"column":1})
        );
        assert!(selection_args(&args, "clear", caret()).is_err());
    }
}
