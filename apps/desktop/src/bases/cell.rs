use super::*;
use vault::{
    bases::{CellDraft, lane_edit},
    properties::{Action, Format},
};

pub(super) enum Target {
    Column(usize),
    Lane(usize),
}

pub(super) struct Loading {
    pub(super) path: String,
    stage: Arc<()>,
    _task: Task<()>,
}

type SearchSelection = (std::ops::Range<usize>, Box<super::rename::Edit>);

pub(super) struct Editor {
    repeated: Option<Occurrences>,
    return_to_search: Option<Box<super::rename::Edit>>,
    pub(super) draft: Arc<CellDraft>,
    pub(super) conflict: bool,
    preparing: Option<Task<()>>,
    input: Entity<InputState>,
    action: Action,
    preview: Option<Preview>,
    pub(super) reviewed: bool,
    pub(super) error: Option<String>,
    stage: Arc<()>,
}
#[derive(Clone, Copy)]
struct Occurrences {
    start: usize,
    end: usize,
    count: usize,
}

#[derive(Clone, Copy)]
enum Change {
    Repeat(Occurrences),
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
            Self::Repeat(hits) => {
                let updated = draft.repeated_text_value(hits.start..hits.end, value)?;
                draft.patch(Action::Value(0), &updated)
            }
            Self::Edit(action) => draft.patch(action, value),
            Self::RemoveProperty => draft.removal(None),
            Self::RemoveItem(i) => draft.removal(Some(i)),
        }
    }
    fn button(self, lang: vault::UiLanguage) -> &'static str {
        match self {
            Self::Edit(_) | Self::Repeat(_) => lang.text("Сохранить", "Save"),
            Self::RemoveProperty => lang.text("Удалить свойство", "Delete property"),
            Self::RemoveItem(_) => lang.text("Удалить элемент", "Remove item"),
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
    pub(super) fn set_conflict(&mut self, conflict: bool) -> bool {
        if self.conflict == conflict {
            return false;
        }
        // Invalidate queued buttons and any preview being prepared. Keep the
        // live input entity, selection, undo stack and IME composition intact.
        self.conflict = conflict;
        self.preparing = None;
        self.stage = Arc::new(());
        self.reviewed = false;
        self.preview = None;
        true
    }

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
    Repeat,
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

fn name(kind: Format, lang: vault::UiLanguage) -> &'static str {
    match kind {
        Format::Text => lang.text("Текст", "Text"),
        Format::Number => lang.text("Число", "Number"),
        Format::Date => lang.text("Дата", "Date"),
        Format::DateTime => lang.text("Дата и время", "Date and time"),
        Format::Boolean => lang.text("Флажок", "Checkbox"),
        Format::List => lang.text("Список", "List"),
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
        self.begin_base_cell_at(id, row, Target::Column(col), path, None, w, cx)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(in crate::bases) fn begin_base_cell_at(
        &mut self,
        id: &std::sync::Weak<()>,
        row: usize,
        target: Target,
        path: &str,
        selected: Option<SearchSelection>,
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
        let request = if view.row_writes.pending() && selected.is_none() {
            Err(self
                .appearance
                .language
                .text(
                    "Обновляются строки базы. Повторите правку после обновления.",
                    "Base rows are refreshing. Retry the edit after refresh.",
                )
                .to_owned())
        } else {
            match target {
                Target::Column(col) => doc.cell_request(&view.path, row, col).map(|r| (r, None)),
                Target::Lane(choice) => doc
                    .kanban_request(&view.path, row, choice)
                    .map(|(r, v)| (r, Some(v))),
            }
        };
        let (request, lane) = match request {
            Ok(request) => request,
            Err(error) => {
                self.status = error;
                if let Some((_, search)) = selected {
                    search.input.focus_handle(cx).focus(w, cx);
                    self.base.as_mut().unwrap().edit = Some(*search);
                }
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
                    let result = result.and_then(|draft| {
                        if let (Some((span, _)),Target::Column(col)) = (&selected,target) {
                            let value = view.data.as_ref().and_then(|d| d.as_ref().ok())
                                .and_then(|d| d.table.as_ref().ok()).and_then(|t| t.rows.get(row))
                                .and_then(|r| r.cells.get(col)).and_then(|text| draft.exact_cell_text(text));
                            if value.and_then(|s| s.get(span.clone())).is_none_or(str::is_empty) {
                                return Err(s.appearance.language.text(
                                    "Для замены выберите текстовое свойство без преобразования значения",
                                    "Choose a plain text property whose displayed value is unchanged",
                                ).into());
                            }
                        }
                        Ok(draft)
                    });
                    s.finish_base_cell(result, selected, lane, w, cx)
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
        selected: Option<SearchSelection>,
        lane: Option<serde_json::Value>,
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
                if let Some((_, search)) = selected {
                    search.input.focus_handle(cx).focus(w, cx);
                    self.base.as_mut().unwrap().edit = Some(*search);
                }
                cx.notify();
                return;
            }
        };
        let (selected, return_to_search) = selected.unzip();
        let repeated = selected.as_ref().and_then(|span| {
            let count = draft.text_repetitions(span.clone())?;
            (count > 1).then_some(Occurrences {
                start: span.start,
                end: span.end,
                count,
            })
        });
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
        let (action, value, step) = if let Some(target) = lane {
            match lane_edit(&draft, target, self.workspace.property_type(&draft.key)) {
                Ok(Some((action, value))) => (action, value, Some(Step::Preview)),
                Ok(None) => (action, value, Some(Step::RemoveProperty)),
                Err(message) => {
                    self.status = message;
                    cx.notify();
                    return;
                }
            }
        } else {
            (action, value, None)
        };
        let lang = self.appearance.language;
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(value)
                .placeholder(lang.text("Значение свойства", "Property value"))
        });
        input.update(cx, |field, cx| {
            field.focus(w, cx);
            if let Some(span) = selected {
                field.set_selected_range(span, cx);
            }
        });
        self.base.as_mut().unwrap().cell = Some(Editor {
            repeated,
            return_to_search,
            draft: Arc::new(draft),
            conflict: false,
            preparing: None,
            input,
            action,
            preview: None,
            reviewed: false,
            error: None,
            stage: Arc::new(()),
        });
        if let Some(step) = step {
            self.cell_step(step, w, cx);
        }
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
            if let Some(host) = &self.file_host {
                host.with_owner(
                    move |desk, _, cx| {
                        if let Some(tags) = &mut desk.tags {
                            tags.update_note(&next);
                        }
                        desk.after_notes_changed([next.path].into(), cx);
                        cx.notify();
                    },
                    cx,
                );
            } else {
                if let Some(tags) = &mut self.tags {
                    tags.update_note(&next);
                }
                self.after_notes_changed([next.path].into(), cx);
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
        if cell.conflict && !matches!(step, Step::Cancel | Step::Copy) {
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
                let search = cell.return_to_search.take();
                view.cell = None;
                if let Some(search) = search
                    .filter(|_| view.external.is_none() && !view.source && view.edit.is_none())
                {
                    search.input.focus_handle(cx).focus(w, cx);
                    view.edit = Some(*search);
                } else {
                    self.view_focus.focus(w, cx);
                }
            }
            Step::Back => {
                cell.preparing = None;
                cell.preview = None;
                cell.reviewed = false;
                cell.stage = Arc::new(());
                cell.input.update(cx, |i, cx| i.focus(w, cx));
            }
            Step::Copy => {
                let value = match &cell.preview {
                    Some(Preview {
                        change: Change::Repeat(hits),
                        value,
                        ..
                    }) => match cell.draft.repeated_text_value(hits.start..hits.end, value) {
                        Ok(updated) => updated,
                        Err(message) => {
                            cell.error = Some(message);
                            cx.notify();
                            return;
                        }
                    },
                    _ => cell.input.read(cx).value().to_string(),
                };
                cx.write_to_clipboard(ClipboardItem::new_string(value));
                self.status = self
                    .appearance
                    .language
                    .text("Значение скопировано", "Value copied")
                    .into();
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
                if matches!(cell.action, Action::Value(_) | Action::Append) && cell.changed(cx) {
                    cell.error = Some(
                        "Сначала сохраните изменённый элемент или верните его исходное значение"
                            .into(),
                    );
                    cx.notify();
                    return;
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
            Step::Preview | Step::Repeat | Step::RemoveItem(_) | Step::RemoveProperty
                if cell.preview.is_none() =>
            {
                let change = match step {
                    Step::Repeat => {
                        let Some(hits) = cell.repeated else { return };
                        Change::Repeat(hits)
                    }
                    Step::RemoveItem(i) if cell.action == Action::Value(i) => Change::RemoveItem(i),
                    Step::RemoveItem(_) => return,
                    Step::RemoveProperty => Change::RemoveProperty,
                    _ => Change::Edit(cell.action),
                };
                if matches!(change, Change::RemoveItem(_) | Change::RemoveProperty)
                    && cell.changed(cx)
                {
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
        let lang = self.appearance.language;
        let tint = self.selected();
        let button = |id: usize, label: String, step: Step| {
            let stage = Arc::downgrade(&cell.stage);
            div()
                .id(("cell-action", id))
                .role(Role::Button)
                .aria_label(label.clone())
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
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                "{} · {}",
                lang.text("Свойство", "Property"),
                draft.key
            )));
        if draft.values_only {
            form = form.child(div().text_xs().opacity(0.75).child(lang.text(
                "Вложенный YAML · последнюю запись группы удалять нельзя",
                "Nested YAML · keep at least one entry per group",
            )));
        }
        if let Some(error) = &cell.error {
            form = form.child(div().text_color(self.accent()).child(error.clone()))
        }
        let mut footer = div()
            .flex()
            .gap_1()
            .flex_wrap()
            .child(button(
                0,
                lang.text("Отмена", "Cancel").into(),
                Step::Cancel,
            ))
            .child(button(
                5,
                lang.text("Копировать значение", "Copy value").into(),
                Step::Copy,
            ));
        if cell.conflict {
            form = form
                .child(div().text_color(self.accent()).child(lang.text(
                    "База или заметка изменилась либо недоступна. Скопируйте значение и закройте правку для обновления.",
                    "The base or note changed or is unavailable. Copy your value and close the editor to refresh.",
                )))
                .child(Input::new(&cell.input));
        } else if cell.preparing.is_some() {
            form = form.child(lang.text(
                "Проверяем YAML и ревизии файлов…",
                "Checking YAML and file revisions…",
            ));
            footer = footer.child(button(
                2,
                lang.text("Назад · Esc", "Back · Esc").into(),
                Step::Back,
            ));
        } else if let Some(Preview {
            before,
            after,
            change,
            ..
        }) = &cell.preview
        {
            let warning = match change {
                Change::Repeat(hits) => Some(format!(
                    "{} · {}",
                    self.appearance.language.text(
                        "Точные замены в этой ячейке",
                        "Exact replacements in this cell"
                    ),
                    hits.count
                )),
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
                lang.text("(фрагмент удалён)", "(removed)")
            } else {
                after.as_str()
            };
            form = form
                .child(lang.text(
                    "Изменится YAML заметки. Файл базы останется прежним.",
                    "Only the note’s YAML will change. The base file will stay unchanged.",
                ))
                .child(
                    div()
                        .id("cell-yaml-review")
                        .w_full()
                        .overflow_x_scroll()
                        .map(crate::fonts::code_style)
                        .whitespace_nowrap()
                        .child(format!(
                            "{}\n{before}\n{}\n{after}",
                            lang.text("Было", "Before"),
                            lang.text("Станет", "After")
                        )),
                )
                .child(button(
                    1,
                    if cell.reviewed {
                        lang.text("☑ Изменение проверено", "☑ Change reviewed")
                    } else {
                        lang.text("☐ Изменение проверено", "☐ Change reviewed")
                    }
                    .into(),
                    Step::Review,
                ));
            footer = footer.child(button(2, lang.text("Назад", "Back").into(), Step::Back));
            if cell.reviewed {
                footer = footer.child(button(3, change.button(lang).into(), Step::Save))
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
                    form = form.child(list);
                    form = form.child(option(
                        6,
                        Action::Append,
                        lang.text("+ Элемент списка", "+ List item").into(),
                    ));
                } else {
                    form = form.child(name(field.format().unwrap_or(Format::Text), lang));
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
                    kinds = kinds.child(option(10 + i, Action::Add(kind), name(kind, lang).into()));
                }
                form = form
                    .child(if draft.field.is_some() {
                        lang.text("Заполнить пустое свойство", "Fill empty property")
                    } else {
                        lang.text("Добавить свойство в заметку", "Add property to note")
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
                        .child(button(
                            7,
                            lang.text("Да · true", "Yes · true").into(),
                            Step::Flag(true),
                        ))
                        .child(button(
                            8,
                            lang.text("Нет · false", "No · false").into(),
                            Step::Flag(false),
                        )),
                ),
                Some(Format::Date) => {
                    form.child(lang.text("Дата · ГГГГ-ММ-ДД", "Date · YYYY-MM-DD"))
                }
                Some(Format::DateTime) => form.child(lang.text(
                    "Дата и время · ГГГГ-ММ-ДДTчч:мм",
                    "Date and time · YYYY-MM-DDThh:mm",
                )),
                Some(Format::List) => form.child(lang.text(
                    "Введите первый элемент или оставьте поле пустым для пустого списка",
                    "Enter the first item or leave blank for an empty list",
                )),
                _ => form,
            };
            form = form.child(Input::new(&cell.input));
            if let Some(hits) = cell.repeated {
                form = form.child(div().text_sm().child(lang.text(
                    "Измените только выделенный фрагмент. Можно заменить все точные повторы в этой ячейке с учётом регистра.",
                    "Edit only the selected text to replace all exact, case-sensitive matches in this cell.",
                )));
                footer = footer.child(button(
                    18,
                    format!(
                        "{} · {}",
                        lang.text("Проверить все замены", "Preview all replacements"),
                        hits.count
                    ),
                    Step::Repeat,
                ));
            }
            footer = footer.child(button(
                4,
                lang.text("Проверить", "Preview").into(),
                Step::Preview,
            ));
            if let Some(field) = &draft.field {
                if field.list
                    && let Action::Value(i) = cell.action
                {
                    footer = footer.child(button(
                        16,
                        format!(
                            "{} {}…",
                            lang.text("Удалить элемент №", "Remove item"),
                            i + 1
                        ),
                        Step::RemoveItem(i),
                    ));
                }
                if draft.can_remove_property {
                    footer = footer.child(button(
                        17,
                        lang.text("Удалить свойство…", "Delete property…").into(),
                        Step::RemoveProperty,
                    ));
                }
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
        let lang = self.appearance.language;
        self.status = match change {
            Change::Edit(_) | Change::Repeat(_) => {
                lang.text("Свойство заметки сохранено", "Note property saved")
            }
            Change::RemoveProperty => {
                lang.text("Свойство удалено из заметки", "Property deleted from note")
            }
            Change::RemoveItem(_) => lang.text("Элемент удалён из списка", "List item removed"),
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
        let lane = if a["operation"] == "moveCard" {
            Some(kanban::expected_lane(doc, a, "lane")?)
        } else {
            None
        };
        let column = if lane.is_none() { index("column")? } else { 0 };
        let table = doc.table.as_ref().map_err(|_| "Table unavailable")?;
        let target = table.rows.get(row).ok_or("Unknown row")?;
        if a["notePath"] != target.path
            || (lane.is_none() && table.note_key(column) != a["property"].as_str())
        {
            return Err("Wrong note or computed column. Refresh desktop_base.");
        }
        let (request, destination) = if let Some(i) = lane {
            let (request, value) = doc
                .kanban_request(path, row, i)
                .map_err(|_| "Cannot move this card")?;
            (request, Some(value))
        } else {
            (
                doc.cell_request(path, row, column)
                    .map_err(|_| "Cell unavailable")?,
                None,
            )
        };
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
        let mut edited = None;
        let change = match a["operation"].as_str() {
            Some("moveCard") => {
                mcp_session::check_parameters(
                    a,
                    &[
                        "row",
                        "notePath",
                        "noteRevision",
                        "property",
                        "lane",
                        "laneJson",
                    ],
                )?;
                match lane_edit(
                    &draft,
                    destination.ok_or("Missing destination")?,
                    self.workspace.property_type(&draft.key),
                )
                .map_err(|_| "Incompatible lane type")?
                {
                    Some((action, input)) => {
                        edited = Some(input);
                        Change::Edit(action)
                    }
                    None => Change::RemoveProperty,
                }
            }
            Some("replaceMatch" | "replaceAllMatches") => {
                params(&["startByte", "endByte", "matched", "value"])?;
                let text = target
                    .cells
                    .get(column)
                    .and_then(|shown| draft.exact_cell_text(shown))
                    .ok_or("Choose a plain text property with an unchanged displayed value")?;
                let span = index("startByte")?..index("endByte")?;
                let matched = text
                    .get(span.clone())
                    .filter(|s| !s.is_empty())
                    .ok_or("Expected a non-empty UTF-8 byte range in the displayed text")?;
                if a["matched"] != matched {
                    return Err("Cell match changed. Refresh search results");
                }
                let replacement = a["value"]
                    .as_str()
                    .filter(|s| !s.contains(['\n', '\r', '\0']))
                    .ok_or("Expected a single-line replacement")?;
                let mut next = text.to_owned();
                next.replace_range(span.clone(), replacement);
                edited = Some(next);
                if a["operation"] == "replaceAllMatches" {
                    let count = draft
                        .text_repetitions(span.clone())
                        .ok_or("Selected match overlaps a previous exact match")?;
                    Change::Repeat(Occurrences {
                        start: span.start,
                        end: span.end,
                        count,
                    })
                } else {
                    Change::Edit(Action::Value(0))
                }
            }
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
        let value: SharedString = if let Some(next) = edited {
            next.into()
        } else if matches!(change, Change::Edit(_)) {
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
        let mut review = serde_json::json!({"request":a,"target":draft.note.path,"property":draft.key,"valuesOnly":draft.values_only,"before":before,"after":after});
        if let Change::Repeat(hits) = change {
            review["replacementCount"] = hits.count.into();
        }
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
