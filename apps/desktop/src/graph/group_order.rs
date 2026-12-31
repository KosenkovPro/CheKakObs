use super::*;

#[derive(Clone)]
struct Drag {
    owner: EntityId,
    rows: Rc<[EntityId]>,
    from: usize,
    color: u32,
    caption: String,
    surface: Rgba,
    ink: Rgba,
}

struct Session(AnyWindowHandle, WeakEntity<Drag>);
impl Global for Session {}

pub(crate) fn dragging_group(owner: EntityId, w: &Window, cx: &App) -> bool {
    cx.try_global::<Session>().is_some_and(|s| {
        s.0.window_id() == w.window_handle().window_id()
            && s.1
                .upgrade()
                .is_some_and(|drag| drag.read(cx).owner == owner)
    })
}

impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap_2()
            .max_w(px(245.))
            .rounded_md()
            .bg(self.surface)
            .text_color(self.ink)
            .shadow_md()
            .px_3()
            .py_1()
            .child(div().size(px(12.)).rounded_full().bg(rgb(self.color)))
            .child(div().truncate().child(self.caption.clone()))
    }
}

impl Graph {
    pub(super) fn group_order(&self) -> Rc<[EntityId]> {
        self.inputs
            .iter()
            .map(|row| row.input.entity_id())
            .collect()
    }

    pub(super) fn can_move_group(&self, cx: &App) -> bool {
        self.inputs.len() > 1
            && self.color_edit.is_none()
            && self.drag.is_none()
            && !self.query.read(cx).is_composing()
            && !self
                .inputs
                .iter()
                .any(|row| row.input.read(cx).is_composing())
    }

    pub(super) fn scroll_groups(&self, panel: Stateful<Div>) -> Stateful<Div> {
        let owner = self.query.entity_id();
        let scroll = self.group_scroll.clone();
        let motion = self.group_motion.clone();
        panel
            .track_scroll(&self.group_scroll)
            .on_drag_move::<Drag>(move |event, w, cx| {
                if event.bounds.contains(&event.event.position) && dragging_group(owner, w, cx) {
                    motion.start(&scroll, drag_scroll::Axis::GraphGroups(owner), w);
                }
            })
    }
}

impl Desk {
    pub(super) fn graph_group_button(
        &self,
        rows: &Rc<[EntityId]>,
        index: usize,
        delta: i8,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let lang = self.appearance.language;
        let (glyph, title, action) = match delta {
            -1 => (
                "↑",
                lang.text("Повысить приоритет группы", "Move group up"),
                Control::MoveGroup(index, index.saturating_sub(1)),
            ),
            1 => (
                "↓",
                lang.text("Понизить приоритет группы", "Move group down"),
                Control::MoveGroup(index, index + 1),
            ),
            _ => (
                "×",
                lang.text("Удалить группу", "Remove group"),
                Control::RemoveGroup(index),
            ),
        };
        let hover = self.chrome_hover();
        let order = rows.clone();
        div()
            .id((glyph, rows[index]))
            .role(Role::Button)
            .aria_label(format!("{title} · {}", index + 1))
            .flex()
            .items_center()
            .justify_center()
            .size(px(26.))
            .rounded_md()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .child(glyph)
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(title).build(w, cx))
            .on_click(cx.listener(move |s, _, w, cx| {
                let Some(g) = &s.graph else { return };
                if !g.panel_open
                    || !g.sections[1]
                    || g.group_order() != order
                    || g.inputs[index].input.read(cx).is_composing()
                    || g.color_edit
                        .as_ref()
                        .is_some_and(|e| e.input.read(cx).is_composing())
                {
                    return;
                }
                s.action(Cmd::GraphControl(action), w, cx);
            }))
    }

    pub(super) fn graph_group_row(
        &self,
        g: &Graph,
        rows: &Rc<[EntityId]>,
        index: usize,
        movable: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let owner = g.query.entity_id();
        let id = rows[index];
        let lang = self.appearance.language;
        let row = div().id(("graph-group-row", id)).py_1();
        let field = self.graph_filter_field(g, &g.inputs[index].input, cx);
        if !movable {
            return row.child(field);
        }
        let text = g.inputs[index].input.read(cx).value();
        let caption = if text.trim().is_empty() {
            format!("{} {}", lang.text("Группа", "Group"), index + 1)
        } else {
            text.chars().take(64).collect()
        };
        let drag = Drag {
            owner,
            rows: rows.clone(),
            from: index,
            color: g.inputs[index].color,
            caption,
            surface: self.panel(),
            ink: self.muted_text(),
        };
        let tip = lang.text(
            "Перетащите для изменения приоритета",
            "Drag to change group priority",
        );
        let grip = div()
            .id(("graph-group-grip", id))
            .flex_none()
            .px_1()
            .text_color(self.muted_text())
            .cursor(CursorStyle::OpenHand)
            .aria_label(tip)
            .flex()
            .flex_col()
            .gap(px(2.))
            .children((0..3).map(|_| {
                div().flex().gap(px(2.)).children(
                    (0..2).map(|_| div().size(px(2.)).rounded_full().bg(self.muted_text())),
                )
            }))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip).build(w, cx))
            .on_drag(drag, |drag, _, w, cx| {
                let preview = cx.new(|_| drag.clone());
                cx.set_global(Session(w.window_handle(), preview.downgrade()));
                preview
            });
        let accent = self.accent();
        let order = rows.clone();
        row.child(
            div()
                .flex()
                .items_center()
                .child(grip)
                .child(div().flex_1().min_w_0().child(field)),
        )
        .drag_over::<Drag>(move |d, source, _, _| {
            if source.owner != owner || source.from == index || source.rows != order {
                d
            } else if source.from < index {
                d.border_b_2().border_color(accent)
            } else {
                d.border_t_2().border_color(accent)
            }
        })
        .on_drop(cx.listener(move |s, source: &Drag, w, cx| {
            let Some(g) = s.graph.as_ref() else { return };
            if !g.panel_open
                || !g.sections[1]
                || !g.can_move_group(cx)
                || owner != source.owner
                || g.query.entity_id() != owner
                || source.from == index
                || source.rows.get(index) != Some(&id)
                || g.group_order() != source.rows
            {
                return;
            }
            cx.stop_propagation();
            s.graph_control(Control::MoveGroup(source.from, index), w, cx);
            cx.notify();
        }))
    }
}
