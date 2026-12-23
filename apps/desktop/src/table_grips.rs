use super::*;

#[derive(Clone)]
struct Grip {
    editor: EntityId,
    revision: String,
    text: Rope,
    table: usize,
    column: bool,
    slot: usize,
    offset: usize,
}
impl Grip {
    fn label(&self) -> String {
        format!(
            "{} {}",
            if self.column {
                "Столбец"
            } else {
                "Строка"
            },
            self.slot + 1
        )
    }
    fn accepts(&self, other: &Self) -> bool {
        self.editor == other.editor
            && self.table == other.table
            && self.column == other.column
            && self.slot != other.slot
            && self.revision == other.revision
            && ropes_are_instances(&self.text, &other.text)
    }
}
impl Render for Grip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .child(self.label())
    }
}

fn drop_part(
    desk: &mut Desk,
    source: &Grip,
    target: &Grip,
    w: &mut Window,
    cx: &mut Context<Desk>,
) {
    let Some(t) = desk.tabs.get(desk.active) else {
        return;
    };
    if !desk.workspace.live
        || desk.preview()
        || desk.special_view()
        || desk.review.is_some()
        || desk.graph.is_some()
        || !target.accepts(source)
        || source.editor != t.e.entity_id()
        || t.n.rev != source.revision
        || !ropes_are_instances(t.e.read(cx).text(), &source.text)
    {
        return;
    }
    let action = if source.column {
        vault::TableAction::ColumnTo(target.slot)
    } else {
        vault::TableAction::RowTo(target.slot)
    };
    if let Err(message) = desk.move_table_part(source.editor, source.offset, action, w, cx) {
        desk.status = message;
        cx.notify();
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static POSITIONS:RefCell<Vec<(bool,usize,Point<Pixels>)>>=const{RefCell::new(Vec::new())};
}

fn collect(t: &Tab, bounds: Bounds<Pixels>, cx: &App) -> Vec<(Grip, Bounds<Pixels>)> {
    let mut result = Vec::new();
    let state = t.e.read(cx);
    let index = t.live.0.borrow();
    let Some(s) = index
        .as_ref()
        .filter(|s| !s.tables.is_empty() && ropes_are_instances(&s.source, state.text()))
    else {
        return result;
    };
    if state.is_composing() || state.selections().len() != 1 {
        return result;
    }
    let caret = state.selected_range().start;
    let Some(row) = s
        .tables
        .get(s.tables.partition_point(|r| r.source.end < caret))
        .filter(|r| r.source.start <= caret)
    else {
        return result;
    };
    let first = s.tables.partition_point(|r| r.header < row.header);
    let table = &s.tables[first..s.tables.partition_point(|r| r.header <= row.header)];
    let Some(visible) = state.visible_row_range() else {
        return result;
    };
    let mut add = |column: bool, slot: usize, offset: usize, rect: Bounds<Pixels>| {
        if !bounds.contains(&rect.center()) {
            return;
        }
        result.push((
            Grip {
                editor: t.e.entity_id(),
                revision: t.n.rev.clone(),
                text: s.source.clone(),
                table: row.header,
                column,
                slot,
                offset,
            },
            rect,
        ));
    };
    // Place column handles in a blank line above the heading. Otherwise
    // use the separator line instead, leaving the heading editable.
    let header = &table[0];
    if let Some(head) = state.row_bounds(header.row)
        && let Some(width) = t.live.1.width()
        && let Some(left) = state.range_to_bounds(&(header.source.start..header.source.start))
    {
        let gap = header.row > 0
            && s.source
                .try_slice(
                    s.source.line_to_byte_idx(header.row - 1, LineType::LF)..header.source.start,
                )
                .is_ok_and(|s| s.chars().all(char::is_whitespace));
        let y = if gap && head.top() - px(15.) >= bounds.top() {
            head.top() - px(15.)
        } else {
            head.bottom() + px(3.)
        };
        let col = (width - px(15.)) / header.cells.len() as f32;
        if col >= px(30.) {
            for (j, cell) in header.cells.iter().enumerate() {
                let x = left.left() + col * (j as f32 + 0.5) - px(13.);
                add(
                    true,
                    j,
                    cell.start,
                    Bounds::new(point(x, y), size(px(26.), px(14.))),
                );
            }
        }
    }
    for (j, r) in table
        .iter()
        .enumerate()
        .take(visible.end.saturating_sub(row.header))
        .skip(visible.start.saturating_sub(row.header).max(2))
    {
        if let Some(b) = state.range_to_bounds(&(r.source.start..r.source.start)) {
            let x = (b.left() - px(18.)).max(bounds.left());
            add(
                false,
                j - 2,
                r.cells[0].start,
                Bounds::new(point(x, b.center().y - px(10.)), size(px(15.), px(20.))),
            );
        }
    }
    result
}

pub(crate) fn layer(id: EntityId, cx: &Context<Desk>) -> impl IntoElement {
    let owner = cx.weak_entity();
    canvas(
        move |bounds, w, cx| {
            let Some(desk) = owner.upgrade() else {
                return Vec::new();
            };
            let state = desk.read(cx);
            let Some(t) = state
                .tabs
                .get(state.active)
                .filter(|t| t.e.entity_id() == id)
            else {
                return Vec::new();
            };
            let light = state.appearance.light;
            let grips = collect(t, bounds, cx);
            #[cfg(test)]
            POSITIONS.with_borrow_mut(|v| {
                *v = grips
                    .iter()
                    .map(|(g, b)| (g.column, g.slot, b.center()))
                    .collect()
            });
            let mut children = Vec::new();
            for (target, rect) in grips {
                let weak = owner.clone();
                let over = target.clone();
                let tip = format!("{} · Перетащите на другой маркер", target.label());
                let mut element = div()
                    .id((
                        if target.column {
                            "drag-column"
                        } else {
                            "drag-row"
                        },
                        target.offset,
                    ))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .w(rect.size.width)
                    .h(rect.size.height)
                    .text_size(px(13.))
                    .line_height(px(13.))
                    .text_color(rgb(if light { 0x665d76 } else { 0xb3a9c5 }))
                    .bg(rgb(if light { 0xf1eef6 } else { 0x302d38 }))
                    .child(if target.column { "•••" } else { "⋮" })
                    .occlude()
                    .cursor(CursorStyle::OpenHand)
                    .hover(|d| d.bg(rgb(0x7654c5)).text_color(rgb(0xffffff)))
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .on_drag(target.clone(), |drag, _, _, cx| cx.new(|_| drag.clone()))
                    .drag_over::<Grip>(move |d, source, _, _| {
                        if over.accepts(source) {
                            d.bg(rgb(0x7654c5)).text_color(rgb(0xffffff))
                        } else {
                            d
                        }
                    })
                    .on_drop(move |source: &Grip, w, cx| {
                        cx.stop_propagation();
                        let _ = weak.update(cx, |desk, cx| drop_part(desk, source, &target, w, cx));
                    })
                    .into_any_element();
                element.layout_as_root(rect.size.map(AvailableSpace::Definite), w, cx);
                element.prepaint_at(rect.origin, w, cx);
                children.push(element);
            }
            children
        },
        |_, mut children, w, cx| {
            for child in &mut children {
                child.paint(w, cx)
            }
        },
    )
    .absolute()
    .inset_0()
}
