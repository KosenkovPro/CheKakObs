use super::super::find::Field;
use super::*;
use gpui_component::menu::PopupMenu;

pub(super) struct Found {
    query: String,
    parsed: find::RowQuery,
    indices: Vec<usize>,
    copy_notice: Option<String>,
    preview_page: Option<usize>,
    no_cell_text: bool,
    match_index: usize,
    occurrence: usize,
}
impl Edit {
    pub(super) fn row_query_matches(&self, query: &str) -> bool {
        self.rows.as_ref().is_some_and(|r| r.query == query)
    }

    pub(super) fn row_stamp(&self) -> Option<(&str, usize, usize, Option<usize>)> {
        self.rows.as_ref().map(|r| {
            (
                r.query.as_str(),
                r.match_index,
                r.occurrence,
                r.preview_page,
            )
        })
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
        let query = &self.parsed;
        row.cells
            .iter()
            .take(table.headers.len())
            .enumerate()
            .filter_map(|(i, value)| query.matches_cell(Field::Cell(i), value).then_some(i))
            .collect()
    }

    fn occurrences(
        &self,
        table: &vault::bases::Table,
        row: usize,
        column: usize,
    ) -> Vec<std::ops::Range<usize>> {
        let Some(value) = table.rows.get(row).and_then(|r| r.cells.get(column)) else {
            return vec![];
        };
        self.parsed
            .for_field(Field::Cell(column))
            .occurrences(value)
    }

    // Search in display order. Visit the starting row again only after wrapping.
    // A row can qualify through its path alone, or a cell through a presence
    // predicate, without containing any selectable text.
    fn adjacent_text(
        &self,
        table: &vault::bases::Table,
        from: usize,
        backwards: bool,
    ) -> Option<(usize, usize, usize)> {
        let count = self.indices.len();
        if self.no_cell_text
            || from >= count
            || table.presentation != Presentation::Table
            || !self.parsed.has_cell_terms()
        {
            return None;
        }
        for distance in 0..=count {
            let choice = if backwards {
                (from + count - distance) % count
            } else {
                (from + distance) % count
            };
            let row = self.indices[choice];
            let columns = self.columns(table, row);
            for offset in 0..columns.len() {
                let ordinal = if backwards {
                    columns.len() - 1 - offset
                } else {
                    offset
                };
                if distance == 0
                    && (if backwards {
                        ordinal > self.match_index
                    } else {
                        ordinal < self.match_index
                    })
                {
                    continue;
                }
                let len = self.occurrences(table, row, columns[ordinal]).len();
                if len == 0 {
                    continue;
                }
                if distance == 0 && ordinal == self.match_index {
                    let next = if backwards {
                        self.occurrence.checked_sub(1)
                    } else {
                        self.occurrence.checked_add(1)
                    };
                    if let Some(hit) = next.filter(|&n| n < len) {
                        return Some((choice, ordinal, hit));
                    }
                    continue;
                }
                return Some((choice, ordinal, if backwards { len - 1 } else { 0 }));
            }
        }
        None
    }

    pub(super) fn new(doc: &Document, query: &str) -> Self {
        let parsed = find::RowQuery::new(query, doc);
        Self {
            query: query.into(),
            match_index: 0,
            occurrence: 0,
            indices: parsed.rows(doc),
            copy_notice: None,
            preview_page: None,
            no_cell_text: false,
            parsed,
        }
    }
}
impl View {
    // The pinned header is outside the scroll area. Count group headings and summaries.
    // Use this mapping for both the search dialog and the desktop agent.
    pub(in crate::bases) fn page_targets(
        &self,
        table: &vault::bases::Table,
        offset: usize,
    ) -> Vec<Option<usize>> {
        let mut targets = Vec::new();
        for (i, item) in table.rows.iter().enumerate().skip(offset).take(PAGE) {
            if table.empty_groups_before(i).len() > 0 {
                targets.push(None);
            }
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
        if offset + PAGE >= table.rows.len()
            && table.empty_groups_before(table.rows.len()).len() > 0
        {
            targets.push(None);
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
        let kanban = table.kanban;
        let is_table = table.presentation == Presentation::Table;
        self.found = Some(row.path.clone());
        self.clear_row_cursor(w, cx);
        self.source = false;
        if self.offset != offset || !is_table {
            self.restart_page_scroll();
        }
        self.offset = offset;
        self.revealing_row.set(is_table || kanban);
        if !kanban {
            self.scroll.scroll_to_item(child);
        }
        self.refresh_images();
        true
    }
}

mod clipboard;
mod detail;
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
    fn edit_row_occurrence(&mut self, field: EntityId, w: &mut Window, cx: &mut Context<Self>) {
        if !self.workspace.properties {
            return;
        }
        let Some(view) = self.search_session(field) else {
            return;
        };
        let Some(edit) = &view.edit else { return };
        let at = edit.inline_at;
        if view.source
            || edit.input.entity_id() != field
            || edit.input.read(cx).is_composing()
            || view.external.is_some()
            || view.checking
            || view.interrupted_range
        {
            return;
        }
        let Some(found) = &edit.rows else { return };
        if edit.input.read(cx).value().as_ref() != found.query {
            return;
        }
        let Some(&row) = found.indices.get(edit.choice) else {
            return;
        };
        let Some(table) = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.table.as_ref().ok())
        else {
            return;
        };
        let Some(&col) = found.columns(table, row).get(found.match_index) else {
            return;
        };
        let Some(span) = found
            .occurrences(table, row, col)
            .get(found.occurrence)
            .cloned()
        else {
            return;
        };
        if table.note_key(col).is_none() {
            return;
        }
        let occurrence = found.occurrence;
        let path = table.rows[row].path.clone();
        let generation = Arc::downgrade(&view.generation);
        let Some(view) = self
            .panel_mut(at, &generation)
            .filter(|v| generation.ptr_eq(&Arc::downgrade(&v.generation)))
        else {
            return;
        };
        let Some(search) = view.edit.take() else {
            return;
        };
        if view.reveal_cell((row, col), w, cx).is_err() {
            view.edit = Some(search);
            return;
        }
        if at.is_some() {
            let query = search.input.read(cx).value();
            if let Err(message) =
                self.start_cursor_match(at, &generation, Some((span, query, occurrence)), w, cx)
            {
                if let Some(view) = self.panel_mut(at, &generation) {
                    search.input.focus_handle(cx).focus(w, cx);
                    view.edit = Some(search);
                }
                self.status = message;
                cx.notify();
            }
        } else {
            self.begin_base_cell_at(
                &generation,
                row,
                super::super::cell::Target::Column(col),
                &path,
                Some((span, Box::new(search))),
                w,
                cx,
            );
        }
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
            found.preview_page = None;
            found.occurrence = 0;
            found.match_index =
                (found.match_index as isize + delta).rem_euclid(count as isize) as usize;
            cx.notify();
        }
    }

    fn step_occurrence(
        &mut self,
        field: EntityId,
        row: usize,
        column: usize,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.search_session(field) else {
            return;
        };
        let Some(edit) = &mut view.edit else { return };
        let Some(found) = &mut edit.rows else { return };
        let Some(table) = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.table.as_ref().ok())
        else {
            return;
        };
        if edit.input.read(cx).is_composing()
            || view.external.is_some()
            || view.checking
            || edit.input.read(cx).value().as_ref() != found.query
            || found.indices.get(edit.choice) != Some(&row)
            || found.columns(table, row).get(found.match_index) != Some(&column)
        {
            return;
        }
        let n = found.occurrences(table, row, column).len();
        if n > 1 {
            found.preview_page = None;
            found.occurrence = (found.occurrence as isize + delta).rem_euclid(n as isize) as usize;
            cx.notify();
        }
    }

    pub(in crate::bases) fn step_table_text(
        &mut self,
        field: EntityId,
        backwards: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let view = self.search_session(field).ok_or("Search closed")?;
        let edit = view.edit.as_mut().ok_or("Search closed")?;
        let found = edit.rows.as_mut().ok_or("Open row search first")?;
        if view.external.is_some()
            || view.checking
            || view.source
            || edit.input.read(cx).is_composing()
            || edit.input.read(cx).value().as_ref() != found.query
        {
            return Err("Search busy or stale");
        }
        let table = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.table.as_ref().ok())
            .ok_or("Table unavailable")?;
        if table.presentation != Presentation::Table {
            return Err("Show a table first");
        }
        let Some((choice, ordinal, hit)) = found.adjacent_text(table, edit.choice, backwards)
        else {
            found.no_cell_text = true;
            cx.notify();
            return Err("No matching text in table cells");
        };
        edit.choice = choice;
        found.preview_page = None;
        found.match_index = ordinal;
        found.occurrence = hit;
        edit.scroll.scroll_to_item(choice % PAGE);
        edit.input.focus_handle(cx).focus(w, cx);
        cx.notify();
        Ok(())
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
        found.preview_page = None;
        found.occurrence = 0;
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
        let properties = self.workspace.properties;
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
        let key = e.keystroke.key.as_str();
        if key == "f4"
            && !e.keystroke.modifiers.control
            && !e.keystroke.modifiers.platform
            && !e.keystroke.modifiers.alt
            && !e.keystroke.modifiers.shift
        {
            let action = if found.preview_page.is_some() {
                "hideResultCell"
            } else {
                "showResultCell"
            };
            w.prevent_default();
            cx.stop_propagation();
            if !e.is_held {
                let _ = self.result_cell_action(field, action, None, cx);
            }
            return true;
        }
        if key == "f2"
            && properties
            && !e.keystroke.modifiers.control
            && !e.keystroke.modifiers.platform
            && !e.keystroke.modifiers.alt
            && !e.keystroke.modifiers.shift
        {
            w.prevent_default();
            cx.stop_propagation();
            if !e.is_held {
                self.edit_row_occurrence(field, w, cx);
            }
            return true;
        }
        if key == "f3"
            && crate::hotkeys::primary(e.keystroke.modifiers)
            && !e.keystroke.modifiers.alt
        {
            w.prevent_default();
            cx.stop_propagation();
            let _ = self.step_table_text(field, e.keystroke.modifiers.shift, w, cx);
            return true;
        }
        if key == "f3"
            && !e.keystroke.modifiers.control
            && !e.keystroke.modifiers.platform
            && !e.keystroke.modifiers.alt
        {
            w.prevent_default();
            cx.stop_propagation();
            if let Some(&row) = found.indices.get(edit.choice)
                && let Some(table) = view
                    .data
                    .as_ref()
                    .and_then(|d| d.as_ref().ok())
                    .and_then(|d| d.table.as_ref().ok())
                && let Some(&col) = found.columns(table, row).get(found.match_index)
            {
                self.step_occurrence(
                    field,
                    row,
                    col,
                    if e.keystroke.modifiers.shift { -1 } else { 1 },
                    cx,
                );
            }
            return true;
        }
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
        let query = &found.parsed;
        let empty_label = |row: &vault::bases::Row, column: Option<usize>| match column
            .and_then(|i| row.property_present(i))
        {
            Some(false) => lang.text("(нет свойства)", "(property missing)"),
            Some(true) => lang.text("(пустое свойство)", "(empty property)"),
            None => lang.text("(пусто)", "(empty)"),
        };
        let marker = self.accent().opacity(0.38);
        let tint = self.selected();
        let mut columns = div()
            .id(("base-row-columns", field))
            .flex()
            .items_center()
            .gap_1()
            .overflow_x_scroll()
            .flex_shrink_0()
            .pb_1();
        for (index, title) in table.headers.iter().enumerate() {
            let prefix = find::column_prefix(table, index);
            let property = table.property_name(index).is_some();
            let hint = if property {
                format!(
                    "{title} · {prefix} · {}",
                    lang.text(
                        "Правая кнопка — наличие свойства",
                        "Right-click for property presence"
                    )
                )
            } else {
                format!("{title} · {prefix}")
            };
            let menu_prefix = prefix.clone();
            let owner = cx.weak_entity();
            let generation = Arc::downgrade(&view.generation);
            let label = format!("{} · {title}", index + 1);
            let button = div()
                .id(("base-row-column", index))
                .role(Role::Button)
                .aria_label(hint.clone())
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                })
                .text_xs()
                .flex_shrink_0()
                .max_w(px(180.))
                .truncate()
                .rounded_md()
                .py_1()
                .px_2()
                .bg(tint)
                .cursor_pointer()
                .hover(move |d| d.bg(marker))
                .child(label)
                .on_click(cx.listener(move |s, _, w, cx| {
                    let Some(view) = s.search_session(field) else {
                        return;
                    };
                    let Some(edit) = &view.edit else { return };
                    let Some(rows) = &edit.rows else { return };
                    let Some(table) = view
                        .data
                        .as_ref()
                        .and_then(|d| d.as_ref().ok())
                        .and_then(|d| d.table.as_ref().ok())
                    else {
                        return;
                    };
                    if edit.input.read(cx).value().as_ref() != rows.query
                        || index >= table.headers.len()
                        || find::column_prefix(table, index) != prefix
                    {
                        return;
                    }
                    let input = edit.input.clone();
                    let (query, caret) = rows.parsed.insert_column(&rows.query, &prefix);
                    if view.update_search_filter(&query, w, cx).is_ok()
                        && input.read(cx).value().as_ref() == query
                    {
                        input.update(cx, |field, cx| field.set_selected_range(caret..caret, cx));
                    }
                }));
            if !property {
                columns = columns.child(button);
                continue;
            }
            columns = columns.child(button.context_menu(move |mut menu: PopupMenu, _, _| {
                for (title, predicate) in [
                    (lang.text("Свойство есть", "Property exists"), "@present"),
                    (
                        lang.text("Свойство отсутствует", "Property missing"),
                        "@missing",
                    ),
                    (
                        lang.text(
                            "Свойство есть, значение пустое",
                            "Property exists and is empty",
                        ),
                        "@empty",
                    ),
                    (
                        lang.text("Свойство заполнено", "Property has a value"),
                        "@filled",
                    ),
                ] {
                    let owner = owner.clone();
                    let generation = generation.clone();
                    let prefix = menu_prefix.clone();
                    menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |s, cx| {
                            let Some(view) = s.search_session(field) else {
                                return;
                            };
                            if !generation.ptr_eq(&Arc::downgrade(&view.generation)) {
                                return;
                            }
                            let Some(edit) = &view.edit else { return };
                            let Some(rows) = &edit.rows else { return };
                            let Some(table) = view
                                .data
                                .as_ref()
                                .and_then(|d| d.as_ref().ok())
                                .and_then(|d| d.table.as_ref().ok())
                            else {
                                return;
                            };
                            if edit.input.read(cx).value().as_ref() != rows.query
                                || table.property_name(index).is_none()
                                || find::column_prefix(table, index) != prefix
                            {
                                return;
                            }
                            let query =
                                rows.parsed.insert_presence(&rows.query, &prefix, predicate);
                            let _ = view.update_search_filter(&query, w, cx);
                        });
                    }));
                }
                menu
            }));
        }
        area = area
            .child(format!(
                "{} {total} {} {}",
                lang.text("Найти строку · совпадений", "Find row · Matches"),
                lang.text("из", "of"),
                table.rows.len()
            ))
            .child(Input::new(&edit.input))
            .child(columns)
            .child(div().text_xs().child(lang.text(
                "Пример  \"точная фраза\"  path:Проекты  -group:Архив  col:2:Срочно",
                "Example  \"exact phrase\"  path:Projects  -group:Archive  col:2:Urgent",
            )));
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
            list = list.child(match query.issue {
                Some(find::Issue::NotProperty) => lang.text(
                    "Выберите столбец свойства заметки",
                    "Choose a note property column",
                ),
                Some(find::Issue::Unknown) => lang.text(
                    "Такого столбца нет в представлении",
                    "Column not found in this view",
                ),
                Some(find::Issue::Ambiguous) => lang.text(
                    "Несколько столбцов с таким именем. Выберите столбец выше",
                    "Ambiguous name. Choose a column above",
                ),
                Some(find::Issue::Incomplete) => {
                    lang.text("Укажите столбец и значение", "Enter a column and value")
                }
                None => lang.text("Нет совпадений", "No matches"),
            })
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
                .filter(|(col, _, value)| {
                    query.matches_cell(col.map_or(Field::Group, Field::Cell), value)
                });
            let ordinal = if pos == edit.choice {
                found.match_index
            } else {
                0
            };
            let detail = if let Some((col, title, value)) = matching.nth(ordinal) {
                let more = ordinal + matching.count();
                let detail = div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .child(div().max_w(px(144.)).truncate().child(title.to_owned()))
                    .child(div().min_w_0().flex_1().truncate().child(
                        if pos == edit.choice
                            && let Some(column) = col
                            && !value.is_empty()
                        {
                            find::Query::marked_label(
                                value,
                                marker,
                                found.occurrences(table, i, column),
                                found.occurrence,
                            )
                        } else {
                            query
                                .for_field(col.map_or(Field::Group, Field::Cell))
                                .label(
                                    if value.is_empty() {
                                        empty_label(item, col)
                                    } else {
                                        value
                                    },
                                    marker,
                                )
                        },
                    ))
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
                    .child(find::Query::default().label(&line, marker))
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
                                .child(query.for_field(Field::Path).label(&item.path, marker)),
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
        if found.parsed.issue.is_none() && total > 0 && !view.checking && view.external.is_none() {
            if table.presentation == Presentation::Table
                && !found.no_cell_text
                && found.parsed.has_cell_terms()
            {
                for (id, label, backwards, hint) in [
                    (
                        "table-hit-prev",
                        "⇤",
                        true,
                        lang.text(
                            "Предыдущее в таблице · Ctrl+Shift+F3",
                            "Previous in table · Ctrl+Shift+F3",
                        ),
                    ),
                    (
                        "table-hit-next",
                        "⇥",
                        false,
                        lang.text("Следующее в таблице · Ctrl+F3", "Next in table · Ctrl+F3"),
                    ),
                ] {
                    footer = footer.child(
                        div()
                            .id(id)
                            .role(Role::Button)
                            .aria_label(hint)
                            .cursor_pointer()
                            .rounded_sm()
                            .px_2()
                            .hover(move |d| d.bg(tint))
                            .child(label)
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                let _ = s.step_table_text(field, backwards, w, cx);
                            })),
                    );
                }
            }
            footer = self.row_copy_buttons(footer, view, field, cx);
        }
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
                let mut bar = div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .min_w_0()
                    .flex_wrap();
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
                let spans = found.occurrences(table, index, column);
                let cell = &table.rows[index].cells[column];
                let active = spans.get(found.occurrence);
                let detail = found
                    .preview_page
                    .map(|page| self.result_detail(view, field, cell, active, page, cx));
                bar = bar.child(self.result_action(
                    view,
                    field,
                    if detail.is_some() {
                        (
                            "hideResultCell",
                            lang.text("Свернуть · F4", "Collapse · F4"),
                        )
                    } else {
                        (
                            "showResultCell",
                            lang.text("Подробнее · F4", "Details · F4"),
                        )
                    },
                    None,
                    cx,
                ));
                if !spans.is_empty()
                    && self.workspace.properties
                    && table.note_key(column).is_some()
                    && !view.interrupted_range
                {
                    let hint = lang.text(
                        "Изменить совпадение в текстовом свойстве · F2",
                        "Edit match in a text property · F2",
                    );
                    bar = bar.child(
                        div()
                            .id("edit-match")
                            .role(Role::Button)
                            .aria_label(hint)
                            .cursor_pointer()
                            .rounded_sm()
                            .px_2()
                            .hover(move |d| d.bg(tint))
                            .child(lang.text("Изменить · F2", "Edit · F2"))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                            })
                            .on_click(
                                cx.listener(move |s, _, w, cx| s.edit_row_occurrence(field, w, cx)),
                            ),
                    );
                }
                if spans.len() > 1 {
                    for (id, label, delta, hint) in [
                        (
                            "occ-prev",
                            "‹",
                            -1,
                            lang.text(
                                "Предыдущее вхождение · Shift+F3",
                                "Previous occurrence · Shift+F3",
                            ),
                        ),
                        (
                            "occ-next",
                            "›",
                            1,
                            lang.text("Следующее вхождение · F3", "Next occurrence · F3"),
                        ),
                    ] {
                        bar = bar.child(
                            div()
                                .id(id)
                                .role(Role::Button)
                                .aria_label(hint)
                                .cursor_pointer()
                                .rounded_sm()
                                .px_2()
                                .hover(move |d| d.bg(tint))
                                .child(label)
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                                })
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.step_occurrence(field, index, column, delta, cx)
                                })),
                        );
                        if delta < 0 {
                            bar = bar.child(format!("{}/{}", found.occurrence + 1, spans.len()));
                        }
                    }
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
                        .child(div().flex_1().min_w_0().truncate().child(
                            find::Query::marked_label(
                                if table.rows[index].cells[column].is_empty() {
                                    empty_label(&table.rows[index], Some(column))
                                } else {
                                    &table.rows[index].cells[column]
                                },
                                marker,
                                spans,
                                found.occurrence,
                            ),
                        ))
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
                if let Some(panel) = detail {
                    area = area.child(panel);
                }
            }
        }
        if found.no_cell_text && total > 0 {
            area = area.child(div().text_xs().child(lang.text(
                "В ячейках нет совпадений. Выбирайте строки клавишами ↑ и ↓.",
                "No matching text in cells. Use ↑ and ↓ to select rows.",
            )));
        }
        if let Some(notice) = &found.copy_notice {
            area = area.child(div().text_xs().child(notice.clone()));
        }
        area.child(footer)
    }
}
