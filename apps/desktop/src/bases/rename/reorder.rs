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
#[derive(Clone)]
struct ColumnDrag {
    source: Drag,
    at: Option<(Host, usize)>,
}

impl Desk {
    pub(in crate::bases) fn column_move_target(
        &self,
        header: Stateful<Div>,
        view: &View,
        at: Option<(Host, usize)>,
        to: usize,
        title: &str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        if !view.mcp_idle() || view.checking || view.interrupted_range {
            return header;
        }
        let generation = Arc::downgrade(&view.generation);
        let target = generation.clone();
        let drag = ColumnDrag {
            source: Drag {
                generation: generation.clone(),
                from: to,
                title: title.to_owned(),
            },
            at,
        };
        let accent = self.accent();
        header
            .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.source.clone()))
            .drag_over::<ColumnDrag>(move |d, drag, _, _| {
                if drag.at == at && drag.source.from != to && drag.source.generation.ptr_eq(&target)
                {
                    d.bg(accent.opacity(0.3))
                } else {
                    d
                }
            })
            .on_drop(cx.listener(move |_, drag: &ColumnDrag, w, cx| {
                cx.stop_propagation();
                let from = drag.source.from;
                if from == to || drag.at != at || !drag.source.generation.ptr_eq(&generation) {
                    return;
                }
                // Wait until GPUI releases the drag before checking the edit target.
                let desk = cx.weak_entity();
                let id = generation.clone();
                w.defer(cx, move |w, cx| {
                    let _ = desk.update(cx, |s, cx| {
                        let Some(v) = s.panel_mut(at, &id) else {
                            return;
                        };
                        if !id.ptr_eq(&Arc::downgrade(&v.generation))
                            || v.checking
                            || v.interrupted_range
                            || !v.mcp_idle()
                            || v.source
                        {
                            return;
                        }
                        let Some(t) = v
                            .data
                            .as_ref()
                            .and_then(|d| d.as_ref().ok())
                            .and_then(|d| d.table.as_ref().ok())
                        else {
                            return;
                        };
                        if t.kanban {
                            if v.selection.is_some() || v.row_writes.pending() {
                                return;
                            }
                            if at.is_some() {
                                s.open_embedded_lanes(at, &id, Some((from, to)), w, cx);
                                return;
                            }
                            s.rename_step(Step::Grouping, w, cx);
                            let Some(edit) = s
                                .panel_mut(None, &id)
                                .and_then(|v| v.edit.as_mut())
                                .filter(|e| e.plan.is_none())
                            else {
                                return;
                            };
                            let Some(group) = edit.grouping.as_mut() else {
                                return;
                            };
                            match group.reorder_lanes(from, to, w, cx) {
                                Ok(()) => s.rename_step(Step::Preview, w, cx),
                                Err(message) => {
                                    edit.error = Some(message);
                                    cx.notify();
                                }
                            }
                            return;
                        }
                        if t.presentation != Presentation::Table
                            || from >= t.headers.len()
                            || to >= t.headers.len()
                        {
                            return;
                        }
                        let Some(order) = (0..t.headers.len())
                            .map(|i| t.column_key(i).map(str::to_owned))
                            .collect::<Option<Vec<_>>>()
                        else {
                            return;
                        };
                        if at.is_some() {
                            s.preview_embedded_move(at, &id, order, from, to, w, cx);
                            return;
                        }
                        s.rename_step(Step::Columns, w, cx);
                        let Some(cols) = s
                            .base
                            .as_mut()
                            .and_then(|v| v.edit.as_mut())
                            .filter(|e| e.titles.is_some() && e.plan.is_none())
                            .and_then(|e| e.columns.as_mut())
                        else {
                            return;
                        };
                        if cols.order != order {
                            return;
                        }
                        let key = cols.order.remove(from);
                        cols.order.insert(to, key);
                        s.rename_step(Step::Preview, w, cx);
                    });
                });
            }))
    }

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
