use super::*;
use chekakobs_mcp::Reply;
use serde_json::json;

impl View {
    pub(in crate::bases) fn row_query_current(&self, cx: &App) -> bool {
        self.edit.as_ref().is_some_and(|edit| {
            edit.search
                && !edit.composing(cx)
                && edit
                    .rows
                    .as_ref()
                    .is_some_and(|found| edit.input.read(cx).value().as_ref() == found.query)
        })
    }

    pub(in crate::bases) fn search_csv(
        &self,
        table: &vault::bases::Table,
        cx: &App,
    ) -> Result<vault::bases::CsvExport, &'static str> {
        let edit = self
            .edit
            .as_ref()
            .filter(|e| e.search)
            .ok_or("Open row search first")?;
        let found = edit.rows.as_ref().ok_or("Open row search first")?;
        if edit.composing(cx)
            || edit.input.read(cx).value().as_ref() != found.query
            || found.parsed.issue.is_some()
            || found.indices.is_empty()
        {
            return Err("Refresh row search first");
        }
        self.export_rows(table, Some(&found.indices), None)
    }

    pub(in crate::bases) fn copy_search_rows(
        &self,
        vault: &Vault,
        action: &str,
        cx: &mut App,
    ) -> Reply {
        let markdown = match action {
            "copyResultsTsv" => false,
            "copyResultsMarkdown" => true,
            _ => return Err("Unknown search copy format"),
        };
        let edit = self
            .edit
            .as_ref()
            .filter(|e| e.search)
            .ok_or("Open row search first")?;
        let found = edit.rows.as_ref().ok_or("Open row search first")?;
        if self.checking
            || self.source
            || self.external.is_some()
            || edit.composing(cx)
            || edit.input.read(cx).value().as_ref() != found.query
        {
            return Err("Search busy or stale");
        }
        let doc = self
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Base unavailable")?;
        if doc
            .file_revision()
            .is_some_and(|rev| vault.base_changed(&self.path, rev))
        {
            return Err("Base changed. Refresh first");
        }
        if found.parsed.issue.is_some() || found.indices.is_empty() {
            return Err("No matching rows to copy");
        }
        let table = doc.table.as_ref().map_err(|_| "Table unavailable")?;
        let text = table.clipboard_results(&found.indices, markdown)?;
        let bytes = text.len();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        Ok(
            json!({"copied":true,"format":if markdown {"markdown"} else {"tsv"},
            "rows":found.indices.len(),"columns":table.headers.len(),"bytes":bytes,"headers":true}),
        )
    }
}

impl Desk {
    pub(super) fn row_copy_buttons(
        &self,
        mut footer: Div,
        view: &View,
        field: EntityId,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let tint = self.selected();
        for (action, format) in [
            ("copyResultsTsv", "TSV"),
            ("copyResultsMarkdown", "Markdown"),
        ] {
            let generation = Arc::downgrade(&view.generation);
            let stamp = view.search_stamp();
            let title = format!(
                "{} · {format}",
                lang.text(
                    "Копировать найденные строки с заголовками, включая свёрнутые группы",
                    "Copy matching rows with headers, including collapsed groups"
                )
            );
            footer = footer.child(
                div()
                    .id(action)
                    .flex()
                    .items_center()
                    .gap_1()
                    .role(Role::Button)
                    .aria_label(title.clone())
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .hover(move |d| d.bg(tint))
                    .child(format!("{} {format}", lang.text("Копировать", "Copy")))
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(title.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |desk, _, _, cx| {
                        cx.stop_propagation();
                        let vault = desk.v.clone();
                        let Some(v) = desk.search_session(field) else {
                            return;
                        };
                        if !generation.ptr_eq(&Arc::downgrade(&v.generation))
                            || v.search_stamp() != stamp
                        {
                            return;
                        }
                        let notice = match v.copy_search_rows(&vault, action, cx) {
                            Ok(reply) => format!(
                                "{} · {} · {format}",
                                lang.text("Скопировано строк", "Rows copied"),
                                reply["rows"]
                            ),
                            Err(message) => match message {
                                "Base result exceeds 4 MiB" => lang.text(
                                    "Результат больше 4 МиБ. Уточните запрос",
                                    "Result exceeds 4 MiB. Narrow the search",
                                ),
                                "Base cell contains NUL" => lang.text(
                                    "Невозможно скопировать ячейку с нулевым символом",
                                    "Cannot copy a cell containing NUL",
                                ),
                                _ => lang.text(
                                    "Не удалось скопировать строки. Обновите базу и повторите поиск",
                                    "Could not copy rows. Refresh the base and search again",
                                ),
                            }.to_owned(),
                        };
                        if let Some(found) = v.edit.as_mut().and_then(|edit|edit.rows.as_mut()) {
                            found.copy_notice = Some(notice.clone());
                        }
                        desk.status = notice;
                        cx.notify();
                    })),
            );
        }
        let generation = Arc::downgrade(&view.generation);
        let stamp = view.search_stamp();
        let formatted = view.csv_formatted();
        let separator = view.csv_separator;
        let label = if formatted {
            lang.text("В CSV с форматами…", "Formatted CSV…")
        } else {
            lang.text("В CSV…", "Export CSV…")
        };
        footer.child(
            div()
                .id("export-base-row-csv")
                .role(Role::Button)
                .aria_label(if formatted {
                    lang.text(
                        "Экспортировать найденные строки с форматами столбцов в CSV",
                        "Export formatted matching rows to CSV",
                    )
                } else {
                    lang.text(
                        "Экспортировать найденные строки в CSV",
                        "Export matching rows to CSV",
                    )
                })
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .hover(move |d| d.bg(tint))
                .child(label)
                .on_click(cx.listener(move |desk, _, _, cx| {
                    cx.stop_propagation();
                    let vault = desk.v.clone();
                    let Some(v) = desk.search_session(field) else {
                        return;
                    };
                    if generation.ptr_eq(&Arc::downgrade(&v.generation))
                        && v.search_stamp() == stamp
                        && formatted == v.csv_formatted()
                        && separator == v.csv_separator
                        && let Err(message) = v.start_csv(vault, CsvScope::Search, cx)
                    {
                        desk.status = message.into();
                        cx.notify();
                    }
                })),
        )
    }
}
