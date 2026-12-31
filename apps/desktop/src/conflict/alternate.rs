use super::*;
use gpui_component::input::InputEvent;

pub(super) struct Picker {
    pub(super) input: Entity<InputState>,
    pub(super) paths: Vec<String>,
    pub(super) selected: usize,
    pub(super) scroll: ScrollHandle,
    _subscription: Subscription,
}

fn suggestions(v: &Vault, query: &str, old: &str) -> Vec<String> {
    let mut paths = v.path_suggestions(query, false);
    paths.retain(|p| p != old && p != query);
    if query != old && v.contains_note(query) {
        paths.insert(0, query.to_owned());
    }
    paths
}

impl Desk {
    pub(crate) fn alternate_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = self.review.as_mut().and_then(|r| r.picker.as_mut()) else {
            return false;
        };
        if p.input.read(cx).is_composing() {
            return true;
        }
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        if m.control
            || m.alt
            || m.platform
            || m.shift
            || !matches!(key, "escape" | "up" | "down" | "enter")
        {
            return true;
        }
        cx.stop_propagation();
        w.prevent_default();
        match key {
            "escape" => self.review_action(Action::CancelAlternate, w, cx),
            "enter" => {
                if let Some(path) = p.paths.get(p.selected).cloned() {
                    let field = p.input.clone();
                    self.choose_alternate(&field, &path, w, cx);
                }
            }
            _ if !p.paths.is_empty() => {
                let n = p.paths.len();
                p.selected = (p.selected + if key == "up" { n - 1 } else { 1 }) % n;
                p.scroll.scroll_to_item(p.selected);
                cx.notify();
            }
            _ => {}
        }
        true
    }

    pub(super) fn pick_alternate(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.review else { return };
        let Some(data) = &r.data else { return };
        if r.saving
            || r.written
            || r.preparing
            || r.preview.is_some()
            || r.picker.is_some()
            || self.v.contains_note(&data.base.path)
            || (r.alternate.is_none() && !data.original_absent)
        {
            return;
        }
        let query = r
            .alternate
            .as_ref()
            .unwrap_or(&data.base.path)
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned();
        let paths = suggestions(&self.v, &query, &data.base.path);
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("Имя или путь заметки"));
        input.update(cx, |field, cx| {
            field.set_value(query, w, cx);
            field.focus(w, cx);
        });
        let subscription = cx.subscribe(&input, |s, field, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                s.update_alternates(&field, cx);
            }
        });
        r.picker = Some(Picker {
            input,
            paths,
            selected: 0,
            scroll: ScrollHandle::new(),
            _subscription: subscription,
        });
        cx.notify();
    }

    pub(super) fn update_alternates(&mut self, input: &Entity<InputState>, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.review
            && let Some(data) = &r.data
            && let Some(p) = &mut r.picker
            && &p.input == input
        {
            let paths = suggestions(&self.v, &input.read(cx).value(), &data.base.path);
            if paths != p.paths {
                p.paths = paths;
                p.selected = 0;
                p.scroll.scroll_to_item(0);
            }
            cx.notify();
        }
    }

    pub(super) fn choose_alternate(
        &mut self,
        field: &Entity<InputState>,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(r) = &self.review else { return false };
        let Some(p) = &r.picker else { return false };
        let Some(data) = &r.data else { return false };
        if &p.input != field
            || field.read(cx).is_composing()
            || !p.paths.iter().any(|value| value == path)
            || !self.v.contains_note(path)
            || self.v.contains_note(&data.base.path)
            || r.saving
            || self
                .tabs
                .iter()
                .any(|t| t.e.entity_id() == r.id && t.e.read(cx).is_composing())
        {
            return false;
        }
        self.review_with_alternate(Action::Show(r.id), Some(path.to_owned()), w, cx);
        self.review
            .as_ref()
            .is_some_and(|r| r.picker.is_none() && r.alternate.as_deref() == Some(path))
    }

    pub(super) fn alternate_choices(&self, picker: &Picker, cx: &Context<Self>) -> AnyElement {
        let fill = self.panel_active();
        let mut rows = div()
            .id("moved-note-suggestions")
            .flex_1()
            .min_h_0()
            .overflow_scroll()
            .track_scroll(&picker.scroll);
        for (i, path) in picker.paths.iter().enumerate() {
            let path = path.clone();
            let field = picker.input.clone();
            rows = rows.child(
                div()
                    .id(("moved-note-option", i))
                    .cursor_pointer()
                    .rounded_sm()
                    .px_2()
                    .py_1()
                    .when(i == picker.selected, |d| d.bg(fill))
                    .hover(move |d| d.bg(fill))
                    .child(path.clone())
                    .on_click(cx.listener(move |s, _: &ClickEvent, w, cx| {
                        if !s.choose_alternate(&field, &path, w, cx)
                            && let Some(r) = &mut s.review
                            && r.picker.as_ref().is_some_and(|p| p.input == field)
                        {
                            r.notice = "Выбор изменился. Обновите сравнение.".into();
                            cx.notify();
                        }
                    })),
            );
        }
        div().flex().flex_col().flex_1().min_h_0().gap_2()
            .child("Выберите версию с диска. Несохранённые правки в выбранной заметке в сравнение не войдут.")
            .child("Смена файла сбросит выбор блоков. Результат можно сохранить отдельной копией.")
            .child(Input::new(&picker.input))
            .when(picker.paths.is_empty(), |d| d.child("Совпадений нет. Измените запрос."))
            .child(rows)
            .child(self.btn(155043, "Отмена".into(), Cmd::Review(Action::CancelAlternate), cx))
            .into_any_element()
    }
}
