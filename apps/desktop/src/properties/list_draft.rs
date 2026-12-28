use super::*;

#[derive(Clone, Copy)]
pub(crate) enum DraftAction {
    Stage,
    Remove(usize),
    Move(usize, usize),
    Edit(usize),
    CancelEdit,
}

pub(crate) struct Editing {
    pub index: usize,
    pub pending: String,
    selection: std::ops::Range<usize>,
    reversed: bool,
}

#[derive(Clone)]
struct Drag {
    marker: std::sync::Weak<()>,
    index: usize,
    text: String,
}

impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_2()
            .max_w(px(280.))
            .truncate()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .child(self.text.clone())
    }
}

#[derive(Default)]
pub(crate) struct ListDraft {
    pub(crate) items: Vec<String>,
    pub(crate) append: bool,
    pub(crate) editing: Option<Editing>,
    pub(crate) generation: Arc<()>,
}

impl ListDraft {
    pub(crate) fn enabled(&self, op: Op) -> bool {
        op == Op::Add(Format::List) || (op == Op::Append && self.append)
    }

    pub(crate) fn can_stage(&self, text: &str) -> bool {
        !text.trim().is_empty()
            && text.len() <= 32000
            && !text.chars().any(char::is_control)
            && (self.editing.is_some() || self.items.len() < 128)
            && self
                .items
                .iter()
                .enumerate()
                .filter(|(i, _)| !self.editing.as_ref().is_some_and(|e| e.index == *i))
                .map(|(_, s)| s.len())
                .sum::<usize>()
                + text.len()
                <= 256 * 1024
    }

    pub(crate) fn patch(
        &self,
        src: &str,
        op: Op,
        key: &str,
        value: &str,
    ) -> vault::Result<(std::ops::Range<usize>, String)> {
        let Some(edit) = &self.editing else {
            return yaml::change_staged(src, op, key, value, &self.items);
        };
        if !self.enabled(op) || !self.can_stage(value) {
            return Err("Введите значение или отмените правку элемента".into());
        }
        let mut items = self.items.clone();
        *items.get_mut(edit.index).ok_or("Список изменился")? = value.to_owned();
        yaml::change_staged(src, op, key, &edit.pending, &items)
    }

    pub(crate) fn update(
        &mut self,
        op: Op,
        input: &Entity<InputState>,
        action: DraftAction,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        if !self.enabled(op) || input.read(cx).is_composing() {
            return false;
        }
        let len = self.items.len();
        match action {
            DraftAction::Edit(index) if self.editing.is_none() && index < len => {
                let state = input.read(cx);
                self.editing = Some(Editing {
                    index,
                    pending: state.value().to_string(),
                    selection: state.selected_range(),
                    reversed: state.is_selection_reversed(),
                });
                input.update(cx, |e, cx| {
                    e.set_value(self.items[index].clone(), w, cx);
                    e.set_selected_range(0..self.items[index].len(), cx);
                });
            }
            DraftAction::Stage | DraftAction::CancelEdit => {
                let save = matches!(action, DraftAction::Stage);
                let text = input.read(cx).value();
                if save && !self.can_stage(&text) {
                    return false;
                }
                if let Some(edit) = self.editing.take() {
                    if save {
                        self.items[edit.index] = text.to_string();
                    }
                    input.update(cx, |e, cx| {
                        e.set_value(edit.pending, w, cx);
                        e.set_selected_range_with_direction(edit.selection, edit.reversed, cx);
                    });
                } else if save {
                    self.items.push(text.to_string());
                    input.update(cx, |e, cx| e.replace_all(String::new(), w, cx));
                } else {
                    return false;
                }
            }
            DraftAction::Remove(index) if index < len => {
                if let Some(edit) = &mut self.editing {
                    if edit.index == index {
                        return false;
                    }
                    if edit.index > index {
                        edit.index -= 1;
                    }
                }
                self.items.remove(index);
            }
            DraftAction::Move(from, to) if from < len && to < len && from != to => {
                let item = self.items.remove(from);
                self.items.insert(to, item);
                if let Some(edit) = &mut self.editing {
                    edit.index = if edit.index == from {
                        to
                    } else if from < edit.index && edit.index <= to {
                        edit.index - 1
                    } else if to <= edit.index && edit.index < from {
                        edit.index + 1
                    } else {
                        edit.index
                    };
                }
            }
            _ => return false,
        }
        self.generation = Arc::default();
        input.update(cx, |e, cx| e.focus(w, cx));
        true
    }

    pub(crate) fn shortcut(
        &self,
        op: Op,
        input: &Entity<InputState>,
        event: &KeyDownEvent,
        w: &Window,
        cx: &App,
    ) -> Option<DraftAction> {
        let m = event.keystroke.modifiers;
        let field = input.read(cx);
        if !self.enabled(op)
            || field.is_composing()
            || !field.focus_handle(cx).is_focused(w)
            || m.control
            || m.platform
        {
            return None;
        }
        match event.keystroke.key.as_str() {
            "enter" if m.shift && !m.alt => Some(DraftAction::Stage),
            "backspace" if !m.modified() && field.value().is_empty() && self.editing.is_none() => {
                self.items.len().checked_sub(1).map(DraftAction::Edit)
            }
            "left" | "right" if m.alt && m.shift => {
                let i = self.editing.as_ref()?.index;
                let to = if event.keystroke.key == "left" {
                    i.checked_sub(1)?
                } else {
                    i + 1
                };
                (to < self.items.len()).then_some(DraftAction::Move(i, to))
            }
            _ => None,
        }
    }

    pub(crate) fn copy_text(&self) -> Option<String> {
        if self.items.is_empty() {
            return None;
        }
        serde_json::to_string(&self.items).ok()
    }

    pub(crate) fn copy_button(&self, lang: vault::UiLanguage) -> Option<impl IntoElement + use<>> {
        let text = self.copy_text()?;
        let label = lang.text("Копировать список", "Copy staged list");
        let marker = Arc::downgrade(&self.generation);
        Some(
            div()
                .id("copy-staged-list")
                .role(Role::Button)
                .aria_label(label)
                .cursor_pointer()
                .px_2()
                .py_1()
                .rounded_md()
                .text_xs()
                .child(label)
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .on_click(move |_, _, cx| {
                    if marker.upgrade().is_some() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    }
                }),
        )
    }

    pub(crate) fn pending_button(
        &self,
        lang: vault::UiLanguage,
    ) -> Option<impl IntoElement + use<>> {
        let pending = self.editing.as_ref()?.pending.clone();
        if pending.is_empty() {
            return None;
        }
        let marker = Arc::downgrade(&self.generation);
        let label = format!(
            "{} · {pending}",
            lang.text("Копировать отложенный ввод", "Copy pending input")
        );
        Some(
            div()
                .id("copy-pending-list-input")
                .role(Role::Button)
                .aria_label(label.clone())
                .max_w_full()
                .truncate()
                .cursor_pointer()
                .px_2()
                .py_1()
                .text_xs()
                .child(label)
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .on_click(move |_, _, cx| {
                    if marker.upgrade().is_some() {
                        cx.write_to_clipboard(ClipboardItem::new_string(pending.clone()));
                    }
                }),
        )
    }

    pub(crate) fn controls<T: 'static>(
        &self,
        d: &Desk,
        op: Op,
        input: &Entity<InputState>,
        cx: &Context<T>,
        change: fn(&mut T, DraftAction, &mut Window, &mut Context<T>),
    ) -> Option<Div> {
        if !self.enabled(op) {
            return None;
        }
        let lang = d.appearance.language;
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .text_xs()
            .w_full();
        let hover = d.selected();
        let accent = d.accent();
        let editing = self.editing.as_ref().map(|e| e.index);
        for (i, item) in self.items.iter().enumerate() {
            let marker = Arc::downgrade(&self.generation);
            let drag = Drag {
                marker: marker.clone(),
                index: i,
                text: item.clone(),
            };
            let over = marker.clone();
            let drop_target = marker.clone();
            let edit_marker = marker.clone();
            let active = editing == Some(i);
            let edit_label = format!("{} · {item}", lang.text("Изменить значение", "Edit item"));
            let remove_label = format!(
                "{} · {item}",
                lang.text("Убрать из черновика", "Remove from draft")
            );
            let chip = div()
                .id(("staged-property", i))
                .rounded_md()
                .bg(hover)
                .px_2()
                .py_1()
                .max_w_full()
                .flex()
                .gap_1()
                .items_center()
                .when(active, |el| {
                    el.border_1().border_color(accent).text_color(accent)
                })
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .child(
                    div()
                        .id(("edit-staged-property", i))
                        .role(Role::Button)
                        .aria_label(edit_label)
                        .min_w_0()
                        .truncate()
                        .child(item.clone())
                        .when(editing.is_none(), |el| {
                            el.cursor_pointer()
                                .hover(move |el| el.text_color(accent))
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    if edit_marker.upgrade().is_some() {
                                        change(s, DraftAction::Edit(i), w, cx);
                                    }
                                }))
                        }),
                )
                .when(!active, |el| {
                    el.child(
                        div()
                            .id(("remove-staged-property", i))
                            .role(Role::Button)
                            .aria_label(remove_label)
                            .cursor_pointer()
                            .px_1()
                            .child("×")
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                if marker.upgrade().is_some() {
                                    change(s, DraftAction::Remove(i), w, cx);
                                }
                            })),
                    )
                })
                .when(self.items.len() > 1, |el| {
                    el.on_drag(drag, |item, _, _, cx| cx.new(|_| item.clone()))
                        .drag_over::<Drag>(move |d, source, _, _| {
                            if source.index != i && source.marker.ptr_eq(&over) {
                                d.bg(accent.opacity(0.25))
                            } else {
                                d
                            }
                        })
                        .on_drop(cx.listener(move |s, source: &Drag, w, cx| {
                            if source.index != i
                                && source.marker.ptr_eq(&drop_target)
                                && drop_target.upgrade().is_some()
                            {
                                cx.stop_propagation();
                                change(s, DraftAction::Move(source.index, i), w, cx);
                            }
                        }))
                });
            row = row.child(chip);
        }
        let can_stage = self.can_stage(&input.read(cx).value()) && !input.read(cx).is_composing();
        let label = if editing.is_some() {
            lang.text(
                "Обновить элемент · Shift+Enter",
                "Update item · Shift+Enter",
            )
        } else {
            lang.text(
                "+ Ещё значение · Shift+Enter",
                "+ Another value · Shift+Enter",
            )
        };
        let pending_hint = self
            .editing
            .as_ref()
            .filter(|e| !e.pending.is_empty())
            .map(|e| {
                div()
                    .max_w_full()
                    .truncate()
                    .text_color(d.muted_text())
                    .child(format!(
                        "{} · {}",
                        lang.text(
                            "При применении добавится последним",
                            "Will be added last on apply"
                        ),
                        e.pending
                    ))
            });
        let move_hint = (editing.is_some() && self.items.len() > 1).then(|| {
            div()
                .text_color(d.muted_text())
                .child(lang.text("Alt+Shift+← → Переместить", "Alt+Shift+← → Move"))
        });
        let cancel_marker = Arc::downgrade(&self.generation);
        let cancel = editing.map(|i| {
            div()
                .id("cancel-staged-edit")
                .role(Role::Button)
                .cursor_pointer()
                .rounded_md()
                .px_2()
                .py_1()
                .hover(move |el| el.bg(hover))
                .child(format!(
                    "{} {} · Esc",
                    lang.text("Отменить правку элемента", "Cancel edit of item"),
                    i + 1
                ))
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .on_click(cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    if cancel_marker.upgrade().is_some() {
                        change(s, DraftAction::CancelEdit, w, cx);
                    }
                }))
        });
        let marker = Arc::downgrade(&self.generation);
        let previous = input.read(cx).value();
        let input = input.clone();
        let chips = (!self.items.is_empty())
            .then(|| row.id("staged-list").max_h(px(92.)).overflow_y_scroll());
        Some(
            div()
                .flex()
                .flex_col()
                .items_start()
                .w_full()
                .text_xs()
                .children(chips)
                .children(move_hint)
                .children(pending_hint)
                .children(cancel)
                .child(
                    div()
                        .id("stage-property")
                        .role(Role::Button)
                        .aria_label(label)
                        .rounded_md()
                        .px_2()
                        .py_1()
                        .text_color(if can_stage {
                            d.accent()
                        } else {
                            d.muted_text()
                        })
                        .child(label)
                        .when(can_stage, |el| {
                            el.cursor_pointer()
                                .hover(move |el| el.bg(hover))
                                .on_mouse_down(MouseButton::Left, |_, w, cx| {
                                    w.prevent_default();
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    if marker.upgrade().is_some()
                                        && input.read(cx).value() == previous
                                    {
                                        change(s, DraftAction::Stage, w, cx);
                                    }
                                }))
                        }),
                ),
        )
    }
}

impl Desk {
    pub(super) fn stage_property(
        &mut self,
        action: DraftAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = &mut self.picker else { return };
        let picker::Mode::Property(edit) = &mut p.mode else {
            return;
        };
        if edit.confirm || p.input.read(cx).is_composing() {
            return;
        }
        let input = edit.extra.as_ref().unwrap_or(&p.input);
        if edit.draft.update(edit.op, input, action, w, cx) {
            if matches!(edit.op, Op::Add(_)) {
                edit.manual_type = true;
            }
            p.error.clear();
        } else {
            p.error = self
                .appearance
                .language
                .text(
                    "Проверьте значение и размер списка",
                    "Check the value and list size",
                )
                .into();
        }
        cx.notify();
    }
}
