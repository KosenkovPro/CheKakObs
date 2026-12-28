use super::*;
use gpui_component::{WindowExt as _, dialog::DialogId, input::Rope};
use ropey::extra::esoterica::ropes_are_instances;
use std::ops::Range;

pub(super) struct Picker {
    desk: WeakEntity<Desk>,
    window: AnyWindowHandle,
    editor: EntityId,
    group: Option<std::sync::Weak<()>>,
    revision: String,
    source: Rope,
    selection: Vec<(Range<usize>, bool)>,
    pub rows: usize,
    pub columns: usize,
    dialog: Option<DialogId>,
    error: Option<String>,
    light: bool,
    focus: FocusHandle,
}

impl Picker {
    pub fn current(tab: &Tab, w: &Window, cx: &App) -> Option<Entity<Self>> {
        let picker = tab.live.3.borrow().as_ref()?.upgrade()?;
        let p = picker.read(cx);
        (p.window == w.window_handle() && p.dialog.is_some()).then_some(picker)
    }

    pub fn matches(&self, desk: &Desk, tab: &Tab, cx: &App) -> bool {
        match &self.group {
            Some(group)
                if tab.popout.is_none()
                    && group.ptr_eq(&Arc::downgrade(&desk.main_links[0].group)) => {}
            None if tab.in_window(self.window) => {}
            _ => return false,
        }
        let state = tab.e.read(cx);
        self.editor == tab.e.entity_id()
            && self.revision == tab.n.rev
            && ropes_are_instances(&self.source, state.text())
            && state.selections() == self.selection
            && !state.is_composing()
            && state.is_editable()
            && !tab.opening
            && tab.conflict.is_none()
    }

    pub fn close(&mut self, w: &mut Window, cx: &mut App) {
        if let Some(id) = self.dialog.take() {
            w.close_dialog_by_id(id, cx);
        }
    }

    fn insert(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.dialog.is_none() || self.window != w.window_handle() {
            return false;
        }
        let result = self.desk.update(cx, |d, cx| -> vault::Result<()> {
            let t = d
                .tabs
                .iter()
                .find(|t| t.e.entity_id() == self.editor)
                .ok_or("Заметка закрыта")?;
            let active = if t.popout.is_some() {
                t.in_window(self.window) && popout::selected_editor(d, w, cx, self.editor)
            } else {
                d.tabs.get(d.active).is_some_and(|tab| tab.e == t.e)
                    && !d.preview()
                    && !d.special_view()
                    && d.graph.is_none()
            };
            if !active || !self.matches(d, t, cx) || d.mcp_dialog_open() || cx.has_active_drag() {
                return Err(
                    "Редактор или выделение изменилось. Откройте выбор размера заново".into(),
                );
            }
            d.format_note(
                self.editor,
                &Cmd::Table(vault::TableAction::InsertSized(self.rows, self.columns)),
                w,
                cx,
            )
        });
        match result {
            Ok(Ok(())) => true,
            other => {
                self.error = Some(
                    other
                        .ok()
                        .and_then(Result::err)
                        .unwrap_or_else(|| "Окно закрыто".into()),
                );
                cx.notify();
                false
            }
        }
    }

    fn adjust(&mut self, column: bool, delta: isize, cx: &mut Context<Self>) {
        let n = if column {
            &mut self.columns
        } else {
            &mut self.rows
        };
        *n = n.saturating_add_signed(delta).clamp(1, 64);
        cx.notify();
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = rgb(if self.light { 0x6844b8 } else { 0xb59af5 });
        let edge = rgb(if self.light { 0xd7d3dd } else { 0x514b5d });
        let fill = rgb(if self.light { 0xe7dfff } else { 0x503b7d });
        let mut grid = div().flex().flex_col().gap_1().items_center();
        for row in 1..=7 {
            let mut line = div().flex().gap_1();
            for col in 1..=10 {
                let active = row <= self.rows && col <= self.columns;
                line = line.child(
                    div()
                        .id(("table-size-cell", row * 10 + col))
                        .role(Role::Button)
                        .aria_label(format!("Строки {row}, столбцы {col}"))
                        .w(px(23.))
                        .h(px(18.))
                        .rounded_sm()
                        .border_1()
                        .border_color(if active { accent } else { edge })
                        .when(active, |d| d.bg(if row == 1 { accent } else { fill }))
                        .cursor_pointer()
                        .on_hover(cx.listener(move |s, over, _, cx| {
                            if *over && (s.rows, s.columns) != (row, col) {
                                s.rows = row;
                                s.columns = col;
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.rows = row;
                            s.columns = col;
                            if s.insert(w, cx) {
                                s.close(w, cx);
                            }
                        })),
                );
            }
            grid = grid.child(line);
        }
        let mut counts = div().flex().justify_between().gap_2();
        for (column, label, n) in [
            (false, "Строки", self.rows),
            (true, "Столбцы", self.columns),
        ] {
            let step = |delta: isize| {
                div()
                    .id((
                        "size-step",
                        usize::from(column) * 2 + usize::from(delta > 0),
                    ))
                    .role(Role::Button)
                    .aria_label(format!("{label} {delta:+}"))
                    .w(px(22.))
                    .text_center()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|d| d.bg(fill))
                    .child(if delta > 0 { "+" } else { "−" })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.focus.focus(w, cx);
                        s.adjust(column, delta, cx);
                    }))
            };
            counts = counts.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(label)
                    .child(step(-1))
                    .child(div().w(px(20.)).text_center().child(n.to_string()))
                    .child(step(1)),
            );
        }
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_3()
            .text_sm()
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                match e.keystroke.key.as_str() {
                    "left" => s.adjust(true, -1, cx),
                    "right" => s.adjust(true, 1, cx),
                    "up" => s.adjust(false, -1, cx),
                    "down" => s.adjust(false, 1, cx),
                    "enter" => {
                        if s.insert(w, cx) {
                            s.close(w, cx)
                        }
                    }
                    "escape" => s.close(w, cx),
                    _ => return,
                }
                cx.stop_propagation();
                w.prevent_default();
            }))
            .child(grid)
            .child(counts)
            .child(
                div()
                    .text_xs()
                    .child("Первая строка — заголовок. Размер можно менять стрелками до 64 × 64."),
            )
            .when_some(self.error.clone(), |d, e| {
                d.child(div().text_color(rgb(0xd95353)).child(e))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        div()
                            .id("table-cancel")
                            .role(Role::Button)
                            .cursor_pointer()
                            .rounded_md()
                            .px_3()
                            .py_1()
                            .hover(|d| d.bg(fill))
                            .child("Отмена")
                            .on_click(cx.listener(|s, _, w, cx| s.close(w, cx))),
                    )
                    .child(
                        div()
                            .id("table-insert")
                            .role(Role::Button)
                            .cursor_pointer()
                            .rounded_md()
                            .px_3()
                            .py_1()
                            .bg(rgb(0x6945b9))
                            .text_color(rgb(0xffffff))
                            .child("Вставить")
                            .on_click(cx.listener(|s, _, w, cx| {
                                if s.insert(w, cx) {
                                    s.close(w, cx)
                                }
                            })),
                    ),
            )
    }
}

impl Desk {
    pub(super) fn choose_table_size(
        &mut self,
        id: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if w.has_active_dialog(cx) || self.mcp_dialog_open() {
            return Err("Завершите действие в открытом окне".into());
        }
        let tab = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == id)
            .ok_or("Заметка закрыта")?;
        let state = tab.e.read(cx);
        let selection = state.selections();
        if tab.opening || tab.conflict.is_some() || !state.is_editable() || state.is_composing() {
            return Err("Редактор недоступен".into());
        }
        vault::edit_table(&state.value(), &selection, vault::TableAction::InsertTable)?;
        let focus = cx.focus_handle();
        let data = Picker {
            desk: cx.weak_entity(),
            window: w.window_handle(),
            editor: id,
            group: tab
                .popout
                .is_none()
                .then(|| Arc::downgrade(&self.main_links[0].group)),
            revision: tab.n.rev.clone(),
            source: state.text().clone(),
            selection,
            rows: 2,
            columns: 2,
            dialog: None,
            error: None,
            light: self.appearance.light,
            focus: focus.clone(),
        };
        let picker = cx.new(|_| data);
        tab.live.3.replace(Some(picker.downgrade()));
        let view = picker.clone();
        let dialog = w.open_dialog(cx, move |d, _, _| {
            let ok = view.clone();
            let closed = view.clone();
            d.title("Вставить таблицу")
                .centered()
                .width(px(368.))
                .child(view.clone())
                .on_ok(move |_, w, cx| ok.update(cx, |p, cx| p.insert(w, cx)))
                .on_close(move |_, _, cx| {
                    closed.update(cx, |p, _| p.dialog = None);
                })
        });
        picker.update(cx, |s, _| s.dialog = Some(dialog));
        focus.focus(w, cx);
        Ok(())
    }
}
