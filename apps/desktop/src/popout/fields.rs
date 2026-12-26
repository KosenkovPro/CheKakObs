use super::*;
use crate::properties::reorder;
use crate::properties::{
    TYPES, preview_yaml, removal_action, removal_label, replace_property_token,
};
use gpui_component::input::Rope;
use std::rc::Rc;
use vault::properties::{self as yaml, Action as Op, Format};

pub(super) struct Snapshot {
    pub(super) id: EntityId,
    path: String,
    revision: String,
    pub(super) text: Rope,
    pub(super) fields: vault::Result<Vec<yaml::Field>>,
    rail: Option<Arc<()>>,
}
use crate::properties::{copy_field_input, parse_fields, yaml_prefix};
impl Snapshot {
    pub(super) fn from_rail(
        id: EntityId,
        path: String,
        revision: String,
        text: Rope,
        token: Arc<()>,
        fields: vault::Result<Vec<yaml::Field>>,
    ) -> Rc<Self> {
        Rc::new(Self {
            id,
            path,
            revision,
            text,
            fields,
            rail: Some(token),
        })
    }
    fn valid_origin(&self, d: &Desk, h: AnyWindowHandle, cx: &App) -> bool {
        self.rail.as_ref().is_none_or(|token| {
            d.rail_source(h, token, cx)
                .is_some_and(|t| self.current(t, cx) && t.in_window(h))
                && palette::Target::current(d, h) == Some(palette::Target::Editor(self.id))
        })
    }
    fn current(&self, t: &Tab, cx: &App) -> bool {
        t.e.entity_id() == self.id
            && t.n.path == self.path
            && t.property_snapshot(&self.revision, &self.text, t.e.read(cx).text())
    }
}

pub(super) struct Sheet {
    pub(super) source: Rc<Snapshot>,
    focus: FocusHandle,
    edit: Option<Form>,
    error: Option<String>,
}
struct Form {
    key: String,
    initial: String,
    initial_action: Op,
    manual_type: bool,
    action: Op,
    name: Entity<InputState>,
    value: Entity<InputState>,
    kind: Option<Format>,
    month: Option<String>,
    preview: std::cell::RefCell<Option<(Op, vault::Result<(String, String)>)>>,
}
fn preview_only(op: Op) -> bool {
    op.is_move() || matches!(op, Op::Delete | Op::RemoveItem(_) | Op::Convert(_))
}

impl Form {
    fn pending(&self, cx: &App) -> bool {
        self.composing(cx)
            || self.name.read(cx).value().as_ref() != self.key
            || self.value.read(cx).value().as_ref() != self.initial
            || self.action != self.initial_action
    }

    // Operations without editable inputs have a preview that depends only
    // on the immutable form snapshot and the chosen operation.
    fn preview(&self, source: &Snapshot, cx: &App) -> vault::Result<(String, String)> {
        let mut cached = self.preview.borrow_mut();
        if let Some((action, result)) = &*cached
            && *action == self.action
        {
            return result.clone();
        }
        let text = yaml_prefix(&source.text);
        let result = self
            .patch(&text, cx)
            .map(|(span, token)| preview_yaml(&text, span, &token));
        *cached = Some((self.action, result.clone()));
        result
    }
    fn composing(&self, cx: &App) -> bool {
        self.name.read(cx).is_composing() || self.value.read(cx).is_composing()
    }
    fn patch(&self, text: &str, cx: &App) -> vault::Result<(std::ops::Range<usize>, String)> {
        let name = self.name.read(cx).value();
        let value = self.value.read(cx).value();
        match self.action {
            Op::Add(_) => yaml::change(text, self.action, &name, &value),
            Op::Rename => yaml::change(text, self.action, &self.key, &name),
            _ => yaml::change(text, self.action, &self.key, &value),
        }
    }
}

#[derive(Clone)]
enum Pick {
    List,
    Edit(String, Op),
    Source,
}

impl Popout {
    pub(super) fn retain_field_input(&mut self, cx: &App) {
        if !self
            .field_sheet
            .as_ref()
            .and_then(|s| s.edit.as_ref())
            .is_some_and(|f| f.pending(cx))
        {
            self.field_sheet = None;
        }
    }

    pub(super) fn guard_field_close(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(sheet) = self.field_sheet.as_mut() else {
            return true;
        };
        let Some(form) = &sheet.edit else { return true };
        if !form.pending(cx) {
            return true;
        }
        sheet.error =
            Some("Сохраните изменения свойства или отмените редактирование перед закрытием".into());
        cx.notify();
        false
    }

    fn field_snapshot(&self, t: &Tab, cx: &App) -> Rc<Snapshot> {
        let mut cache = self.field_cache.borrow_mut();
        if let Some(s) = &*cache
            && s.current(t, cx)
        {
            return s.clone();
        }
        let editor = t.e.read(cx);
        let source = Rc::new(Snapshot {
            id: t.e.entity_id(),
            path: t.n.path.clone(),
            revision: t.n.rev.clone(),
            text: editor.text().clone(),
            fields: parse_fields(editor.text()),
            rail: None,
        });
        *cache = Some(source.clone());
        source
    }

    pub(super) fn edit_rail_property(
        &mut self,
        src: Rc<Snapshot>,
        key: String,
        op: Op,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.field_sheet.is_some()
            || self.blank.quick.is_some()
            || self.palette.is_some()
            || self.link_choice.is_some()
            || self.picture.is_some()
            || self.search.input.read(cx).is_composing()
        {
            return;
        }
        let Ok(true) = self.desk.read_with(cx, |d, cx| {
            let h = w.window_handle();
            src.valid_origin(d, h, cx)
                && !d.jump_busy(cx)
                && d.rename.is_none()
                && d.picker.is_none()
                && d.deleting.is_none()
                && !d.window_slides.contains_key(&h.window_id())
                && d.window_tab(h).is_some_and(|t| {
                    t.conflict.is_none() && !t.opening && t.e.read(cx).is_editable()
                })
        }) else {
            return;
        };
        self.pick_field(src, Pick::Edit(key, op), w, cx);
    }

    fn pick_field(
        &mut self,
        source: Rc<Snapshot>,
        pick: Pick,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_field_close(cx) {
            return;
        }
        let Some(desk) = self.desk.upgrade() else {
            return;
        };
        let d = desk.read(cx);
        let Some(t) = d.window_tab(w.window_handle()) else {
            return;
        };
        if !d.workspace.properties
            || !source.current(t, cx)
            || !source.valid_origin(d, w.window_handle(), cx)
            || t.e.read(cx).is_composing()
            || self.id != Some(source.id)
            || self.blank.active.is_some()
            || self.readers.contains_key(&source.id)
        {
            self.field_sheet = None;
            self.format_error = Some("Заметка изменилась. Откройте свойства ещё раз".into());
            self.resume_editor = true;
            cx.notify();
            return;
        }
        let editor = t.e.clone();
        let focus = cx.focus_handle();
        let edit = match pick {
            Pick::Source => {
                self.field_sheet = None;
                editor.update(cx, |e, cx| {
                    e.set_folded(0, false, cx);
                    e.set_cursor_position(gpui_component::input::Position::new(0, 0), w, cx);
                    e.focus(w, cx);
                });
                cx.notify();
                return;
            }
            Pick::List => {
                focus.focus(w, cx);
                None
            }
            Pick::Edit(key, action) => {
                let current = source
                    .fields
                    .as_ref()
                    .ok()
                    .and_then(|fs| fs.iter().find(|f| f.key == key));
                let initial = match action {
                    Op::Value(i) => current
                        .and_then(|f| f.values.get(i))
                        .map(|v| v.text.clone())
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                let month = initial
                    .split('T')
                    .next()
                    .filter(|s| yaml::month(s, 0).is_some())
                    .map(str::to_owned);
                let name = cx.new(|cx| {
                    InputState::new(w, cx)
                        .placeholder("Название")
                        .default_value(key.clone())
                });
                let value = cx.new(|cx| {
                    InputState::new(w, cx)
                        .placeholder("Значение")
                        .default_value(initial.clone())
                });
                if matches!(action, Op::Add(_)) {
                    cx.subscribe(
                        &name,
                        |p, input, event: &gpui_component::input::InputEvent, cx| {
                            if matches!(event, gpui_component::input::InputEvent::Change)
                                && let Some(desk) = p.desk.upgrade()
                                && let Some(sheet) = &mut p.field_sheet
                                && let Some(form) = &mut sheet.edit
                                && form.name == input
                                && !form.manual_type
                            {
                                let name = input.read(cx).value();
                                let kind = desk
                                    .read(cx)
                                    .workspace
                                    .property_type(&name)
                                    .unwrap_or(Format::Text);
                                form.action = Op::Add(kind);
                                sheet.error = None;
                                cx.notify();
                            }
                        },
                    )
                    .detach();
                }
                match action {
                    Op::Add(_) | Op::Rename => name.update(cx, |v, cx| v.focus(w, cx)),
                    op if preview_only(op) => focus.focus(w, cx),
                    _ => value.update(cx, |v, cx| v.focus(w, cx)),
                }
                Some(Form {
                    preview: Default::default(),
                    initial,
                    initial_action: action,
                    manual_type: false,
                    key,
                    action,
                    name,
                    value,
                    kind: current.and_then(|f| f.format()),
                    month,
                })
            }
        };
        self.field_sheet = Some(Sheet {
            source,
            focus,
            edit,
            error: None,
        });
        self.format_error = None;
        cx.notify();
    }

    fn dismiss_fields(&mut self, cx: &mut Context<Self>) {
        if self
            .field_sheet
            .as_ref()
            .and_then(|s| s.edit.as_ref())
            .is_some_and(|f| f.composing(cx))
        {
            return;
        }
        self.field_sheet = None;
        self.resume_editor = true;
        cx.notify();
    }

    fn save_field(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = &self.field_sheet else {
            return;
        };
        let Some(form) = &sheet.edit else { return };
        let src = &sheet.source;
        let result = (|| -> vault::Result<()> {
            let desk = self.desk.upgrade().ok_or("Окно закрыто")?;
            if desk
                .read(cx)
                .pending_save
                .as_ref()
                .is_some_and(|p| p.contains(src.id))
                && !desk.update(cx, |d, cx| d.finish_periodic(cx))
            {
                return Err(desk.read(cx).status.clone());
            }
            let d = desk.read(cx);
            let t = d.window_tab(w.window_handle()).ok_or("Заметка закрыта")?;
            let e = t.e.read(cx);
            if !d.workspace.properties
                || d.review.is_some()
                || d.move_progress.is_some()
                || !src.current(t, cx)
                || !src.valid_origin(d, w.window_handle(), cx)
                || d.rename.is_some()
                || d.picker.is_some()
                || d.deleting.is_some()
                || d.window_slides.contains_key(&w.window_handle().window_id())
                || t.opening
                || t.conflict.is_some()
                || !e.is_editable()
                || self.id != Some(src.id)
                || self.blank.active.is_some()
                || self.readers.contains_key(&src.id)
                || d.v.changed(&src.path, &t.n.rev)
            {
                return Err("Закройте свойства и проверьте актуальную версию заметки".into());
            }
            if e.is_composing() || form.composing(cx) {
                return Err("Завершите ввод".into());
            }
            let text = e.value();
            let (span, token) = form.patch(&text, cx)?;
            if preview_only(form.action)
                && form.preview(src, cx)? != preview_yaml(&text, span.clone(), &token)
            {
                return Err("Проверьте результат изменения ещё раз".into());
            }
            if text[span.clone()] != token {
                // Use the owning editor's normal undo and save path, including any unsaved body edits.
                let dirty = text.as_ref() != t.n.text;
                let input = t.e.clone();
                replace_property_token(&input, span, token, w, cx)?;
                desk.update(cx, |d, cx| d.persist_property(src.id, dirty, w, cx))?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => self.dismiss_fields(cx),
            Err(message) => {
                if let Some(sheet) = self.field_sheet.as_mut() {
                    sheet.error = Some(message);
                }
                cx.notify();
            }
        }
    }

    pub(super) fn field_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = &self.field_sheet else {
            return;
        };
        if sheet.edit.as_ref().is_some_and(|f| f.composing(cx)) {
            return;
        }
        match e.keystroke.key.as_str() {
            "escape" => self.dismiss_fields(cx),
            "enter" => {
                if !e.is_held && sheet.edit.as_ref().is_some_and(|f| !preview_only(f.action)) {
                    self.save_field(w, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        w.prevent_default();
    }

    pub(super) fn field_button(&self, t: &Tab, cx: &Context<Self>) -> Stateful<Div> {
        div()
            .id("window-fields")
            .px_2()
            .py_1()
            .cursor_pointer()
            .hover(|b| b.underline())
            .child("Свойства")
            .on_click(cx.listener({
                let id = t.e.entity_id();
                move |p, _, w, cx| p.open_fields(id, false, w, cx)
            }))
    }

    pub(super) fn open_fields(
        &mut self,
        id: EntityId,
        add: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = self
            .desk
            .read_with(cx, |d, cx| {
                d.window_tab(w.window_handle())
                    .filter(|t| t.e.entity_id() == id)
                    .map(|t| self.field_snapshot(t, cx))
            })
            .ok()
            .flatten();
        if let Some(s) = source {
            let pick = if add && s.fields.is_ok() {
                Pick::Edit(String::new(), Op::Add(Format::Text))
            } else {
                Pick::List
            };
            self.pick_field(s, pick, w, cx);
        }
    }

    pub(super) fn field_list(&self, src: Rc<Snapshot>, d: &Desk, cx: &Context<Self>) -> Div {
        let hover = d.selected();
        let mut n = 0usize;
        let mut item_id = 0usize;
        let mut button = |label: String, pick: Pick| {
            n += 1;
            let source = src.clone();
            div()
                .id(("window-field", n))
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .max_w_full()
                .truncate()
                .hover(move |b| b.bg(hover))
                .child(label)
                .on_click(cx.listener(move |p, _, w, cx| {
                    cx.stop_propagation();
                    p.pick_field(source.clone(), pick.clone(), w, cx)
                }))
        };
        let mut list = div().flex().flex_col().gap_1();
        match &src.fields {
            Err(message) => list = list.child(message.clone()),
            Ok(fields) => {
                for (index, f) in fields.iter().enumerate() {
                    let target = reorder::Target {
                        owner: src.id,
                        snapshot: &src.text,
                        field: f,
                        index,
                        accent: d.accent(),
                    };
                    let source = src.clone();
                    let drop_field =
                        move |p: &mut Self,
                              key: String,
                              op: Op,
                              _: &Rope,
                              w: &mut Window,
                              cx: &mut Context<Self>| {
                            p.pick_field(source.clone(), Pick::Edit(key, op), w, cx);
                        };
                    let edit = |op| Pick::Edit(f.key.clone(), op);
                    let mut row = div().flex().items_center().gap_1();
                    if let Some(kind) = f.format() {
                        let icon = match kind {
                            Format::Text => "Aa",
                            Format::Number => "123",
                            Format::Date => "▦",
                            Format::DateTime => "◷",
                            Format::Boolean => "☑",
                            Format::List => "☷",
                        };
                        row = row.child(
                            button(icon.into(), edit(Op::Convert(kind)))
                                .text_color(d.accent())
                                .text_xs()
                                .w(px(42.)),
                        );
                    }
                    row = row.child(
                        target.bind(
                            button(f.key.clone(), edit(Op::Rename))
                                .w(relative(0.3))
                                .text_xs(),
                            None,
                            cx,
                            drop_field.clone(),
                        ),
                    );
                    let mut values = div().min_w_0().flex_1().flex().flex_wrap().gap_1();
                    for (i, v) in f.values.iter().enumerate() {
                        let label = if v.text.is_empty() {
                            "Пусто".into()
                        } else {
                            v.text.clone()
                        };
                        let value = button(label, edit(Op::Value(i))).min_w_0();
                        if f.list && !f.read_only {
                            let value = target.bind(value, Some(i), cx, drop_field.clone());
                            item_id += 1;
                            let source = src.clone();
                            let remove = edit(Op::RemoveItem(i));
                            let control =
                                div()
                                    .id(("remove-window-item", item_id))
                                    .on_click(cx.listener(move |p, _, w, cx| {
                                        cx.stop_propagation();
                                        p.pick_field(source.clone(), remove.clone(), w, cx)
                                    }));
                            values = values.child(crate::properties::list_chip(
                                value, &f.key, i, hover, control,
                            ));
                        } else {
                            values = values.child(value);
                        }
                    }
                    if f.list || f.values.is_empty() {
                        values = values.child(button("+ Значение".into(), edit(Op::Append)));
                    }
                    list = list.child(row.child(values));
                }
                list = list.child(
                    button(
                        "+ Добавить свойство".into(),
                        Pick::Edit(String::new(), Op::Add(Format::Text)),
                    )
                    .text_color(d.accent()),
                );
            }
        }
        list.child(button("Открыть YAML".into(), Pick::Source).text_xs())
    }
    pub(super) fn inline_fields(&self, t: &Tab, d: &Desk, cx: &Context<Self>) -> impl IntoElement {
        Desk::property_layer(t, self.field_list(self.field_snapshot(t, cx), d, cx))
    }

    pub(super) fn detached_field_form(
        &self,
        parent: &Entity<Desk>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if let Some(sheet) = &self.field_sheet
            && !sheet.focus.contains_focused(w, cx)
            && !sheet.edit.as_ref().is_some_and(|f| f.composing(cx))
        {
            sheet.focus.focus(w, cx);
        }
        let d = parent.read(cx);
        div()
            .relative()
            .size_full()
            .bg(d.panel())
            .text_color(rgb(if d.appearance.light {
                0x272433
            } else {
                0xeeeaf9
            }))
            .capture_key_down(cx.listener(|p, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    p.field_key(e, w, cx);
                }
            }))
            .children(self.field_overlay(d, false, cx))
    }

    pub(super) fn field_overlay(
        &self,
        d: &Desk,
        attached: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let sheet = self.field_sheet.as_ref()?;
        let hover = d.selected();
        let mut body = div().flex().flex_col().gap_2();
        if let Some(f) = &sheet.edit {
            let title = match f.action {
                Op::Add(_) => "Новое свойство".to_string(),
                Op::Rename => format!("Переименовать «{}»", f.key),
                Op::RemoveItem(i) => format!("Удалить элемент {} из списка «{}»?", i + 1, f.key),
                Op::MoveProperty(_) | Op::MoveItem { .. } => reorder::title(f.action, &f.key)?,
                Op::Delete => format!("Удалить «{}» со всеми значениями?", f.key),
                Op::Convert(_) => format!("Изменить тип · {}", f.key),
                Op::Value(_) => f.key.clone(),
                Op::Append => format!("Добавить значение · {}", f.key),
            };
            body = body.child(div().font_weight(FontWeight::SEMIBOLD).child(title));
            if matches!(f.action, Op::Add(_) | Op::Rename) {
                body = body.child(Input::new(&f.name));
            }
            if matches!(f.action, Op::Add(_)) {
                body = body.children(d.property_suggestions(&f.name, cx));
            }
            if matches!(f.action, Op::Add(_) | Op::Convert(_)) {
                let mut types = div().flex().flex_wrap().gap_1();
                for (i, (kind, label)) in TYPES.into_iter().enumerate() {
                    let op = if matches!(f.action, Op::Add(_)) {
                        Op::Add(kind)
                    } else {
                        Op::Convert(kind)
                    };
                    types = types.child(
                        div()
                            .id(("window-field-type", i))
                            .px_2()
                            .py_1()
                            .cursor_pointer()
                            .rounded_md()
                            .when(f.action == op, |b| b.bg(hover))
                            .hover(move |b| b.bg(hover))
                            .child(label)
                            .on_click(cx.listener(move |p, _, _, cx| {
                                if let Some(sheet) = &mut p.field_sheet
                                    && let Some(form) = &mut sheet.edit
                                {
                                    form.manual_type = true;
                                    form.action = op;
                                    sheet.error = None;
                                    cx.notify();
                                }
                            })),
                    );
                }
                body = body.child(types);
            }
            if matches!(f.action, Op::Add(_) | Op::Value(_) | Op::Append) {
                body = body.child(Input::new(&f.value));
                let kind = match f.action {
                    Op::Add(kind) => Some(kind),
                    _ => f.kind,
                };
                if matches!(kind, Some(Format::Date | Format::DateTime)) {
                    let datetime = kind == Some(Format::DateTime);
                    let month = f
                        .month
                        .clone()
                        .or_else(|| vault::Journal::default().clock_text(false).ok());
                    body = d.date_controls(
                        body,
                        datetime,
                        month.as_deref(),
                        &f.value.read(cx).value(),
                        cx,
                        |p, choice, w, cx| {
                            let Some(sheet) = &mut p.field_sheet else {
                                return;
                            };
                            let Some(f) = &mut sheet.edit else { return };
                            if f.composing(cx) {
                                return;
                            }
                            let datetime = matches!(f.action, Op::Add(Format::DateTime))
                                || f.kind == Some(Format::DateTime);
                            match choice.resolve(&mut f.month, datetime, &f.value.read(cx).value())
                            {
                                Ok(Some(value)) => {
                                    f.value.update(cx, |v, cx| {
                                        v.set_value(value, w, cx);
                                        v.focus(w, cx);
                                    });
                                    sheet.error = None;
                                }
                                Ok(None) => {}
                                Err(message) => sheet.error = Some(message),
                            }
                            cx.notify();
                        },
                    );
                }
                if kind == Some(Format::Boolean) {
                    let mut options = div().flex().gap_2();
                    for choice in ["true", "false"] {
                        let value = f.value.clone();
                        options = options.child(
                            div()
                                .id(choice)
                                .cursor_pointer()
                                .px_2()
                                .py_1()
                                .hover(move |b| b.bg(hover))
                                .child(choice)
                                .on_click(cx.listener(move |_, _, w, cx| {
                                    value.update(cx, |v, cx| v.set_value(choice, w, cx));
                                })),
                        );
                    }
                    body = body.child(options);
                }
            }
            let current = attached
                && d.workspace.properties
                && self.blank.active.is_none()
                && self.id == Some(sheet.source.id)
                && !self.readers.contains_key(&sheet.source.id)
                && d.tabs
                    .iter()
                    .any(|t| sheet.source.current(t, cx) && t.conflict.is_none());
            if !current {
                body =
                    body.child(div().text_sm().child(
                        "Источник изменился или недоступен. Скопируйте ввод перед отменой.",
                    ));
            }
            let mut can_apply = current;
            if preview_only(f.action) {
                match f.preview(&sheet.source, cx) {
                    Ok((before, after)) => {
                        body = body.child(
                            div()
                                .font_family(crate::fonts::mono())
                                .text_sm()
                                .child(format!("− {before}")),
                        );
                        if !after.is_empty() {
                            body = body.child(
                                div()
                                    .font_family(crate::fonts::mono())
                                    .text_color(d.accent())
                                    .child(format!("+ {after}")),
                            );
                        }
                    }
                    Err(message) => {
                        can_apply = false;
                        body = body.child(message);
                    }
                }
            }
            let mut actions = div().flex().flex_wrap().items_center().gap_2();
            if matches!(f.action, Op::Rename | Op::Add(_)) {
                actions = actions.child(copy_field_input(&f.name, "Копировать имя"));
            }
            if matches!(f.action, Op::Add(_) | Op::Value(_) | Op::Append) {
                actions = actions.child(copy_field_input(&f.value, "Копировать значение"));
            }
            if current && let Some(removal) = removal_action(f.action, f.kind == Some(Format::List))
            {
                let key = f.key.clone();
                let source = sheet.source.clone();
                actions = actions.child(
                    div()
                        .id("field-delete")
                        .role(Role::Button)
                        .aria_label(removal_label(removal))
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .child(removal_label(removal))
                        .on_click(cx.listener(move |p, _, w, cx| {
                            p.pick_field(source.clone(), Pick::Edit(key.clone(), removal), w, cx)
                        })),
                );
            }
            if can_apply {
                actions = actions.child(
                    div()
                        .id("field-apply")
                        .role(Role::Button)
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(d.accent())
                        .text_color(rgb(0xffffff))
                        .child(if matches!(f.action, Op::Delete | Op::RemoveItem(_)) {
                            "Подтвердить удаление"
                        } else {
                            "Применить"
                        })
                        .on_click(cx.listener(|p, _, w, cx| p.save_field(w, cx))),
                );
            }
            body = body.child(actions);
        } else {
            body = body.child(self.field_list(sheet.source.clone(), d, cx));
        }
        if let Some(error) = &sheet.error {
            body = body.child(div().text_sm().child(error.clone()));
        }
        let panel = div()
            .track_focus(&sheet.focus)
            .flex()
            .flex_col()
            .gap_2()
            .rounded_lg()
            .shadow_lg()
            .bg(d.panel())
            .min_h_0()
            .max_w(px(560.))
            .w_full()
            .p_3()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_xs()
                            .text_color(d.accent())
                            .child(format!("СВОЙСТВА · {}", sheet.source.path)),
                    )
                    .child(
                        div()
                            .id("field-close")
                            .cursor_pointer()
                            .px_2()
                            .py_1()
                            .child(if sheet.edit.is_some() {
                                "Отменить"
                            } else {
                                "Закрыть"
                            })
                            .on_click(cx.listener(|p, _, _, cx| p.dismiss_fields(cx))),
                    ),
            )
            .child(
                div()
                    .id("window-field-body")
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00000066))
                .flex()
                .flex_col()
                .items_center()
                .p_3()
                .pt_8()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|p, _, w, cx| {
                        cx.stop_propagation();
                        if p.guard_field_close(cx) {
                            p.dismiss_fields(cx)
                        } else {
                            w.prevent_default();
                        }
                    }),
                )
                .child(panel),
        )
    }
}
