use super::*;
use std::collections::BTreeMap;

pub(super) struct Editor {
    saved: BTreeMap<String, String>,
    drafts: BTreeMap<Option<String>, (String, bool)>,
    pub selected: Option<String>,
    pub expression: Entity<InputState>,
    pub show: bool,
}

impl Editor {
    pub fn new(saved: BTreeMap<String, String>, w: &mut Window, cx: &mut Context<Desk>) -> Self {
        Self {
            saved,
            drafts: BTreeMap::new(),
            selected: None,
            show: true,
            expression: cx
                .new(|cx| InputState::new(w, cx).placeholder("Например, file.name.upper()")),
        }
    }
    pub fn name<'a>(&'a self, input: &'a str) -> &'a str {
        self.selected.as_deref().unwrap_or_else(|| input.trim())
    }
    pub fn signature(&self, input: &str, cx: &App) -> SharedString {
        serde_json::json!({"name":self.name(input),"expression":self.expression.read(cx).value().to_string(),"create":self.selected.is_none(),"show":self.show}).to_string().into()
    }
}
impl Desk {
    pub(super) fn formula_form(
        &self,
        edit: &Edit,
        f: &Editor,
        cols: &vault::bases::Columns,
        cx: &Context<Self>,
    ) -> Div {
        let mut area = div().flex().flex_col().min_h_0().gap_2();
        if let Some(key) = &f.selected {
            area = area.child(div().truncate().child(format!("Изменение · formula.{key}")));
        } else {
            area = area.child(Input::new(&edit.input))
        }
        area = area.child(Input::new(&f.expression)).child(
            "Формула общая для всей базы. Проверка покажет значения текущего представления.",
        );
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
        let mut list = div()
            .id("formula-list")
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll();
        for (i, key) in std::iter::once(None)
            .chain(f.saved.keys().map(Some))
            .enumerate()
        {
            let selected = f.selected.as_ref() == key;
            let name = key.cloned();
            let text = match key {
                Some(k) => format!("formula.{k}  =  {}", f.saved[k]),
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
                                    .and_then(|k| f.saved.get(k))
                                    .cloned()
                                    .unwrap_or_default(),
                                name.is_none(),
                            )
                        });
                        f.selected = name.clone();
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
