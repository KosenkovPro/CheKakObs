use super::*;

#[derive(Clone)]
struct Drag {
    generation: std::sync::Weak<()>,
    from: usize,
    title: String,
}
impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .child(self.title.clone())
    }
}
impl Desk {
    pub(in crate::bases) fn view_move_target(
        &self,
        d: Stateful<Div>,
        view: &View,
        to: usize,
        name: &str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let generation = Arc::downgrade(&view.generation);
        let target = generation.clone();
        let drag = Drag {
            generation: generation.clone(),
            from: to,
            title: name.to_owned(),
        };
        let accent = self.accent();
        d.on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .drag_over::<Drag>(move |d, drag, _, _| {
                if drag.from != to && drag.generation.ptr_eq(&target) {
                    d.bg(accent.opacity(0.25))
                } else {
                    d
                }
            })
            .on_drop(cx.listener(move |s, drag: &Drag, w, cx| {
                if drag.from == to
                    || !drag.generation.ptr_eq(&generation)
                    || !s.base.as_ref().is_some_and(|v| {
                        generation.ptr_eq(&Arc::downgrade(&v.generation))
                            && v.edit.is_none()
                            && !v.source
                            && v.external.is_none()
                    })
                {
                    return;
                }
                cx.stop_propagation();
                s.rename_step(Step::Move(drag.from, to), w, cx);
                if s.base
                    .as_ref()
                    .and_then(|v| v.edit.as_ref())
                    .is_some_and(|e| e.moving == Some(drag.from))
                {
                    s.rename_step(Step::Preview, w, cx);
                }
            }))
    }
    pub(super) fn move_view_form(
        &self,
        view: &View,
        edit: &Edit,
        from: usize,
        cx: &Context<Self>,
    ) -> Div {
        let mut area = div().flex().flex_col().gap_2().min_h_0();
        let Some(Ok(doc)) = &view.data else {
            return area;
        };
        let Some(title) = doc.views.get(from) else {
            return area;
        };
        let mut indices: Vec<_> = (0..doc.views.len()).collect();
        let target = edit
            .input
            .read(cx)
            .value()
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .filter(|n| *n < indices.len());
        if let Some(to) = target {
            indices.remove(from);
            indices.insert(to, from);
        }
        area = area.child(format!(
            "«{title}» · сейчас {}. Введите номер от 1 до {} или выберите место в списке.",
            from + 1,
            indices.len()
        ));
        let mut list = div()
            .id("view-position")
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll();
        for (i, index) in indices.into_iter().enumerate() {
            let input = edit.input.clone();
            let tint = self.selected();
            let marker = if index == from { "→ " } else { "" };
            list = list.child(
                div()
                    .id(("view-position", i))
                    .px_2()
                    .py_1()
                    .flex_none()
                    .truncate()
                    .cursor_pointer()
                    .when(index == from, |d| d.bg(tint))
                    .hover(move |d| d.bg(tint))
                    .child(format!("{marker}{}. {}", i + 1, doc.views[index]))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let Some(e) = s.base.as_mut().and_then(|v| v.edit.as_mut()) else {
                            return;
                        };
                        if e.input != input || e.plan.is_some() || e.composing(cx) {
                            return;
                        }
                        e.error = None;
                        input.update(cx, |field, cx| {
                            field.set_value((i + 1).to_string(), w, cx);
                            field.focus(w, cx);
                        });
                        cx.notify()
                    })),
            );
        }
        area.child(list)
    }
}
