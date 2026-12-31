use super::*;
use vault::properties::Format;

#[derive(Clone)]
struct Repeated {
    draft: Arc<vault::bases::CellDraft>,
    span: std::ops::Range<usize>,
    count: usize,
}

#[derive(Clone)]
pub(super) struct Editor {
    search: Option<(SharedString, Cell, usize)>,
    repeated: Option<Repeated>,
    pub(super) replacement_count: Option<usize>,
    pub(super) focus: FocusHandle,
    input: Entity<InputState>,
    owner: embedded::RangeOwner,
    at: Location,
    path: String,
    revision: String,
    key: String,
    formula: bool,
    plan: Option<Arc<DefinitionPlan>>,
    evaluation: Option<vault::Result<String>>,
    kind: Option<Format>,
    declared: Option<Format>,
    error: Option<String>,
}

impl View {
    pub(in crate::bases) fn editing_cursor(&self) -> bool {
        self.selection.as_ref().is_some_and(|s| s.editor.is_some())
    }
}

impl Desk {
    pub(super) fn start_cursor_edit(
        &mut self,
        at: Location,
        generation: &std::sync::Weak<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.start_cursor_match(at, generation, None, w, cx)
    }

    pub(in crate::bases) fn start_cursor_match(
        &mut self,
        at: Location,
        generation: &std::sync::Weak<()>,
        selected: Option<(std::ops::Range<usize>, SharedString, usize)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let (view, owner) = self.range_view(at, cx)?;
        let owner = owner.ok_or("Откройте блок")?;
        let (row, column) = view.selection.as_ref().ok_or("Выделите ячейку")?.cursor;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Обновите базу")?;
        let source = if doc.file_revision().is_some() {
            &view.path
        } else {
            &owner.origin
        };
        let table = doc.table.as_ref().map_err(Clone::clone)?;
        let column_key = table.column_key(column).ok_or("Выберите столбец")?;
        let formula = column_key.starts_with("formula.");
        let key = if formula {
            column_key
        } else {
            table.note_key(column).ok_or("Выберите свойство")?
        }
        .to_owned();
        let declared = self.workspace.property_type(&key);
        let mut repeated = None;
        let (path, revision, value, kind) = if let Some((span, _, _)) = &selected {
            let draft = self
                .v
                .base_cursor_text(source, doc, row, column, &self.workspace)?;
            let value = table
                .rows
                .get(row)
                .and_then(|r| r.cells.get(column))
                .filter(|text| text.get(span.clone()).is_some_and(|s| !s.is_empty()))
                .ok_or("Совпадение изменилось")?
                .clone();
            let target = (
                draft.note.path.clone(),
                draft.note.rev.clone(),
                value,
                Some(Format::Text),
            );
            if let Some(count) = draft.text_repetitions(span.clone()).filter(|n| *n > 1) {
                repeated = Some(Repeated {
                    draft: Arc::new(draft),
                    span: span.clone(),
                    count,
                });
            }
            target
        } else if let Some(name) = column_key.strip_prefix("formula.") {
            let expression = doc
                .base_formulas()?
                .remove(name)
                .ok_or("Формула не найдена")?;
            let rev = doc
                .file_revision()
                .or_else(|| owner.route.last().map(|(_, r)| r.as_str()))
                .ok_or("Обновите заметку")?;
            (source.clone(), rev.to_owned(), expression, None)
        } else {
            self.v
                .base_cursor_value(source, doc, row, column, &self.workspace)?
        };
        let input = cx.new(|cx| InputState::new(w, cx).default_value(value));
        let focus = input.read(cx).focus_handle(cx);
        let selection = self
            .panel_mut(at, generation)
            .and_then(|v| v.selection.as_mut())
            .ok_or("Выделение изменилось")?;
        input.update(cx, |i, cx| {
            i.focus(w, cx);
            if let Some((span, _, _)) = &selected {
                i.set_selected_range(span.clone(), cx);
            }
        });
        selection.editor = Some(Editor {
            search: selected.map(|(_, query, n)| (query, (row, column), n)),
            repeated,
            replacement_count: None,
            focus,
            input,
            owner,
            at,
            path,
            revision,
            key,
            formula,
            plan: None,
            evaluation: None,
            kind,
            declared,
            error: None,
        });
        cx.notify();
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    fn finish_cursor_edit(
        &mut self,
        at: Location,
        generation: &std::sync::Weak<()>,
        id: EntityId,
        review: bool,
        repeat: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self
            .panel_mut(at, generation)
            .and_then(|v| v.selection.as_mut())
        else {
            return;
        };
        if !s
            .editor
            .as_ref()
            .is_some_and(|e| e.input.entity_id() == id && !e.input.read(cx).is_composing())
        {
            return;
        }
        let Some(mut edit) = s.editor.take() else {
            return;
        };
        cx.notify();
        if !review {
            if edit.plan.take().is_some() {
                edit.evaluation = None;
                edit.focus.focus(w, cx);
                s.editor = Some(edit);
            } else {
                s.focus.focus(w, cx);
                if let (Some(location), Some((query, (row, column), occurrence))) =
                    (at, edit.search)
                    && self
                        .open_inline_search(location, generation, &query, false, w, cx)
                        .is_ok()
                    && let Some(field) = self
                        .panel_mut(at, generation)
                        .and_then(|v| v.inline_search_id())
                {
                    let _ = self.pick_row_result(
                        field,
                        row,
                        Some(column),
                        Some(occurrence),
                        false,
                        w,
                        cx,
                    );
                }
            }
            return;
        }
        let text = edit.input.read(cx).value();
        if edit.formula {
            let result = (|| -> vault::Result<()> {
                if at != edit.at {
                    return Err("Положение блока изменилось".into());
                }
                let plan = self.plan_cursor_formula(at, &text, cx)?;
                if plan.owner != edit.owner
                    || plan.key != edit.key
                    || plan.patch.path() != edit.path
                    || plan.patch.revision() != edit.revision
                {
                    return Err("Формула изменилась. Обновите блок".into());
                }
                let plan = Arc::new(plan);
                let evaluate = plan.definition_job();
                let vault = self.v.clone();
                let ticket = Arc::downgrade(&plan);
                let cancel = ticket.clone();
                let generation = generation.clone();
                let task = cx
                    .background_executor()
                    .spawn(async move { evaluate(&vault, &|| cancel.strong_count() == 0) });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |desk, cx| {
                        if let Some(editor) = desk
                            .panel_mut(at, &generation)
                            .and_then(|v| v.selection.as_mut())
                            .and_then(|s| s.editor.as_mut())
                            && editor
                                .plan
                                .as_ref()
                                .is_some_and(|p| ticket.ptr_eq(&Arc::downgrade(p)))
                        {
                            editor.evaluation = Some(result);
                            cx.notify();
                        }
                    });
                })
                .detach();
                edit.evaluation = None;
                edit.plan = Some(plan);
                Ok(())
            })();
            if let Some(s) = self
                .panel_mut(at, generation)
                .and_then(|v| v.selection.as_mut())
            {
                edit.error = result.err();
                if edit.plan.is_some() {
                    s.focus.focus(w, cx)
                } else {
                    edit.focus.focus(w, cx)
                }
                s.editor = Some(edit);
            }
            return;
        }
        let result = (|| -> vault::Result<PastePlan> {
            if at != edit.at || self.workspace.property_type(&edit.key) != edit.declared {
                return Err(
                    "Блок или тип свойства изменился. Скопируйте ввод и обновите таблицу".into(),
                );
            }
            edit.replacement_count = None;
            let updated;
            let input = if repeat {
                let matches = edit.repeated.as_ref().ok_or("Выберите совпадение")?;
                updated = matches
                    .draft
                    .repeated_text_value(matches.span.clone(), &text)?;
                edit.replacement_count = Some(matches.count);
                updated.as_str()
            } else {
                text.as_ref()
            };
            let plan = self.plan_paste(at, input, RangeMode::EditCursor, cx)?;
            if plan.owner.as_ref() != Some(&edit.owner)
                || plan.patch.selected_notes().next()
                    != Some((edit.path.as_str(), edit.revision.as_str()))
                || !plan
                    .patch
                    .changes()
                    .any(|(_, changes)| changes.len() == 1 && changes[0]["key"] == edit.key)
            {
                return Err("Ячейка изменилась. Скопируйте ввод и обновите таблицу".into());
            }
            Ok(plan)
        })();
        let Some(view) = self.panel_mut(at, generation) else {
            return;
        };
        let Some(s) = view.selection.as_mut() else {
            return;
        };
        match result {
            Ok(mut plan) => {
                edit.error = None;
                plan.editor = Some(edit);
                view.paste = Some(plan.open(w, cx));
            }
            Err(error) => {
                edit.error = Some(error);
                edit.input.update(cx, |i, cx| i.focus(w, cx));
                s.editor = Some(edit);
            }
        }
    }

    fn save_cursor_formula(
        &mut self,
        at: Location,
        plan: &Arc<DefinitionPlan>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if at != Some(plan.at) {
            return;
        }
        let Some(s) = self
            .panel_mut(at, &plan.generation)
            .and_then(|v| v.selection.as_mut())
        else {
            return;
        };
        if !s
            .editor
            .as_ref()
            .filter(|e| matches!(e.evaluation, Some(Ok(_))))
            .and_then(|e| e.plan.as_ref())
            .is_some_and(|p| Arc::ptr_eq(p, plan))
        {
            return;
        }
        let Some(mut edit) = s.editor.take() else {
            return;
        };
        match self.apply_embedded_edit(plan, cx) {
            Ok(path) => {
                self.status = format!(
                    "{} · {path}",
                    self.appearance
                        .language
                        .text("Формула сохранена", "Formula saved")
                )
            }
            Err(error) => {
                if let Some(s) = self
                    .panel_mut(at, &plan.generation)
                    .and_then(|v| v.selection.as_mut())
                {
                    edit.plan = None;
                    edit.evaluation = None;
                    edit.error = Some(error);
                    edit.focus.focus(w, cx);
                    s.editor = Some(edit);
                }
            }
        }
        cx.notify();
    }

    pub(in crate::bases) fn cursor_edit_panel(
        &self,
        view: &View,
        at: Location,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let edit = view.selection.as_ref()?.editor.as_ref()?;
        let lang = self.appearance.language;
        let id = edit.input.entity_id();
        let token = Arc::downgrade(&view.generation);
        if let Some(plan) = &edit.plan {
            let review = plan.patch.review();
            let held = plan.clone();
            let back = token.clone();
            let label = lang.text("Поля проверены. Сохранить", "Fields reviewed. Save");
            let route = plan
                .owner
                .route
                .iter()
                .map(|(p, _)| p.as_str())
                .collect::<Vec<_>>()
                .join(" → ");
            return Some(
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .gap_2()
                    .p_2()
                    .text_sm()
                    .track_focus(&view.selection.as_ref()?.focus)
                    .child(
                        div()
                            .id("formula-review")
                            .flex_1()
                            .min_h_0()
                            .overflow_scroll()
                            .child(div().child(route))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(edit.path.clone()),
                            )
                            .child(div().child(review.before().to_owned()))
                            .child(div().child(review.after().to_owned()))
                            .child(
                                div().py_1().child(match &edit.evaluation {
                                    None => lang
                                        .text("Вычисление формулы…", "Evaluating formula…")
                                        .to_owned(),
                                    Some(Ok(report)) => report.clone(),
                                    Some(Err(message)) => format!(
                                        "{} · {message}",
                                        lang.text("Ошибка вычисления", "Evaluation failed")
                                    ),
                                }),
                            )
                            .child(div().child(format!(
                                "{} · {:?}",
                                lang.text("Дополнительные поля", "Additional fields"),
                                review.fields()
                            )))
                            .child(
                                div()
                                    .font_family(crate::fonts::mono())
                                    .child(review.preview().to_owned()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div()
                                    .id("formula-back")
                                    .role(Role::Button)
                                    .cursor_pointer()
                                    .p_1()
                                    .child(lang.text("К вводу", "Back to editing"))
                                    .on_click(cx.listener(move |desk, _, w, cx| {
                                        cx.stop_propagation();
                                        desk.finish_cursor_edit(at, &back, id, false, false, w, cx)
                                    })),
                            )
                            .when(matches!(edit.evaluation, Some(Ok(_))), |bar| {
                                bar.child(
                                    div()
                                        .id("formula-save")
                                        .role(Role::Button)
                                        .cursor_pointer()
                                        .rounded_md()
                                        .p_1()
                                        .bg(self.selected())
                                        .child(label)
                                        .on_click(cx.listener(move |desk, _, w, cx| {
                                            cx.stop_propagation();
                                            desk.save_cursor_formula(at, &held, w, cx)
                                        })),
                                )
                            }),
                    )
                    .on_key_down(cx.listener(move |desk, e: &KeyDownEvent, w, cx| {
                        if e.keystroke.key == "escape" {
                            cx.stop_propagation();
                            w.prevent_default();
                            if !e.is_held {
                                desk.finish_cursor_edit(at, &token, id, false, false, w, cx)
                            }
                        }
                    })),
            );
        }
        let mut actions = div().flex().gap_2().flex_wrap();
        for (review, label) in [
            (false, lang.text("Отмена", "Cancel")),
            (true, lang.text("Проверить изменение", "Review change")),
        ] {
            let generation = token.clone();
            actions = actions.child(
                div()
                    .id(if review {
                        "cursor-review"
                    } else {
                        "cursor-cancel"
                    })
                    .role(Role::Button)
                    .aria_label(label)
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .bg(if review {
                        self.selected()
                    } else {
                        self.panel()
                    })
                    .child(label)
                    .on_click(cx.listener(move |desk, _, w, cx| {
                        cx.stop_propagation();
                        desk.finish_cursor_edit(at, &generation, id, review, false, w, cx)
                    })),
            );
        }
        if let Some(matches) = &edit.repeated {
            let label = format!(
                "{} · {}",
                lang.text("Проверить все замены", "Preview all replacements"),
                matches.count
            );
            let generation = token.clone();
            actions = actions.child(
                div()
                    .id("cursor-repeat")
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .bg(self.selected())
                    .child(label)
                    .on_click(cx.listener(move |desk, _, w, cx| {
                        cx.stop_propagation();
                        desk.finish_cursor_edit(at, &generation, id, true, true, w, cx)
                    })),
            );
        }
        let input = edit.input.clone();
        Some(
            div()
                .flex()
                .flex_col()
                .size_full()
                .gap_2()
                .p_3()
                .text_sm()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(edit.key.clone()),
                )
                .child(div().text_xs().child(edit.path.clone()))
                .when(edit.kind == Some(Format::List), |d| {
                    d.child(lang.text(
                        "JSON-массив строк. [] очищает список",
                        "JSON string array. [] clears the list",
                    ))
                })
                .child(Input::new(&edit.input))
                .when(edit.repeated.is_some(), |d| {
                    d.child(div().text_xs().child(lang.text(
                    "Для замены всех точных повторов в ячейке измените только выделенный фрагмент.",
                    "Edit only the selected text to replace all exact matches in this cell.",
                )))
                })
                .child(actions)
                .when_some(edit.error.clone(), |d, error| d.child(error))
                .capture_key_down(cx.listener(move |desk, e: &KeyDownEvent, w, cx| {
                    let key = e.keystroke.key.as_str();
                    if matches!(key, "enter" | "escape") && !input.read(cx).is_composing() {
                        cx.stop_propagation();
                        w.prevent_default();
                        if !e.is_held {
                            desk.finish_cursor_edit(at, &token, id, key == "enter", false, w, cx);
                        }
                    }
                })),
        )
    }
}
