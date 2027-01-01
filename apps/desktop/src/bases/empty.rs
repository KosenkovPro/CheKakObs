use super::*;

pub(super) struct Picker {
    row: usize,
    path: String,
    choices: Vec<(usize, String)>,
    selected: usize,
    scroll: ScrollHandle,
    stage: Arc<()>,
}
fn blank_columns(table: &vault::bases::Table, row: usize) -> impl Iterator<Item = usize> + '_ {
    table.rows[row]
        .cells
        .iter()
        .enumerate()
        .filter_map(move |(col, value)| {
            (value.is_empty() && table.note_key(col).is_some()).then_some(col)
        })
}
fn label(table: &vault::bases::Table, col: usize) -> String {
    let name = &table.headers[col];
    let key = table.note_key(col).unwrap_or(name);
    if name == key || name.is_empty() {
        key.to_owned()
    } else {
        format!("{name} · {key}")
    }
}
impl Desk {
    pub(super) fn with_empty_fields(
        &self,
        entry: Div,
        view: &View,
        table: &vault::bases::Table,
        row: usize,
        cx: &Context<Self>,
    ) -> Div {
        let item = &table.rows[row];
        let mut columns = blank_columns(table, row);
        let Some(first) = columns.next() else {
            return entry;
        };
        let count = columns.count() + 1;
        let title = if count == 1 {
            format!("＋ {}", label(table, first))
        } else {
            format!("＋ Пустые свойства · {count}")
        };
        let entry = if item.cells.first().is_some_and(String::is_empty) {
            entry.child(
                div()
                    .px_3()
                    .text_sm()
                    .opacity(0.75)
                    .truncate()
                    .child(item.path.clone()),
            )
        } else {
            entry
        };
        let path = item.path.clone();
        let token = Arc::downgrade(&view.generation);
        let tint = self.selected();
        let button = div()
            .id(("base-empty", row))
            .role(Role::Button)
            .aria_label(title.clone())
            .text_sm()
            .text_color(self.accent())
            .cursor_pointer()
            .rounded_md()
            .px_2()
            .py_1()
            .max_w_full()
            .truncate()
            .child(title)
            .hover(move |d| d.bg(tint))
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                let Some(v) = &mut s.base else { return };
                if !token.ptr_eq(&Arc::downgrade(&v.generation))
                    || v.source
                    || v.cell.is_some()
                    || v.edit.is_some()
                    || v.external.is_some()
                    || !s.workspace.properties
                    || !s.workspace.bases
                {
                    return;
                }
                if count == 1 {
                    s.begin_base_cell(&token, row, first, &path, w, cx);
                } else {
                    let Some(Ok(doc)) = &v.data else { return };
                    let Ok(table) = &doc.table else { return };
                    if table.rows.get(row).is_none_or(|item| item.path != path) {
                        return;
                    }
                    let choices: Vec<_> = blank_columns(table, row)
                        .map(|col| (col, label(table, col)))
                        .collect();
                    if choices.is_empty() {
                        return;
                    }
                    v.cell_load = None;
                    v.empty = Some(Picker {
                        row,
                        path: path.clone(),
                        choices,
                        selected: 0,
                        scroll: ScrollHandle::default(),
                        stage: Arc::new(()),
                    });
                    s.view_focus.focus(w, cx);
                    cx.notify()
                }
            }));
        entry.child(div().flex().px_2().pb_1().child(button))
    }
    fn choose_empty(&mut self, choice: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = &mut self.base else { return };
        let Some(picker) = v.empty.take() else { return };
        let token = Arc::downgrade(&v.generation);
        self.view_focus.focus(w, cx);
        if let Some((col, _)) = choice.and_then(|i| picker.choices.get(i)) {
            self.begin_base_cell(&token, picker.row, *col, &picker.path, w, cx)
        }
        cx.notify();
    }
    pub(super) fn empty_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = self.base.as_mut().and_then(|v| v.empty.as_mut()) else {
            return false;
        };
        let n = p.choices.len();
        let index = p.selected;
        w.prevent_default();
        cx.stop_propagation();
        match e.keystroke.key.as_str() {
            "escape" if !e.is_held => self.choose_empty(None, w, cx),
            "enter" if !e.is_held => self.choose_empty(Some(index), w, cx),
            key @ ("up" | "down" | "home" | "end") => {
                p.selected = match key {
                    "up" => (index + n - 1) % n,
                    "down" => (index + 1) % n,
                    "home" => 0,
                    _ => n - 1,
                };
                p.scroll.scroll_to_item(p.selected);
                cx.notify()
            }
            _ => {}
        }
        true
    }
    pub(super) fn empty_form(&self, p: &Picker, cx: &Context<Self>) -> Div {
        let tint = self.selected();
        let button = |index: Option<usize>, label: String| {
            let stage = Arc::downgrade(&p.stage);
            div()
                .id(("base-empty-option", index.unwrap_or(p.choices.len())))
                .role(Role::Button)
                .aria_label(label.clone())
                .cursor_pointer()
                .px_2()
                .py_1()
                .rounded_md()
                .when(index == Some(p.selected), |d| d.bg(tint))
                .hover(move |d| d.bg(tint))
                .child(label)
                .on_click(cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    if s.base
                        .as_ref()
                        .and_then(|v| v.empty.as_ref())
                        .is_some_and(|p| stage.ptr_eq(&Arc::downgrade(&p.stage)))
                    {
                        s.choose_empty(index, w, cx)
                    }
                }))
        };
        let list = div()
            .id("base-empty-list")
            .track_scroll(&p.scroll)
            .min_h_0()
            .max_h(px(320.))
            .overflow_y_scroll()
            .children(
                p.choices
                    .iter()
                    .enumerate()
                    .map(|(i, (_, label))| button(Some(i), label.clone())),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000066))
            .p_4()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .bg(self.panel())
                    .rounded_lg()
                    .shadow_lg()
                    .p_3()
                    .w_full()
                    .max_w(px(480.))
                    .max_h_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child("Заполнить свойство")
                    .child(div().truncate().text_sm().child(p.path.clone()))
                    .child(list)
                    .child(button(None, "Отмена · Esc".into())),
            )
    }
}

impl Desk {
    // One scroll target per gap preserves row and card geometry. Long runs
    // of empty groups are virtualized independently of the data page.
    pub(super) fn empty_group_strip(
        &self,
        table: &vault::bases::Table,
        boundary: usize,
        lanes: Option<kanban::Board<'_>>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let groups = table.empty_groups_before(boundary);
        if groups.len() == 0 {
            return None;
        }
        let labels: Vec<SharedString> = groups.map(|s| s.to_owned().into()).collect();
        let kanban = table.kanban;
        let property = table.group_label.clone().unwrap_or_default();
        let lang = self.appearance.language;
        let tint = self.selected();
        let muted = self.muted_text();
        let header = move |name: &SharedString| {
            let value = if name.is_empty() {
                lang.text("Без значения", "No value")
            } else {
                name.as_ref()
            };
            div()
                .flex()
                .items_center()
                .gap_2()
                .bg(tint)
                .px_2()
                .h(px(30.))
                .w_full()
                .flex_none()
                .child(div().w(px(15.)).flex_none())
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if kanban {
                            value.to_owned()
                        } else {
                            format!("{property}  ·  {value}")
                        }),
                )
                .child(div().flex_none().text_sm().text_color(muted).child("0"))
        };
        if table.kanban
            && labels.len() <= 128
            && let Presentation::Cards { width, .. } = table.presentation
        {
            return Some(
                div()
                    .flex()
                    .gap(px(12.))
                    .w_full()
                    .children(labels.iter().enumerate().map(|(index, name)| {
                        let head = header(name).w(px(width));
                        if let Some(((view, at), choice)) =
                            lanes.zip(table.empty_group_choice(boundary, index))
                        {
                            let title = if name.is_empty() {
                                lang.text("Без значения", "No value")
                            } else {
                                name.as_ref()
                            };
                            let header = self.column_move_target(
                                head.id(("empty-lane", choice)),
                                view,
                                at,
                                choice,
                                title,
                                cx,
                            );
                            if table.can_create_in_lane(choice, &self.workspace) {
                                let board = (view, at);
                                let head = header.child(self.card_button(
                                    board,
                                    choice,
                                    kanban::CreateAt::Header,
                                    cx,
                                ));
                                let lane = div()
                                    .id(("empty-kanban-column", choice))
                                    .flex()
                                    .flex_col()
                                    .flex_none()
                                    .w(px(width))
                                    .gap_2()
                                    .child(head)
                                    .child(self.card_button(
                                        board,
                                        choice,
                                        kanban::CreateAt::Bottom,
                                        cx,
                                    ));
                                kanban::drop_zone(lane, board, choice, self, cx).into_any_element()
                            } else {
                                header.into_any_element()
                            }
                        } else {
                            head.into_any_element()
                        }
                    }))
                    .into_any_element(),
            );
        }
        if labels.len() <= 16 {
            return Some(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .flex_none()
                    .children(labels.iter().map(header))
                    .into_any_element(),
            );
        }
        Some(
            uniform_list(
                ("base-empty-groups", boundary),
                labels.len(),
                cx.processor(move |_, range: std::ops::Range<usize>, _, _| {
                    range
                        .filter_map(|i| labels.get(i).map(&header))
                        .collect::<Vec<_>>()
                }),
            )
            .w_full()
            .h(px(300.))
            .flex_none()
            .into_any_element(),
        )
    }
}
