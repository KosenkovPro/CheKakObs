use super::*;
use serde_json::{Value, json};
use vault::bases::{RangeMode, Table};
mod cursor;
mod formula;
pub(crate) use formula::DefinitionPlan;
mod drag;
mod files;
mod history;
mod pages;
mod paste;
pub(super) mod summary;
pub(crate) use history::PropertySteps;
use pages::Visible;
pub(crate) use paste::PastePlan;

type Location = Option<(Host, usize)>;
type Cell = (usize, usize);

pub(super) struct Selection {
    visible: Visible,
    anchor: Cell,
    head: Cell,
    cursor: Cell,
    editor: Option<cursor::Editor>,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    geometry: std::rc::Rc<std::cell::RefCell<drag::Geometry>>,
    reveal: std::rc::Rc<std::cell::Cell<bool>>,
}

#[derive(Clone, Copy)]
enum Change {
    Start,
    Activate,
    Clear,
    Pick(Cell, bool),
    Rectangle(Cell, Cell),
    All,
    AllResults,
    Group,
    Direction(bool, bool),
    Rows,
    Columns,
    Traverse(bool, bool),
    Page(bool, bool),
    Edge(bool, bool, bool),
    Copy,
    CopyLists,
    Files(files::Action),
    Paste(RangeMode),
    History(bool),
    Move(isize, isize, bool),
}

impl Selection {
    fn columns(&self) -> std::ops::RangeInclusive<usize> {
        self.anchor.1.min(self.head.1)..=self.anchor.1.max(self.head.1)
    }
    fn rows(&self) -> std::ops::RangeInclusive<usize> {
        self.anchor.0.min(self.head.0)..=self.anchor.0.max(self.head.0)
    }
}

impl View {
    pub(super) fn range_focused(&self, w: &Window, range_key: bool) -> bool {
        self.inline_search_focused(w)
            || self.resize.as_ref().and_then(|d|d.focus.as_ref()).is_some_and(|h|h.is_focused(w))
            || self.summary.as_ref().is_some_and(|p| p.focused(w))
            || self.selection.is_none()
                && range_key
                && self.history_focus.as_ref().is_some_and(|h| h.is_focused(w))
            || self.selection.as_ref().is_some_and(|s| {
                range_key && s.focus.is_focused(w)
                    || s.editor.as_ref().is_some_and(|e| e.focus.is_focused(w))
            })
    }
    pub(super) fn range_state(&self) -> Option<Value> {
        let s = self.selection.as_ref()?;
        let rows = s.visible.ranks(s.rows()).len();
        Some(
            json!({"editing":s.editor.is_some(),"anchorRow":s.anchor.0,"anchorColumn":s.anchor.1,"headRow":s.head.0,
            "cursorRow":s.cursor.0,"cursorColumn":s.cursor.1,"cursorPage":s.cursor.0/PAGE,
            "headColumn":s.head.1,"anchorPage":s.anchor.0/PAGE,"headPage":s.head.0/PAGE,"rows":rows,"columns":s.columns().count()}),
        )
    }

    pub(super) fn clear_row_cursor(&mut self, w: &mut Window, cx: &mut Context<Desk>) {
        if let Some(s) = self.selection.take()
            && s.focus.is_focused(w)
            && let Some(back) = s.previous
        {
            back.focus(w, cx);
        }
    }

    // Validate the entire target before changing folds, the page or focus.
    // reveal_row discards the old visibility map before selecting the cell.
    pub(super) fn reveal_cell(
        &mut self,
        cell: Cell,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<(), &'static str> {
        if self.checking || !self.mcp_idle() {
            return Err("Finish editing or refreshing the table first");
        }
        let table = self.data.as_ref().and_then(|d| d.as_ref().ok())
            .and_then(|d| d.table.as_ref().ok()).ok_or("Table unavailable")?;
        if table.presentation != Presentation::Table
            || cell.1 >= table.headers.len()
            || !table.rows.get(cell.0).is_some_and(|row| cell.1 < row.cells.len()) {
            return Err("Choose a cell in a table view");
        }
        if !self.reveal_row(cell.0, w, cx) {
            return Err("Row unavailable");
        }
        self.change_range(Change::Pick(cell, false), w, cx)
    }

    fn change_range(
        &mut self,
        change: Change,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<(), &'static str> {
        if matches!(change, Change::Clear) {
            self.clear_row_cursor(w, cx);
            cx.notify();
            return Ok(());
        }
        if self.source || self.checking || !self.mcp_idle() {
            return Err("Finish editing or refreshing the table first");
        }
        let doc = self
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Base unavailable")?;
        let t = doc.table.as_ref().map_err(|_| "Table unavailable")?;
        if t.presentation != Presentation::Table || t.headers.is_empty() {
            return Err("Use a table view");
        }
        let old = self.selection.as_ref();
        let visible = old
            .map(|s| s.visible.clone())
            .unwrap_or_else(|| Visible::new(self, t));
        let current = || old.ok_or("Select a cell first");
        let page = || {
            visible
                .span(self.offset, self.offset + PAGE)
                .ok_or("No visible rows")
        };
        let all = || visible.span(0, t.rows.len()).ok_or("No visible rows");
        let right = t.headers.len() - 1;
        let mut cursor = None;
        let (anchor, head) = match change {
            Change::Traverse(vertical, reverse) => {
                let s = current()?;
                let cell = s.traverse(vertical, reverse, t);
                if s.anchor == s.head {
                    (cell, cell)
                } else {
                    cursor = Some(cell);
                    (s.anchor, s.head)
                }
            }
            Change::Group => {
                let s = current()?;
                let group = t.group_range(s.cursor.0).unwrap_or(0..t.rows.len());
                let (first, last) = visible
                    .span(group.start, group.end)
                    .ok_or("No visible rows")?;
                cursor = Some(s.cursor);
                ((first, 0), (last, right))
            }
            Change::Direction(vertical, forward) => {
                let s = current()?;
                let mut head = s.cursor;
                if vertical {
                    head.0 = if forward { all()?.1 } else { all()?.0 };
                } else {
                    head.1 = if forward { right } else { 0 };
                }
                (s.anchor, head)
            }
            Change::Rows => {
                let s = current()?;
                cursor = Some(s.cursor);
                ((s.anchor.0, 0), (s.head.0, right))
            }
            Change::Columns => {
                let s = current()?;
                let (first, last) = all()?;
                cursor = Some(s.cursor);
                ((first, s.anchor.1), (last, s.head.1))
            }
            Change::Start => {
                let first = page().or_else(|_| all())?.0;
                ((first, 0), (first, 0))
            }
            Change::All | Change::AllResults => {
                let (first, last) = if matches!(change, Change::All) {
                    page()?
                } else {
                    all()?
                };
                ((first, 0), (last, right))
            }
            Change::Activate
            | Change::Clear
            | Change::Paste(_)
            | Change::Files(_)
            | Change::History(_)
            | Change::CopyLists => {
                unreachable!()
            }
            Change::Copy => {
                let s = current()?;
                if !visible.contains(s.anchor.0) || !visible.contains(s.head.0) {
                    return Err("Selection changed");
                }
                let indices = visible
                    .ranks(s.rows())
                    .filter_map(|i| visible.get(i))
                    .collect::<Vec<_>>();
                let text = t.clipboard_cells(&indices, s.columns())?;
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                return Ok(());
            }
            Change::Rectangle(from, to) => {
                if [from, to]
                    .iter()
                    .any(|&(r, c)| !visible.contains(r) || c > right)
                {
                    return Err("Both endpoints must be in expanded rows of the loaded table");
                }
                (from, to)
            }
            Change::Pick(cell, extend) => {
                if !visible.contains(cell.0) || cell.1 > right {
                    return Err("Select a cell in an expanded row");
                }
                (if extend { current()?.anchor } else { cell }, cell)
            }
            Change::Move(dy, dx, extend) => {
                let s = current()?;
                let head = (
                    visible.step(s.cursor.0, dy),
                    s.cursor.1.saturating_add_signed(dx).min(right),
                );
                (if extend { s.anchor } else { head }, head)
            }
            Change::Page(forward, extend) => {
                let s = current()?;
                let Some(row) = visible.page(s.cursor.0, forward) else {
                    return Err("No further expanded page");
                };
                let head = (row, s.cursor.1);
                (if extend { s.anchor } else { head }, head)
            }
            Change::Edge(end, whole, extend) => {
                let s = current()?;
                let row = if !whole {
                    s.cursor.0
                } else if end {
                    all()?.1
                } else {
                    all()?.0
                };
                let head = (row, if end { right } else { 0 });
                (if extend { s.anchor } else { head }, head)
            }
        };
        let focus = old
            .map(|s| s.focus.clone())
            .unwrap_or_else(|| cx.focus_handle());
        let previous = old
            .map(|s| s.previous.clone())
            .unwrap_or_else(|| w.focused(cx));
        let cursor = cursor.unwrap_or(head);
        let offset = cursor.0 / PAGE * PAGE;
        if offset != self.offset {
            self.move_page(offset);
        }
        focus.focus(w, cx);
        self.selection = Some(Selection {
            visible,
            anchor,
            head,
            cursor,
            editor: None,
            focus,
            previous,
            geometry: Default::default(),
            reveal: std::rc::Rc::new(std::cell::Cell::new(!matches!(change, Change::All))),
        });
        self.link_page = None;
        cx.notify();
        Ok(())
    }
}

impl Desk {
    pub(crate) fn range_key_focused(&self, e: &KeyDownEvent, w: &Window, popout: bool) -> bool {
        let range_key = Change::key(e).is_some();
        let focused = |v: &View| v.range_focused(w, range_key);
        if popout {
            self.window_blocks.values().any(|b| {
                b.active && b.window == w.window_handle() && b.blocks.range_focused(w, range_key)
            })
        } else {
            self.base.as_ref().is_some_and(focused)
                || self.embeds.bases.range_focused(w, range_key)
                || self
                    .split_readers()
                    .any(|(_, p)| p.embeds.bases.range_focused(w, range_key))
        }
    }

    pub(in crate::bases) fn range_row(&self, entry: Div, view: &View, index: usize) -> Div {
        let Some(s) = view.selection.as_ref() else {
            return entry;
        };
        let scroll = view.scroll.clone();
        let (row, col) = s.cursor;
        let geometry = s.geometry.clone();
        let reveal = s.reveal.clone();
        entry.on_children_prepainted(move |children, w, _| {
            geometry
                .borrow_mut()
                .record(index, &children, scroll.offset());
            if row != index {
                return;
            }
            let Some(target) = children.get(col) else {
                return;
            };
            let bounds = scroll.bounds();
            if !reveal.replace(false) {
                return;
            }
            let delta = |start: Pixels, end: Pixels, a: Pixels, b: Pixels| {
                if start < a || end - start > b - a {
                    a - start
                } else if end > b {
                    b - end
                } else {
                    px(0.)
                }
            };
            let dx = delta(target.left(), target.right(), bounds.left(), bounds.right());
            let dy = delta(target.top(), target.bottom(), bounds.top(), bounds.bottom());
            if dx != px(0.) || dy != px(0.) {
                scroll.set_offset(scroll.offset() + point(dx, dy));
                w.request_animation_frame();
            }
        })
    }

    fn activate_range_cell(
        &mut self,
        at: Location,
        generation: &std::sync::Weak<()>,
        agent: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let properties = self.workspace.properties;
        let view = self
            .panel_mut(at, generation)
            .filter(|v| {
                generation.ptr_eq(&Arc::downgrade(&v.generation))
                    && v.mcp_idle()
                    && !v.checking
                    && !v.source
            })
            .ok_or("Refresh the table")?;
        let (row, col) = view.selection.as_ref().ok_or("Select a cell first")?.cursor;
        let table = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.table.as_ref().ok())
            .ok_or("Table unavailable")?;
        let item = table.rows.get(row).ok_or("Row unavailable")?;
        if let Some(name) = table
            .column_key(col)
            .and_then(|k| k.strip_prefix("formula."))
        {
            if at.is_some() {
                if agent {
                    return Err("Use desktop_range_plan with mode editFormula and value");
                }
                if let Err(message) = self.start_cursor_edit(at, generation, w, cx) {
                    self.status = message;
                    cx.notify();
                }
            } else {
                let name = name.to_owned();
                self.focus_base_formula(&name, w, cx);
            }
        } else if let Some(key) = table.note_key(col).filter(|_| properties) {
            let path = item.path.clone();
            let checkbox = item.checkbox(col).is_some();
            let key = key.to_owned();
            if checkbox
                || self.workspace.property_type(&key) == Some(vault::properties::Format::Boolean)
            {
                if agent {
                    return Err("Use desktop_range_plan with mode toggleCheckbox");
                }
                self.preview_paste(at, generation, RangeMode::ToggleCheckbox, w, cx);
            } else if at.is_none() && self.v.contains_note(&path) {
                self.begin_base_cell(generation, row, col, &path, w, cx);
            } else if at.is_some() && self.v.contains_note(&path) {
                if agent {
                    return Err("Use desktop_range_plan with mode editCursor and value");
                }
                if let Err(message) = self.start_cursor_edit(at, generation, w, cx) {
                    self.status = message;
                    cx.notify();
                }
            } else {
                return Err("Select an editable property or formula");
            }
        } else {
            return Err("Select an editable property or formula");
        }
        Ok(())
    }

    pub(super) fn shift_selection(
        &self,
        view: &View,
        at: Location,
        row: usize,
        column: usize,
    ) -> impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + use<> {
        let act = self.range_handler(view, at);
        move |desk, w, cx| {
            cx.stop_propagation();
            act(desk, Change::Pick((row, column), false), w, cx);
        }
    }

    fn range_handler(
        &self,
        view: &View,
        at: Location,
    ) -> impl Fn(&mut Desk, Change, &mut Window, &mut Context<Desk>) + use<> {
        let generation = Arc::downgrade(&view.generation);
        let state = (
            view.index,
            view.sort,
            view.offset,
            view.folds.version,
            view.selection
                .as_ref()
                .map(|s| (s.anchor, s.head, s.cursor)),
        );
        move |desk, change, w, cx| {
            let vault = desk.v.clone();
            let lang = desk.appearance.language;
            let Some(v) = desk.panel_mut(at, &generation) else {
                return;
            };
            if !generation.ptr_eq(&Arc::downgrade(&v.generation))
                || state
                    != (
                        v.index,
                        v.sort,
                        v.offset,
                        v.folds.version,
                        v.selection.as_ref().map(|s| (s.anchor, s.head, s.cursor)),
                    )
            {
                return;
            }
            if let Change::Files(action) = change {
                if let Err(message) = desk.range_files(at, &generation, action, w, cx) {
                    desk.status = message.into();
                    cx.notify();
                }
                return;
            }
            if matches!(change, Change::Activate) {
                if let Err(message) = desk.activate_range_cell(at, &generation, false, w, cx) {
                    desk.status = lang
                        .text("Выберите доступное свойство или формулу", message)
                        .into();
                    cx.notify();
                }
                return;
            }
            if matches!(change, Change::CopyLists) {
                desk.status = match desk.copy_base_lists(at, cx) {
                    Ok(()) => lang.text("Списки скопированы", "Lists copied").into(),
                    Err(e) => e,
                };
                cx.notify();
                return;
            }
            if let Change::History(redo) = change {
                desk.preview_history(at, redo, w, cx);
                return;
            }
            if let Change::Paste(mode) = change {
                if desk.workspace.properties {
                    desk.preview_paste(at, &generation, mode, w, cx);
                } else {
                    desk.status = lang
                        .text(
                            "Откройте файл базы и включите свойства",
                            "Open the Base file and enable properties",
                        )
                        .into();
                    cx.notify();
                }
                return;
            }
            if matches!(change, Change::Copy)
                && v.data
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .and_then(|d| d.file_revision())
                    .is_some_and(|r| vault.base_changed(&v.path, r))
            {
                desk.status = lang
                    .text(
                        "Обновите базу перед копированием",
                        "Refresh the base before copying",
                    )
                    .into();
            } else {
                match v.change_range(change, w, cx) {
                    Ok(()) if matches!(change, Change::Copy) => {
                        desk.status = lang.text("Ячейки скопированы", "Cells copied").into()
                    }
                    Ok(()) => return,
                    Err(message) => {
                        desk.status = match message {
                            "No further expanded page" => {
                                lang.text("Больше нет страниц с развёрнутыми строками", message)
                            }
                            "No visible rows" => lang.text("Нет видимых строк", message),
                            "Finish editing or refreshing the table first" => {
                                lang.text("Дождитесь обновления или завершите правку", message)
                            }
                            "Base result exceeds 4 MiB" => {
                                lang.text("Объём выделенных данных превышает 4 МиБ", message)
                            }
                            "Base cell contains NUL" => {
                                lang.text("В ячейке есть нулевой символ", message)
                            }
                            _ => message,
                        }
                        .into()
                    }
                }
            }
            cx.notify();
        }
    }

    pub(super) fn range_page_button(
        &self,
        view: &View,
        at: Location,
        forward: bool,
        button: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = Arc::downgrade(&view.generation);
        let offset = view.offset;
        let active = view.selection.is_some();
        let act = self.range_handler(view, at);
        let lang = self.appearance.language;
        let hint = lang.text(
            "Shift · Продлить выделение в этом направлении",
            "Shift · Extend selection in this direction",
        );
        button
            .when(active, |d| {
                d.tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
            })
            .on_click(cx.listener(move |desk, e: &ClickEvent, w, cx| {
                cx.stop_propagation();
                if active && e.modifiers().shift {
                    act(desk, Change::Page(forward, true), w, cx);
                    return;
                }
                let Some(v) = desk.panel_mut(at, &id) else {
                    return;
                };
                if !id.ptr_eq(&Arc::downgrade(&v.generation))
                    || v.offset != offset
                    || v.source
                    || v.selection.is_some() != active
                {
                    return;
                }
                v.move_page(if forward {
                    offset + PAGE
                } else {
                    offset.saturating_sub(PAGE)
                });
                cx.notify()
            }))
    }

    pub(super) fn range_bar(&self, view: &View, at: Location, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let active = view.selection.is_some();
        let label = if active {
            lang.text("Снять выделение", "Clear selection")
        } else {
            lang.text(
                "Выделить ячейки · Перетащите мышью или используйте Shift",
                "Select cells · Drag or use Shift for a range",
            )
        };
        let act = self.range_handler(view, at);
        let mut bar = div().flex().flex_wrap().gap_1().items_center().child(
            self.base_icon(
                div().id("base-range"),
                if active { Icon::Close } else { Icon::CellRange },
                label,
            )
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                act(s, if active { Change::Clear } else { Change::Start }, w, cx)
            })),
        );
        if let Some(selection) = &view.selection {
            if self.workspace.properties {
                let action = self.range_handler(view, at);
                let label = lang.text("Копировать списки", "Copy lists");
                bar = bar.child(
                    div()
                        .id("copy-base-lists")
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(lang.text(
                                "Скопировать текстовые списки как JSON для повторной вставки",
                                "Copy text lists as JSON for pasting into list properties",
                            ))
                            .build(w, cx)
                        })
                        .role(Role::Button)
                        .aria_label(label)
                        .px_2()
                        .py_1()
                        .text_sm()
                        .cursor_pointer()
                        .rounded_md()
                        .bg(self.selected())
                        .child(label)
                        .on_click(cx.listener(move |desk, _, w, cx| {
                            cx.stop_propagation();
                            action(desk, Change::CopyLists, w, cx)
                        })),
                );
                for (id, mode, label, hint) in [
                    (
                        "paste-range",
                        RangeMode::Values,
                        lang.text("Вставить", "Paste"),
                        lang.text(
                            "Вставить значения. Для списков используйте JSON-массив строк",
                            "Paste values. Use a JSON string array for lists",
                        ),
                    ),
                    (
                        "delete-properties",
                        RangeMode::DeleteProperties,
                        lang.text("Удалить свойства", "Delete properties"),
                        lang.text(
                            "Просмотреть удаление выбранных свойств из заметок (Delete)",
                            "Review removing selected properties from notes (Delete)",
                        ),
                    ),
                    (
                        "append-lists",
                        RangeMode::AppendLists,
                        lang.text("Дополнить списки", "Append to lists"),
                        lang.text(
                            "Добавить текст или JSON-массив строк из буфера",
                            "Append clipboard text or a JSON string array",
                        ),
                    ),
                    (
                        "replace-lists",
                        RangeMode::ReplaceLists,
                        lang.text("Заменить списки", "Replace lists"),
                        lang.text(
                            "Вставить JSON-массив строк. [] очищает список",
                            "Paste a JSON string array. [] clears the list",
                        ),
                    ),
                ] {
                    let paste = self.range_handler(view, at);
                    bar = bar.child(
                        div()
                            .id(id)
                            .role(Role::Button)
                            .aria_label(hint)
                            .px_2()
                            .py_1()
                            .text_sm()
                            .cursor_pointer()
                            .rounded_md()
                            .bg(self.selected())
                            .child(label)
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                            })
                            .on_click(cx.listener(move |desk, _, w, cx| {
                                cx.stop_propagation();
                                paste(desk, Change::Paste(mode), w, cx)
                            })),
                    );
                }
            }
            let copy = self.range_handler(view, at);
            let all = self.range_handler(view, at);
            let all_hint = lang.text(
                "Выделить развёрнутые строки на всех страницах",
                "Select expanded rows on every page",
            );
            let start = selection.rows().start() / PAGE + 1;
            let end = selection.rows().end() / PAGE + 1;
            let rows = selection.visible.ranks(selection.rows()).len();
            let columns = selection.columns().count();
            let mut count = format!("{rows} × {columns}");
            if start != end {
                count.push_str(&format!(" · {} {start}–{end}", lang.text("стр.", "pp.")));
            }
            bar = bar
                .child(
                    div()
                        .id("base-selection-count")
                        .text_xs()
                        .child(count)
                        .tooltip(move |w, cx| {
                            let hint = lang.text(
                                "Tab · Вперёд. Shift + Tab · Назад. Enter · Открыть ячейку. Ctrl + A · Группа. Ctrl + Shift + стрелка · До края. Shift + пробел · Строки. Ctrl + пробел · Столбцы. Shift + Page Up / Page Down · Расширить по страницам",
                                "Tab · Next. Shift + Tab · Previous. Enter · Activate cell. Ctrl + A · Group. Ctrl + Shift + arrow · Extend to edge. Shift + Space · Rows. Ctrl + Space · Columns. Shift + Page Up / Page Down · Extend across pages",
                            );
                            gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                        }),
                )
                .child(
                    self.base_icon(div().id("base-select-results"), Icon::CellRange, all_hint)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            all(s, Change::AllResults, w, cx)
                        })),
                )
                .child(
                    self.base_icon(
                        div().id("copy-range"),
                        Icon::CopyBlock,
                        lang.text(
                            "Копировать выделенные ячейки (TSV)",
                            "Copy selected cells (TSV)",
                        ),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        copy(s, Change::Copy, w, cx)
                    })),
                );
        }
        bar
    }

    pub(super) fn range_cell(
        &self,
        field: Div,
        view: &View,
        at: Location,
        selection: &Selection,
        row: usize,
        col: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let act = self.range_handler(view, at);
        let cell = (row, col);
        let selected = selection.rows().contains(&row) && selection.columns().contains(&col);
        let lang = self.appearance.language;
        let label = format!(
            "{} {} · {} {}{}",
            lang.text("Строка", "Row"),
            row + 1,
            lang.text("Столбец", "Column"),
            col + 1,
            if selection.cursor == cell {
                lang.text(" · активная ячейка", " · active cell")
            } else if selected {
                lang.text(" · выделено", " · selected")
            } else {
                ""
            }
        );
        let field = field
            .id(("base-range-cell", row * 65536 + col))
            .role(Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .when(selected, |d| d.bg(self.selected()))
            .when(selection.cursor == cell, |d| {
                d.border_1().border_color(self.accent())
            })
            .on_drag(
                drag::Sweep::new(view, selection, at, cell, cx),
                |sweep, _, w, cx| sweep.start(w, cx),
            )
            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                cx.stop_propagation();
                act(s, Change::Pick(cell, e.modifiers().shift), w, cx)
            }));
        if selected {
            self.range_context_menu(field, view, at, cx)
        } else {
            field.into_any_element()
        }
    }

    pub(super) fn range_keys(
        &self,
        grid: Stateful<Div>,
        view: &View,
        at: Location,
        selection: &Selection,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let act = self.range_handler(view, at);
        let geometry = std::rc::Rc::downgrade(&selection.geometry);
        grid.track_focus(&selection.focus)
            .on_drag_move::<drag::Sweep>(move |event, w, cx| {
                let sweep = event.drag(cx);
                if sweep.matches(at, &geometry) {
                    sweep.resume(w);
                }
            })
            .on_drop(cx.listener(move |desk, sweep: &drag::Sweep, w, cx| {
                cx.stop_propagation();
                sweep.finish(desk, at, w, cx)
            }))
            .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                let Some(change) = Change::key(e) else { return };
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held || !matches!(change, Change::History(_)) {
                    act(s, change, w, cx)
                }
            }))
    }
}

pub(super) fn valid_range_fields(a: &Value, active: bool) -> bool {
    let rectangle = active && a["rangeAction"] == "rectangle";
    let pick =
        rectangle || active && matches!(a["rangeAction"].as_str(), Some("select" | "extend" | "reveal"));
    a.get("rangeAction").is_some() == active
        && ["cellRow", "cellColumn", "cellPath"]
            .iter()
            .all(|k| a.get(*k).is_some() == pick)
        && ["endRow", "endColumn", "endPath"]
            .iter()
            .all(|k| a.get(*k).is_some() == rectangle)
}

impl Desk {
    fn copy_base_lists(&self, at: Location, cx: &mut App) -> vault::Result<()> {
        let (v, owner) = self.range_view(at, cx)?;
        let v = Some(v)
            .filter(|v| self.workspace.properties && !v.source && v.mcp_idle() && !v.checking)
            .ok_or("Проверьте доступность таблицы и свойств")?;
        let doc = v
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("База недоступна")?;
        let s = v.selection.as_ref().ok_or("Выделите ячейки")?;
        let ranks = s.visible.ranks(s.rows());
        if ranks.len() > 128 {
            return Err("Выберите до 128 строк".into());
        }
        let rows = ranks.filter_map(|i| s.visible.get(i)).collect::<Vec<_>>();
        let source = if doc.file_revision().is_some() {
            &v.path
        } else {
            &owner.as_ref().ok_or("Откройте заметку")?.origin
        };
        let text = self
            .v
            .clipboard_base_lists(source, doc, &rows, s.columns())?;
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        Ok(())
    }

    pub(super) fn mcp_range(
        &mut self,
        at: Location,
        id: &std::sync::Weak<()>,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let v = self
            .panel_mut(at, id)
            .filter(|v| id.ptr_eq(&Arc::downgrade(&v.generation)))
            .ok_or("Base changed")?;
        if let Some(action) = a["rangeAction"].as_str().and_then(files::Action::parse) {
            return self.range_files(at, id, action, w, cx);
        }
        if a["rangeAction"] == "activate" {
            self.activate_range_cell(at, id, true, w, cx)?;
            return Ok(json!({"dispatched":true}));
        }
        if a["rangeAction"] == "copyLists" {
            let state = v.range_state();
            self.copy_base_lists(at, cx)
                .map_err(|_| "Select saved text lists on an idle Base")?;
            return Ok(json!({"copied":true,"dispatched":true,"selection":state}));
        }
        let change = match a["rangeAction"].as_str() {
            Some("select" | "extend" | "rectangle" | "reveal") => {
                let number = |key: &str| {
                    a[key]
                        .as_u64()
                        .and_then(|i| usize::try_from(i).ok())
                        .ok_or("Expected cell index")
                };
                let table = v
                    .data
                    .as_ref()
                    .and_then(|d| d.as_ref().ok())
                    .and_then(|d| d.table.as_ref().ok())
                    .ok_or("Table unavailable")?;
                let endpoint = |r: &str, c: &str, path: &str| {
                    let row = number(r)?;
                    if !table.rows.get(row).is_some_and(|item| a[path] == item.path) {
                        return Err(
                            "Check absolute row indices and exact paths for all range endpoints",
                        );
                    }
                    Ok((row, number(c)?))
                };
                let start = endpoint("cellRow", "cellColumn", "cellPath")?;
                if a["rangeAction"] == "reveal" {
                    v.reveal_cell(start,w,cx)?;
                    return Ok(json!({"dispatched":true,"selection":v.range_state(),"found":v.found,"copied":false}));
                }
                if a["rangeAction"] == "rectangle" {
                    Change::Rectangle(start, endpoint("endRow", "endColumn", "endPath")?)
                } else {
                    Change::Pick(start, a["rangeAction"] == "extend")
                }
            }
            Some("all") => Change::All,
            Some("group") => Change::Group,
            Some("toTop") => Change::Direction(true, false),
            Some("toBottom") => Change::Direction(true, true),
            Some("toLeft") => Change::Direction(false, false),
            Some("toRight") => Change::Direction(false, true),
            Some("allResults") => Change::AllResults,
            Some("rows") => Change::Rows,
            Some("columns") => Change::Columns,
            Some("tab") => Change::Traverse(false, false),
            Some("backTab") => Change::Traverse(false, true),
            Some("enter") => Change::Traverse(true, false),
            Some("backEnter") => Change::Traverse(true, true),
            Some("left") => Change::Move(0, -1, false),
            Some("right") => Change::Move(0, 1, false),
            Some("up") => Change::Move(-1, 0, false),
            Some("down") => Change::Move(1, 0, false),
            Some("extendLeft") => Change::Move(0, -1, true),
            Some("extendRight") => Change::Move(0, 1, true),
            Some("extendUp") => Change::Move(-1, 0, true),
            Some("extendDown") => Change::Move(1, 0, true),
            Some("home") => Change::Edge(false, false, false),
            Some("end") => Change::Edge(true, false, false),
            Some("firstCell") => Change::Edge(false, true, false),
            Some("lastCell") => Change::Edge(true, true, false),
            Some("extendHome") => Change::Edge(false, false, true),
            Some("extendEnd") => Change::Edge(true, false, true),
            Some("extendFirstCell") => Change::Edge(false, true, true),
            Some("extendLastCell") => Change::Edge(true, true, true),
            Some("pageDown") => Change::Page(true, false),
            Some("pageUp") => Change::Page(false, false),
            Some("extendNext") => Change::Page(true, true),
            Some("extendPrevious") => Change::Page(false, true),
            Some("clear") => Change::Clear,
            Some("copy") => Change::Copy,
            _ => return Err("Choose a range action"),
        };
        v.change_range(change, w, cx)?;
        Ok(
            json!({"dispatched":true,"selection":v.range_state(),"copied":matches!(change,Change::Copy)}),
        )
    }
}
