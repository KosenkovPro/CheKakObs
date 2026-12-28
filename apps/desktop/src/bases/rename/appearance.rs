use super::*;
use vault::bases::{Appearance, Marker, Presentation, Table};

pub(in crate::bases) struct Editor {
    initial: Appearance,
    handles: [FocusHandle; 2],
    pub text: String,
    width: Entity<InputState>,
    aspect: Entity<InputState>,
    contain: bool,
    marker: Marker,
    indent: bool,
}
impl Editor {
    pub fn new(initial: Appearance, w: &mut Window, cx: &mut Context<Desk>) -> vault::Result<Self> {
        let (text, width, aspect, contain, marker, indent) = match &initial.presentation {
            Presentation::Cards {
                width,
                aspect,
                contain,
            } => (
                initial.image.clone(),
                *width,
                *aspect,
                *contain,
                Marker::None,
                false,
            ),
            Presentation::List {
                marker,
                separator,
                indent,
            } => {
                let quoted = serde_json::to_string(separator).map_err(|e| e.to_string())?;
                (
                    quoted[1..quoted.len() - 1].to_owned(),
                    200.,
                    1.,
                    false,
                    marker.clone(),
                    *indent,
                )
            }
            Presentation::Table => return Err("Выберите список или карточки".into()),
        };
        let width = cx.new(|cx| InputState::new(w, cx).default_value(width.to_string()));
        let aspect = cx.new(|cx| InputState::new(w, cx).default_value(aspect.to_string()));
        Ok(Self {
            handles: [
                width.read(cx).focus_handle(cx),
                aspect.read(cx).focus_handle(cx),
            ],
            initial,
            text,
            width,
            aspect,
            contain,
            marker,
            indent,
        })
    }
    pub fn focused(&self, w: &Window) -> bool {
        self.handles.iter().any(|h| h.is_focused(w))
    }
    pub fn inputs(&self) -> [Entity<InputState>; 2] {
        [self.width.clone(), self.aspect.clone()]
    }
    pub fn change(
        &mut self,
        input: &Entity<InputState>,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        let a = self;
        match &action {
            Action::Fit(v) => a.contain = *v,
            Action::Marker(v) => a.marker = v.clone(),
            Action::Indent(v) => a.indent = *v,
            Action::Input(v) => input.update(cx, |field, cx| field.set_value(v.clone(), w, cx)),
            Action::Aspect(v) => a.aspect.update(cx, |field, cx| field.set_value(*v, w, cx)),
            Action::Defaults => {
                a.width
                    .update(cx, |field, cx| field.set_value("200", w, cx));
                a.aspect.update(cx, |field, cx| field.set_value("1", w, cx));
                a.contain = false;
                a.marker = Marker::Bullet;
                a.indent = true;
                input.update(cx, |field, cx| {
                    field.set_value(if a.cards() { "" } else { ", " }, w, cx)
                });
            }
        }
    }
    pub fn composing(&self, cx: &App) -> bool {
        self.width.read(cx).is_composing() || self.aspect.read(cx).is_composing()
    }
    pub fn cards(&self) -> bool {
        matches!(self.initial.presentation, Presentation::Cards { .. })
    }
    pub fn signature(&self, text: &str, cx: &App) -> SharedString {
        serde_json::json!({"input":text,"width":self.width.read(cx).value().to_string(),"aspect":self.aspect.read(cx).value().to_string(),"contain":self.contain,"marker":format!("{:?}",self.marker),"indent":self.indent}).to_string().into()
    }
    pub fn settings(&self, text: &str, cx: &App) -> vault::Result<Appearance> {
        if self.cards() {
            let number = |field: &Entity<InputState>| {
                field
                    .read(cx)
                    .value()
                    .trim()
                    .replace(',', ".")
                    .parse::<f32>()
                    .map_err(|_| "Введите ширину и пропорции числами".to_owned())
            };
            Ok(Appearance {
                presentation: Presentation::Cards {
                    width: number(&self.width)?,
                    aspect: number(&self.aspect)?,
                    contain: self.contain,
                },
                image: text.trim().to_owned(),
            })
        } else {
            let separator = serde_json::from_str::<String>(&format!("\"{text}\""))
                .map_err(|_| "Проверьте экранирование разделителя")?;
            Ok(Appearance {
                presentation: Presentation::List {
                    marker: self.marker.clone(),
                    indent: self.indent,
                    separator,
                },
                image: self.initial.image.clone(),
            })
        }
    }
}
#[derive(Clone)]
pub(in crate::bases) enum Action {
    Fit(bool),
    Marker(Marker),
    Indent(bool),
    Input(String),
    Aspect(&'static str),
    Defaults,
}
impl Desk {
    pub(super) fn appearance_form(
        &self,
        edit: &Edit,
        a: &Editor,
        cols: &vault::bases::Columns,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let stage = edit.stage.clone();
        self.appearance_controls(
            &edit.input,
            &edit.scroll,
            a,
            cols,
            cx,
            move |s, action, w, cx| {
                let Some(e) = s.base.as_mut().and_then(|v| v.edit.as_mut()) else {
                    return;
                };
                if !Arc::ptr_eq(&stage, &e.stage) || e.plan.is_some() || e.composing(cx) {
                    return;
                }
                let Some(a) = &mut e.appearance else { return };
                a.change(&e.input, action, w, cx);
                e.stage = Arc::new(());
                e.error = None;
                cx.notify()
            },
        )
    }

    pub(in crate::bases) fn appearance_controls(
        &self,
        input: &Entity<InputState>,
        scroll: &ScrollHandle,
        a: &Editor,
        cols: &vault::bases::Columns,
        cx: &Context<Self>,
        handler: impl Fn(&mut Desk, Action, &mut Window, &mut Context<Desk>) + Clone + 'static,
    ) -> AnyElement {
        let tint = self.selected();
        let button = |id: usize, label: String, active: bool, action: Action| {
            let handle = handler.clone();
            div()
                .id(("base-look", id))
                .role(Role::Button)
                .aria_label(label.clone())
                .cursor_pointer()
                .px_2()
                .py_1()
                .rounded_md()
                .hover(move |d| d.bg(tint))
                .when(active, |d| d.bg(tint))
                .child(label)
                .on_click(cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    handle(s, action.clone(), w, cx);
                }))
        };
        let row = || div().flex().flex_wrap().gap_1().items_center();
        let mut form = div().flex().flex_col().gap_2();
        if a.cards() {
            let query = input.read(cx).value();
            let needle = query.trim().to_lowercase();
            let mut list = div()
                .id("cover-properties")
                .track_scroll(scroll)
                .max_h(px(105.))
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
                    100 + i,
                    if key == label {
                        key.clone()
                    } else {
                        format!("{label} · {key}")
                    },
                    key == query.as_ref(),
                    Action::Input(key.clone()),
                ));
            }
            form = form
                .child(list)
                .child(button(
                    1,
                    "Без обложки".into(),
                    query.is_empty(),
                    Action::Input(String::new()),
                ))
                .child("Ширина карточки · 60–1200")
                .child(Input::new(&a.width))
                .child("Ширина обложки / высота · 0,1–10")
                .child(Input::new(&a.aspect))
                .child(
                    row()
                        .child(button(2, "Квадрат".into(), false, Action::Aspect("1")))
                        .child(button(3, "4:3".into(), false, Action::Aspect("1.3333334")))
                        .child(button(4, "16:9".into(), false, Action::Aspect("1.7777778"))),
                )
                .child(
                    row()
                        .child(button(
                            5,
                            "Заполнить".into(),
                            !a.contain,
                            Action::Fit(false),
                        ))
                        .child(button(6, "Вместить".into(), a.contain, Action::Fit(true))),
                );
        } else {
            form=form.child(r#"Разделитель применяется в одну строку. Для переноса используйте \n, для кавычки — \"."#)
                .child(row().child(button(7,"Запятая".into(),false,Action::Input(", ".into()))).child(button(8,"Точка".into(),false,Action::Input(" · ".into()))).child(button(9,"Тире".into(),false,Action::Input(" — ".into()))))
                .child("Маркеры").child(row().child(button(10,"• Точки".into(),a.marker==Marker::Bullet,Action::Marker(Marker::Bullet))).child(button(11,"1. Номера".into(),a.marker==Marker::Number,Action::Marker(Marker::Number))).child(button(12,"Нет".into(),a.marker==Marker::None,Action::Marker(Marker::None))))
                .child("Свойства").child(row().child(button(13,"С отступом".into(),a.indent,Action::Indent(true))).child(button(14,"В одну строку".into(),!a.indent,Action::Indent(false))));
        }
        div()
            .id("base-look-options")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(form.child(button(15, "По умолчанию".into(), false, Action::Defaults)))
            .into_any_element()
    }
}
pub(crate) struct Sample {
    layout: Presentation,
    fields: Vec<(String, String)>,
    cover: Option<Cover>,
    index: usize,
}
impl Sample {
    pub fn new(t: &Table) -> Option<Self> {
        if t.presentation == Presentation::Table {
            return None;
        }
        let index = t
            .rows
            .iter()
            .position(|r| matches!(r.cover, Some(Cover::Image(_) | Cover::Color(_))))
            .unwrap_or(0);
        let row = t.rows.get(index)?;
        Some(Self {
            layout: t.presentation.clone(),
            fields: t
                .headers
                .iter()
                .cloned()
                .zip(row.cells.iter().cloned())
                .collect(),
            cover: row.cover.clone(),
            index,
        })
    }
    pub fn image(&self) -> Option<&str> {
        match &self.cover {
            Some(Cover::Image(p)) => Some(p),
            _ => None,
        }
    }
    pub fn render(&self, desk: &Desk) -> Div {
        let mut item = div()
            .rounded_md()
            .border_1()
            .border_color(desk.selected())
            .overflow_hidden();
        match &self.layout {
            Presentation::Cards {
                width,
                aspect,
                contain,
            } => {
                item = item.w(px(*width));
                if let Some(cover) = &self.cover {
                    item = item.child(desk.base_cover_frame(cover, *aspect, *contain));
                }
                let mut fields = div().p_3().flex().flex_col().gap_2();
                for (i, (key, value)) in self.fields.iter().enumerate() {
                    if i == 0 {
                        fields = fields.child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(value.clone()),
                        )
                    } else if !value.is_empty() {
                        fields = fields
                            .child(div().text_sm().opacity(0.65).truncate().child(key.clone()))
                            .child(div().truncate().child(value.clone()))
                    }
                }
                item = item.child(fields);
            }
            Presentation::List {
                marker,
                indent,
                separator,
            } => {
                item = item.px_3().py_2();
                let prefix = match marker {
                    Marker::None => String::new(),
                    Marker::Bullet => "•  ".into(),
                    Marker::Number => format!("{}.  ", self.index + 1),
                };
                if *indent {
                    for (i, (_, value)) in self.fields.iter().enumerate() {
                        if i == 0 {
                            item = item.child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("{prefix}{value}")),
                            )
                        } else if !value.is_empty() {
                            item = item.child(div().pl_6().child(value.clone()))
                        }
                    }
                } else {
                    item = item.child(
                        prefix
                            + &self
                                .fields
                                .iter()
                                .map(|(_, v)| v.as_str())
                                .filter(|v| !v.is_empty())
                                .collect::<Vec<_>>()
                                .join(separator),
                    )
                }
            }
            Presentation::Table => {}
        }
        div()
            .pb_2()
            .child(format!("Образец · строка {}", self.index + 1))
            .child(item)
    }
}
