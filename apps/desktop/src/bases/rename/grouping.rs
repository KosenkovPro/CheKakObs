use super::*;
use vault::bases::{GroupChoices, Grouping};
const PAGE: usize = 40;

#[derive(Clone)]
struct GroupDrag {
    editor: EntityId,
    signature: SharedString,
    from: usize,
    title: String,
}

impl Render for GroupDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .child(self.title.clone())
    }
}

pub(in crate::bases) struct Editor {
    pub property: String,
    descending: bool,
    choices: Option<GroupChoices>,
    page: usize,
    order: Entity<InputState>,
    _watch: [Subscription; 2],
    entry: Entity<InputState>,
    literal: bool,
    lang: vault::UiLanguage,
    limit: Entity<InputState>,
    handles: [FocusHandle; 3],
}
impl Editor {
    pub fn new(
        value: Grouping,
        choices: Option<GroupChoices>,
        lang: vault::UiLanguage,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Self {
        let order = value
            .order
            .map(|items| serde_json::json!(items).to_string())
            .unwrap_or_default();
        let limit = value.limit.map(|n| n.to_string()).unwrap_or_default();
        let order = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(order)
                .placeholder(lang.text(
                    r#"Например, ["В работе","Готово",null]"#,
                    r#"Example: ["Active","Done",null]"#,
                ))
        });
        let entry = cx.new(|cx| {
            InputState::new(w, cx).placeholder(lang.text("Значение группы", "Group value"))
        });
        let watch = [&order, &entry].map(|field| {
            cx.subscribe(
                field,
                |_, _, event: &gpui_component::input::InputEvent, cx| {
                    if matches!(event, gpui_component::input::InputEvent::Change) {
                        cx.notify()
                    }
                },
            )
        });
        let limit = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(limit)
                .placeholder(lang.text("Без ограничения", "No limit"))
        });
        Self {
            handles: [
                order.read(cx).focus_handle(cx),
                limit.read(cx).focus_handle(cx),
                entry.read(cx).focus_handle(cx),
            ],
            lang,
            entry,
            literal: false,
            choices,
            page: 0,
            property: value.property,
            descending: value.descending,
            order,
            _watch: watch,
            limit,
        }
    }
    pub(in crate::bases) fn reorder_lanes(
        &mut self,
        from: usize,
        to: usize,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
        let choices = self.choices.as_ref().ok_or("Обновите доску")?;
        let mut next = self.settings(&self.property, cx)?;
        // An oversized key can be absent from the bounded catalog. Resolve
        // actual manual ranks by typed key rather than assuming equal indices.
        let rank = |index: usize| -> vault::Result<usize> {
            if let Some(order) = &next.order {
                order
                    .iter()
                    .position(|v| choices.index(v) == Some(index))
                    .ok_or_else(|| "Колонка скрыта".into())
            } else {
                Ok(index)
            }
        };
        let (from, to) = (rank(from)?, rank(to)?);
        next.move_rank(Some(choices), from, to)?;
        let order = serde_json::json!(next.order).to_string();
        self.order
            .update(cx, |field, cx| field.set_value(order, w, cx));
        self.page = to / PAGE;
        Ok(())
    }
    pub fn inputs(&self) -> [Entity<InputState>; 3] {
        [self.order.clone(), self.limit.clone(), self.entry.clone()]
    }
    pub fn focused(&self, w: &Window) -> bool {
        self.handles.iter().any(|h| h.is_focused(w))
    }
    pub fn change(
        &mut self,
        input: &Entity<InputState>,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        let g = self;
        match &action {
            Action::Pick(key) => input.update(cx, |field, cx| {
                field.set_value(key.clone(), w, cx);
                field.focus(w, cx);
            }),
            Action::Move(expected, from, to) => {
                let current = g.order.read(cx).value();
                if &g.signature(&input.read(cx).value(), cx) != expected {
                    return;
                }
                let Ok(mut items) = serde_json::from_str::<Vec<serde_json::Value>>(&current) else {
                    return;
                };
                if *from >= items.len() {
                    return;
                }
                match to {
                    Some(i) => {
                        if !Grouping::move_value(&mut items, *from, *i) {
                            return;
                        }
                        g.page = *i / PAGE;
                    }
                    None => {
                        items.remove(*from);
                        g.page = (*from).min(items.len().saturating_sub(1)) / PAGE;
                    }
                }
                let text = serde_json::json!(items).to_string();
                g.order.update(cx, |field, cx| field.set_value(text, w, cx));
            }
            Action::Literal => g.literal = !g.literal,
            Action::Add => {
                let key = input.read(cx).value();
                let Ok(Some(items)) = g.draft_order(key.trim(), cx) else {
                    return;
                };
                if g.entry.read(cx).value().trim().is_empty() {
                    return;
                }
                g.page = items.len().saturating_sub(1) / PAGE;
                let text = serde_json::json!(items).to_string();
                g.order.update(cx, |field, cx| field.set_value(text, w, cx));
                g.entry.update(cx, |field, cx| {
                    field.set_value("", w, cx);
                    field.focus(w, cx);
                });
            }
            Action::Page(page) => g.page = *page,
            Action::HideAll => {
                g.entry.update(cx, |field, cx| field.set_value("", w, cx));
                g.page = 0;
                g.order.update(cx, |field, cx| field.set_value("[]", w, cx));
            }
            Action::Show(expected, index) => {
                let current = g.order.read(cx).value();
                if current != *expected || input.read(cx).value().trim() != g.property {
                    return;
                }
                let Some(choices) = &g.choices else {
                    return;
                };
                let mut items = if current.trim().is_empty() {
                    vec![]
                } else {
                    let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(&current) else {
                        return;
                    };
                    items
                };
                if let Some(i) = index {
                    let Some((value, _)) = choices.values.get(*i) else {
                        return;
                    };
                    if items.iter().any(|v| choices.index(v) == Some(*i)) {
                        return;
                    }
                    items.push(value.clone());
                } else {
                    let Some(all) = choices.reveal_all(&items) else {
                        return;
                    };
                    items = all;
                }
                g.page = items.len().saturating_sub(1) / PAGE;
                let text = serde_json::json!(items).to_string();
                g.order.update(cx, |field, cx| field.set_value(text, w, cx));
            }
            Action::Reverse => {
                let current = g.order.read(cx).value();
                if current.trim().is_empty() {
                    g.descending = !g.descending;
                } else if let Ok(mut items) =
                    serde_json::from_str::<Vec<serde_json::Value>>(&current)
                {
                    items.reverse();
                    let text = serde_json::json!(items).to_string();
                    g.order.update(cx, |field, cx| field.set_value(text, w, cx));
                    g.page = 0;
                }
            }
            Action::Clear => {
                input.update(cx, |field, cx| field.set_value("", w, cx));
                g.order.update(cx, |field, cx| field.set_value("", w, cx));
                g.entry.update(cx, |field, cx| field.set_value("", w, cx));
                g.descending = false;
            }
            Action::ClearOrder => {
                g.page = 0;
                g.entry.update(cx, |field, cx| field.set_value("", w, cx));
                g.order.update(cx, |field, cx| field.set_value("", w, cx));
            }
            Action::Unlimited => g.limit.update(cx, |field, cx| field.set_value("", w, cx)),
        }
    }
    pub fn composing(&self, cx: &App) -> bool {
        self.order.read(cx).is_composing()
            || self.limit.read(cx).is_composing()
            || self.entry.read(cx).is_composing()
    }
    pub fn signature(&self, key: &str, cx: &App) -> SharedString {
        serde_json::json!({"property":key,"entry":self.entry.read(cx).value().to_string(),"literal":self.literal,"descending":self.descending,"order":self.order.read(cx).value().to_string(),"limit":self.limit.read(cx).value().to_string()}).to_string().into()
    }
    fn draft_order(&self, key: &str, cx: &App) -> vault::Result<Option<Vec<serde_json::Value>>> {
        let raw = self.order.read(cx).value();
        let entry = self.entry.read(cx).value();
        let choices = self.choices.as_ref().filter(|_| key == self.property);
        draft(&raw, &entry, self.literal, choices, self.lang)
    }
    pub fn settings(&self, key: &str, cx: &App) -> vault::Result<Grouping> {
        let property = key.trim().to_owned();
        let limit = self.limit.read(cx).value();
        let order = self.draft_order(&property, cx)?;
        let limit = if limit.trim().is_empty() {
            None
        } else {
            Some(
                limit
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| "Лимит должен быть целым неотрицательным числом")?,
            )
        };
        Ok(Grouping {
            descending: !property.is_empty() && self.descending,
            property,
            order,
            limit,
        })
    }
}
fn draft(
    raw: &str,
    entry: &str,
    literal: bool,
    choices: Option<&GroupChoices>,
    lang: vault::UiLanguage,
) -> vault::Result<Option<Vec<serde_json::Value>>> {
    use serde_json::Value;
    let entry = entry.trim();
    let mut items: Vec<Value> = if !raw.trim().is_empty() {
        serde_json::from_str(raw).map_err(|_| {
            lang.text(
                "Проверьте массив порядка групп",
                "Check the group order array",
            )
        })?
    } else if entry.is_empty() {
        return Ok(None);
    } else {
        choices.and_then(|c| c.reveal_all(&[])).ok_or_else(|| {
            lang.text(
                "Сначала сохраните группировку или задайте ручной порядок",
                "Save the grouping first or specify a manual order",
            )
        })?
    };
    if !entry.is_empty() {
        let value = if literal {
            serde_json::from_str::<Value>(entry)
                .ok()
                .filter(|v| !v.is_string())
                .ok_or_else(|| {
                    lang.text(
                        "Введите число, true, false, null, список или объект JSON",
                        "Enter a number, true, false, null, a JSON list or object",
                    )
                })?
        } else {
            Value::String(entry.to_owned())
        };
        items.push(value);
    }
    if let Some(i) = GroupChoices::invalid_entry(&items) {
        return Err(format!(
            "{} · {}",
            lang.text(
                "Повтор или недопустимое значение в позиции",
                "Duplicate or invalid group at position"
            ),
            i + 1
        ));
    }
    Ok(Some(items))
}

#[derive(Clone)]
pub(in crate::bases) enum Action {
    Pick(String),
    Add,
    Literal,
    Reverse,
    Clear,
    ClearOrder,
    Unlimited,
    Move(SharedString, usize, Option<usize>),
    Page(usize),
    HideAll,
    Show(SharedString, Option<usize>),
}
impl Desk {
    pub(super) fn grouping_form(
        &self,
        edit: &Edit,
        g: &Editor,
        cols: &vault::bases::Columns,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let stage = edit.stage.clone();
        self.grouping_controls(
            &edit.input,
            &edit.scroll,
            g,
            cols,
            cx,
            move |s, action, w, cx| {
                let Some(e) = s.base.as_mut().and_then(|v| v.edit.as_mut()) else {
                    return;
                };
                let Some(g) = &mut e.grouping else { return };
                if !Arc::ptr_eq(&stage, &e.stage)
                    || e.plan.is_some()
                    || g.composing(cx)
                    || e.input.read(cx).is_composing()
                {
                    return;
                }
                g.change(&e.input, action, w, cx);
                e.stage = Arc::new(());
                e.error = None;
                cx.notify()
            },
        )
    }

    pub(in crate::bases) fn grouping_controls(
        &self,
        input: &Entity<InputState>,
        scroll: &ScrollHandle,
        g: &Editor,
        cols: &vault::bases::Columns,
        cx: &Context<Self>,
        handler: impl Fn(&mut Desk, Action, &mut Window, &mut Context<Desk>) + Clone + 'static,
    ) -> AnyElement {
        let tint = self.selected();
        let button = |id: usize, label: String, action: Action| {
            let handle = handler.clone();
            div()
                .id(("grouping-action", id))
                .role(Role::Button)
                .aria_label(label.clone())
                .cursor_pointer()
                .px_2()
                .py_1()
                .rounded_md()
                .hover(move |d| d.bg(tint))
                .child(label)
                .on_click(cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    handle(s, action.clone(), w, cx);
                }))
        };
        let query = input.read(cx).value();
        let needle = query.trim().to_lowercase();
        let mut list = div()
            .id("grouping-suggestions")
            .track_scroll(scroll)
            .max_h(px(130.))
            .overflow_y_scroll();
        for (i, (key, label)) in cols
            .titles
            .iter()
            .filter(|(k, l)| {
                k.to_lowercase().contains(&needle) || l.to_lowercase().contains(&needle)
            })
            .take(100)
            .enumerate()
        {
            list = list.child(button(
                10 + i,
                if key == label {
                    key.clone()
                } else {
                    format!("{label} · {key}")
                },
                Action::Pick(key.clone()),
            ));
        }
        let lang = self.appearance.language;
        let current = g.order.read(cx).value();
        let choices = g.choices.as_ref().filter(|_| query.trim() == g.property);
        let manual = !current.trim().is_empty();
        let issue = g.draft_order(query.trim(), cx).err();
        let can_add = issue.is_none()
            && !query.trim().is_empty()
            && !g.entry.read(cx).value().trim().is_empty();
        let mut order_list = div().id("group-items").max_h(px(190.)).overflow_y_scroll();
        let parsed = if manual {
            serde_json::from_str::<Vec<serde_json::Value>>(&current)
        } else {
            Ok(vec![])
        };
        if let Ok(items) = parsed {
            let mut hidden = Vec::new();
            if let Some(c) = choices {
                let mut seen = vec![false; c.values.len()];
                for item in &items {
                    if let Some(i) = c.index(item) {
                        seen[i] = true;
                    }
                }
                hidden.extend(
                    seen.into_iter()
                        .enumerate()
                        .filter_map(|(i, yes)| (!yes).then_some(i)),
                );
                if c.incomplete {
                    order_list = order_list.child(lang.text(
                        "Часть групп недоступна для ручного порядка",
                        "Some groups are unavailable for manual order",
                    ));
                } else if !hidden.is_empty() {
                    order_list = order_list.child(button(
                        6,
                        lang.text(
                            if manual {
                                "Показать все"
                            } else {
                                "Задать ручной порядок"
                            },
                            if manual {
                                "Show all"
                            } else {
                                "Use manual order"
                            },
                        )
                        .into(),
                        Action::Show(current.clone(), None),
                    ));
                }
            }
            let total = items.len() + hidden.len();
            let page = g.page.min(total.saturating_sub(1) / PAGE);
            let start = page * PAGE;
            if total > PAGE {
                order_list = order_list.child(
                    div()
                        .flex()
                        .gap_1()
                        .items_center()
                        .when(page > 0, |d| {
                            d.child(button(7, "←".into(), Action::Page(page - 1)))
                        })
                        .child(format!(
                            "{}–{} / {total}",
                            start + 1,
                            (start + PAGE).min(total)
                        ))
                        .when(start + PAGE < total, |d| {
                            d.child(button(8, "→".into(), Action::Page(page + 1)))
                        }),
                );
            }
            let signature = g.signature(&query, cx);
            let editor = g.order.entity_id();
            for i in start..(start + PAGE).min(total) {
                let id = 200 + (i - start) * 3;
                if let Some(item) = items.get(i) {
                    let count = choices.and_then(|c| {
                        c.index(item)
                            .map(|j| c.values[j].1)
                            .or_else(|| (!c.incomplete).then_some(0))
                    });
                    let suffix = count.map(|n| format!(" · {n}")).unwrap_or_default();
                    let change = |to| Action::Move(signature.clone(), i, to);
                    let handle = handler.clone();
                    let drag = GroupDrag {
                        editor,
                        signature: signature.clone(),
                        from: i,
                        title: format!(
                            "{}. {}",
                            i + 1,
                            item.to_string().chars().take(64).collect::<String>()
                        ),
                    };
                    let over = signature.clone();
                    let drop_signature = signature.clone();
                    let accent = self.accent();
                    let grip = div()
                        .id(("group-grip", i))
                        .px_1()
                        .cursor(CursorStyle::OpenHand)
                        .child("⠿")
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(lang.text(
                                "Перетащите на нужную позицию",
                                "Drag to the desired position",
                            ))
                            .build(w, cx)
                        })
                        .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()));
                    order_list = order_list.child(
                        div()
                            .id(("manual-group", i))
                            .drag_over::<GroupDrag>(move |d, source, _, _| {
                                if source.editor == editor
                                    && source.signature == over
                                    && source.from != i
                                {
                                    d.bg(accent.opacity(0.25))
                                } else {
                                    d
                                }
                            })
                            .on_drop(cx.listener(move |desk, source: &GroupDrag, w, cx| {
                                cx.stop_propagation();
                                if source.editor == editor
                                    && source.signature == drop_signature
                                    && source.from != i
                                {
                                    handle(
                                        desk,
                                        Action::Move(
                                            source.signature.clone(),
                                            source.from,
                                            Some(i),
                                        ),
                                        w,
                                        cx,
                                    );
                                }
                            }))
                            .child(grip)
                            .flex()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(format!("{}. {item}{suffix}", i + 1)),
                            )
                            .when(i > 0, |d| {
                                d.child(button(id, "↑".into(), change(Some(i - 1))))
                            })
                            .when(i + 1 < items.len(), |d| {
                                d.child(button(id + 1, "↓".into(), change(Some(i + 1))))
                            })
                            .child(button(
                                id + 2,
                                lang.text("Скрыть", "Hide").into(),
                                change(None),
                            )),
                    );
                } else if let Some(c) = choices {
                    let j = hidden[i - items.len()];
                    let (value, n) = &c.values[j];
                    let label = if manual {
                        lang.text("Показать", "Show")
                    } else {
                        lang.text("Только эту", "Only this")
                    };
                    order_list = order_list.child(
                        div()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(format!("{value} · {n}")),
                            )
                            .child(button(
                                id,
                                label.into(),
                                Action::Show(current.clone(), Some(j)),
                            )),
                    );
                }
            }
        }
        div()
            .id("grouping-form")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(list)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(button(
                                1,
                                if manual {
                                    lang.text("Обратить порядок", "Reverse order")
                                } else if g.descending {
                                    lang.text("По убыванию ↓", "Descending ↓")
                                } else {
                                    lang.text("По возрастанию ↑", "Ascending ↑")
                                }
                                .into(),
                                Action::Reverse,
                            ))
                            .child(button(
                                2,
                                lang.text("Без группировки", "No grouping").into(),
                                Action::Clear,
                            )),
                    )
                    .child(lang.text("Ручной порядок групп", "Manual group order"))
                    .child(order_list)
                    .child(Input::new(&g.entry))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(button(
                                110,
                                if g.literal {
                                    lang.text(
                                        "Число / логика / null / список / объект",
                                        "Number / bool / null / list / object",
                                    )
                                } else {
                                    lang.text("Текст", "Text")
                                }
                                .into(),
                                Action::Literal,
                            ))
                            .when(can_add, |d| {
                                d.child(button(
                                    111,
                                    lang.text("+ Добавить группу", "+ Add group").into(),
                                    Action::Add,
                                ))
                            }),
                    )
                    .when_some(issue, |d, msg| {
                        d.child(div().text_color(self.accent()).child(msg))
                    })
                    .child(lang.text(
                        "Числа показывают строки до лимита. Порядок групп в JSON",
                        "Counts precede the row limit. Group order in JSON",
                    ))
                    .child(Input::new(&g.order))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .child(button(
                                3,
                                lang.text("Автоматически", "Automatic").into(),
                                Action::ClearOrder,
                            ))
                            .child(button(
                                5,
                                lang.text("Скрыть все", "Hide all").into(),
                                Action::HideAll,
                            )),
                    )
                    .child(lang.text(
                        "Лимит строк · 0 скроет все строки",
                        "Row limit · 0 hides all rows",
                    ))
                    .child(Input::new(&g.limit))
                    .child(button(
                        4,
                        lang.text("Снять ограничение", "Remove limit").into(),
                        Action::Unlimited,
                    )),
            )
            .into_any_element()
    }
}
