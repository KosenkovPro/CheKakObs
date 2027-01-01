use super::*;
use vault::bases::{Columns, Suggestion};

const PAGE: usize = 4;

#[derive(Default)]
pub(super) struct Menu {
    source: SharedString,
    name: String,
    cursor: usize,
    choices: Vec<Suggestion>,
    selected: usize,
    generation: Arc<()>,
}

impl Menu {
    pub(super) fn refresh(
        &mut self,
        field: &Entity<InputState>,
        columns: &Columns,
        catalog: &vault::bases::FormulaCatalog,
        current: &str,
        force: bool,
        cx: &App,
    ) -> bool {
        let input = field.read(cx);
        if input.is_composing() || !input.selected_range().is_empty() {
            let visible = !self.choices.is_empty();
            *self = Self::default();
            return visible;
        }
        let source = input.value();
        let cursor = input.cursor();
        if !force && source == self.source && cursor == self.cursor && self.name == current {
            return false;
        }
        let show = force
            || source
                .get(..cursor)
                .and_then(|s| s.chars().next_back())
                .is_some_and(|c| matches!(c, '.' | '_' | '[' | '"' | '\'') || c.is_alphanumeric());
        self.choices = if show {
            catalog
                .suggestions(columns, &source, cursor, Some(current))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        self.name = current.to_owned();
        self.source = source;
        self.cursor = cursor;
        self.selected = 0;
        self.generation = Arc::new(());
        true
    }

    fn accept(
        &mut self,
        field: &Entity<InputState>,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        let Some(choice) = self.choices.get(index) else {
            return;
        };
        field.update(cx, |input, cx| {
            if input.is_composing()
                || input.value() != self.source
                || input.cursor() != self.cursor
                || !input.selected_range().is_empty()
            {
                return;
            }
            input.focus(w, cx);
            input.set_selected_range(choice.start..choice.end, cx);
            input.replace(choice.insert.clone(), w, cx);
            input.set_selected_range(choice.cursor..choice.cursor, cx);
        });
        self.choices.clear();
    }
}

impl Desk {
    pub(in crate::bases::rename) fn formula_completion_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = self.base.as_mut().and_then(|v| v.edit.as_mut()) else {
            return false;
        };
        let (Some(f), Some(cols)) = (&mut edit.formula, &edit.columns) else {
            return false;
        };
        if f.remove || f.rename.is_some() || !f.expression.focus_handle(cx).is_focused(w) {
            return false;
        }
        let mods = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        let input = edit.input.read(cx).value();
        let current = f.name(&input).to_owned();
        if matches!(key, "space" | " ")
            && crate::hotkeys::primary(mods)
            && !(mods.control && mods.platform)
            && !mods.shift
            && !mods.alt
        {
            f.menu
                .refresh(&f.expression, cols, &f.catalog, &current, true, cx);
        } else {
            if mods.control || mods.platform || mods.alt || mods.shift {
                return false;
            }
            if f.menu.name != current && !f.menu.choices.is_empty() {
                f.menu
                    .refresh(&f.expression, cols, &f.catalog, &current, true, cx);
                cx.notify();
                return false;
            }
            let menu = &mut f.menu;
            let count = menu.choices.len();
            if count == 0 {
                return false;
            }
            match key {
                "down" => menu.selected = (menu.selected + 1) % count,
                "up" => menu.selected = (menu.selected + count - 1) % count,
                "pageup" => menu.selected = menu.selected.saturating_sub(PAGE),
                "pagedown" => menu.selected = (menu.selected + PAGE).min(count - 1),
                "escape" => menu.choices.clear(),
                "tab" => {
                    if !event.is_held {
                        menu.accept(&f.expression, menu.selected, w, cx);
                        edit.error = None;
                    }
                }
                _ => return false,
            }
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
        true
    }

    pub(super) fn completion_button(
        &self,
        edit: &Edit,
        f: &Editor,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let stage = Arc::downgrade(&edit.stage);
        let expression = f.expression.clone();
        let hover = self.chrome_hover();
        let label = self.appearance.language.text("Подсказки", "Suggestions");
        div()
            .id("formula-complete")
            .role(Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .rounded_sm()
            .px_2()
            .py_1()
            .text_sm()
            .bg(self.selected())
            .hover(move |d| d.bg(hover))
            .child(label)
            .on_mouse_down(MouseButton::Left, |_, w, cx| {
                cx.stop_propagation();
                w.prevent_default();
            })
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                let Some(edit) = s.base.as_mut().and_then(|v| v.edit.as_mut()) else {
                    return;
                };
                if edit.plan.is_some() || !stage.ptr_eq(&Arc::downgrade(&edit.stage)) {
                    return;
                }
                let (Some(f), Some(cols)) = (&mut edit.formula, &edit.columns) else {
                    return;
                };
                if f.remove
                    || f.rename.is_some()
                    || f.expression != expression
                    || expression.read(cx).is_composing()
                    || edit.input.read(cx).is_composing()
                {
                    return;
                }
                expression.update(cx, |field, cx| field.focus(w, cx));
                let current = f.name(&edit.input.read(cx).value()).to_owned();
                f.menu
                    .refresh(&expression, cols, &f.catalog, &current, true, cx);
                cx.notify();
            }))
    }

    pub(super) fn completion_menu(&self, f: &Editor, cx: &Context<Self>) -> Option<Div> {
        let menu = &f.menu;
        if menu.choices.is_empty() {
            return None;
        }
        let hover = self.chrome_hover();
        let selected = self.selected();
        let mut list = div()
            .flex()
            .flex_col()
            .p_1()
            .rounded_md()
            .bg(self.panel())
            .text_sm();
        for (index, choice) in menu
            .choices
            .iter()
            .enumerate()
            .skip(menu.selected / PAGE * PAGE)
            .take(PAGE)
        {
            let generation = Arc::downgrade(&menu.generation);
            let label = choice.label.clone();
            list = list.child(
                div()
                    .id(("formula-suggestion", index))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .when(index == menu.selected, |d| d.bg(selected))
                    .hover(move |d| d.bg(hover))
                    .cursor_pointer()
                    .child(div().truncate().child(label))
                    .when(index == menu.selected, |d| {
                        d.child(div().text_xs().text_color(self.muted_text()).child(format!(
                            "↑ ↓  {}/{}   Tab",
                            index + 1,
                            menu.choices.len()
                        )))
                    })
                    .on_mouse_down(MouseButton::Left, |_, w, cx| {
                        cx.stop_propagation();
                        w.prevent_default();
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        if let Some(edit) = s.base.as_mut().and_then(|v| v.edit.as_mut())
                            && edit.plan.is_none()
                            && let Some(editor) = &mut edit.formula
                            && !editor.remove
                            && editor.rename.is_none()
                            && editor.menu.name == editor.name(&edit.input.read(cx).value())
                            && generation.ptr_eq(&Arc::downgrade(&editor.menu.generation))
                        {
                            editor.menu.accept(&editor.expression, index, w, cx);
                            edit.error = None;
                            cx.notify();
                        }
                    })),
            );
        }
        Some(list)
    }
}
