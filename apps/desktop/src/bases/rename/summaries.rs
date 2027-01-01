use super::*;
use std::collections::BTreeMap;

pub(in crate::bases) const FUNCTIONS: [(&str, &str); 14] = [
    ("Empty", "Пустые"),
    ("Filled", "Заполненные"),
    ("Unique", "Уникальные"),
    ("Checked", "Отмеченные"),
    ("Unchecked", "Неотмеченные"),
    ("Earliest", "Ранняя дата"),
    ("Latest", "Поздняя дата"),
    ("Sum", "Сумма"),
    ("Average", "Среднее"),
    ("Median", "Медиана"),
    ("Min", "Минимум"),
    ("Max", "Максимум"),
    ("Range", "Размах / интервал"),
    ("Stddev", "Стандартное отклонение"),
];
fn title(name: &str) -> &str {
    FUNCTIONS
        .iter()
        .find(|(k, _)| *k == name)
        .map_or(name, |(_, label)| *label)
}
pub(in crate::bases) fn label(cell: &str) -> String {
    let Some((name, value)) = cell.split_once(" · ") else {
        return cell.to_owned();
    };
    format!(
        "{} · {}",
        title(name),
        if value.is_empty() { "—" } else { value }
    )
}
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Formula,
    Rename,
    Delete,
}

pub(super) struct Draft {
    mode: Mode,
    key: String,
    existing: Option<String>,
    name: Entity<InputState>,
    expression: Entity<InputState>,
}
impl Draft {
    pub(super) fn focus(&self, w: &mut Window, cx: &mut Context<Desk>) {
        let input = if self.mode == Mode::Formula {
            &self.expression
        } else {
            &self.name
        };
        input.update(cx, |field, cx| field.focus(w, cx));
    }
}
pub(super) struct Editor {
    pub draft: Option<Draft>,
    pub rules: BTreeMap<String, String>,
    custom: Vec<String>,
    selected: usize,
}
impl Editor {
    pub fn search(&mut self, cols: &vault::bases::Columns, text: &str) {
        let query = text.trim().to_lowercase();
        if let Some(i) = cols.order.iter().position(|k| {
            k.to_lowercase().contains(&query)
                || cols
                    .titles
                    .get(k)
                    .is_some_and(|s| s.to_lowercase().contains(&query))
        }) {
            self.selected = i;
        }
    }
    pub fn new(rules: BTreeMap<String, String>, custom: Vec<String>) -> Self {
        Self {
            draft: None,
            rules,
            custom,
            selected: 0,
        }
    }
}
#[derive(Clone, Copy)]
enum Action {
    Column(usize),
    Function(&'static str),
    Custom(usize),
    Define(bool),
    Manage(usize, Mode),
    Remove,
    Clear,
}
impl Desk {
    pub(in crate::bases) fn open_column_summary(
        &mut self,
        token: &std::sync::Weak<()>,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.base.as_ref().is_some_and(|v| {
            token.ptr_eq(&Arc::downgrade(&v.generation)) && v.edit.is_none() && !v.source
        }) {
            return;
        }
        self.rename_step(Step::Summaries, w, cx);
        if let Some(edit) = self.base.as_mut().and_then(|v| v.edit.as_mut())
            && let Some(s) = &mut edit.summaries
            && edit
                .columns
                .as_ref()
                .is_some_and(|cols| index < cols.order.len())
        {
            s.selected = index;
            edit.scroll.scroll_to_item(index);
            cx.notify();
        }
    }
    pub(super) fn summaries_form(
        &self,
        edit: &Edit,
        s: &Editor,
        cols: &vault::bases::Columns,
        cx: &Context<Self>,
    ) -> Div {
        let tint = self.selected();
        let button = |id: usize, text: String, active: bool, action: Action| {
            let stage = edit.stage.clone();
            div()
                .id(("summary-action", id))
                .role(Role::Button)
                .aria_label(text.clone())
                .cursor_pointer()
                .rounded_md()
                .px_2()
                .py_1()
                .when(active, |d| d.bg(tint))
                .hover(move |d| d.bg(tint))
                .child(text)
                .on_click(cx.listener(move |desk, _, w, cx| {
                    let Some(view) = desk.base.as_mut() else {
                        return;
                    };
                    let Some(e) = view.edit.as_mut() else { return };
                    if !Arc::ptr_eq(&stage, &e.stage) || e.plan.is_some() || e.composing(cx) {
                        return;
                    }
                    let (Some(s), Some(cols)) = (&mut e.summaries, &e.columns) else {
                        return;
                    };
                    let Some(key) = cols.order.get(s.selected) else {
                        return;
                    };
                    match action {
                        Action::Column(i) if i < cols.order.len() => s.selected = i,
                        Action::Function(name) => {
                            s.rules.insert(key.clone(), name.into());
                        }
                        Action::Custom(i) => {
                            let Some(name) = s.custom.get(i) else { return };
                            s.rules.insert(key.clone(), name.clone());
                        }
                        Action::Manage(i, mode) => {
                            let Some(old) = s.custom.get(i).cloned() else {
                                return;
                            };
                            let Some(Ok(doc)) = &view.data else { return };
                            if doc.summary_rules().as_ref().ok() != Some(&s.rules) {
                                e.error =
                                    Some("Сначала сохраните или отмените назначения сводок".into());
                                cx.notify();
                                return;
                            }
                            let name = cx.new(|cx| {
                                InputState::new(w, cx)
                                    .default_value(if mode == Mode::Rename {
                                        old.clone()
                                    } else {
                                        String::new()
                                    })
                                    .placeholder(if mode == Mode::Rename {
                                        "Новое название"
                                    } else {
                                        "Имя удаляемой сводки"
                                    })
                            });
                            let expression = cx.new(|cx| InputState::new(w, cx));
                            let draft = Draft {
                                mode,
                                key: key.clone(),
                                existing: Some(old),
                                name,
                                expression,
                            };
                            draft.focus(w, cx);
                            s.draft = Some(draft);
                        }
                        Action::Define(create) => {
                            let (existing, value) = if create {
                                (None, String::new())
                            } else {
                                let Some(name) = s.rules.get(key) else { return };
                                let Some(Ok(doc)) = &view.data else { return };
                                match doc.summary_definition(name) {
                                    Ok(value) => (Some(name.clone()), value),
                                    Err(error) => {
                                        e.error = Some(error);
                                        cx.notify();
                                        return;
                                    }
                                }
                            };
                            let name =
                                cx.new(|cx| InputState::new(w, cx).placeholder("Название сводки"));
                            let expression = cx.new(|cx| {
                                InputState::new(w, cx)
                                    .placeholder("Например, values.mean().round(2)")
                            });
                            expression.update(cx, |field, cx| field.set_value(value, w, cx));
                            (if create { &name } else { &expression })
                                .update(cx, |field, cx| field.focus(w, cx));
                            s.draft = Some(Draft {
                                mode: Mode::Formula,
                                key: key.clone(),
                                existing,
                                name,
                                expression,
                            });
                        }
                        Action::Remove => {
                            s.rules.remove(key);
                        }
                        Action::Clear => s.rules.clear(),
                        _ => return,
                    }
                    e.stage = Arc::new(());
                    e.error = None;
                    cx.notify()
                }))
        };
        let query = edit.input.read(cx).value().trim().to_lowercase();
        let mut list = div()
            .id("summary-fields")
            .track_scroll(&edit.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut found = false;
        for (i, key) in cols.order.iter().enumerate() {
            let name = cols.titles.get(key).unwrap_or(key);
            if !name.to_lowercase().contains(&query) && !key.to_lowercase().contains(&query) {
                continue;
            }
            found = true;
            let name = if name == key {
                key.clone()
            } else {
                format!("{name} · {key}")
            };
            let func = s.rules.get(key).map_or("Без сводки", |v| title(v));
            list = list.child(button(
                100 + i,
                format!("{name}   ·   {func}"),
                s.selected == i,
                Action::Column(i),
            ));
        }
        if !found {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(list.child("Нет видимых столбцов с таким именем"));
        }
        let key = &cols.order[s.selected];
        let current = s.rules.get(key).map(String::as_str);
        let mut options = div().flex().flex_wrap().gap_1().child(button(
            1,
            "Без сводки".into(),
            current.is_none(),
            Action::Remove,
        ));
        for (i, name) in s.custom.iter().enumerate() {
            let lang = self.appearance.language;
            options = options.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(button(
                        1_100_000 + 3 * i,
                        format!("ƒ · {name}"),
                        current == Some(name.as_str()),
                        Action::Custom(i),
                    ))
                    .child(button(
                        1_100_001 + 3 * i,
                        lang.text("Переименовать", "Rename").into(),
                        false,
                        Action::Manage(i, Mode::Rename),
                    ))
                    .child(button(
                        1_100_002 + 3 * i,
                        lang.text("Удалить", "Delete").into(),
                        false,
                        Action::Manage(i, Mode::Delete),
                    )),
            );
        }
        for (i, (name, label)) in FUNCTIONS.into_iter().enumerate() {
            if s.custom.iter().any(|k| k == name) {
                continue;
            }
            options = options.child(button(
                10 + i,
                label.into(),
                current == Some(name),
                Action::Function(name),
            ));
        }
        div().flex().flex_col().flex_1().min_h_0().gap_2()
            .child(list)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("Столбец · {key}")))
            .child(div().id("summary-functions").max_h(px(190.)).overflow_y_scroll().child(options))
            .child(div().flex().flex_wrap().gap_2()
                .child(button(3,"＋ Создать сводку".into(),false,Action::Define(true)))
                .when(current.is_some_and(|k|s.custom.iter().any(|name|name==k)),|d|
                    d.child(button(4,"Изменить формулу".into(),false,Action::Define(false)))))
            .child(if current == Some("Range") {
                "Размах — разность крайних значений. Выберите столбец чисел, дат или длительностей. Пустые ячейки пропускаются."
            } else {
                "Числовые функции учитывают только числа. При группировке каждая группа получает отдельный итог."
            })
            .child(button(2,format!("Снять все сводки · {}",s.rules.len()),false,Action::Clear))
    }
}

impl Editor {
    pub fn composing(&self, cx: &App) -> bool {
        self.draft
            .as_ref()
            .is_some_and(|d| d.name.read(cx).is_composing() || d.expression.read(cx).is_composing())
    }
    pub fn name(&self, cx: &App) -> Option<String> {
        let d = self.draft.as_ref()?;
        match d.mode {
            Mode::Rename => return Some(d.name.read(cx).value().trim().to_owned()),
            Mode::Delete => return None,
            Mode::Formula => {}
        }
        Some(
            d.existing
                .clone()
                .unwrap_or_else(|| d.name.read(cx).value().trim().to_owned()),
        )
    }
    pub fn signature(&self, cx: &App) -> SharedString {
        let change = self.draft.as_ref().map(|d| {
            (
                &d.key,
                self.name(cx),
                &d.existing,
                d.mode as u8,
                d.name.read(cx).value().to_string(),
                d.expression.read(cx).value().to_string(),
            )
        });
        serde_json::json!({"summaries":self.rules,"definition":change})
            .to_string()
            .into()
    }
    pub fn plan(
        &self,
        v: &Vault,
        path: &str,
        doc: &Document,
        cx: &App,
    ) -> vault::Result<RenamePlan> {
        let Some(d) = &self.draft else {
            return v.plan_base_summaries(path, doc, &self.rules);
        };
        if d.mode != Mode::Formula {
            let old = d.existing.as_deref().ok_or("Нет имени сводки")?;
            if self.rules != doc.summary_rules()? {
                return Err("Проверьте назначения сводок".into());
            }
            if d.mode == Mode::Delete && d.name.read(cx).value().as_ref() != old {
                return Err("Введите точное имя удаляемой сводки".into());
            }
            return v.plan_base_summary_name(path, doc, old, self.name(cx).as_deref());
        }
        let name = self.name(cx).ok_or("Нет имени сводки")?;
        let mut rules = self.rules.clone();
        rules.insert(d.key.clone(), name.clone());
        v.plan_base_summary_edit(
            path,
            doc,
            &rules,
            Some((&name, &d.expression.read(cx).value(), d.existing.is_none())),
        )
    }
}
impl Desk {
    pub(super) fn summary_draft(&self, edit: &Edit, d: &Draft, cx: &Context<Self>) -> Div {
        let stage = edit.stage.clone();
        let mut form = div().flex().flex_col().min_h_0().gap_2();
        let lang = self.appearance.language;
        if d.mode == Mode::Formula {
            form = form.child(format!("Столбец · {}", d.key));
            form = if let Some(name) = &d.existing {
                form.child(format!("Изменение общей сводки · {name}"))
            } else {
                form.child(Input::new(&d.name))
            };
            form=form.child(Input::new(&d.expression))
            .child("values содержит значения столбца в текущей группе. Формула общая для всех представлений базы.")
            .child("Для подсчёта заполненных значений используйте values.filter(!value.isEmpty()).length");
        } else {
            let old = d.existing.as_deref().unwrap_or_default();
            let prompt = if d.mode == Mode::Rename {
                lang.text(
                    "Переименовать во всех представлениях",
                    "Rename in all views",
                )
            } else {
                lang.text(
                    "Для удаления неиспользуемой сводки введите её имя",
                    "Enter the unused summary name to delete it",
                )
            };
            form = form
                .child(format!("{prompt} · {old}"))
                .child(Input::new(&d.name));
        }
        form.child(
            div()
                .id("summary-discard")
                .cursor_pointer()
                .text_color(self.accent())
                .child(lang.text(
                    "Отменить и вернуться к столбцам",
                    "Cancel and return to columns",
                ))
                .on_click(cx.listener(move |desk, _, w, cx| {
                    let Some(e) = desk.base.as_mut().and_then(|v| v.edit.as_mut()) else {
                        return;
                    };
                    if !Arc::ptr_eq(&stage, &e.stage) || e.plan.is_some() || e.composing(cx) {
                        return;
                    }
                    let Some(s) = &mut e.summaries else { return };
                    s.draft = None;
                    e.error = None;
                    e.stage = Arc::new(());
                    e.input.update(cx, |field, cx| field.focus(w, cx));
                    cx.notify();
                })),
        )
    }
}
