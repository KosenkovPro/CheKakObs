use super::*;
use gpui_component::menu::PopupMenu;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use vault::bases::{CellFormat, Row, Table};

pub(super) type Formats = BTreeMap<usize, BTreeMap<String, CellFormat>>;

impl View {
    pub(super) fn column_format(&self, table: &Table, column: usize) -> CellFormat {
        if table.presentation != Presentation::Table {
            return CellFormat::Original;
        }
        self.formats
            .get(&self.index)
            .and_then(|map| map.get(table.column_key(column)?))
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn column_title(
        &self,
        table: &Table,
        column: usize,
        title: &str,
        arrow: &str,
    ) -> String {
        let marker = match self.column_format(table, column) {
            CellFormat::Original => "",
            CellFormat::Grouped => "1 000 · ",
            CellFormat::Integer => "0 · ",
            CellFormat::Decimal => "0.00 · ",
            CellFormat::Percent => "% · ",
            CellFormat::Date => "DD.MM · ",
            CellFormat::DateTime => "DD.MM hh:mm · ",
            CellFormat::Checkbox => "☑ · ",
        };
        format!("{marker}{title}{arrow}")
    }

    pub(super) fn cell_overrides(&self, table: &Table, row: &Row) -> Value {
        let mut result = serde_json::Map::new();
        if self.formats.contains_key(&self.index) && table.presentation == Presentation::Table {
            for i in 0..row.cells.len() {
                if let Some(text) = self.column_format(table, i).display(row, i)
                    && text != row.cells[i]
                {
                    result.insert(i.to_string(), Value::String(text));
                }
            }
        }
        Value::Object(result)
    }

    pub(super) fn custom_display(&self) -> bool {
        self.formats.contains_key(&self.index)
            || self.csv_formatted()
            || self.csv_separator != vault::bases::CsvSeparator::Comma
    }

    pub(super) fn reset_display(&mut self, cx: &mut Context<Desk>) -> chekakobs_mcp::Reply {
        if self.source
            || self.checking
            || !self.mcp_idle()
            || self.interrupted_range
            || self.csv.borrow()["busy"] == true
            || !self
                .data
                .as_ref()
                .is_some_and(|r| r.as_ref().is_ok_and(|doc| doc.table.is_ok()))
        {
            return Err("Finish editing or exporting and refresh the view");
        }
        self.formats.remove(&self.index);
        self.embedded_separators.remove(&self.index);
        self.formatted_csv.remove(&self.index);
        self.csv_separator = Default::default();
        cx.notify();
        Ok(
            json!({"customDisplay":false,"csvFormatted":false,"csvSeparator":self.csv_separator.name()}),
        )
    }

    pub(super) fn set_column_format(
        &mut self,
        column: usize,
        id: &str,
        cx: &mut Context<Desk>,
    ) -> chekakobs_mcp::Reply {
        if self.source
            || self.checking
            || !self.mcp_idle()
            || self.interrupted_range
            || self.csv.borrow()["busy"] == true
        {
            return Err("Finish the current action and refresh the table");
        }
        let format = CellFormat::ALL
            .into_iter()
            .find(|f| f.id() == id)
            .ok_or("Unknown cell format")?;
        let table = self
            .data
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|doc| doc.table.as_ref().ok())
            .filter(|t| t.presentation == Presentation::Table)
            .ok_or("Select a table view")?;
        let key = table.column_key(column).ok_or("Unknown table column")?;
        if format == CellFormat::Original {
            if let Some(map) = self.formats.get_mut(&self.index) {
                map.remove(key);
                if map.is_empty() {
                    self.formats.remove(&self.index);
                }
            }
        } else {
            self.formats
                .entry(self.index)
                .or_default()
                .insert(key.to_owned(), format);
        }
        cx.notify();
        Ok(json!({"column":column,"cellFormat":id}))
    }
}

impl Desk {
    pub(super) fn column_context_menu(
        &self,
        header: Stateful<Div>,
        view: &View,
        at: Option<(Host, usize)>,
        column: usize,
        table: &Table,
        cx: &Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let generation = Arc::downgrade(&view.generation);
        let index = view.index;
        let active = view.column_format(table, column);
        let custom = view.custom_display();
        let lang = self.appearance.language;
        header
            .context_menu(move |mut menu: PopupMenu, _, _| {
                let choose = owner.clone();
                let stamp = generation.clone();
                let settings = if at.is_some() {
                    lang.text("Настройки столбца…", "Column settings…")
                } else {
                    lang.text("Настроить сводку…", "Configure summary…")
                };
                menu = menu
                    .item(PopupMenuItem::new(settings).on_click(move |_, w, cx| {
                        let _ = choose.update(cx, |s, cx| {
                            s.choose_column_summary(at, &stamp, column, w, cx)
                        });
                    }))
                    .separator();
                for format in CellFormat::ALL {
                    let label = match format {
                        CellFormat::Original => lang.text("Исходное значение", "Original value"),
                        CellFormat::Grouped => {
                            lang.text("Разряды · 1 234.56", "Thousands · 1 234.56")
                        }
                        CellFormat::Integer => lang.text("Целое · 1235", "Integer · 1235"),
                        CellFormat::Decimal => {
                            lang.text("Два знака · 12.30", "Two decimals · 12.30")
                        }
                        CellFormat::Percent => lang.text("Процент · 12.30%", "Percent · 12.30%"),
                        CellFormat::Date => lang.text("Дата · 31.12.2026", "Date · 31.12.2026"),
                        CellFormat::DateTime => lang.text("Дата и время", "Date and time"),
                        CellFormat::Checkbox => lang.text("Флажок · ☑", "Checkbox · ☑"),
                    };
                    let desk = owner.clone();
                    let stamp = generation.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(active == format)
                            .on_click(move |_, _, cx| {
                                let _ = desk.update(cx, |s, cx| {
                                    if !s.workspace.bases || s.mcp_dialog_open() {
                                        return;
                                    }
                                    if let Some(v) = s.panel_mut(at, &stamp)
                                        && stamp.ptr_eq(&Arc::downgrade(&v.generation))
                                        && v.index == index
                                        && v.set_column_format(column, format.id(), cx).is_err()
                                    {
                                        s.status = lang
                                            .text(
                                                "Завершите редактирование и обновите таблицу",
                                                "Finish editing and refresh the table",
                                            )
                                            .into();
                                        cx.notify();
                                    }
                                });
                            }),
                    );
                }
                if custom {
                    let desk = owner.clone();
                    let stamp = generation.clone();
                    let title = lang.text(
                        "Сбросить форматы и разделитель CSV",
                        "Reset formats and CSV separator",
                    );
                    menu = menu.separator().item(PopupMenuItem::new(title).on_click(
                        move |_, _, cx| {
                            let _ = desk.update(cx, |s, cx| {
                                if !s.workspace.bases || s.mcp_dialog_open() {
                                    return;
                                }
                                if let Some(v) = s.panel_mut(at, &stamp)
                                    && stamp.ptr_eq(&Arc::downgrade(&v.generation))
                                    && v.index == index
                                    && v.reset_display(cx).is_err()
                                {
                                    s.status = lang
                                        .text(
                                            "Завершите правку или экспорт и обновите базу",
                                            "Finish editing or exporting and refresh the view",
                                        )
                                        .into();
                                    cx.notify();
                                }
                            });
                        },
                    ));
                }
                menu
            })
            .into_any_element()
    }
}
