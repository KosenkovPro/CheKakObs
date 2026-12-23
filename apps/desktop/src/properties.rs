use super::*;
use vault::properties::{self as yaml, Action as Op, Format, Kind};

pub(super) struct Edit {
    pub heading: String,
    pub value: String,
    key: String,
    pub op: Op,
    pub extra: Option<Entity<InputState>>,
    pub confirm: bool,
    inline: bool,
    boolean: bool,
    path: String,
    revision: String,
    month: Option<String>,
}

impl Desk {
    pub(super) fn inline_field(&self, cx: &App) -> Option<&picker::Picker> {
        let p = self.picker.as_ref()?;
        let picker::Mode::Property(edit) = &p.mode else {
            return None;
        };
        let t = self.tabs.get(self.active)?;
        (edit.inline
            && self.workspace.live
            && self.workspace.properties
            && !self.preview()
            && !self.special_view()
            && self.graph.is_none()
            && t.n.path == edit.path
            && t.n.rev == edit.revision
            && t.live.1.property_rows.get() > 0
            && t.e.read(cx).display_map().is_folded_at(0))
        .then_some(p)
    }

    fn edit_field(
        &mut self,
        cmd: Cmd,
        inline: bool,
        owner: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker.is_some() {
            return;
        }
        if !inline && !self.focus_sidebar_note(RightTab::Properties, owner, w, cx) {
            return;
        }
        self.action(cmd, w, cx);
        if !inline {
            return;
        }
        let Some(p) = &mut self.picker else { return };
        let picker::Mode::Property(edit) = &mut p.mode else {
            return;
        };
        edit.inline = true;
        if edit.boolean {
            let value = if edit.value == "true" {
                "false"
            } else {
                "true"
            };
            self.choose_property_value(value, w, cx);
            self.apply_property(w, cx);
        } else {
            let len = edit.value.len();
            p.input.update(cx, |q, cx| q.set_selected_range(0..len, cx));
        }
        cx.notify();
    }

    fn field_input(&self, p: &picker::Picker, cx: &Context<Self>) -> Div {
        let input = p.input.clone();
        let accent = self.accent();
        let hover = self.selected();
        let controls = div()
            .id("inline-value")
            .flex()
            .w_full()
            .items_center()
            .gap_1()
            .on_mouse_down_out(cx.listener(move |s, _, w, cx| {
                if s.picker.as_ref().is_some_and(|p| p.input == input)
                    && !input.read(cx).is_composing()
                {
                    s.dismiss_picker(w, cx);
                }
            }))
            .child(div().min_w_0().flex_1().child(Input::new(&p.input)))
            .child(
                div()
                    .id("apply-value")
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(accent)
                    .hover(move |d| d.bg(hover))
                    .child("✓")
                    .tooltip(|w, cx| {
                        gpui_component::tooltip::Tooltip::new("Сохранить · Enter").build(w, cx)
                    })
                    .on_click(cx.listener(|s, _, w, cx| s.apply_property(w, cx))),
            )
            .child(
                div()
                    .id("cancel-value")
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover))
                    .child("×")
                    .tooltip(|w, cx| {
                        gpui_component::tooltip::Tooltip::new("Отменить · Esc").build(w, cx)
                    })
                    .on_click(cx.listener(|s, _, w, cx| s.dismiss_picker(w, cx))),
            )
            .child(
                div()
                    .id("expand-value")
                    .when(cfg!(all(test, windows)), |d| {
                        #[cfg(all(test, windows))]
                        let d = smoke::toolbar_point(d, 80111);
                        d
                    })
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover))
                    .child("…")
                    .tooltip(|w, cx| {
                        gpui_component::tooltip::Tooltip::new("Открыть редактор свойства")
                            .build(w, cx)
                    })
                    .on_click(cx.listener(|s, _, w, cx| {
                        if let Some(p) = &mut s.picker
                            && let picker::Mode::Property(edit) = &mut p.mode
                        {
                            edit.inline = false;
                            p.input.update(cx, |q, cx| q.focus(w, cx));
                            cx.notify();
                        }
                    })),
            );
        #[cfg(all(test, windows))]
        let controls = smoke::toolbar_point(controls, 80109);
        div()
            .flex()
            .flex_col()
            .w_full()
            .child(controls)
            .when(!p.error.is_empty(), |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(rgb(0xdf647b))
                        .child(p.error.clone()),
                )
            })
    }

    pub(super) fn properties_view(&self, t: &Tab, cx: &Context<Self>) -> impl IntoElement {
        self.property_fields(t, false, cx)
    }

    pub(super) fn inline_properties(&self, t: &Tab, cx: &Context<Self>) -> impl IntoElement {
        let editor = t.e.clone();
        let rows = t.live.1.property_rows.get();
        let fields = self.property_fields(t, true, cx);
        let scroll = t.live.1.property_scroll.clone();
        canvas(
            move |bounds, w, cx| {
                let state = editor.read(cx);
                if !state.display_map().is_folded_at(0) || state.is_composing() {
                    return None;
                }
                let heading = state.range_to_bounds(&(0..3))?;
                let origin = point(heading.left(), heading.bottom());
                let width = bounds.right() - origin.x - px(16.);
                let height = heading.size.height * rows as f32;
                if width < px(60.)
                    || origin.y >= bounds.bottom()
                    || origin.y + height <= bounds.top()
                {
                    return None;
                }
                let mut form = div()
                    .id(("inline-properties", editor.entity_id()))
                    .occlude()
                    .w(width)
                    .h(height)
                    .relative()
                    .child(
                        div()
                            .id("property-list")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&scroll)
                            .text_sm()
                            .pr_3()
                            .py_1()
                            .child(fields),
                    )
                    .child(
                        gpui_component::scroll::Scrollbar::vertical(&scroll)
                            .mode(gpui_component::scroll::ScrollbarMode::Always),
                    )
                    .into_any_element();
                form.layout_as_root(size(width, height).map(AvailableSpace::Definite), w, cx);
                form.prepaint_at(origin, w, cx);
                Some(form)
            },
            |_, mut form, w, cx| {
                if let Some(form) = form.as_mut() {
                    form.paint(w, cx);
                }
            },
        )
        .absolute()
        .inset_0()
    }

    fn property_fields(&self, t: &Tab, inline: bool, cx: &Context<Self>) -> Div {
        let owner = t.e.entity_id();
        let mut panel = div().flex().flex_col().gap_1();
        let fields = match yaml::fields(&t.n.text) {
            Err(e) => return panel.child(div().py_2().text_xs().child(e)),
            Ok(fields) => fields,
        };
        if !inline {
            panel = panel.child(
                div()
                    .text_xs()
                    .py_2()
                    .child(format!("СВОЙСТВА · {}", fields.len())),
            );
        }
        let mut id = 0usize;
        for field in fields {
            let command =
                |op| Cmd::Property(field.key.clone(), op, t.n.path.clone(), t.n.rev.clone());
            let editing = if inline {
                self.inline_field(cx).and_then(|p| match &p.mode {
                    picker::Mode::Property(edit) if edit.key == field.key => Some((p, edit.op)),
                    _ => None,
                })
            } else {
                None
            };
            let rename = command(Op::Rename);
            let append = command(Op::Append);
            let mut values = div().flex().flex_wrap().gap_1();
            let empty = field.values.is_empty();
            for (i, v) in field.values.into_iter().enumerate() {
                id += 1;
                if let Some((p, Op::Value(index))) = editing
                    && i == index
                {
                    values = values.child(self.field_input(p, cx));
                    continue;
                }
                let cmd = command(Op::Value(i));
                let color = self.selected();
                let label = match v.kind {
                    Kind::Date => format!("▦  {}", v.text),
                    Kind::Boolean => {
                        if v.text == "true" {
                            "☑".into()
                        } else {
                            "☐".into()
                        }
                    }
                    _ if v.text.is_empty() => "Пусто".into(),
                    _ => v.text,
                };
                values = values.child(
                    div()
                        .id(("prop", id))
                        .when(!inline && id == 1, |d| {
                            #[cfg(all(test, windows))]
                            let d = smoke::toolbar_point(d, 188600);
                            d
                        })
                        .when(inline, |d| {
                            #[cfg(all(test, windows))]
                            let d = if id == 1 {
                                smoke::toolbar_point(d, 80108)
                            } else if id == 2 {
                                smoke::toolbar_point(d, 80110)
                            } else {
                                d
                            };
                            d
                        })
                        .rounded_md()
                        .px_2()
                        .py_1()
                        .max_w_full()
                        .truncate()
                        .cursor_pointer()
                        .when(field.list, |d| d.bg(color))
                        .hover(move |d| d.bg(color).underline())
                        .child(label)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.edit_field(cmd.clone(), inline, owner, w, cx)
                        })),
                );
            }
            if let Some((p, Op::Append)) = editing {
                values = values.child(self.field_input(p, cx));
            } else if field.list || empty {
                values = values.child(
                    div()
                        .id(("append-property", field.row))
                        .when(inline, |d| {
                            #[cfg(all(test, windows))]
                            let d = smoke::toolbar_point(d, 80112);
                            d
                        })
                        .px_2()
                        .py_1()
                        .cursor_pointer()
                        .rounded_md()
                        .hover(|d| d.underline())
                        .child(if empty { "+ Значение" } else { "+" })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.edit_field(append.clone(), inline, owner, w, cx)
                        })),
                );
            }
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id(("property-name", field.row))
                            .cursor_pointer()
                            .hover(|d| d.underline())
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if inline
                                    || s.focus_sidebar_note(RightTab::Properties, owner, w, cx)
                                {
                                    s.action(rename.clone(), w, cx)
                                }
                            }))
                            .w(relative(if inline { 0.28 } else { 0.38 }))
                            .truncate()
                            .text_xs()
                            .child(field.key),
                    )
                    .child(values.flex_1().min_w_0()),
            );
        }
        if inline {
            panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .text_xs()
                    .child(self.btn(
                        80106,
                        "+ Добавить свойство".into(),
                        Cmd::AddInlineProperty,
                        cx,
                    ))
                    .child(self.btn(80107, "YAML".into(), Cmd::Jump(0), cx)),
            )
        } else {
            panel.child(self.btn(
                80101,
                "+ Добавить свойство".into(),
                Cmd::AddPanelProperty(owner),
                cx,
            ))
        }
    }

    pub(super) fn add_property(
        &mut self,
        inline: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.workspace.properties || !self.sync(w, cx) {
            return Ok(());
        }
        self.leave_graph();
        let tab = self.tabs.get(self.active).ok_or("Откройте заметку")?;
        yaml::fields(&tab.n.text)?;
        let extra = cx.new(|cx| InputState::new(w, cx).placeholder("Значение"));
        cx.subscribe(
            &extra,
            |s, q, ev: &gpui_component::input::InputEvent, cx| {
                if matches!(ev, gpui_component::input::InputEvent::Change)
                    && let Some(p) = &mut s.picker
                    && let picker::Mode::Property(edit) = &p.mode
                    && edit.extra.as_ref() == Some(&q)
                {
                    p.error.clear();
                    cx.notify();
                }
            },
        )
        .detach();
        let edit = Edit {
            heading: "Добавить свойство".into(),
            key: String::new(),
            value: String::new(),
            op: Op::Add(Format::Text),
            confirm: false,
            extra: Some(extra),
            inline: false,
            boolean: false,
            path: tab.n.path.clone(),
            revision: tab.n.rev.clone(),
            month: None,
        };
        if !inline {
            self.right = true;
            self.history = None;
        }
        self.start_picker(picker::Mode::Property(edit), w, cx);
        Ok(())
    }

    pub(super) fn open_property(
        &mut self,
        key: String,
        op: Op,
        path: String,
        revision: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.workspace.properties || !self.sync(w, cx) {
            return Ok(());
        }
        let tab = self.tabs.get(self.active).ok_or("Откройте заметку")?;
        if tab.n.rev != revision || tab.n.path != path {
            return Err("Заметка изменилась. Выберите свойство ещё раз".into());
        }
        let fields = yaml::fields(&tab.n.text)?;
        let field = fields
            .iter()
            .find(|f| f.key == key)
            .ok_or("Свойство не найдено")?;
        let (heading, initial, month) = match op {
            Op::Rename => (format!("Переименовать свойство «{key}»"), key.clone(), None),
            Op::Append => (format!("{key} · Добавить значение"), String::new(), None),
            Op::Value(index) => {
                let value = field.values.get(index).ok_or("Значение не найдено")?;
                let kind = match value.kind {
                    Kind::Text => "Текст",
                    Kind::Number => "Число",
                    Kind::Boolean => "true / false",
                    Kind::Date => "Дата · ГГГГ-ММ-ДД",
                };
                (
                    format!("{key}   ·   {kind}"),
                    value.text.clone(),
                    (value.kind == Kind::Date).then(|| value.text.clone()),
                )
            }
            _ => return Err("Выберите свойство".into()),
        };
        let edit = Edit {
            heading,
            inline: false,
            boolean: matches!(op,Op::Value(i) if field.values[i].kind==Kind::Boolean),
            key,
            op,
            extra: None,
            confirm: false,
            path,
            revision,
            value: initial,
            month,
        };
        self.start_picker(picker::Mode::Property(edit), w, cx);
        Ok(())
    }

    fn patch_property(
        &mut self,
        deleting: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let p = self.picker.as_ref().ok_or("Закрыто")?;
        let picker::Mode::Property(edit) = &p.mode else {
            return Err("Выберите свойство".into());
        };
        let tab = self.tabs.get(self.active).ok_or("Откройте заметку")?;
        let editor = tab.e.read(cx);
        if !self.workspace.properties
            || tab.n.path != edit.path
            || tab.n.rev != edit.revision
            || tab.conflict.is_some()
            || self.v.changed(&edit.path, &edit.revision)
            || editor.value().as_ref() != tab.n.text
        {
            return Err("Заметка изменилась. Закройте окно и проверьте новую версию".into());
        }
        if editor.is_composing()
            || p.input.read(cx).is_composing()
            || edit
                .extra
                .as_ref()
                .is_some_and(|q| q.read(cx).is_composing())
        {
            return Err("Завершите ввод".into());
        }
        let input = p.input.read(cx).value();
        let (span, token) = if deleting && edit.confirm && edit.op == Op::Rename {
            yaml::change(&tab.n.text, Op::Delete, &edit.key, "")?
        } else if deleting || edit.confirm {
            return Err("Для удаления нажмите кнопку подтверждения".into());
        } else if let Some(extra) = &edit.extra {
            yaml::change(&tab.n.text, edit.op, &input, &extra.read(cx).value())?
        } else {
            yaml::change(&tab.n.text, edit.op, &edit.key, &input)?
        };
        let changed = tab.n.text[span.clone()] != token;
        // A form edit replaces one YAML token. Keep body selections on the same text.
        let mut selections = editor.selections();
        let preserve = tab.live.1.property_rows.get() != 0
            && selections.iter().all(|(r, _)| r.start >= span.end);
        if preserve {
            for (r, _) in &mut selections {
                *r = (r.start - span.len() + token.len())..(r.end - span.len() + token.len());
            }
        }
        let e = tab.e.clone();
        let detached = tab.popout;
        if changed {
            self.in_note_window(tab, w, cx, |w, cx| {
                e.update(cx, |editor, cx| {
                    editor.set_selections(vec![(span, false)], cx);
                    editor.replace(token, w, cx);
                    if preserve {
                        editor.set_selections(selections, cx);
                    }
                });
                Ok(())
            })?;
            self.tabs[self.active].reading = false;
        }
        self.dismiss_picker(w, cx);
        if changed {
            if let Some(h) = detached {
                self.select_window(h, e.entity_id(), cx);
            } else {
                self.focus_document(w, cx);
            }
            self.status = "Свойство изменено · Ctrl+Z для отмены".into();
            self.sync(w, cx);
        }
        Ok(())
    }

    pub(super) fn apply_property(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.patch_property(false, w, cx)
            && let Some(p) = &mut self.picker
        {
            p.error = e;
        }
        cx.notify();
    }
    pub(super) fn delete_property(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.picker
            && let picker::Mode::Property(edit) = &mut p.mode
            && edit.op == Op::Rename
        {
            if !edit.confirm {
                edit.confirm = true;
                edit.heading = format!("Удалить свойство «{}» со всеми значениями?", edit.key);
                p.error.clear();
            } else if let Err(e) = self.patch_property(true, w, cx)
                && let Some(p) = &mut self.picker
            {
                p.error = e;
            }
            cx.notify();
        }
    }

    pub(super) fn property_form(
        &self,
        edit: &Edit,
        query: &str,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let bg = self.selected();
        let extra_text = edit.extra.as_ref().map(|q| q.read(cx).value());
        let current = extra_text.as_ref().map_or(query, |text| text.as_ref());
        let mut form = div().flex().flex_col().gap_2();
        if let Some(extra) = &edit.extra {
            let mut types = div().flex().flex_wrap().gap_1();
            for (i, (kind, label)) in [
                (Format::Text, "Текст"),
                (Format::Number, "Число"),
                (Format::Date, "Дата"),
                (Format::Boolean, "Флажок"),
                (Format::List, "Список"),
            ]
            .into_iter()
            .enumerate()
            {
                types = types.child(
                    div()
                        .id(("prop-type", i))
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .when(edit.op == Op::Add(kind), |d| d.bg(bg))
                        .hover(move |d| d.bg(bg))
                        .child(label)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(p) = &mut s.picker
                                && let picker::Mode::Property(edit) = &mut p.mode
                            {
                                edit.op = Op::Add(kind);
                                edit.boolean = kind == Format::Boolean;
                                edit.month = if kind == Format::Date {
                                    edit.extra
                                        .as_ref()
                                        .map(|e| e.read(cx).value().to_string())
                                        .filter(|s| yaml::month(s, 0).is_some())
                                        .or_else(|| {
                                            vault::Journal::default().clock_text(false).ok()
                                        })
                                } else {
                                    None
                                };
                                p.error.clear();
                                cx.notify();
                            }
                        })),
                );
            }
            form = form
                .child(types)
                .child(Input::new(extra))
                .child(div().text_xs().child(match edit.op {
                    Op::Add(Format::List) => "Введите первый элемент или оставьте список пустым",
                    Op::Add(Format::Date) => "ГГГГ-ММ-ДД",
                    Op::Add(Format::Boolean) => "true или false",
                    Op::Add(Format::Number) => "Десятичный разделитель — точка",
                    _ => "Кавычки добавятся автоматически",
                }));
        }
        if edit.boolean {
            let mut buttons = div().flex().gap_2();
            for (id, value, label) in [
                ("yes", "true", "☑ Отмечено"),
                ("no", "false", "☐ Не отмечено"),
            ] {
                buttons = buttons.child(
                    div()
                        .id(id)
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .when(current == value, |d| d.bg(bg))
                        .hover(move |d| d.bg(bg))
                        .child(label)
                        .on_click(
                            cx.listener(move |s, _, w, cx| s.choose_property_value(value, w, cx)),
                        ),
                );
            }
            form = form.child(buttons);
        }
        if edit.op == Op::Rename {
            form = form.child(
                div()
                    .id("remove-property")
                    .cursor_pointer()
                    .text_color(rgb(0xe27179))
                    .p_2()
                    .child(if edit.confirm {
                        "Подтвердить удаление"
                    } else {
                        "Удалить свойство…"
                    })
                    .on_click(cx.listener(|s, _, w, cx| s.delete_property(w, cx))),
            );
            if edit.confirm {
                return form;
            }
        }
        if let Some(month) = edit.month.as_deref().and_then(|s| yaml::month(s, 0)) {
            let date = month.first.to_string();
            let mut header = div().flex().items_center().justify_between();
            for step in [-1, 0, 1] {
                if step == 0 {
                    header = header.child(date[..7].to_owned());
                    continue;
                }
                if let Some(next) = yaml::month(&date, step) {
                    header = header.child(
                        div()
                            .id(("month", (step + 1) as usize))
                            .cursor_pointer()
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .hover(move |d| d.bg(bg))
                            .child(if step < 0 { "‹" } else { "›" })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(p) = &mut s.picker
                                    && let picker::Mode::Property(edit) = &mut p.mode
                                {
                                    edit.month = Some(next.first.to_string());
                                    cx.notify();
                                }
                            })),
                    );
                }
            }
            let mut grid = div().flex().flex_wrap();
            for day in ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"] {
                grid = grid.child(
                    div()
                        .w(relative(1. / 7.01))
                        .text_center()
                        .text_xs()
                        .child(day),
                );
            }
            for _ in 0..month.offset {
                grid = grid.child(div().w(relative(1. / 7.01)));
            }
            for d in 1..=month.days {
                let value = format!("{}-{d:02}", &date[..7]);
                grid = grid.child(
                    div()
                        .id(("day", d as usize))
                        .w(relative(1. / 7.01))
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .text_center()
                        .when(value == current, |el| el.bg(bg))
                        .hover(move |el| el.bg(bg))
                        .child(d.to_string())
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.choose_property_value(&value, w, cx);
                        })),
                );
            }
            form = form.child(header).child(grid);
        }
        form.child(
            div()
                .id("apply-property")
                .cursor_pointer()
                .rounded_md()
                .bg(bg)
                .p_2()
                .text_center()
                .child("Применить")
                .on_click(cx.listener(|s, _, w, cx| s.apply_property(w, cx))),
        )
    }

    pub(super) fn choose_property_value(
        &mut self,
        value: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(p) = &mut self.picker
            && let picker::Mode::Property(edit) = &p.mode
        {
            let input = edit.extra.as_ref().unwrap_or(&p.input);
            if input.read(cx).is_composing() {
                return;
            }
            input.update(cx, |q, cx| {
                q.set_value(value.to_owned(), w, cx);
                q.focus(w, cx);
            });
            p.error.clear();
            cx.notify();
        }
    }
}
