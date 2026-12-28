use super::*;

pub(super) struct Found {
    query: String,
    indices: Vec<usize>,
    match_index: usize,
}
impl Edit {
    pub(super) fn row_query_matches(&self, query: &str) -> bool {
        self.rows.as_ref().is_some_and(|r| r.query == query)
    }

    pub(super) fn row_stamp(&self) -> Option<(&str, usize)> {
        self.rows
            .as_ref()
            .map(|r| (r.query.as_str(), r.match_index))
    }
}
impl Found {
    fn columns(&self, table: &vault::bases::Table, index: usize) -> Vec<usize> {
        if table.presentation != Presentation::Table || self.query.trim().is_empty() {
            return Vec::new();
        }
        let Some(row) = table.rows.get(index) else {
            return Vec::new();
        };
        let query = find::Query::new(&self.query);
        row.cells
            .iter()
            .take(table.headers.len())
            .enumerate()
            .filter_map(|(i, value)| query.matches_field(value).then_some(i))
            .collect()
    }

    pub(super) fn new(doc: &Document, query: &str) -> Self {
        Self {
            query: query.into(),
            match_index: 0,
            indices: find::Query::new(query).rows(doc),
        }
    }
}
impl View {
    // Display rows include the table header, group headings and summaries.
    // Use this mapping for both the search dialog and the desktop agent.
    pub(in crate::bases) fn page_targets(
        &self,
        table: &vault::bases::Table,
        offset: usize,
    ) -> Vec<Option<usize>> {
        let mut targets = Vec::new();
        if table.presentation == Presentation::Table {
            targets.push(None)
        }
        for (i, item) in table.rows.iter().enumerate().skip(offset).take(PAGE) {
            let hidden = self.folds.hidden(table, i);
            if item.group.is_some() && (i == offset || !table.rows[i - 1].same_group(item)) {
                targets.push(None);
                if !hidden
                    && table
                        .summaries
                        .range(..=i)
                        .next_back()
                        .is_some_and(|(start, _)| table.rows[*start].same_group(item))
                {
                    targets.push(None);
                }
            }
            if !hidden {
                targets.push(Some(i))
            }
        }
        targets
    }

    pub(in crate::bases) fn reveal_row(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> bool {
        if self.checking || self.editing_cursor() || self.external.is_some() {
            return false;
        }
        let Some(Ok(doc)) = &self.data else {
            return false;
        };
        let Ok(table) = &doc.table else { return false };
        let Some(row) = table.rows.get(index) else {
            return false;
        };
        let offset = index / PAGE * PAGE;
        if self.folds.hidden(table, index) {
            self.folds.set(table, Some(index), false);
        }
        let Some(child) = self
            .page_targets(table, offset)
            .iter()
            .position(|row| *row == Some(index))
        else {
            return false;
        };
        self.found = Some(row.path.clone());
        self.clear_row_cursor(w, cx);
        self.link_page = None;
        self.source = false;
        self.offset = offset;
        self.scroll = ScrollHandle::default();
        self.scroll.scroll_to_item(child);
        self.refresh_images();
        true
    }
}

mod inline;

impl Desk {
    // A block may move between panes while the input has focus. Resolve its
    // current owner by input identity, never just by path or Markdown line.
    pub(super) fn search_session(&mut self, field: EntityId) -> Option<&mut View> {
        self.watched_bases(false).map(|(v, _)| v).find(|v| {
            v.edit
                .as_ref()
                .is_some_and(|edit| edit.search && edit.input.entity_id() == field)
        })
    }

    fn choose_row(
        &mut self,
        field: EntityId,
        index: usize,
        column: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let main_focus = self.view_focus.clone();
        let Some(view) = self.search_session(field) else {
            return;
        };
        let Some(edit) = &view.edit else { return };
        let Some(found) = &edit.rows else { return };
        if edit.input.entity_id() != field
            || edit.input.read(cx).is_composing()
            || view.external.is_some()
            || edit.input.read(cx).value().as_ref() != found.query
            || found.indices.binary_search(&index).is_err()
        {
            return;
        }
        let previous = edit
            .inline_focus
            .as_ref()
            .map(|(_, back)| back.clone())
            .unwrap_or(Some(main_focus));
        let restore = |w: &mut Window, cx: &mut Context<Self>| {
            if let Some(back) = &previous {
                back.focus(w, cx)
            } else {
                w.blur(cx)
            }
        };
        if let Some(column) = column {
            let Some(table) = view
                .data
                .as_ref()
                .and_then(|d| d.as_ref().ok())
                .and_then(|d| d.table.as_ref().ok())
            else {
                return;
            };
            if !found.columns(table, index).contains(&column) {
                return;
            }
            let saved = view.edit.take();
            restore(w, cx);
            if view.reveal_cell((index, column), w, cx).is_err() {
                view.edit = saved;
                if let Some(edit) = &view.edit {
                    edit.input.focus_handle(cx).focus(w, cx);
                }
            }
        } else {
            if !view.reveal_row(index, w, cx) {
                return;
            }
            view.edit = None;
            restore(w, cx);
        }
        cx.notify();
    }
    fn step_row_match(
        &mut self,
        field: EntityId,
        index: usize,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.search_session(field) else {
            return;
        };
        let Some(edit) = &mut view.edit else { return };
        let Some(found) = &mut edit.rows else { return };
        if edit.input.entity_id() != field
            || edit.input.read(cx).is_composing()
            || edit.input.read(cx).value().as_ref() != found.query
            || found.indices.get(edit.choice) != Some(&index)
        {
            return;
        }
        let Some(table) = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.table.as_ref().ok())
        else {
            return;
        };
        let count = found.columns(table, index).len();
        if count > 1 {
            found.match_index =
                (found.match_index as isize + delta).rem_euclid(count as isize) as usize;
            cx.notify();
        }
    }

    fn move_row_choice(&mut self, field: EntityId, delta: isize, cx: &mut Context<Self>) {
        let Some(edit) = self.search_session(field).and_then(|v| v.edit.as_mut()) else {
            return;
        };
        let Some(found) = &mut edit.rows else { return };
        if field != edit.input.entity_id() || found.indices.is_empty() {
            return;
        }
        found.match_index = 0;
        edit.choice = edit
            .choice
            .saturating_add_signed(delta)
            .min(found.indices.len() - 1);
        edit.scroll.scroll_to_item(edit.choice % PAGE);
        cx.notify();
    }
    pub(super) fn row_search_key(
        &mut self,
        field: EntityId,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.search_session(field) else {
            return false;
        };
        let Some(edit) = &view.edit else {
            return false;
        };
        let Some(found) = &edit.rows else {
            return false;
        };
        let field = edit.input.entity_id();
        let delta = match e.keystroke.key.as_str() {
            "up" => -1,
            "down" => 1,
            "pageup" => -(PAGE as isize),
            "pagedown" => PAGE as isize,
            "enter" => 0,
            _ => return true,
        };
        w.prevent_default();
        cx.stop_propagation();
        if e.keystroke.modifiers.alt {
            if let Some(&index) = found.indices.get(edit.choice) {
                if delta == 1 || delta == -1 {
                    self.step_row_match(field, index, delta, cx);
                } else if delta == 0
                    && !e.is_held
                    && let Some(table) = view
                        .data
                        .as_ref()
                        .and_then(|d| d.as_ref().ok())
                        .and_then(|d| d.table.as_ref().ok())
                    && let Some(&col) = found.columns(table, index).get(found.match_index)
                {
                    self.choose_row(field, index, Some(col), w, cx);
                }
            }
        } else if delta != 0 {
            self.move_row_choice(field, delta, cx)
        } else if !e.is_held
            && let Some(&index) = found.indices.get(edit.choice)
        {
            self.choose_row(field, index, None, w, cx);
        }
        true
    }
    pub(super) fn row_search_form(
        &self,
        mut area: Div,
        view: &View,
        edit: &Edit,
        found: &Found,
        cx: &Context<Self>,
    ) -> Div {
        let Some(Ok(doc)) = &view.data else {
            return area;
        };
        let Ok(table) = &doc.table else { return area };
        let field = edit.input.entity_id();
        let start = edit.choice / PAGE * PAGE;
        let total = found.indices.len();
        let lang = self.appearance.language;
        let query = find::Query::new(&found.query);
        let marker = self.accent().opacity(0.38);
        let tint = self.selected();
        area = area
            .child(format!(
                "{} {total} {} {}",
                lang.text("Найти строку · совпадений", "Find row · Matches"),
                lang.text("из", "of"),
                table.rows.len()
            ))
            .child(Input::new(&edit.input));
        if let Some(message) = &view.external {
            area = area.child(div().text_color(self.accent()).child(message.clone()))
        }
        let mut list = div()
            .id(("base-row-results", start))
            .track_scroll(&edit.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if total == 0 {
            list = list.child(lang.text("Нет совпадений", "No matches"))
        }
        for (pos, &i) in found.indices.iter().enumerate().skip(start).take(PAGE) {
            let item = &table.rows[i];
            let group = table
                .group_label
                .as_deref()
                .unwrap_or(lang.text("Группа", "Group"));
            let mut matching = table
                .headers
                .iter()
                .zip(&item.cells)
                .enumerate()
                .map(|(col, (title, value))| (Some(col), title.as_str(), value))
                .chain(item.group.iter().map(|value| (None, group, value)))
                .filter(|(_, _, value)| query.matches_field(value));
            let detail = if let Some((col, title, value)) = matching.next() {
                let more = matching.count();
                let detail = div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .child(div().max_w(px(144.)).truncate().child(title.to_owned()))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .child(query.label(value, marker)),
                    )
                    .when(more > 0, |d| {
                        d.child(div().flex_shrink_0().child(format!("+{more}")))
                    });
                if let Some(col) = col.filter(|_| {
                    table.presentation == Presentation::Table
                        && !view.checking
                        && view.external.is_none()
                }) {
                    detail
                        .id(("base-row-cell", i))
                        .role(Role::Button)
                        .rounded_sm()
                        .hover(move |d| d.bg(marker))
                        .child(div().text_color(self.accent()).child("↗"))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            s.choose_row(field, i, Some(col), w, cx);
                        }))
                        .into_any_element()
                } else {
                    detail.into_any_element()
                }
            } else {
                let mut line = String::new();
                for value in item
                    .group
                    .iter()
                    .chain(&item.cells)
                    .filter(|v| !v.is_empty())
                {
                    if !line.is_empty() {
                        line.push_str(" · ")
                    }
                    line.extend(value.chars().take(181));
                    if line.len() > 720 || line.chars().count() > 180 {
                        break;
                    }
                }
                div()
                    .truncate()
                    .text_sm()
                    .child(query.label(&line, marker))
                    .into_any_element()
            };
            list = list.child(
                div()
                    .id(("base-row-result", i))
                    .role(Role::Button)
                    .cursor_pointer()
                    .rounded_md()
                    .py_1()
                    .px_2()
                    .when(pos == edit.choice, |d| d.bg(tint))
                    .hover(move |d| d.bg(tint))
                    .child(
                        div().flex().gap_2().child((i + 1).to_string()).child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(query.label(&item.path, marker)),
                        ),
                    )
                    .child(detail)
                    .on_click(cx.listener(move |s, _, w, cx| s.choose_row(field, i, None, w, cx))),
            );
        }
        let mut footer = div()
            .flex()
            .gap_2()
            .items_center()
            .flex_wrap()
            .child(self.search_close_button(view, edit, cx));
        if total > PAGE {
            footer = footer.child(format!(
                "{}–{} {} {total}",
                start + 1,
                (start + PAGE).min(total),
                lang.text("из", "of")
            ));
            for (label, delta) in [
                (lang.text("← Назад", "← Previous"), -(PAGE as isize)),
                (lang.text("Далее →", "Next →"), PAGE as isize),
            ] {
                if (delta < 0 && start > 0) || (delta > 0 && start + PAGE < total) {
                    footer = footer.child(
                        div()
                            .id(label)
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(move |d| d.bg(tint))
                            .child(label)
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.move_row_choice(field, delta, cx)),
                            ),
                    );
                }
            }
        }
        area = area.child(list);
        if view.external.is_none()
            && !view.checking
            && let Some(&index) = found.indices.get(edit.choice)
        {
            let columns = found.columns(table, index);
            if let Some(&column) = columns.get(found.match_index) {
                let mut bar = div().flex().gap_2().items_center().text_sm().min_w_0();
                if columns.len() > 1 {
                    for (id, label, delta) in [("match-prev", "↑", -1), ("match-next", "↓", 1)]
                    {
                        bar = bar.child(
                            div()
                                .id(id)
                                .role(Role::Button)
                                .cursor_pointer()
                                .rounded_md()
                                .px_2()
                                .py_1()
                                .hover(move |d| d.bg(tint))
                                .child(label)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.step_row_match(field, index, delta, cx)
                                })),
                        );
                    }
                    bar = bar.child(format!(
                        "{}/{} · Alt ↑↓",
                        found.match_index + 1,
                        columns.len()
                    ));
                }
                bar = bar.child(
                    div()
                        .id("match-reveal")
                        .role(Role::Button)
                        .cursor_pointer()
                        .flex()
                        .min_w_0()
                        .flex_1()
                        .gap_2()
                        .items_center()
                        .rounded_md()
                        .py_1()
                        .px_2()
                        .hover(move |d| d.bg(tint))
                        .child(
                            div()
                                .max_w(px(144.))
                                .truncate()
                                .child(table.headers[column].clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(query.label(&table.rows[index].cells[column], marker)),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(self.accent())
                                .child(lang.text("К ячейке · Alt Enter", "Go to cell · Alt Enter")),
                        )
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.choose_row(field, index, Some(column), w, cx)
                        })),
                );
                area = area.child(bar);
            }
        }
        area.child(footer)
    }
}
