use super::*;

pub(in crate::bases) struct Drag {
    pub column: usize,
    start: Pixels,
    initial: u16,
    pub current: u16,
}
impl Drag {
    fn value(&self, x: Pixels) -> u16 {
        (f32::from(self.initial) + f32::from(x - self.start))
            .round()
            .clamp(48., 4096.) as u16
    }
}
impl Desk {
    pub(in crate::bases) fn width_handle(
        &self,
        view: &View,
        column: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let id = Arc::downgrade(&view.generation);
        let color = self.accent();
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(8.))
            .id(("base-width", column))
            .occlude()
            .cursor(CursorStyle::ResizeColumn)
            .hover(move |d| d.bg(color))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    cx.stop_propagation();
                    let Some(v) = s
                        .base
                        .as_mut()
                        .filter(|v| id.ptr_eq(&Arc::downgrade(&v.generation)))
                    else {
                        return;
                    };
                    if v.edit.is_some()
                        || v.source
                        || v.cell.is_some()
                        || v.empty.is_some()
                        || v.external.is_some()
                    {
                        return;
                    }
                    let Some(Ok(doc)) = &v.data else { return };
                    let Some(width) = doc.table.as_ref().ok().and_then(|t| t.widths.get(column))
                    else {
                        return;
                    };
                    let initial = width.round() as u16;
                    v.cell_load = None;
                    v.resize = Some(Drag {
                        column,
                        start: e.position.x,
                        initial,
                        current: initial,
                    });
                    s.view_focus.focus(w, cx);
                    cx.notify();
                }),
            )
    }

    pub(in crate::bases) fn width_events(&self, area: Div, view: &View, cx: &Context<Self>) -> Div {
        let id = Arc::downgrade(&view.generation);
        let moved = id.clone();
        let finish =
            move |s: &mut Self, e: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>| {
                let Some(drag) = s
                    .base
                    .as_mut()
                    .filter(|v| id.ptr_eq(&Arc::downgrade(&v.generation)))
                    .and_then(|v| v.resize.take())
                else {
                    return;
                };
                let pixels = drag.value(e.position.x);
                let changed = pixels != drag.initial;
                s.rename_step(Step::Width(drag.column, Some(pixels)), w, cx);
                if changed
                    && s.base
                        .as_ref()
                        .and_then(|v| v.edit.as_ref())
                        .is_some_and(|edit| edit.width == Some(drag.column))
                {
                    s.rename_step(Step::Preview, w, cx);
                }
                cx.notify();
            };
        area.on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
            let Some(v) = s
                .base
                .as_mut()
                .filter(|v| moved.ptr_eq(&Arc::downgrade(&v.generation)))
            else {
                return;
            };
            let Some(drag) = &mut v.resize else { return };
            if !e.dragging() {
                v.resize = None;
            } else {
                let next = drag.value(e.position.x);
                if drag.current == next {
                    return;
                }
                drag.current = next;
            }
            cx.notify();
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(finish.clone()))
        .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
    }

    pub(super) fn width_form(
        &self,
        view: &View,
        edit: &Edit,
        column: usize,
        cx: &Context<Self>,
    ) -> Div {
        let mut area = div().flex().flex_col().min_h_0().gap_2();
        let Some(Ok(doc)) = &view.data else {
            return area;
        };
        let Ok(table) = &doc.table else { return area };
        let initial = table.widths[column].round() as u16;
        area = area
            .child(format!(
                "{} · {} · сейчас {} px",
                table.headers[column],
                table.column_key(column).unwrap_or_default(),
                initial
            ))
            .child("Для сброса до 196 px очистите поле. Выбор другого столбца заменит ввод.");
        let mut list = div()
            .id("width-columns")
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll();
        for (i, h) in table.headers.iter().enumerate() {
            let n = table.widths[i].round() as u16;
            let input = edit.input.clone();
            let tint = self.selected();
            list = list.child(
                div()
                    .flex_none()
                    .id(("width-select", i))
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .when(i == column, |d| d.bg(tint))
                    .hover(move |d| d.bg(tint))
                    .child(format!(
                        "{h} · {} · {n} px",
                        table.column_key(i).unwrap_or_default()
                    ))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let Some(edit) = s.base.as_mut().and_then(|v| v.edit.as_mut()) else {
                            return;
                        };
                        if edit.input != input
                            || edit.plan.is_some()
                            || edit.composing(cx)
                            || edit.width == Some(i)
                        {
                            return;
                        }
                        edit.width = Some(i);
                        edit.error = None;
                        edit.stage = Arc::new(());
                        input.update(cx, |field, cx| {
                            field.set_value(n.to_string(), w, cx);
                            field.focus(w, cx);
                        });
                        cx.notify();
                    })),
            );
        }
        area.child(list)
    }
}
