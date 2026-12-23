use super::*;
use vault::bases::RenamePlan;

pub(super) struct Edit {
    pub(super) input: Entity<InputState>,
    plan: Option<RenamePlan>,
    scan: Arc<()>,
    links: Option<vault::Result<vault::bases::ViewLinks>>,
    loading: bool,
    reviewed: bool,
    error: Option<String>,
}
#[derive(Clone, Copy)]
pub(super) enum Step {
    Start,
    Preview,
    Review,
    Save,
    Cancel,
    Back,
    Previous,
}

#[cfg(all(test, windows))]
impl View {
    pub(crate) fn rename_input(&self) -> Option<&Entity<InputState>> {
        self.edit.as_ref().map(|e| &e.input)
    }
    pub(crate) fn link_count(&self) -> Option<usize> {
        Some(self.edit.as_ref()?.links.as_ref()?.as_ref().unwrap().count)
    }
    pub(crate) fn rename_conflict(&self) -> bool {
        self.edit
            .as_ref()
            .and_then(|e| e.error.as_ref())
            .is_some_and(|e| e.contains("Конфликт"))
    }
}

impl Desk {
    fn refresh_renamed_base(&mut self, path: &str, plan: &RenamePlan, cx: &mut Context<Self>) {
        self.bases = self.base_states();
        for state in &mut self.bases {
            plan.migrate_position(state)
        }
        if let Some(state) = self.bases.iter().find(|state| state.path == path) {
            self.base = Some(self.load_base(state, cx));
        }
        // Replace the generation even for panes whose previous read is still
        // running. No callback from the old revision can populate the new view.
        for pane in self
            .split
            .iter_mut()
            .chain(self.grid.branches.iter_mut().map(|(_, p)| p))
        {
            for file in &mut pane.state.shared {
                if let vault::FileView::Base(state) = file {
                    plan.migrate_position(state)
                }
            }
            if let Some(pane_file::Preview::Base(view)) = &mut pane.file
                && view.path == path
            {
                let mut state = match pane.state.shared_view(path) {
                    Some(vault::FileView::Base(state)) => state.clone(),
                    _ => vault::BaseState {
                        path: path.to_owned(),
                        view: view.index,
                        active: true,
                        position: None,
                    },
                };
                view.capture(&mut state);
                plan.migrate_position(&mut state);
                let mut next = Self::load_base_from(self.v.clone(), &state, cx);
                next.source = view.source;
                **view = next;
            }
        }
    }

    fn rename_step(&mut self, step: Step, w: &mut Window, cx: &mut Context<Self>) {
        if self.review.is_some() || self.move_progress.is_some() || !self.workspace.bases {
            return;
        }
        let Some(view) = self.base.as_mut() else {
            return;
        };
        let Some(Ok(doc)) = &view.data else { return };
        if doc.table.is_err() {
            return;
        }
        match step {
            Step::Start => {
                let Some(name) = doc.views.get(view.index) else {
                    return;
                };
                let input = cx.new(|cx| {
                    InputState::new(w, cx)
                        .default_value(name.clone())
                        .placeholder("Название представления")
                });
                input.update(cx, |i, cx| i.focus(w, cx));
                let scan = Arc::new(());
                let token = Arc::downgrade(&scan);
                let vault = self.v.clone();
                let path = view.path.clone();
                let title = name.clone();
                let task = cx.background_executor().spawn(async move {
                    let result = vault.base_view_links(&path, &title, || token.strong_count() == 0);
                    (token, result)
                });
                cx.spawn(async move |this, cx| {
                    let (token, result) = task.await;
                    let _ = this.update(cx, |s, cx| {
                        if let Some(edit) = s.base.as_mut().and_then(|v| v.edit.as_mut())
                            && token.ptr_eq(&Arc::downgrade(&edit.scan))
                        {
                            edit.links = Some(result);
                            cx.notify()
                        }
                    });
                })
                .detach();
                view.edit = Some(Edit {
                    scan,
                    links: None,
                    input,
                    plan: None,
                    loading: false,
                    reviewed: false,
                    error: None,
                });
            }
            Step::Cancel => {
                view.edit = None;
                self.view_focus.focus(w, cx)
            }
            _ => {
                let Some(edit) = &mut view.edit else { return };
                if edit.input.read(cx).is_composing() {
                    return;
                }
                if edit.loading {
                    return;
                }
                match step {
                    Step::Previous if self.workspace.recovery_enabled && edit.plan.is_none() => {
                        let vault = self.v.clone();
                        let path = view.path.clone();
                        let index = view.index;
                        let source = doc.source.clone();
                        let id = edit.input.entity_id();
                        edit.loading = true;
                        edit.error = None;
                        self.view_focus.focus(w, cx);
                        let task = cx
                            .background_executor()
                            .spawn(async move { vault.previous_base_name(&path, index, &source) });
                        cx.spawn(async move |this, cx| {
                            let result = task.await;
                            let _ = this.update(cx, |s, cx| {
                                let Some(view) = &mut s.base else { return };
                                let Some(edit) = &mut view.edit else { return };
                                if edit.input.entity_id() != id || !edit.loading {
                                    return;
                                }
                                edit.loading = false;
                                let Some(Ok(doc)) = &view.data else { return };
                                match result
                                    .and_then(|n| {
                                        n.ok_or_else(|| {
                                            "Нет подходящего снимка для этого представления"
                                                .to_string()
                                        })
                                    })
                                    .and_then(|n| s.v.plan_base_rename(&view.path, doc, &n))
                                {
                                    Ok(plan) => {
                                        edit.plan = Some(plan);
                                        edit.reviewed = false;
                                    }
                                    Err(e) => edit.error = Some(e),
                                }
                                cx.notify()
                            });
                        })
                        .detach();
                    }
                    Step::Previous => return,
                    Step::Preview => {
                        let name = edit.input.read(cx).value();
                        match self.v.plan_base_rename(&view.path, doc, &name) {
                            Ok(plan) => {
                                edit.plan = Some(plan);
                                edit.error = None;
                                edit.reviewed = false;
                                self.view_focus.focus(w, cx)
                            }
                            Err(e) => edit.error = Some(e),
                        }
                    }
                    Step::Back => {
                        edit.plan = None;
                        edit.error = None;
                        edit.reviewed = false;
                        edit.input.update(cx, |i, cx| i.focus(w, cx));
                    }
                    Step::Review => {
                        if edit.links.is_some() && edit.plan.is_some() {
                            edit.reviewed = !edit.reviewed
                        }
                    }
                    Step::Save => {
                        let Some(plan) = &edit.plan else { return };
                        if !edit.reviewed {
                            return;
                        }
                        if let Err(e) = self.v.apply_base_rename(plan, edit.reviewed) {
                            edit.error = Some(e);
                            edit.reviewed = false;
                        } else {
                            let path = view.path.clone();
                            let plan = edit.plan.take().unwrap();
                            self.refresh_renamed_base(&path, &plan, cx);
                            self.view_focus.focus(w, cx);
                            self.status = "Название представления сохранено".into();
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }
        cx.notify()
    }
    pub(crate) fn base_edit_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = self.base.as_ref().and_then(|v| v.edit.as_ref()) else {
            return false;
        };
        if edit.input.read(cx).is_composing() {
            return true;
        }
        let action = match e.keystroke.key.as_str() {
            "escape" => Step::Cancel,
            "enter" if edit.plan.is_none() => Step::Preview,
            _ => return true,
        };
        cx.stop_propagation();
        w.prevent_default();
        if !e.is_held {
            self.rename_step(action, w, cx)
        }
        true
    }
    pub(super) fn rename_button(
        &self,
        v: &View,
        step: Step,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let (id, label) = match step {
            Step::Start => (145010, "Переименовать"),
            Step::Preview => (145011, "Проверить"),
            Step::Review => (
                145012,
                if v.edit.as_ref().is_some_and(|e| e.reviewed) {
                    "☑ Исходник и поля проверены"
                } else {
                    "☐ Исходник и поля проверены"
                },
            ),
            Step::Save => (145013, "Сохранить"),
            Step::Cancel => (145014, "Отмена"),
            Step::Previous => (145016, "Вернуть прежнее имя"),
            Step::Back => (145015, "Назад"),
        };
        let token = Arc::downgrade(&v.generation);
        let tint = self.selected();
        let d = div()
            .id(id)
            .px_3()
            .py_2()
            .rounded_md()
            .cursor_pointer()
            .hover(move |d| d.bg(tint))
            .child(label)
            .on_click(cx.listener(move |s, _, w, cx| {
                if s.base
                    .as_ref()
                    .is_some_and(|v| token.ptr_eq(&Arc::downgrade(&v.generation)))
                {
                    s.rename_step(step, w, cx)
                }
            }));
        #[cfg(all(test, windows))]
        let d = if self
            .base
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(&active.generation, &v.generation))
        {
            smoke::toolbar_point(d, id)
        } else {
            d
        };
        d
    }
    pub(crate) fn base_rename_overlay(&self, cx: &Context<Self>) -> Option<Div> {
        let view = self.base.as_ref()?;
        let edit = view.edit.as_ref()?;
        let form = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(760.))
            .max_h_full()
            .when(edit.plan.is_some(), |d| d.h_full())
            .rounded_lg()
            .shadow_lg()
            .border_1()
            .border_color(self.selected())
            .bg(self.panel())
            .p_4()
            .gap_2();
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00000066))
                .p_4()
                .flex()
                .items_center()
                .justify_center()
                .child(self.rename_form(form, view, edit, cx)),
        )
    }
    fn rename_form(&self, mut area: Div, view: &View, edit: &Edit, cx: &Context<Self>) -> Div {
        let button = |step| self.rename_button(view, step, cx);
        area = area.child(
            div()
                .truncate()
                .child(format!("{} · Переименование представления", view.path)),
        );
        if let Some(error) = &edit.error {
            area = area.child(div().text_color(self.accent()).child(error.clone()))
        }
        let mut actions = div().flex().flex_wrap().gap_1().child(button(Step::Cancel));
        if let Some(plan) = &edit.plan {
            area=area.child(div().font_weight(FontWeight::SEMIBOLD).child(format!("«{}» → «{}»",plan.before(),plan.after())))
                .child("Проверьте YAML перед записью. Изменится только название. Ссылки на старое имя останутся прежними.");
            let mut source = div()
                .id("base-review")
                .flex_1()
                .min_h_0()
                .overflow_scroll()
                .p_3()
                .bg(self.panel())
                .font_family("Consolas")
                .whitespace_nowrap();
            let Some(result) = &edit.links else {
                return area
                    .child("Ищем ссылки в заметках и на холстах…")
                    .child(actions);
            };
            let report = match result {
                Err(e) => format!("Не удалось проверить ссылки · {e}"),
                Ok(links) => {
                    let mut text = format!(
                        "Сохранённые файлы · ссылок на прежнее имя {} · неоднозначных {} · файлов пропущено {}",
                        links.count, links.ambiguous, links.skipped
                    );
                    for location in &links.locations {
                        text.push('\n');
                        text.push_str(location)
                    }
                    if links.count + links.ambiguous > links.locations.len() {
                        text.push_str("\nПоказаны первые 100 совпадений")
                    }
                    text
                }
            };
            source = source.child(div().child(report).pb_2());
            if !plan.fields().is_empty() {
                source = source.child(div().text_color(self.accent()).child(format!(
                    "Дополнительные поля · {}\n",
                    plan.fields().join(", ")
                )));
            }
            area = area
                .child(source.child(plan.preview().to_owned()))
                .child(button(Step::Review));
            actions = actions.child(button(Step::Back));
            if edit.reviewed {
                actions = actions.child(button(Step::Save))
            }
        } else {
            if edit.loading {
                return area.child("Поиск в локальной истории…").child(actions);
            }
            area = area.child(Input::new(&edit.input));
            if self.workspace.recovery_enabled {
                actions = actions.child(button(Step::Previous))
            }
            actions = actions.child(button(Step::Preview))
        }
        area.child(actions)
    }
}
