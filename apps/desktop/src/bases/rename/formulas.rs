use super::*;
use std::collections::BTreeMap;
mod completion;

const PAGE_LEN: usize = 50;
pub(super) struct Editor {
    catalog: vault::bases::FormulaCatalog,
    views: Vec<String>,
    issues_only: bool,
    matches: Vec<String>,
    start: usize,
    scroll: ScrollHandle,
    report: String,
    pub filter: Entity<InputState>,
    _watch: Subscription,
    _completion: Subscription,
    menu: completion::Menu,
    drafts: BTreeMap<Option<String>, (String, bool)>,
    pub selected: Option<String>,
    pub expression: Entity<InputState>,
    pub show: bool,
    pub remove: bool,
    pub rename: Option<String>,
}

impl Editor {
    pub fn new(
        catalog: vault::bases::FormulaCatalog,
        views: Vec<String>,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Self {
        let filter =
            cx.new(|cx| InputState::new(w, cx).placeholder("Поиск по имени или выражению"));
        let watch = cx.subscribe(
            &filter,
            |s, field, event: &gpui_component::input::InputEvent, cx| {
                if matches!(event, gpui_component::input::InputEvent::Change)
                    && let Some(e) = s.base.as_mut().and_then(|v| v.edit.as_mut())
                    && e.plan.is_none()
                    && let Some(f) = &mut e.formula
                    && f.filter == field
                {
                    f.refresh(cx);
                    e.stage = Arc::new(());
                    cx.notify();
                }
            },
        );
        let expression =
            cx.new(|cx| InputState::new(w, cx).placeholder("Например, file.name.upper()"));
        let completion = cx.observe(&expression, |s, field, cx| {
            if let Some(edit) = s.base.as_mut().and_then(|v| v.edit.as_mut())
                && edit.plan.is_none()
                && let (Some(f), Some(cols)) = (&mut edit.formula, &edit.columns)
                && f.expression == field
            {
                let name = edit.input.read(cx).value();
                let current = f.name(&name).to_owned();
                if f.menu
                    .refresh(&field, cols, &f.catalog, &current, false, cx)
                {
                    cx.notify();
                }
            }
        });
        Self {
            issues_only: false,
            matches: catalog.entries.keys().cloned().collect(),
            catalog,
            views,
            filter,
            _watch: watch,
            start: 0,
            scroll: ScrollHandle::new(),
            report: String::new(),
            drafts: BTreeMap::new(),
            selected: None,
            show: true,
            remove: false,
            rename: None,
            expression,
            _completion: completion,
            menu: Default::default(),
        }
    }
    pub fn name<'a>(&'a self, input: &'a str) -> &'a str {
        self.selected.as_deref().unwrap_or_else(|| input.trim())
    }
    fn refresh(&mut self, cx: &App) {
        self.matches = self
            .catalog
            .matching(&self.filter.read(cx).value())
            .filter(|(_, info)| !self.issues_only || info.has_issue())
            .map(|(name, _)| name.clone())
            .collect();
        self.start = 0;
        self.scroll.scroll_to_item(0);
    }
    fn report(&self, key: &str) -> String {
        let info = &self.catalog.entries[key];
        let mut lines = Vec::new();
        if self.catalog.incomplete {
            lines
                .push("Не все выражения распознаны. Список связей может быть неполным.".to_owned());
        }
        if info.cycle {
            lines.push("Циклическая зависимость".to_owned());
        }
        if let Some(error) = &info.error {
            lines.push(error.clone());
        }
        for (label, set) in [
            ("Не найдены", &info.missing),
            ("Использует", &info.dependencies),
            ("Зависят от неё", &info.dependents),
        ] {
            if !set.is_empty() {
                lines.push(format!(
                    "{label} · {}",
                    set.iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        if info.common_filter {
            lines.push("Общий фильтр".into());
        }
        if info.display_settings {
            lines.push("Настройки отображения свойства".into());
        }
        for i in self.catalog.affected(key) {
            let mut labels = Vec::new();
            if let Some(fields) = info.views.get(&i) {
                for field in fields {
                    labels.push(match *field {
                        "order" => "столбец",
                        "filters" => "фильтр",
                        "sort" => "сортировка",
                        "groupBy" => "группировка",
                        "image" => "обложка",
                        "summaries" => "сводка",
                        _ => "ширина",
                    });
                }
            }
            if labels.is_empty() {
                labels.push(if self.catalog.incomplete {
                    "нужна проверка"
                } else if info.common_filter {
                    "общий фильтр"
                } else {
                    "через другие формулы"
                });
            }
            lines.push(format!(
                "{} · {} · {}",
                i + 1,
                self.views[i],
                labels.join(", ")
            ));
        }
        if lines.is_empty() {
            lines.push("В сохранённых настройках базы связи не найдены".into());
        }
        lines.join("\n")
    }
    pub fn signature(&self, input: &str, cx: &App) -> SharedString {
        serde_json::json!({"newName":self.rename.as_ref().map(|_| input),"remove":self.remove,"name":self.name(input),"expression":self.expression.read(cx).value().to_string(),"create":self.selected.is_none(),"show":self.show}).to_string().into()
    }
}
impl Desk {
    pub(in crate::bases) fn focus_base_formula(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rename_step(Step::Formula, w, cx);
        let Some(f) = self
            .base
            .as_mut()
            .and_then(|v| v.edit.as_mut())
            .and_then(|e| e.formula.as_mut())
        else {
            return;
        };
        let Some(index) = f.matches.iter().position(|k| k == key) else {
            return;
        };
        f.start = index / PAGE_LEN * PAGE_LEN;
        f.report = f.report(key);
        f.selected = Some(key.to_owned());
        f.show = false;
        let expression = f.catalog.entries[key].expression.clone();
        f.expression.update(cx, |field, cx| {
            field.set_value(expression, w, cx);
            field.focus(w, cx);
        });
        cx.notify();
    }

    pub(super) fn formula_form(
        &self,
        edit: &Edit,
        f: &Editor,
        cols: &vault::bases::Columns,
        cx: &Context<Self>,
    ) -> Div {
        let mut area = div().flex().flex_col().min_h_0().gap_2();
        if let Some(key) = &f.selected {
            let stage = Arc::downgrade(&edit.stage);
            let tint = self.selected();
            area = area.child(
                div()
                    .flex()
                    .gap_2()
                    .justify_between()
                    .child(div().truncate().child(format!("formula.{key}")))
                    .when(!f.remove, |row| {
                        row.child(
                            div()
                                .id("formula-rename")
                                .px_2()
                                .rounded_sm()
                                .cursor_pointer()
                                .hover(move |d| d.bg(tint))
                                .child(if f.rename.is_some() {
                                    "Вернуться к изменению"
                                } else {
                                    "Переименовать…"
                                })
                                .on_click(cx.listener({
                                    let stage = stage.clone();
                                    move |s, _, w, cx| {
                                        let Some(e) = s.base.as_mut().and_then(|v| v.edit.as_mut())
                                        else {
                                            return;
                                        };
                                        if !stage.ptr_eq(&Arc::downgrade(&e.stage))
                                            || e.plan.is_some()
                                            || e.composing(cx)
                                        {
                                            return;
                                        }
                                        let Some(f) = &mut e.formula else {
                                            return;
                                        };
                                        let Some(key) = f.selected.clone() else {
                                            return;
                                        };
                                        if let Some(draft) = f.rename.take() {
                                            e.input.update(cx, |field, cx| {
                                                field.set_value(draft, w, cx)
                                            });
                                            f.expression.update(cx, |field, cx| field.focus(w, cx));
                                        } else {
                                            f.rename = Some(e.input.read(cx).value().to_string());
                                            e.input.update(cx, |field, cx| {
                                                field.set_value(key, w, cx);
                                                field.focus(w, cx);
                                            });
                                        }
                                        e.stage = Arc::new(());
                                        e.error = None;
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .when(f.rename.is_none(), |row| {
                        row.child(
                            div()
                                .id("formula-remove")
                                .px_2()
                                .rounded_sm()
                                .cursor_pointer()
                                .hover(move |d| d.bg(tint))
                                .child(if f.remove {
                                    "Вернуться к изменению"
                                } else {
                                    "Удалить формулу…"
                                })
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    if let Some(e) = s.base.as_mut().and_then(|v| v.edit.as_mut())
                                        && stage.ptr_eq(&Arc::downgrade(&e.stage))
                                        && e.plan.is_none()
                                        && !e.composing(cx)
                                        && let Some(f) = &mut e.formula
                                    {
                                        f.remove = !f.remove;
                                        if f.remove {
                                            s.view_focus.focus(w, cx);
                                        } else {
                                            f.expression.update(cx, |field, cx| field.focus(w, cx));
                                        }
                                        e.stage = Arc::new(());
                                        e.error = None;
                                        cx.notify();
                                    }
                                })),
                        )
                    }),
            );
            area = area.child(
                div()
                    .id("formula-dependencies")
                    .max_h(px(112.))
                    .overflow_y_scroll()
                    .bg(self.panel())
                    .rounded_md()
                    .p_2()
                    .text_sm()
                    .child(div().opacity(0.7).child("Связи сохранённой формулы"))
                    .child(f.report.clone()),
            );
            if f.rename.is_some() {
                return area.child("Новое имя без префикса formula.")
                    .child(Input::new(&edit.input))
                    .child("Ссылки на формулу в этой базе изменятся вместе с именем. Проверьте выражения и настройки представлений перед записью.")
                    .child("Используется сохранённое выражение. После записи несохранённые черновики закроются.");
            }
            if f.remove {
                return area.child(format!("Удалить из всей базы · {}", f.catalog.entries[key].expression))
                    .child("Столбец исчезнет из всех представлений. Если он единственный, появится имя файла. Зависимости нужно убрать заранее.")
                    .child("Проверьте изменения перед сохранением. Несохранённые черновики формул будут закрыты.");
            }
        } else {
            area = area.child(Input::new(&edit.input))
        }
        area = area
            .child(Input::new(&f.expression))
            .when_some(self.completion_menu(f, cx), |d, menu| d.child(menu))
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(self.completion_button(edit, f, cx))
                .child(div().text_sm().text_color(self.muted_text()).child(self.appearance.language.text(
                    "Ctrl+Пробел · Подсказки     Tab · Вставить     Enter · Проверить формулу для всей базы",
                    "Ctrl+Space · Suggestions     Tab · Insert     Enter · Preview formula across the Base",
                ))));
        let key = format!("formula.{}", f.name(&edit.input.read(cx).value()));
        let tint = self.selected();
        if cols.order.contains(&key) {
            area = area.child("Свойство уже показано в этом представлении.");
        } else {
            let stage = Arc::downgrade(&edit.stage);
            area = area.child(
                div()
                    .id("formula-show")
                    .cursor_pointer()
                    .hover(move |d| d.bg(tint))
                    .child(if f.show {
                        "☑ Добавить столбец в это представление"
                    } else {
                        "☐ Добавить столбец в это представление"
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(e) = s.base.as_mut().and_then(|v| v.edit.as_mut())
                            && stage.ptr_eq(&Arc::downgrade(&e.stage))
                            && e.plan.is_none()
                            && let Some(f) = &mut e.formula
                        {
                            f.show = !f.show;
                            e.error = None;
                            cx.notify();
                        }
                    })),
            );
        }
        let count = f.matches.len();
        let stage = Arc::downgrade(&edit.stage);
        let mut bar = div()
            .flex()
            .gap_2()
            .items_center()
            .child(div().flex_1().min_w_0().child(Input::new(&f.filter)))
            .child(
                div()
                    .id("formula-issues")
                    .cursor_pointer()
                    .px_2()
                    .rounded_sm()
                    .when(f.issues_only, |d| d.bg(tint))
                    .hover(move |d| d.bg(tint))
                    .child("Проблемы")
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(e) = s.base.as_mut().and_then(|v| v.edit.as_mut())
                            && stage.ptr_eq(&Arc::downgrade(&e.stage))
                            && e.plan.is_none()
                            && !e.composing(cx)
                            && let Some(f) = &mut e.formula
                        {
                            f.issues_only = !f.issues_only;
                            f.refresh(cx);
                            e.stage = Arc::new(());
                            cx.notify();
                        }
                    })),
            )
            .child(div().text_sm().child(if count == 0 {
                "Нет совпадений".to_string()
            } else {
                format!(
                    "{}–{} из {}",
                    f.start + 1,
                    (f.start + PAGE_LEN).min(count),
                    count
                )
            }));
        for (next, label) in [(false, "Назад"), (true, "Далее")] {
            if (!next && f.start == 0) || (next && f.start + PAGE_LEN >= count) {
                continue;
            }
            let stage = Arc::downgrade(&edit.stage);
            bar = bar.child(
                div()
                    .id(("formula-page", usize::from(next)))
                    .px_2()
                    .cursor_pointer()
                    .hover(move |d| d.bg(tint))
                    .child(label)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(e) = s.base.as_mut().and_then(|v| v.edit.as_mut())
                            && stage.ptr_eq(&Arc::downgrade(&e.stage))
                            && e.plan.is_none()
                            && !e.composing(cx)
                            && let Some(f) = &mut e.formula
                        {
                            f.start = if next {
                                f.start + PAGE_LEN
                            } else {
                                f.start.saturating_sub(PAGE_LEN)
                            };
                            f.scroll.scroll_to_item(0);
                            e.stage = Arc::new(());
                            cx.notify();
                        }
                    })),
            );
        }
        area = area.child(bar);
        let mut list = div()
            .id("formula-list")
            .track_scroll(&f.scroll)
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll();
        for (i, key) in std::iter::once(None)
            .chain(f.matches.iter().skip(f.start).take(PAGE_LEN).map(Some))
            .enumerate()
        {
            let selected = f.selected.as_ref() == key;
            let name = key.cloned();
            let text = match key {
                Some(k) => {
                    let info = &f.catalog.entries[k];
                    let flag = if info.has_issue() { "⚠ " } else { "" };
                    format!("{flag}formula.{k}  =  {}", info.expression)
                }
                None => "+ Новая формула".to_owned(),
            };
            let stage = Arc::downgrade(&edit.stage);
            list = list.child(
                div()
                    .id(("formula-choice", i))
                    .px_2()
                    .py_1()
                    .flex_none()
                    .truncate()
                    .cursor_pointer()
                    .when(selected, |d| d.bg(tint))
                    .hover(move |d| d.bg(tint))
                    .child(text)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let Some(e) = s.base.as_mut().and_then(|v| v.edit.as_mut()) else {
                            return;
                        };
                        if !stage.ptr_eq(&Arc::downgrade(&e.stage))
                            || e.plan.is_some()
                            || e.composing(cx)
                        {
                            return;
                        }
                        let Some(f) = &mut e.formula else { return };
                        if f.selected == name {
                            return;
                        }
                        f.drafts.insert(
                            f.selected.clone(),
                            (f.expression.read(cx).value().to_string(), f.show),
                        );
                        let (value, show) = f.drafts.remove(&name).unwrap_or_else(|| {
                            (
                                name.as_ref()
                                    .and_then(|k| f.catalog.entries.get(k))
                                    .map(|info| info.expression.clone())
                                    .unwrap_or_default(),
                                name.is_none(),
                            )
                        });
                        f.report = name.as_deref().map(|k| f.report(k)).unwrap_or_default();
                        f.selected = name.clone();
                        f.menu = Default::default();
                        f.show = show;
                        e.error = None;
                        e.stage = Arc::new(());
                        f.expression.update(cx, |field, cx| {
                            field.set_value(value, w, cx);
                            if name.is_some() {
                                field.focus(w, cx);
                            }
                        });
                        if name.is_none() {
                            e.input.update(cx, |field, cx| field.focus(w, cx));
                        }
                        cx.notify();
                    })),
            );
        }
        area.child(list).child(
            "Сохранится только выбранная формула. Остальные черновики закроются вместе с окном.",
        )
    }
}
