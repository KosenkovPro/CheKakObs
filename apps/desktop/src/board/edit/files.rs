use super::*;

pub(super) const PAGE: usize = 4;
#[derive(Default)]
pub(super) struct Choices {
    pub(super) scope: CardFiles,
    pub(super) rows: Vec<String>,
    pub(super) offset: usize,
    selected: usize,
    request: Option<(CardFiles, SharedString)>,
    generation: Arc<()>,
    loading: bool,
}

impl Choices {
    pub(super) fn page(&mut self, next: bool) {
        if next {
            if self.offset + PAGE < self.rows.len() {
                self.offset += PAGE;
            }
        } else {
            self.offset = self.offset.saturating_sub(PAGE);
        }
        self.selected = self.offset;
    }
}

impl Desk {
    pub(super) fn refresh_card_files(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.board.as_mut() else {
            return;
        };
        let Some(edit) = view.edit.as_mut() else {
            return;
        };
        if edit.kind != NewCard::File {
            edit.choices = Choices::default();
            return;
        }
        let Some(input) = &edit.input else { return };
        if edit.pending || edit.plan.is_some() || input.read(cx).is_composing() {
            return;
        }
        let choices = &mut edit.choices;
        let scope = choices.scope;
        let query = input.read(cx).value();
        if choices
            .request
            .as_ref()
            .is_some_and(|(s, q)| *s == scope && q == &query)
        {
            return;
        }
        choices.request = Some((scope, query.clone()));
        choices.offset = 0;
        choices.selected = 0;
        choices.rows.clear();
        choices.loading = true;
        choices.generation = Arc::new(());
        let generation = Arc::downgrade(&choices.generation);
        let token = generation.clone();
        let board = view.path.clone();
        let vault = self.v.clone();
        let task = cx.background_executor().spawn(async move {
            vault::quick::card_files(&vault, &board, scope, &query, || token.strong_count() == 0)
        });
        cx.spawn(async move |this, cx| {
            let rows = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(edit) = s.board.as_mut().and_then(|v| v.edit.as_mut()) else {
                    return;
                };
                if generation.ptr_eq(&Arc::downgrade(&edit.choices.generation)) {
                    edit.choices.rows = rows;
                    edit.choices.loading = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn select_card_file(
        &mut self,
        i: usize,
        generation: &std::sync::Weak<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.board.as_mut().and_then(|v| v.edit.as_mut()) else {
            return;
        };
        let choices = &edit.choices;
        if !generation.ptr_eq(&Arc::downgrade(&choices.generation))
            || edit.pending
            || edit.plan.is_some()
            || edit.kind != NewCard::File
            || !(choices.offset..choices.offset + PAGE).contains(&i)
        {
            return;
        }
        let Some(input) = &edit.input else { return };
        if input.read(cx).is_composing()
            || !choices
                .request
                .as_ref()
                .is_some_and(|(_, q)| *q == input.read(cx).value())
        {
            return;
        }
        let Some(path) = choices.rows.get(i) else {
            return;
        };
        edit.error = None;
        input.update(cx, |field, cx| {
            field.set_value(path.clone(), w, cx);
            field.focus(w, cx);
        });
        self.refresh_card_files(cx);
        cx.notify();
    }

    pub(super) fn card_file_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = self.board.as_mut().and_then(|v| v.edit.as_mut()) else {
            return false;
        };
        if edit.kind != NewCard::File
            || edit.pending
            || edit.plan.is_some()
            || e.keystroke.modifiers != gpui::Modifiers::default()
            || !edit.input.as_ref().is_some_and(|input| {
                input.read(cx).focus_handle(cx).is_focused(w) && !input.read(cx).is_composing()
            })
        {
            return false;
        }
        let rows = &mut edit.choices;
        let key = e.keystroke.key.as_str();
        if !matches!(key, "up" | "down" | "pageup" | "pagedown" | "enter") {
            return false;
        }
        w.prevent_default();
        cx.stop_propagation();
        if rows.rows.is_empty() {
            return true;
        }
        if key == "enter" {
            if !e.is_held {
                let i = rows.selected;
                let generation = Arc::downgrade(&rows.generation);
                self.select_card_file(i, &generation, w, cx);
            }
        } else {
            let step = if key.starts_with("page") { PAGE } else { 1 };
            rows.selected = if key.ends_with("up") {
                rows.selected.saturating_sub(step)
            } else {
                (rows.selected + step).min(rows.rows.len() - 1)
            };
            rows.offset = rows.selected / PAGE * PAGE;
            cx.notify();
        }
        true
    }

    pub(super) fn card_file_choices(&self, edit: &Edit, cx: &Context<Self>) -> Div {
        let choices = &edit.choices;
        let mut list = div().flex().flex_col().gap_1().min_w_0();
        if choices.loading {
            return list.child("Поиск…");
        }
        if choices.rows.is_empty() {
            return list.child("Нет совпадений. Измените запрос или выберите другой фильтр.");
        }
        for (i, path) in choices
            .rows
            .iter()
            .enumerate()
            .skip(choices.offset)
            .take(PAGE)
        {
            let generation = Arc::downgrade(&choices.generation);
            let name = path.clone();
            let tint = self.selected();
            list = list.child(
                div()
                    .id(("card-file", i))
                    .role(Role::Button)
                    .aria_label(path.clone())
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |d| d.bg(tint))
                    .when(choices.selected == i, |d| d.bg(tint))
                    .child(div().truncate().child(name.clone()))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.select_card_file(i, &generation, w, cx);
                    })),
            );
        }
        list
    }
}
