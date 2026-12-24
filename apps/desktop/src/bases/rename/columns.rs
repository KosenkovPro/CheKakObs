use super::*;

#[derive(Clone, Copy)]
pub(super) enum Change {
    Add,
    Title,
    Earlier,
    Later,
    Hide,
    Reverse,
    Promote(bool),
    Clear,
}

impl Desk {
    pub(super) fn change_column(
        &mut self,
        stage: &Arc<()>,
        key: String,
        change: Change,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.base.as_mut().and_then(|v| v.edit.as_mut()) else {
            return;
        };
        if !Arc::ptr_eq(stage, &edit.stage)
            || edit.plan.is_some()
            || edit.composing(cx)
            || edit.titles.as_ref().is_some_and(|t| t.active.is_some())
        {
            return;
        }
        let Some(cols) = &mut edit.columns else {
            return;
        };
        let pos = cols.order.iter().position(|k| k == &key);
        let len = cols.order.len();
        let limit = if edit.descending.is_some() { 16 } else { 64 };
        edit.error = None;
        match (change, pos) {
            (Change::Title, _) => {
                let Some(t) = &mut edit.titles else { return };
                t.begin(cols, key, w, cx);
            }
            (Change::Add, None) if len < limit && !key.trim().is_empty() => {
                cols.titles
                    .entry(key.clone())
                    .or_insert_with(|| key.clone());
                cols.order.push(key);
                edit.input.update(cx, |field, cx| {
                    field.set_value("", w, cx);
                    field.focus(w, cx);
                });
            }
            (Change::Add, Some(_)) => edit.error = Some("Свойство уже выбрано".into()),
            (Change::Add, None) => edit.error = Some(format!("Можно выбрать до {limit} свойств")),
            (Change::Earlier, Some(i)) if i > 0 => cols.order.swap(i, i - 1),
            (Change::Later, Some(i)) if i + 1 < len => cols.order.swap(i, i + 1),
            (Change::Clear, _) if edit.descending.is_some() => {
                cols.order.clear();
                if let Some(dirs) = &mut edit.descending {
                    dirs.clear()
                }
            }
            (Change::Promote(desc), pos) if edit.descending.is_some() => {
                if let Some(i) = pos {
                    cols.order.remove(i);
                }
                if cols.order.len() >= limit {
                    edit.error = Some("Уберите один уровень сортировки".into())
                } else if let Some(dirs) = &mut edit.descending {
                    dirs.remove(&key);
                    if desc {
                        dirs.insert(key.clone());
                    }
                    cols.order.insert(0, key);
                }
            }
            (Change::Reverse, Some(_)) => {
                let Some(dirs) = &mut edit.descending else {
                    return;
                };
                if !dirs.remove(&key) {
                    dirs.insert(key);
                }
            }
            (Change::Hide, Some(i)) if len > 1 || edit.descending.is_some() => {
                if let Some(dirs) = &mut edit.descending {
                    dirs.remove(&key);
                }
                cols.order.remove(i);
            }
            _ => return,
        }
        edit.stage = Arc::new(());
        cx.notify();
    }

    pub(super) fn columns_form(
        &self,
        view: &View,
        edit: &Edit,
        cols: &vault::bases::Columns,
        cx: &Context<Self>,
    ) -> Div {
        let query = edit.input.read(cx).value();
        let needle = query.trim().to_lowercase();
        let tint = self.selected();
        let action = |id: usize, key: &str, label: &'static str, change: Change| {
            let key = key.to_owned();
            let stage = edit.stage.clone();
            div()
                .id(("column-change", id))
                .role(Role::Button)
                .aria_label(format!("{label} · {key}"))
                .rounded_md()
                .px_2()
                .py_1()
                .cursor_pointer()
                .hover(move |d| d.bg(tint))
                .child(label)
                .on_click(cx.listener(move |s, _, w, cx| {
                    s.change_column(&stage, key.clone(), change, w, cx)
                }))
        };
        let row =
            |key: &str| {
                let title = cols.titles.get(key).map(String::as_str).unwrap_or(key);
                div().flex().gap_1().items_center().child(
                    div().flex_1().min_w_0().truncate().child(if title == key {
                        key.to_owned()
                    } else {
                        format!("{title}  ·  {key}")
                    }),
                )
            };
        let mut selected = div()
            .id("columns-selected")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        for (i, key) in cols.order.iter().enumerate() {
            selected = selected.child(
                row(key)
                    .when(edit.titles.is_some(), |d| {
                        d.child(action(600 + i, key, "Подпись", Change::Title))
                    })
                    .when_some(edit.descending.as_ref(), |d, dirs| {
                        d.child(action(
                            400 + i,
                            key,
                            if dirs.contains(key) {
                                "По убыванию"
                            } else {
                                "По возрастанию"
                            },
                            Change::Reverse,
                        ))
                    })
                    .when(i > 0, |d| d.child(action(i * 3, key, "↑", Change::Earlier)))
                    .when(i + 1 < cols.order.len(), |d| {
                        d.child(action(i * 3 + 1, key, "↓", Change::Later))
                    })
                    .when(cols.order.len() > 1 || edit.descending.is_some(), |d| {
                        d.child(action(
                            i * 3 + 2,
                            key,
                            if edit.descending.is_some() {
                                "Убрать"
                            } else {
                                "Скрыть"
                            },
                            Change::Hide,
                        ))
                    }),
            );
        }
        let mut available = div()
            .id("columns-available")
            .track_scroll(&edit.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if !needle.is_empty() && !cols.titles.contains_key(query.trim()) {
            available = available.child(row(query.trim()).child(action(
                200,
                query.trim(),
                "Добавить по ключу",
                Change::Add,
            )));
        }
        for (i, (key, _)) in cols
            .titles
            .iter()
            .filter(|(k, title)| {
                !cols.order.contains(k)
                    && (needle.is_empty()
                        || k.to_lowercase().contains(&needle)
                        || title.to_lowercase().contains(&needle))
            })
            .take(100)
            .enumerate()
        {
            available = available.child(
                row(key)
                    .when(edit.titles.is_some(), |d| {
                        d.child(action(700 + i, key, "Подпись", Change::Title))
                    })
                    .child(action(
                        201 + i,
                        key,
                        if edit.descending.is_some() {
                            "Добавить"
                        } else {
                            "Показать"
                        },
                        Change::Add,
                    )),
            );
        }
        let mut tools = div().flex().flex_wrap().gap_1();
        if edit.descending.is_some() {
            if let Some((column, desc)) = view.sort
                && let Some(Ok(doc)) = &view.data
                && let Ok(table) = &doc.table
                && let Some(key) = table.column_key(column)
            {
                tools = tools.child(action(
                    500,
                    key,
                    "Сделать временную сортировку основной",
                    Change::Promote(desc),
                ));
            }
            if !cols.order.is_empty() {
                tools = tools.child(action(501, "", "Очистить сортировку", Change::Clear))
            }
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(if edit.descending.is_some() {
                format!(
                    "Приоритет сверху вниз · {} из 16. Нажмите на направление, чтобы изменить его.",
                    cols.order.len()
                )
            } else {
                format!(
                    "Отображаются · {} из 64. Изменено подписей · {}",
                    cols.order.len(),
                    edit.titles.as_ref().map_or(0, |t| t.changes.len())
                )
            })
            .when(edit.descending.is_some(), |d| d.child(tools))
            .child(selected)
            .child("Доступные свойства · поиск по подписи и ключу")
            .child(available)
    }
}
