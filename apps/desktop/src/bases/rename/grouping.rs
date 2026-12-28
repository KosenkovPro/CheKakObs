use super::*;
use vault::bases::Grouping;

pub(in crate::bases) struct Editor {
    pub property: String,
    descending: bool,
    order: Entity<InputState>,
    _watch: Subscription,
    limit: Entity<InputState>,
    handles: [FocusHandle; 2],
}
impl Editor {
    pub fn new(value: Grouping, w: &mut Window, cx: &mut Context<Desk>) -> Self {
        let order = value
            .order
            .map(|items| serde_json::json!(items).to_string())
            .unwrap_or_default();
        let limit = value.limit.map(|n| n.to_string()).unwrap_or_default();
        let order = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(order)
                .placeholder(r#"Например, ["В работе","Готово",null]"#)
        });
        let watch = cx.subscribe(
            &order,
            |_, _, event: &gpui_component::input::InputEvent, cx| {
                if matches!(event, gpui_component::input::InputEvent::Change) {
                    cx.notify()
                }
            },
        );
        let limit = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(limit)
                .placeholder("Без ограничения")
        });
        Self {
            handles: [
                order.read(cx).focus_handle(cx),
                limit.read(cx).focus_handle(cx),
            ],
            property: value.property,
            descending: value.descending,
            order,
            _watch: watch,
            limit,
        }
    }
    pub fn inputs(&self) -> [Entity<InputState>; 2] {
        [self.order.clone(), self.limit.clone()]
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
                if &current != expected {
                    return;
                }
                let Ok(mut items) = serde_json::from_str::<Vec<serde_json::Value>>(&current) else {
                    return;
                };
                if *from >= items.len() {
                    return;
                }
                match to {
                    Some(i) if *i < items.len() => items.swap(*from, *i),
                    None => {
                        items.remove(*from);
                    }
                    _ => return,
                }
                let text = serde_json::json!(items).to_string();
                g.order.update(cx, |field, cx| field.set_value(text, w, cx));
            }
            Action::Reverse => g.descending = !g.descending,
            Action::Clear => {
                input.update(cx, |field, cx| field.set_value("", w, cx));
                g.order.update(cx, |field, cx| field.set_value("", w, cx));
                g.descending = false;
            }
            Action::ClearOrder => g.order.update(cx, |field, cx| field.set_value("", w, cx)),
            Action::Unlimited => g.limit.update(cx, |field, cx| field.set_value("", w, cx)),
        }
    }
    pub fn composing(&self, cx: &App) -> bool {
        self.order.read(cx).is_composing() || self.limit.read(cx).is_composing()
    }
    pub fn signature(&self, key: &str, cx: &App) -> SharedString {
        serde_json::json!({"property":key,"descending":self.descending,"order":self.order.read(cx).value().to_string(),"limit":self.limit.read(cx).value().to_string()}).to_string().into()
    }
    pub fn settings(&self, key: &str, cx: &App) -> vault::Result<Grouping> {
        let property = key.trim().to_owned();
        let limit = self.limit.read(cx).value();
        let order = self.order.read(cx).value();
        let order = if order.trim().is_empty() {
            None
        } else {
            Some(
                serde_json::from_str(order.trim())
                    .map_err(|_| "Введите порядок групп массивом JSON или очистите поле")?,
            )
        };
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
#[derive(Clone)]
pub(in crate::bases) enum Action {
    Pick(String),
    Reverse,
    Clear,
    ClearOrder,
    Unlimited,
    Move(SharedString, usize, Option<usize>),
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
        let current = g.order.read(cx).value();
        let mut order_list = div().id("group-items").max_h(px(144.)).overflow_y_scroll();
        if let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(&current) {
            if items.is_empty() {
                order_list = order_list
                    .child("Пустой массив скроет все группы. Чтобы показать их, очистите порядок.")
            }
            if items.len() > 100 {
                order_list = order_list.child(
                    "Кнопки доступны для первых 100 значений. Все значения есть в поле выше.",
                )
            }
            for (i, item) in items.iter().take(100).enumerate() {
                let id = 200 + i * 3;
                let change = |to| Action::Move(current.clone(), i, to);
                order_list = order_list.child(
                    div()
                        .flex()
                        .gap_1()
                        .items_center()
                        .child(div().flex_1().min_w_0().truncate().child(format!(
                            "{}. {}",
                            i + 1,
                            item
                        )))
                        .when(i > 0, |d| {
                            d.child(button(id, "↑".into(), change(Some(i - 1))))
                        })
                        .when(i + 1 < items.len(), |d| {
                            d.child(button(id + 1, "↓".into(), change(Some(i + 1))))
                        })
                        .child(button(id + 2, "Убрать".into(), change(None))),
                );
            }
        }
        div().id("grouping-form").flex_1().min_h_0().overflow_y_scroll().child(
            div().flex().flex_col().gap_2().child(list)
                .child(div().flex().flex_wrap().gap_1()
                    .child(button(1,if g.descending{"По убыванию ↓"}else{"По возрастанию ↑"}.into(),Action::Reverse))
                    .child(button(2,"Без группировки".into(),Action::Clear)))
                .child("Порядок групп · необязательно")
                .child(Input::new(&g.order)).child(order_list)
                .child("Массив JSON задаёт порядок вместо направления и скрывает группы вне списка. Пустое поле показывает все группы.")
                .child(button(3,"Очистить порядок".into(),Action::ClearOrder))
                .child("Лимит строк всего представления · 0 скроет все строки")
                .child(Input::new(&g.limit))
                .child(button(4,"Снять ограничение".into(),Action::Unlimited))
        ).into_any_element()
    }
}
