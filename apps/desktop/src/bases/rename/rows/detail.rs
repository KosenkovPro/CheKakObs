use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use std::ops::Range;

const PAGE_BYTES: usize = 1024;
const READ_BYTES: usize = 8192;

fn bounds(text: &str, page: usize) -> Range<usize> {
    let start = page * PAGE_BYTES;
    text.ceil_char_boundary(start.min(text.len()))
        ..text.ceil_char_boundary((start + PAGE_BYTES).min(text.len()))
}

impl View {
    pub(in crate::bases) fn result_action_name(action: &str) -> bool {
        matches!(
            action,
            "readMatch"
                | "readResultCell"
                | "copyMatch"
                | "copyResultCell"
                | "showResultCell"
                | "hideResultCell"
        )
    }
}

impl Desk {
    pub(in crate::bases) fn result_cell_action(
        &mut self,
        field: EntityId,
        action: &str,
        offset: Option<&Value>,
        cx: &mut Context<Self>,
    ) -> Reply {
        let vault = self.v.clone();
        let view = self.search_session(field).ok_or("Search closed")?;
        if view.checking || view.source || view.external.is_some() || !view.row_query_current(cx) {
            return Err("Search busy or stale");
        }
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Base unavailable")?;
        if doc
            .file_revision()
            .is_some_and(|r| vault.base_changed(&view.path, r))
        {
            return Err("Refresh the base first");
        }
        let table = doc.table.as_ref().map_err(|_| "Table unavailable")?;
        let edit = view.edit.as_mut().ok_or("Open row search")?;
        let found = edit.rows.as_mut().ok_or("Open row search")?;
        let row = *found.indices.get(edit.choice).ok_or("Choose a result")?;
        let col = *found
            .columns(table, row)
            .get(found.match_index)
            .ok_or("Choose a matching column")?;
        let record = &table.rows[row];
        let cell = &record.cells[col];
        let span = found
            .occurrences(table, row, col)
            .get(found.occurrence)
            .cloned();
        let only_match = matches!(action, "readMatch" | "copyMatch");
        let text = if only_match {
            span.clone()
                .and_then(|r| cell.get(r))
                .ok_or("No text match in this cell")?
        } else {
            cell.as_str()
        };
        let offset = offset
            .map(|v| {
                v.as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .filter(|&n| text.is_char_boundary(n))
                    .ok_or("Expected a UTF-8 byte boundary")
            })
            .transpose()?;
        let mut reply = json!({
            "index":row, "column":col, "path":record.path, "cellBytes":cell.len(),
            "startByte":span.as_ref().map(|r| r.start), "endByte":span.as_ref().map(|r| r.end),
            "totalBytes":text.len()
        });
        match action {
            "readMatch" | "readResultCell" => {
                let start = offset.unwrap_or(0);
                let end = text.floor_char_boundary((start + READ_BYTES).min(text.len()));
                reply["text"] = json!(&text[start..end]);
                reply["offset"] = json!(start);
                reply["nextOffset"] = json!((end < text.len()).then_some(end));
            }
            "copyMatch" | "copyResultCell" => {
                if text.is_empty() || text.len() > 4 * 1024 * 1024 || text.contains('\0') {
                    return Err("Cannot copy empty text, NUL or more than 4 MiB");
                }
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                reply["copied"] = json!(true);
            }
            "showResultCell" | "hideResultCell" => {
                let at = offset
                    .or_else(|| span.as_ref().map(|r| r.start))
                    .unwrap_or(0);
                let page =
                    at.min(cell.floor_char_boundary(cell.len().saturating_sub(1))) / PAGE_BYTES;
                found.preview_page = (action == "showResultCell").then_some(page);
                reply["previewPage"] = json!(found.preview_page);
                cx.notify();
            }
            _ => return Err("Unknown cell search action"),
        }
        Ok(reply)
    }

    pub(super) fn result_action(
        &self,
        view: &View,
        field: EntityId,
        (action, label): (&'static str, &'static str),
        offset: Option<usize>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let generation = Arc::downgrade(&view.generation);
        let stamp = view.search_stamp();
        let tint = self.selected();
        let lang = self.appearance.language;
        div()
            .id((action, offset.unwrap_or_default()))
            .role(Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .rounded_sm()
            .px_2()
            .hover(move |d| d.bg(tint))
            .child(label)
            .on_click(cx.listener(move |desk, _, _, cx| {
                cx.stop_propagation();
                if !desk.search_session(field).is_some_and(|v| {
                    generation.ptr_eq(&Arc::downgrade(&v.generation)) && v.search_stamp() == stamp
                }) {
                    return;
                }
                let result =
                    desk.result_cell_action(field, action, offset.map(Value::from).as_ref(), cx);
                let notice = match result {
                    Ok(reply) if reply["copied"] == true => {
                        Some(lang.text("Скопировано", "Copied"))
                    }
                    Ok(_) => None,
                    Err(_) => Some(lang.text(
                        "Проверьте актуальность и размер значения",
                        "Check the value size and refresh the table",
                    )),
                };
                if let Some(found) = desk
                    .search_session(field)
                    .and_then(|v| v.edit.as_mut())
                    .and_then(|e| e.rows.as_mut())
                {
                    found.copy_notice = notice.map(str::to_owned);
                }
                cx.notify();
            }))
    }

    pub(super) fn result_detail(
        &self,
        view: &View,
        field: EntityId,
        cell: &str,
        active: Option<&Range<usize>>,
        page: usize,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let visible = bounds(cell, page);
        let pages = cell.floor_char_boundary(cell.len().saturating_sub(1)) / PAGE_BYTES + 1;
        let mut bar = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .items_center()
            .text_xs()
            .child(format!("{} / {pages}", page + 1));
        if page > 0 {
            bar = bar.child(self.result_action(
                view,
                field,
                ("showResultCell", lang.text("← Назад", "← Previous")),
                Some(bounds(cell, page - 1).start),
                cx,
            ));
        }
        if visible.end < cell.len() {
            bar = bar.child(self.result_action(
                view,
                field,
                ("showResultCell", lang.text("Далее →", "Next →")),
                Some(visible.end),
                cx,
            ));
        }
        if !cell.is_empty() {
            bar = bar.child(self.result_action(
                view,
                field,
                (
                    "copyResultCell",
                    lang.text("Копировать ячейку", "Copy cell"),
                ),
                None,
                cx,
            ));
        }
        if active.is_some() {
            bar = bar.child(self.result_action(
                view,
                field,
                (
                    "copyMatch",
                    lang.text("Копировать совпадение", "Copy match"),
                ),
                None,
                cx,
            ));
        }
        let mark = active.and_then(|r| {
            let start = visible.start.max(r.start);
            let end = visible.end.min(r.end);
            (start < end).then(|| {
                (
                    start - visible.start..end - visible.start,
                    HighlightStyle {
                        background_color: Some(self.accent().opacity(0.38).into()),
                        ..Default::default()
                    },
                )
            })
        });
        let value = if cell.is_empty() {
            lang.text("(пусто)", "(empty)").to_owned()
        } else {
            cell[visible].to_owned()
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_md()
            .bg(self.panel())
            .child(bar)
            .child(
                div()
                    .id(("result-cell-detail", page))
                    .max_h(px(128.))
                    .overflow_scroll()
                    .text_sm()
                    .child(StyledText::new(value).with_highlights(mark)),
            )
    }
}
