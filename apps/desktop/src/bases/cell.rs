use super::*;
use vault::{
    bases::CellDraft,
    properties::{Action, Format},
};

pub(super) struct Loading {
    pub(super) path: String,
    stage: Arc<()>,
    _task: Task<()>,
}

pub(super) struct Editor {
    draft: Arc<CellDraft>,
    preparing: Option<Task<()>>,
    input: Entity<InputState>,
    action: Action,
    preview: Option<Preview>,
    pub(super) reviewed: bool,
    pub(super) error: Option<String>,
    stage: Arc<()>,
}
#[derive(Clone, Copy)]
enum Change {
    Edit(Action),
    RemoveProperty,
    RemoveItem(usize),
}
impl Change {
    fn patch(
        self,
        draft: &CellDraft,
        value: &str,
    ) -> vault::Result<(std::ops::Range<usize>, String)> {
        match self {
            Self::Edit(action) => draft.patch(action, value),
            Self::RemoveProperty => draft.removal(None),
            Self::RemoveItem(i) => draft.removal(Some(i)),
        }
    }
    fn button(self) -> &'static str {
        match self {
            Self::Edit(_) => "Сохранить",
            Self::RemoveProperty => "Удалить свойство",
            Self::RemoveItem(_) => "Удалить элемент",
        }
    }
}
#[derive(Clone)]
struct Preview {
    before: String,
    after: String,
    value: SharedString,
    change: Change,
}
impl Editor {
    fn changed(&self, cx: &App) -> bool {
        let initial = match self.action {
            Action::Value(i) => self
                .draft
                .field
                .as_ref()
                .and_then(|f| f.values.get(i))
                .map(|v| v.text.as_str())
                .unwrap_or(""),
            _ => "",
        };
        self.input.read(cx).value().as_ref() != initial
    }
}
#[derive(Clone, Copy)]
enum Step {
    Cancel,
    Change(Action),
    Flag(bool),
    Copy,
    Preview,
    RemoveProperty,
    RemoveItem(usize),
    Back,
    Review,
    Save,
}

fn name(kind: Format) -> &'static str {
    match kind {
        Format::Text => "Текст",
        Format::Number => "Число",
        Format::Date => "Дата",
        Format::DateTime => "Дата и время",
        Format::Boolean => "Флажок",
        Format::List => "Список",
    }
}
impl Desk {
    fn check_cell_target(&self, draft: &CellDraft, cx: &App) -> vault::Result<()> {
        if !self.workspace.bases
            || !self.workspace.properties
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.deleting.is_some()
            || self.rename.is_some()
        {
            return Err("Правка свойств сейчас недоступна".into());
        }
        let note = &draft.note;
        if self
            .file_host
            .as_ref()
            .is_some_and(|host| !host.can_edit_cell(&note.path, cx))
        {
            return Err(
                "Закройте заметку в основном окне перед правкой из отдельного окна базы".into(),
            );
        }
        if let Some(tab) = self.tabs.iter().find(|t| t.n.path == note.path) {
            let editor = tab.e.read(cx);
            if tab.opening
                || tab.conflict.is_some()
                || tab.n.rev != note.rev
                || !editor.is_editable()
                || editor.is_composing()
                || editor.value().as_ref() != note.text
            {
                return Err(
                    "Заметка изменена или занята. Завершите правку в редакторе и обновите базу"
                        .into(),
                );
            }
        }
        Ok(())
    }
    pub(super) fn begin_base_cell(
        &mut self,
        id: &std::sync::Weak<()>,
        row: usize,
        col: usize,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = &self.base else { return };
        if !id.ptr_eq(&Arc::downgrade(&view.generation))
            || view.source
            || view.empty.is_some()
            || view.cell.is_some()
            || view.edit.is_some()
            || view.external.is_some()
        {
            return;
        }
        let Some(Ok(doc)) = &view.data else { return };
        if doc
            .table
            .as_ref()
            .ok()
            .and_then(|t| t.rows.get(row))
            .is_none_or(|r| r.path != path)
        {
            return;
        }
        let request = match doc.cell_request(&view.path, row, col) {
            Ok(request) => request,
            Err(error) => {
                self.status = error;
                cx.notify();
                return;
            }
        };
        let was_open = self.tabs.iter().any(|t| t.n.path == path);
        let vault = self.v.clone();
        let tree = Arc::downgrade(&vault);
        let generation = id.clone();
        let stage = Arc::new(());
        let ticket = Arc::downgrade(&stage);
        let window = w.window_handle();
        self.view_focus.focus(w, cx);
        let job = cx.background_executor().spawn(async move {
            let draft = vault.read_base_cell(request)?;
            if !was_open {
                draft.check_closed_note(&vault)?;
            }
            Ok(draft)
        });
        let task = cx.spawn_in(w, async move |this, cx| {
            let result: vault::Result<CellDraft> = job.await;
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |s, cx| {
                    let Some(view) = &mut s.base else { return };
                    if !generation.ptr_eq(&Arc::downgrade(&view.generation))
                        || !view
                            .cell_load
                            .as_ref()
                            .is_some_and(|p| ticket.ptr_eq(&Arc::downgrade(&p.stage)))
                    {
                        return;
                    }
                    let Some(load) = view.cell_load.take() else {
                        return;
                    };
                    cx.notify();
                    if view.source
                        || view.cell.is_some()
                        || view.empty.is_some()
                        || view.edit.is_some()
                        || view.external.is_some()
                        || !s.view_focus.is_focused(w)
                        || !w.is_window_active()
                    {
                        return;
                    }
                    let same_row = view
                        .data
                        .as_ref()
                        .and_then(|d| d.as_ref().ok())
                        .and_then(|d| d.table.as_ref().ok())
                        .and_then(|t| t.rows.get(row))
                        .is_some_and(|r| r.path == load.path);
                    if !tree.ptr_eq(&Arc::downgrade(&s.v))
                        || !same_row
                        || was_open != s.tabs.iter().any(|t| t.n.path == load.path)
                    {
                        s.status =
                            "Заметка или представление изменились. Откройте ячейку ещё раз".into();
                        return;
                    }
                    s.finish_base_cell(result, w, cx)
                });
            });
        });
        self.base.as_mut().unwrap().cell_load = Some(Loading {
            path: path.into(),
            stage,
            _task: task,
        });
        cx.notify();
    }
    fn finish_base_cell(
        &mut self,
        result: vault::Result<CellDraft>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = result.and_then(|draft| {
            self.check_cell_target(&draft, cx)?;
            Ok(draft)
        });
        let draft = match result {
            Ok(d) => d,
            Err(error) => {
                self.status = error;
                cx.notify();
                return;
            }
        };
        let (action, value) = match draft
            .field
            .as_ref()
            .filter(|f| f.list || !f.values.is_empty())
        {
            None => (
                Action::Add(
                    self.workspace
                        .property_type(&draft.key)
                        .unwrap_or(Format::Text),
                ),
                String::new(),
            ),
            Some(f) if f.values.is_empty() => (Action::Append, String::new()),
            Some(f) => (Action::Value(0), f.values[0].text.clone()),
        };
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(value)
                .placeholder("Значение свойства")
        });
        input.update(cx, |field, cx| field.focus(w, cx));
        self.base.as_mut().unwrap().cell = Some(Editor {
            draft: Arc::new(draft),
            preparing: None,
            input,
            action,
            preview: None,
            reviewed: false,
            error: None,
            stage: Arc::new(()),
        });
        cx.notify();
    }
    fn save_base_cell(&mut self, w: &mut Window, cx: &mut Context<Self>) -> vault::Result<Change> {
        if !self.finish_periodic(cx) {
            return Err(self.status.clone());
        }
        let cell = self
            .base
            .as_ref()
            .and_then(|v| v.cell.as_ref())
            .ok_or("Нет правки")?;
        let preview = cell.preview.as_ref().ok_or("Проверьте правку")?;
        if !cell.reviewed || cell.input.read(cx).value() != preview.value {
            return Err("Проверьте новое значение".into());
        }
        let draft = cell.draft.clone();
        let preview = preview.clone();
        self.commit_cell_patch(&draft, &preview, w, cx)
    }
    fn commit_cell_patch(
        &mut self,
        draft: &CellDraft,
        preview: &Preview,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<Change> {
        let Preview {
            before,
            after,
            value,
            change,
        } = preview;
        let change = *change;
        self.check_cell_target(draft, cx)?;
        if !self.tabs.iter().any(|t| t.n.path == draft.note.path) {
            draft.check_closed_note(&self.v)?;
        }
        draft.verify(&self.v)?;
        let (span, token) = change.patch(draft, value)?;
        let note = &draft.note;
        let actual = properties::preview_yaml(&note.text, span.clone(), &token);
        if &actual.0 != before || &actual.1 != after {
            return Err("Изменился результат правки".into());
        }
        let history = draft.cell_history(&self.v, &self.workspace, span.clone(), &token)?;
        if let Some(tab) = self.tabs.iter().find(|t| t.n.path == note.path) {
            let id = tab.e.entity_id();
            self.in_note_window(tab, w, cx, |w, cx| {
                properties::replace_property_token(&tab.e, span, token, w, cx)
            })?;
            self.persist_property(id, false, w, cx)?;
        } else {
            let mut next = note.clone();
            next.text.replace_range(span, &token);
            next.rev = self.v.save(&note.path, &note.rev, &next.text)?;
            next.links = vault::links(&next.text);
            if let Some(tags) = &mut self.tags {
                tags.update_note(&next)
            }
        }
        self.property_steps.record_cell(history);
        Ok(change)
    }
    fn cell_step(&mut self, step: Step, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &mut self.base else { return };
        let Some(cell) = &mut view.cell else { return };
        if cell.input.read(cx).is_composing() {
            return;
        }
        if cell.preparing.is_some() && !matches!(step, Step::Back | Step::Cancel | Step::Copy) {
            return;
        }
        if !matches!(step, Step::Copy) {
            cell.error = None;
        }
        match step {
            Step::Cancel => {
                view.cell = None;
                self.view_focus.focus(w, cx)
            }
            Step::Back => {
                cell.preparing = None;
                cell.preview = None;
                cell.reviewed = false;
                cell.stage = Arc::new(());
                cell.input.update(cx, |i, cx| i.focus(w, cx));
            }
            Step::Copy => {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    cell.input.read(cx).value().to_string(),
                ));
                self.status = "Значение скопировано".into();
            }
            Step::Flag(value) if cell.preview.is_none() => {
                cell.input.update(cx, |i, cx| {
                    i.set_value(value.to_string(), w, cx);
                    i.focus(w, cx);
                });
            }
            Step::Change(action) if cell.preview.is_none() => {
                if action == cell.action {
                    return;
                }
                if matches!(cell.action, Action::Value(_) | Action::Append) {
                    if cell.changed(cx) {
                        cell.error=Some("Сначала сохраните изменённый элемент или верните его исходное значение".into());
                        cx.notify();
                        return;
                    }
                }
                if let Action::Value(i) = action {
                    let Some(v) = cell.draft.field.as_ref().and_then(|f| f.values.get(i)) else {
                        return;
                    };
                    cell.input
                        .update(cx, |field, cx| field.set_value(v.text.clone(), w, cx));
                } else if action == Action::Append {
                    cell.input
                        .update(cx, |field, cx| field.set_value("", w, cx));
                }
                cell.action = action;
                cell.input.update(cx, |field, cx| field.focus(w, cx));
            }
            Step::Preview | Step::RemoveItem(_) | Step::RemoveProperty
                if cell.preview.is_none() =>
            {
                let change = match step {
                    Step::RemoveItem(i) if cell.action == Action::Value(i) => Change::RemoveItem(i),
                    Step::RemoveItem(_) => return,
                    Step::RemoveProperty => Change::RemoveProperty,
                    _ => Change::Edit(cell.action),
                };
                if !matches!(change, Change::Edit(_)) && cell.changed(cx) {
                    cell.error =
                        Some("Перед удалением сохраните ввод или верните исходное значение".into());
                    cx.notify();
                    return;
                }
                let value = cell.input.read(cx).value();
                let draft = cell.draft.clone();
                let vault = self.v.clone();
                cell.reviewed = false;
                cell.stage = Arc::new(());
                let stage = Arc::downgrade(&cell.stage);
                let window = w.window_handle();
                self.view_focus.focus(w, cx);
                let job = cx.background_executor().spawn(async move {
                    let (span, token) = change.patch(&draft, &value)?;
                    let (before, after) = properties::preview_yaml(&draft.note.text, span, &token);
                    draft.verify(&vault)?;
                    Ok(Preview {
                        before,
                        after,
                        value,
                        change,
                    })
                });
                cell.preparing = Some(cx.spawn_in(w, async move |this, cx| {
                    let result: vault::Result<Preview> = job.await;
                    let _ = window.update(cx, |_, w, cx| {
                        let _ = this.update(cx, |s, cx| {
                            let Some(cell) = s.base.as_mut().and_then(|v| v.cell.as_mut()) else {
                                return;
                            };
                            if !stage.ptr_eq(&Arc::downgrade(&cell.stage)) {
                                return;
                            }
                            cell.preparing = None;
                            cell.stage = Arc::new(());
                            cell.reviewed = false;
                            if cell.error.is_none() {
                                match result {
                                    Ok(preview) if preview.value == cell.input.read(cx).value() => {
                                        cell.preview = Some(preview)
                                    }
                                    Ok(_) => {
                                        cell.error =
                                            Some("Значение изменилось. Повторите проверку".into())
                                    }
                                    Err(error) => cell.error = Some(error),
                                }
                            }
                            if cell.preview.is_none()
                                && w.is_window_active()
                                && s.view_focus.is_focused(w)
                            {
                                cell.input.update(cx, |i, cx| i.focus(w, cx));
                            }
                            cx.notify();
                        });
                    });
                }));
            }
            Step::Review if cell.preview.is_some() => cell.reviewed = !cell.reviewed,
            Step::Save if cell.reviewed => match self.save_base_cell(w, cx) {
                Err(error) => {
                    if let Some(cell) = self.base.as_mut().and_then(|v| v.cell.as_mut()) {
                        cell.error = Some(error);
                        cell.reviewed = false;
                    }
                }
                Ok(change) => {
                    self.refresh_committed_cell(change, cx);
                    self.view_focus.focus(w, cx);
                }
            },
            _ => return,
        }
        cx.notify();
    }
    pub(super) fn base_cell_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if e.keystroke.key == "escape"
            && self.view_focus.is_focused(w)
            && self
                .base
                .as_mut()
                .and_then(|v| v.cell_load.take())
                .is_some()
        {
            w.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        let Some(cell) = self.base.as_ref().and_then(|v| v.cell.as_ref()) else {
            return false;
        };
        if cell.input.read(cx).is_composing() {
            return true;
        }
        let step = match e.keystroke.key.as_str() {
            "escape" if cell.preparing.is_some() => Step::Back,
            "escape" => Step::Cancel,
            "enter" if cell.preview.is_none() => Step::Preview,
            _ => return true,
        };
        w.prevent_default();
        cx.stop_propagation();
        if !e.is_held {
            self.cell_step(step, w, cx)
        }
        true
    }
    pub(super) fn base_cell_form(&self, cell: &Editor, cx: &Context<Self>) -> Div {
        let tint = self.selected();
        let button = |id: usize, label: String, step: Step| {
            let stage = Arc::downgrade(&cell.stage);
            div()
                .id(("cell-action", id))
                .role(Role::Button)
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .hover(move |d| d.bg(tint))
                .child(label)
                .on_click(cx.listener(move |s, _, w, cx| {
                    if s.base
                        .as_ref()
                        .and_then(|v| v.cell.as_ref())
                        .is_some_and(|c| stage.ptr_eq(&Arc::downgrade(&c.stage)))
                    {
                        s.cell_step(step, w, cx);
                    }
                }))
        };
        let draft = &cell.draft;
        let mut form = div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .max_w(px(680.))
            .max_h_full()
            .bg(self.panel())
            .rounded_lg()
            .shadow_lg()
            .p_4()
            .child(div().truncate().child(draft.note.path.clone()))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Свойство · {}", draft.key)),
            );
        if let Some(error) = &cell.error {
            form = form.child(div().text_color(self.accent()).child(error.clone()))
        }
        let mut footer = div()
            .flex()
            .gap_1()
            .flex_wrap()
            .child(button(0, "Отмена".into(), Step::Cancel))
            .child(button(5, "Копировать значение".into(), Step::Copy));
        if cell.preparing.is_some() {
            form = form.child("Проверяем YAML и ревизии файлов…");
            footer = footer.child(button(2, "Назад · Esc".into(), Step::Back));
        } else if let Some(Preview {
            before,
            after,
            change,
            ..
        }) = &cell.preview
        {
            let warning = match change {
                Change::Edit(_) => None,
                Change::RemoveProperty => Some(format!(
                    "Свойство «{}» будет удалено целиком вместе со всеми значениями.",
                    draft.key
                )),
                Change::RemoveItem(i) => Some(
                    if draft.field.as_ref().is_some_and(|f| f.values.len() == 1) {
                        "Будет удалён последний элемент. Останется пустой список [].".into()
                    } else {
                        format!(
                            "Будет удалён только элемент №{} из списка «{}».",
                            i + 1,
                            draft.key
                        )
                    },
                ),
            };
            if let Some(message) = warning {
                form = form.child(div().font_weight(FontWeight::SEMIBOLD).child(message));
            }
            let after = if after.is_empty() {
                "(фрагмент удалён)"
            } else {
                after.as_str()
            };
            form = form
                .child("Изменится YAML заметки. Файл базы останется прежним.")
                .child(
                    div()
                        .font_family(crate::fonts::mono())
                        .whitespace_nowrap()
                        .child(format!("Было\n{before}\nСтанет\n{after}")),
                )
                .child(button(
                    1,
                    if cell.reviewed {
                        "☑ Изменение проверено"
                    } else {
                        "☐ Изменение проверено"
                    }
                    .into(),
                    Step::Review,
                ));
            footer = footer.child(button(2, "Назад".into(), Step::Back));
            if cell.reviewed {
                footer = footer.child(button(3, change.button().into(), Step::Save))
            }
        } else {
            let option = |id, action, label: String| {
                div()
                    .rounded_md()
                    .when(cell.action == action, |d| d.bg(tint))
                    .child(button(id, label, Step::Change(action)))
            };
            if let Some(field) = draft
                .field
                .as_ref()
                .filter(|f| f.list || !f.values.is_empty())
            {
                if field.list {
                    let mut list = div()
                        .id("base-cell-values")
                        .max_h(px(180.))
                        .overflow_y_scroll();
                    for (i, v) in field.values.iter().enumerate() {
                        list = list.child(option(
                            100 + i,
                            Action::Value(i),
                            format!("{} · {}", i + 1, v.text),
                        ));
                    }
                    form = form.child(list).child(option(
                        6,
                        Action::Append,
                        "+ Элемент списка".into(),
                    ));
                } else {
                    form = form.child(name(field.format().unwrap_or(Format::Text)));
                }
            } else {
                let mut kinds = div().flex().flex_wrap().gap_1();
                for (i, kind) in [
                    Format::Text,
                    Format::Number,
                    Format::Boolean,
                    Format::Date,
                    Format::DateTime,
                    Format::List,
                ]
                .into_iter()
                .enumerate()
                {
                    kinds = kinds.child(option(10 + i, Action::Add(kind), name(kind).into()));
                }
                form = form
                    .child(if draft.field.is_some() {
                        "Заполнить пустое свойство"
                    } else {
                        "Добавить свойство в заметку"
                    })
                    .child(kinds);
            }
            let kind = match cell.action {
                Action::Add(kind) => Some(kind),
                Action::Value(i) => {
                    draft
                        .field
                        .as_ref()
                        .and_then(|f| f.values.get(i))
                        .map(|v| match v.kind {
                            vault::properties::Kind::Boolean => Format::Boolean,
                            vault::properties::Kind::Date => Format::Date,
                            vault::properties::Kind::DateTime => Format::DateTime,
                            vault::properties::Kind::Number => Format::Number,
                            _ => Format::Text,
                        })
                }
                _ => None,
            };
            form = match kind {
                Some(Format::Boolean) => form.child(
                    div()
                        .flex()
                        .gap_1()
                        .child(button(7, "Да · true".into(), Step::Flag(true)))
                        .child(button(8, "Нет · false".into(), Step::Flag(false))),
                ),
                Some(Format::Date) => form.child("Дата · ГГГГ-ММ-ДД"),
                Some(Format::DateTime) => form.child("Дата и время · ГГГГ-ММ-ДДTчч:мм"),
                Some(Format::List) => {
                    form.child("Введите первый элемент или оставьте поле пустым для пустого списка")
                }
                _ => form,
            };
            form = form.child(Input::new(&cell.input));
            footer = footer.child(button(4, "Проверить".into(), Step::Preview));
            if let Some(field) = &draft.field {
                if field.list
                    && let Action::Value(i) = cell.action
                {
                    footer = footer.child(button(
                        16,
                        format!("Удалить элемент №{}…", i + 1),
                        Step::RemoveItem(i),
                    ));
                }
                footer = footer.child(button(17, "Удалить свойство…".into(), Step::RemoveProperty));
            }
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000066))
            .p_4()
            .flex()
            .items_center()
            .justify_center()
            .child(form.child(footer).id("base-cell-form").overflow_scroll())
    }
}

pub(crate) struct CellPlan {
    draft: CellDraft,
    preview: Preview,
    generation: std::sync::Weak<()>,
    token: String,
}

impl Desk {
    fn refresh_committed_cell(&mut self, change: Change, cx: &mut Context<Self>) {
        self.bases = self.base_states();
        if let Some(state) = self
            .bases
            .iter()
            .find(|s| self.base.as_ref().is_some_and(|v| v.path == s.path))
        {
            self.base = Some(self.load_base(state, cx));
        } else if let Some(view) = &mut self.base {
            view.cell = None;
        }
        self.status = match change {
            Change::Edit(_) => "Свойство заметки сохранено",
            Change::RemoveProperty => "Свойство удалено из заметки",
            Change::RemoveItem(_) => "Элемент удалён из списка",
        }
        .into();
    }
}

impl Desk {
    pub(crate) fn mcp_plan_cell(
        &self,
        a: &serde_json::Value,
        cx: &App,
    ) -> Result<(CellPlan, serde_json::Value), &'static str> {
        let (doc, generation) = self.mcp_base_context(a)?;
        if self.base.as_ref().is_some_and(|v| v.source) {
            return Err("Switch from source to the rendered view");
        }
        let path = a["path"].as_str().ok_or("Missing base")?;
        let index = |field: &str| {
            a[field]
                .as_u64()
                .map(|n| n as usize)
                .ok_or("Missing cell index")
        };
        let row = index("row")?;
        let column = index("column")?;
        let table = doc.table.as_ref().map_err(|_| "Table unavailable")?;
        let target = table.rows.get(row).ok_or("Unknown row")?;
        if a["notePath"] != target.path || table.note_key(column) != a["property"].as_str() {
            return Err("Wrong note or computed column. Refresh desktop_base.");
        }
        let request = doc
            .cell_request(path, row, column)
            .map_err(|_| "Cell unavailable")?;
        let draft = self
            .v
            .read_base_cell(request)
            .map_err(|_| "Cannot read cell. Refresh the base.")?;
        if draft.note.rev != a["noteRevision"]
            || draft.note.path != a["notePath"]
            || draft.key != a["property"]
        {
            return Err("Cell target changed. Refresh the base and note.");
        }
        self.check_cell_target(&draft, cx)
            .map_err(|_| "Note is busy, modified or unavailable")?;
        if !self.tabs.iter().any(|t| t.n.path == draft.note.path) {
            draft
                .check_closed_note(&self.v)
                .map_err(|_| "Resolve the saved note draft first")?;
        }
        let params = |specific: &[&str]| {
            let mut keys = vec!["row", "column", "notePath", "noteRevision", "property"];
            keys.extend_from_slice(specific);
            mcp_session::check_parameters(a, &keys)
        };
        let change = match a["operation"].as_str() {
            Some("add") => {
                params(&["value", "format"])?;
                let kind = match a["format"].as_str() {
                    Some("text") => Format::Text,
                    Some("number") => Format::Number,
                    Some("boolean") => Format::Boolean,
                    Some("date") => Format::Date,
                    Some("datetime") => Format::DateTime,
                    Some("list") => Format::List,
                    _ => return Err("Choose a supported property format"),
                };
                Change::Edit(Action::Add(kind))
            }
            Some("set") => {
                params(&["item", "value"])?;
                Change::Edit(Action::Value(index("item")?))
            }
            Some("append") => {
                params(&["value"])?;
                Change::Edit(Action::Append)
            }
            Some("removeItem") => {
                params(&["item"])?;
                Change::RemoveItem(index("item")?)
            }
            Some("removeProperty") => {
                params(&[])?;
                Change::RemoveProperty
            }
            _ => return Err("Unknown cell operation"),
        };
        let value: SharedString = if matches!(change, Change::Edit(_)) {
            a["value"]
                .as_str()
                .ok_or("Missing property value")?
                .to_owned()
                .into()
        } else {
            SharedString::default()
        };
        let (span, replacement) = change
            .patch(&draft, &value)
            .map_err(|_| "Unsupported YAML change, invalid value or no change")?;
        let (before, after) = properties::preview_yaml(&draft.note.text, span, &replacement);
        draft.verify(&self.v).map_err(|_| "Note or base changed")?;
        let review = serde_json::json!({"request":a,"target":draft.note.path,"property":draft.key,"before":before,"after":after});
        let preview = Preview {
            before,
            after,
            value,
            change,
        };
        let token = a["token"].as_str().ok_or("Missing base token")?.to_owned();
        Ok((
            CellPlan {
                draft,
                preview,
                generation,
                token,
            },
            review,
        ))
    }
    pub(crate) fn mcp_commit_cell(
        &mut self,
        path: &str,
        plan: CellPlan,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, &'static str> {
        if !self.finish_periodic(cx) {
            return Err("Pending save failed");
        }
        let view = self
            .base
            .as_ref()
            .filter(|v| {
                v.path == path
                    && v.mcp_idle()
                    && !v.source
                    && plan.generation.ptr_eq(&Arc::downgrade(&v.generation))
            })
            .ok_or("View changed or busy")?;
        let revision = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.file_revision())
            .ok_or("Base unavailable")?;
        if view.mcp_token(revision) != plan.token {
            return Err("Sort or view changed. Prepare again.");
        }
        let change = self
            .commit_cell_patch(&plan.draft, &plan.preview, w, cx)
            .map_err(|_| "Save unconfirmed. Re-read the note and base before trying again.")?;
        self.refresh_committed_cell(change, cx);
        Ok(plan.draft.note.path)
    }
}
