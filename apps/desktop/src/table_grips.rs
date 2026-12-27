use super::*;
use gpui_component::menu::PopupMenu;

#[derive(Clone)]
struct Grip {
    editor: EntityId,
    revision: String,
    text: Rope,
    table: usize,
    column: bool,
    slot: usize,
    count: usize,
    data_rows: usize,
    alignment: Option<vault::ColumnAlignment>,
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

fn active_editor(desk: &Desk, child: Option<AnyWindowHandle>) -> Option<&Tab> {
    if !desk.workspace.live || desk.review.is_some() || desk.move_progress.is_some() {
        return None;
    }
    let tab = if let Some(h) = child {
        if desk.window_slides.contains_key(&h.window_id())
            || desk
                .window_blanks
                .get(&h.window_id())
                .is_some_and(|tabs| tabs.contains(&true))
        {
            return None;
        }
        desk.window_tab(h)?
    } else {
        if desk.preview() || desk.special_view() || desk.graph.is_some() {
            return None;
        }
        desk.tabs.get(desk.active).filter(|t| t.popout.is_none())?
    };
    (!tab.opening && tab.conflict.is_none()).then_some(tab)
}

fn drop_part(
    desk: &mut Desk,
    child: Option<AnyWindowHandle>,
    source: &Grip,
    target: &Grip,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> vault::Result<()> {
    if !target.accepts(source) {
        return Ok(());
    }
    let action = if source.column {
        vault::TableAction::ColumnTo(target.slot)
    } else {
        vault::TableAction::RowTo(target.slot)
    };
    apply(desk, child, source, &Cmd::Table(action), w, cx)
}

fn apply(
    desk: &mut Desk,
    child: Option<AnyWindowHandle>,
    source: &Grip,
    cmd: &Cmd,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> vault::Result<()> {
    let Some(t) = active_editor(desk, child) else {
        return Err("Редактор таблицы недоступен".into());
    };
    let editor = t.e.read(cx);
    if (child.is_some() && !popout::selected_editor(desk, w, cx, source.editor))
        || desk.mcp_dialog_open()
        || source.editor != t.e.entity_id()
        || t.n.rev != source.revision
        || !ropes_are_instances(editor.text(), &source.text)
        || editor.is_composing()
        || !editor.is_editable()
    {
        return Err("Таблица изменилась. Повторите действие".into());
    }
    desk.table_grip_action(source.editor, source.offset, cmd, w, cx)
}

impl Grip {
    fn menu(
        &self,
        mut menu: PopupMenu,
        owner: &WeakEntity<Desk>,
        child: Option<AnyWindowHandle>,
        report: impl Fn(Option<String>, &mut App) + Clone + 'static,
    ) -> PopupMenu {
        use live_table::Cells::*;
        use vault::ColumnAlignment as Align;
        use vault::TableAction::*;
        let mut actions = vec![];
        if self.column {
            if self.count < 64 {
                actions.push(("Вставить столбец слева", Cmd::Table(ColumnBefore)));
                actions.push(("Вставить столбец справа", Cmd::Table(ColumnAfter)));
                actions.push(("Дублировать столбец", Cmd::Table(DuplicateColumn)));
            }
            if self.slot > 0 {
                actions.push(("Переместить влево", Cmd::Table(ColumnLeft)))
            }
            if self.slot + 1 < self.count {
                actions.push(("Переместить вправо", Cmd::Table(ColumnRight)))
            }
            if self.data_rows > 1 {
                actions.push(("По возрастанию", Cmd::Table(SortAscending)));
                actions.push(("По убыванию", Cmd::Table(SortDescending)));
            }
            actions.extend([
                ("По левому краю", Cmd::Table(AlignLeft)),
                ("По центру", Cmd::Table(AlignCenter)),
                ("По правому краю", Cmd::Table(AlignRight)),
                ("Сбросить выравнивание", Cmd::Table(AlignDefault)),
                ("Выделить столбец", Cmd::Cells(SelectColumn)),
                ("Копировать столбец", Cmd::Cells(CopyColumn)),
            ]);
        } else {
            actions.push(("Вставить строку выше", Cmd::Table(RowAbove)));
            actions.push(("Вставить строку ниже", Cmd::Table(RowBelow)));
            actions.push(("Дублировать строку", Cmd::Table(DuplicateRow)));
            if self.slot > 0 {
                actions.push(("Переместить вверх", Cmd::Table(RowUp)))
            }
            if self.slot + 1 < self.count {
                actions.push(("Переместить вниз", Cmd::Table(RowDown)))
            }
            actions.push(("Выделить строку", Cmd::Cells(SelectRow)));
            actions.push(("Копировать строку", Cmd::Cells(CopyRow)));
        }
        actions.push(("Выделить таблицу", Cmd::Cells(SelectTable)));
        actions.push(("Копировать таблицу как TSV", Cmd::Cells(CopyTable)));
        if self.column {
            if self.data_rows > 0 {
                actions.push(("Очистить под заголовком", Cmd::Table(ClearColumn)))
            }
            if self.count > 1 {
                actions.push(("Удалить столбец", Cmd::Table(RemoveColumn)))
            }
        } else {
            actions.push(("Очистить строку", Cmd::Table(ClearRow)));
            actions.push(("Удалить строку", Cmd::Table(RemoveRow)));
        }
        menu = menu
            .min_w(px(220.))
            .max_h(px(420.))
            .scrollable(true)
            .label(self.label());
        for (title, cmd) in actions {
            let checked = matches!(
                (&cmd, self.alignment),
                (Cmd::Table(AlignLeft), Some(Align::Left))
                    | (Cmd::Table(AlignCenter), Some(Align::Center))
                    | (Cmd::Table(AlignRight), Some(Align::Right))
                    | (Cmd::Table(AlignDefault), Some(Align::None))
            );
            let grip = self.clone();
            let owner = owner.clone();
            let report = report.clone();
            menu = menu.item(PopupMenuItem::new(title).checked(checked).on_click(
                move |_, w, cx| {
                    if child.is_some_and(|h| h != w.window_handle()) {
                        return;
                    }
                    let _ = owner.update(cx, |desk, cx| {
                        let error = apply(desk, child, &grip, &cmd, w, cx).err();
                        if child.is_some() {
                            report(error, cx)
                        } else if let Some(message) = error {
                            desk.status = message
                        }
                        cx.notify()
                    });
                },
            ));
        }
        menu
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
                count: if column {
                    row.cells.len()
                } else {
                    table.len().saturating_sub(2)
                },
                data_rows: table.len().saturating_sub(2),
                alignment: if column {
                    row.align.get(slot).copied()
                } else {
                    None
                },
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
    editor_layer(id, cx.weak_entity(), None, |_, _| {})
}

pub(crate) fn editor_layer(
    id: EntityId,
    owner: WeakEntity<Desk>,
    child: Option<AnyWindowHandle>,
    report: impl Fn(Option<String>, &mut App) + Clone + 'static,
) -> impl IntoElement {
    canvas(
        move |bounds, w, cx| {
            let Some(desk) = owner.upgrade() else {
                return Vec::new();
            };
            let state = desk.read(cx);
            let Some(t) = active_editor(state, child).filter(|t| t.e.entity_id() == id) else {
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
                let report = report.clone();
                let over = target.clone();
                let menu_target = target.clone();
                let menu_owner = owner.clone();
                let menu_report = report.clone();
                let tip = format!(
                    "{} · Перетащите для перемещения или нажмите правой кнопкой для меню",
                    target.label()
                );
                let mut element = div()
                    .id((
                        if target.column {
                            "drag-column"
                        } else {
                            "drag-row"
                        },
                        target.offset,
                    ))
                    .role(Role::Button)
                    .aria_label(tip.clone())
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
                        if child.is_some_and(|h| h != w.window_handle()) {
                            return;
                        }
                        let _ = weak.update(cx, |desk, cx| {
                            let error = drop_part(desk, child, source, &target, w, cx).err();
                            if child.is_some() {
                                report(error, cx);
                            } else if let Some(message) = error {
                                desk.status = message;
                            }
                            cx.notify();
                        });
                    })
                    .context_menu(move |menu, _, _| {
                        menu_target.menu(menu, &menu_owner, child, menu_report.clone())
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
