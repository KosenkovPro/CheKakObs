use super::*;
use serde_json::{Value, json};
use vault::bases::{RangeMode, Table};
mod cursor;
mod formula;
pub(crate) use formula::DefinitionPlan;
mod drag;
mod files;
pub(crate) use files::FileRequest;
mod history;
mod pages;
mod paste;
mod statistics;
pub(super) mod summary;
pub(crate) use history::PropertySteps;
use pages::Visible;
pub(crate) use paste::PastePlan;
pub(super) use paste::PasteReview;

type Location = Option<(Host, usize)>;
type Cell = (usize, usize);

pub(super) struct Selection {
    visible: Visible,
    anchor: Cell,
    head: Cell,
    cursor: Cell,
    statistics: Option<statistics::Stats>,
    editor: Option<cursor::Editor>,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    geometry: std::rc::Rc<std::cell::RefCell<drag::Geometry>>,
    reveal: std::rc::Rc<std::cell::Cell<bool>>,
}

#[derive(Clone, Copy)]
enum RangeCopy {
    Cells,
    WithHeaders,
    Markdown,
}

#[derive(Clone, Copy)]
enum Change {
    Start,
    Activate,
    Links,
    Clear,
    Pick(Cell, bool),
    Rectangle(Cell, Cell),
    Header(usize, usize),
    All,
    AllResults,
    Group,
    Direction(bool, bool),
    Rows,
    Columns,
    Traverse(bool, bool),
    Page(bool, bool),
    Edge(bool, bool, bool),
    Copy(RangeCopy),
    CopyLists,
    CopyTyped,
    ExportCsv,
    Statistics,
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
        self.links_focused(w)
            || self.paste.as_ref().is_some_and(|plan| plan.focused(w))
            || self.inline_search_focused(w)
            || self
                .resize
                .as_ref()
                .and_then(|d| d.focus.as_ref())
                .is_some_and(|h| h.is_focused(w))
            || self.summary.as_ref().is_some_and(|p| p.focused(w))
            || self.selection.is_none()
                && range_key
                && self.history_focus.as_ref().is_some_and(|h| h.is_focused(w))
            || self.selection.as_ref().is_some_and(|s| {
                range_key && s.focus.is_focused(w)
                    || s.editor.as_ref().is_some_and(|e| e.focus.is_focused(w))
            })
    }
    pub(super) fn selection_csv(
        &self,
        table: &Table,
    ) -> Result<vault::bases::CsvExport, &'static str> {
        let s = self.selection.as_ref().ok_or("Select a cell first")?;
        if table.presentation != Presentation::Table
            || !s.visible.contains(s.anchor.0)
            || !s.visible.contains(s.head.0)
        {
            return Err("Selection changed");
        }
        let indices = s
            .visible
            .ranks(s.rows())
            .filter_map(|i| s.visible.get(i))
            .collect::<Vec<_>>();
        self.export_rows(table, Some(&indices), Some(s.columns()))
    }

    pub(super) fn header_selection(&self, column: usize) -> (bool, bool) {
        let Some(s) = &self.selection else {
            return (false, false);
        };
        let selected = s.columns().contains(&column);
        let full = selected
            && s.visible
                .span(0, usize::MAX)
                .is_some_and(|(first, last)| s.rows() == (first..=last));
        (selected, full)
    }

    pub(super) fn saved_range(&self, doc: &Document) -> Option<vault::bases::SavedRange> {
        let s = self.selection.as_ref()?;
        if self.source || s.editor.is_some() || self.paste.is_some() {
            return None;
        }
        vault::bases::SavedRange::capture(
            doc.table.as_ref().ok()?,
            s.anchor,
            s.head,
            s.cursor,
            |i| s.visible.contains(i),
        )
    }

    pub(super) fn refresh_images_with_range(
        &mut self,
        saved: Option<vault::bases::SavedRange>,
        cx: &mut Context<Desk>,
    ) {
        // Keep the focus handles, never the old editor, statistics or geometry.
        let focus = self.selection.take().map(|s| (s.focus, s.previous));
        self.refresh_images();
        if let Some(saved) = saved {
            self.restore_range(saved, cx);
            if let (Some((handle, previous)), Some(current)) = (focus, self.selection.as_mut()) {
                current.focus = handle;
                current.previous = previous;
            }
        }
    }

    pub(super) fn restore_range(
        &mut self,
        saved: vault::bases::SavedRange,
        cx: &mut Context<Desk>,
    ) {
        let Some(Ok(doc)) = &self.data else { return };
        let Ok(table) = &doc.table else { return };
        if saved.cursor.0 / PAGE != self.offset / PAGE || self.interrupted_range {
            return;
        }
        let visible = Visible::new(self, table);
        let current =
            vault::bases::SavedRange::capture(table, saved.anchor, saved.head, saved.cursor, |i| {
                visible.contains(i)
            });
        if current.as_ref() != Some(&saved) {
            return;
        }
        // Restore the highlight only. A late background load must not take
        // keyboard focus away from a different pane or scroll past its saved origin.
        self.selection = Some(Selection {
            visible,
            anchor: saved.anchor,
            head: saved.head,
            cursor: saved.cursor,
            statistics: None,
            editor: None,
            focus: cx.focus_handle(),
            previous: None,
            geometry: Default::default(),
            reveal: Default::default(),
        });
    }

    pub(super) fn allows_cell_links(&self, row: usize, col: usize) -> bool {
        self.selection
            .as_ref()
            .is_none_or(|s| s.cursor == (row, col))
    }

    pub(super) fn range_state(&self) -> Option<Value> {
        let s = self.selection.as_ref()?;
        let rows = s.visible.ranks(s.rows()).len();
        Some(
            json!({"statistics":s.statistics.as_ref().map(statistics::Stats::json),"editing":s.editor.is_some(),"anchorRow":s.anchor.0,"anchorColumn":s.anchor.1,"headRow":s.head.0,
            "cursorRow":s.cursor.0,"cursorColumn":s.cursor.1,"cursorPage":s.cursor.0/PAGE,
            "headColumn":s.head.1,"anchorPage":s.anchor.0/PAGE,"headPage":s.head.0/PAGE,"rows":rows,"columns":s.columns().count()}),
        )
    }

    pub(super) fn clear_row_cursor(&mut self, w: &mut Window, cx: &mut Context<Desk>) {
        // Unwind the panel first so the selection can restore its own owner.
        self.dismiss_links(w, cx);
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
        let table = self
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.table.as_ref().ok())
            .ok_or("Table unavailable")?;
        if table.presentation != Presentation::Table
            || cell.1 >= table.headers.len()
            || !table
                .rows
                .get(cell.0)
                .is_some_and(|row| cell.1 < row.cells.len())
        {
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
            Change::Header(start, end) => {
                if start > right || end > right {
                    return Err("Unknown column");
                }
                let (first, last) = all()?;
                // Group labels and summaries also occupy children of the grid.
                let top = self.scroll.top_item();
                let row = self
                    .page_targets(t, self.offset)
                    .into_iter()
                    .skip(top)
                    .flatten()
                    .next()
                    .or_else(|| page().ok().map(|(_, last)| last))
                    .unwrap_or(first);
                cursor = Some((row, end));
                ((first, start), (last, end))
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
            | Change::Links
            | Change::Clear
            | Change::Paste(_)
            | Change::Files(_)
            | Change::History(_)
            | Change::ExportCsv
            | Change::Statistics
            | Change::CopyTyped
            | Change::CopyLists => {
                unreachable!()
            }
            Change::Copy(format) => {
                let s = current()?;
                if !visible.contains(s.anchor.0) || !visible.contains(s.head.0) {
                    return Err("Selection changed");
                }
                let indices = visible
                    .ranks(s.rows())
                    .filter_map(|i| visible.get(i))
                    .collect::<Vec<_>>();
                let text = match format {
                    RangeCopy::Cells => t.clipboard_cells(&indices, s.columns()),
                    RangeCopy::WithHeaders | RangeCopy::Markdown => t.clipboard_range_with_headers(
                        &indices,
                        s.columns(),
                        matches!(format, RangeCopy::Markdown),
                    ),
                }?;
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
        let statistics = old
            .filter(|s| s.anchor == anchor && s.head == head)
            .and_then(|s| s.statistics);
        let cursor = cursor.unwrap_or(head);
        let offset = cursor.0 / PAGE * PAGE;
        // A header click should not snap a partially visible top row into view.
        let horizontal_only = matches!(change, Change::Header(..))
            && offset == self.offset
            && self.reveal_column(cursor.1).is_ok();
        if offset != self.offset {
            self.move_page(offset);
        }
        focus.focus(w, cx);
        // An explicit cell target takes precedence over a pending row jump.
        self.revealing_row.set(false);
        self.selection = Some(Selection {
            statistics,
            visible,
            anchor,
            head,
            cursor,
            editor: None,
            focus,
            previous,
            geometry: Default::default(),
            reveal: std::rc::Rc::new(std::cell::Cell::new(
                !horizontal_only && !matches!(change, Change::All),
            )),
        });
        self.link_page = None;
        self.link_keys = None;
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

    pub(super) fn header_pick(
        &self,
        view: &View,
        at: Location,
        column: usize,
    ) -> impl Fn(&mut Desk, bool, &mut Window, &mut Context<Desk>) + use<> {
        let act = self.range_handler(view, at);
        let anchor = view.selection.as_ref().map_or(column, |s| s.anchor.1);
        move |desk, extend, w, cx| {
            cx.stop_propagation();
            act(
                desk,
                Change::Header(if extend { anchor } else { column }, column),
                w,
                cx,
            );
        }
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
                if let Err(message) = desk.range_files(at, &generation, action, None, w, cx) {
                    desk.status = message.into();
                    cx.notify();
                }
                return;
            }
            if matches!(change, Change::Links) {
                if let Some((row, col)) = v.selection.as_ref().map(|s| s.cursor) {
                    if v.checking || !v.mcp_idle() {
                        return;
                    }
                    if v.visible_links(row, col)
                        .is_some_and(|(_, links)| !links.is_empty())
                    {
                        v.show_cell_links(
                            row,
                            col,
                            crate::search_panel::SearchOpen::Current,
                            w,
                            cx,
                        );
                    } else {
                        desk.status = lang
                            .text("В ячейке нет ссылок", "No links in this cell")
                            .into();
                    }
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
            if matches!(change, Change::Statistics) {
                let show = v.selection.as_ref().is_some_and(|s| s.statistics.is_none());
                if v.selection_statistics(show).is_err() {
                    desk.status = lang
                        .text(
                            "Обновите таблицу и повторите выделение",
                            "Refresh the table and select cells again",
                        )
                        .into();
                }
                cx.notify();
                return;
            }
            if matches!(change, Change::ExportCsv) {
                if let Err(message) = v.start_csv(vault, CsvScope::Selection, cx) {
                    desk.status = message.into();
                    cx.notify();
                }
                return;
            }
            if matches!(change, Change::CopyLists | Change::CopyTyped) {
                let typed = matches!(change, Change::CopyTyped);
                desk.status = match desk.base_property_text(at, typed, cx) {
                    Ok(text) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        if typed {
                            lang.text(
                                "Свойства скопированы с типами",
                                "Property values and types copied",
                            )
                        } else {
                            lang.text("Списки скопированы", "Lists copied")
                        }
                        .into()
                    }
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
            if matches!(change, Change::Copy(_))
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
                    Ok(()) if matches!(change, Change::Copy(_)) => {
                        desk.status = match change {
                            Change::Copy(RangeCopy::Markdown) => lang.text(
                                "Выделение скопировано как таблица Markdown",
                                "Selection copied as a Markdown table",
                            ),
                            Change::Copy(RangeCopy::WithHeaders) => lang.text(
                                "Ячейки скопированы с заголовками",
                                "Cells copied with headers",
                            ),
                            _ => lang.text("Ячейки скопированы", "Cells copied"),
                        }
                        .into()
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
                for (id, label, hint, change) in [
                    (
                        "copy-base-lists",
                        lang.text("Копировать списки", "Copy lists"),
                        lang.text(
                            "Скопировать текстовые списки как JSON для повторной вставки",
                            "Copy text lists as JSON for pasting into list properties",
                        ),
                        Change::CopyLists,
                    ),
                    (
                        "copy-base-typed",
                        lang.text("Копировать с типами", "Copy with types"),
                        lang.text(
                            "Скопировать сохранённые значения и типы свойств",
                            "Copy saved property values and types",
                        ),
                        Change::CopyTyped,
                    ),
                ] {
                    let action = self.range_handler(view, at);
                    bar = bar.child(
                        div()
                            .id(id)
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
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
                                action(desk, change, w, cx)
                            })),
                    );
                }
                for (id, mode, label, hint) in [
                    (
                        "paste-range",
                        RangeMode::Values,
                        lang.text("Вставить", "Paste"),
                        lang.text(
                            "Вставить значения от выбранной ячейки вправо и вниз. Для списков используйте JSON-массив строк",
                            "Paste right and down from a single cell. Use a JSON string array for lists",
                        ),
                    ),
                    (
                        "paste-typed",
                        RangeMode::TypedValues,
                        lang.text("Вставить с типами", "Paste with types"),
                        lang.text("Вставить значения, скопированные с типами", "Paste values copied with types"),
                    ),
                    (
                        "repeat-values",
                        RangeMode::RepeatValues,
                        lang.text("Повторить образец", "Repeat pattern"),
                        lang.text("Заполнить выделение целыми копиями таблицы из буфера", "Fill the selection with complete copies of the clipboard table"),
                    ),
                    (
                        "fill-down",
                        RangeMode::FillDown,
                        lang.text("Заполнить вниз", "Fill down"),
                        lang.text("Из верхней раскрытой строки (Ctrl/Cmd+D)", "From the top expanded row (Ctrl/Cmd+D)"),
                    ),
                    (
                        "fill-up",
                        RangeMode::FillUp,
                        lang.text("Заполнить вверх", "Fill up"),
                        lang.text("Из нижней раскрытой строки (Ctrl/Cmd+Shift+D)", "From the bottom expanded row (Ctrl/Cmd+Shift+D)"),
                    ),
                    (
                        "fill-right",
                        RangeMode::FillRight,
                        lang.text("Заполнить вправо", "Fill right"),
                        lang.text("Из левого столбца каждой строки (Ctrl/Cmd+R)", "From each row’s left column (Ctrl/Cmd+R)"),
                    ),
                    (
                        "fill-left",
                        RangeMode::FillLeft,
                        lang.text("Заполнить влево", "Fill left"),
                        lang.text("Из правого столбца каждой строки (Ctrl/Cmd+Shift+R)", "From each row’s right column (Ctrl/Cmd+Shift+R)"),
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
                    if mode == RangeMode::RepeatValues && selection.anchor == selection.head {
                        continue;
                    }
                    if matches!(mode, RangeMode::FillRight | RangeMode::FillLeft)
                        && selection.columns().count() < 2 {
                        continue;
                    }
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
            let markdown = self.range_handler(view, at);
            for (id, icon, hint, change) in [
                (
                    "base-select-rows",
                    Icon::SelectRows,
                    lang.text(
                        "Выделить строки целиком · Shift + пробел",
                        "Select entire rows · Shift + Space",
                    ),
                    Change::Rows,
                ),
                (
                    "base-select-columns",
                    Icon::SelectColumns,
                    lang.text(
                        "Выделить столбцы на всех страницах · Ctrl + пробел",
                        "Select columns across all pages · Ctrl + Space",
                    ),
                    Change::Columns,
                ),
            ] {
                let action = self.range_handler(view, at);
                bar = bar.child(
                    self.base_icon(div().id(id), icon, hint)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            action(s, change, w, cx)
                        })),
                );
            }
            let all = self.range_handler(view, at);
            let all_hint = lang.text(
                "Выделить развёрнутые строки на всех страницах",
                "Select expanded rows on every page",
            );
            let start = selection.rows().start() / PAGE + 1;
            let end = selection.rows().end() / PAGE + 1;
            let rows = selection.visible.ranks(selection.rows()).len();
            let columns = selection.columns().count();
            let statistics = self.range_handler(view, at);
            let hint = if let Some(stats) = &selection.statistics {
                for label in stats.labels(lang) {
                    bar = bar.child(div().text_xs().px_1().child(label));
                }
                lang.text("Скрыть статистику выделения", "Hide selection statistics")
            } else {
                lang.text("Показать статистику выделения", "Show selection statistics")
            };
            let mut count = format!("{rows} × {columns}");
            if start != end {
                count.push_str(&format!(" · {} {start}–{end}", lang.text("стр.", "pp.")));
            }
            bar = bar
                .child(
                    div()
                        .id("base-selection-count")
                        .role(Role::Button)
                        .aria_label(format!("{hint} · {count}"))
                        .cursor_pointer()
                        .rounded_md()
                        .px_1()
                        .bg(self.selected())
                        .on_click(cx.listener(move |desk, _, w, cx| {
                            cx.stop_propagation();
                            statistics(desk, Change::Statistics, w, cx)
                        }))
                        .text_xs()
                        .child(format!("{count}  ∑"))
                        .tooltip(move |w, cx| {
                            let keys = lang.text(
                                "Tab · Вперёд. Shift + Tab · Назад. Enter · Открыть ячейку. Пробел · Ссылки ячейки. Ctrl + A · Группа. Ctrl + Shift + стрелка · До края. Shift + пробел · Строки. Ctrl + пробел · Столбцы. Shift + Page Up / Page Down · Расширить по страницам",
                                "Tab · Next. Shift + Tab · Previous. Enter · Activate cell. Space · Cell links. Ctrl + A · Group. Ctrl + Shift + arrow · Extend to edge. Shift + Space · Rows. Ctrl + Space · Columns. Shift + Page Up / Page Down · Extend across pages",
                            );
                            gpui_component::tooltip::Tooltip::new(format!("{hint} · {keys}")).build(w, cx)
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
                        copy(s, Change::Copy(RangeCopy::Cells), w, cx)
                    })),
                )
                .child(
                    self.base_icon(div().id("copy-range-markdown"), Icon::CodeBlock,
                        lang.text("Копировать выделение как таблицу Markdown", "Copy selection as Markdown table"))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        markdown(s, Change::Copy(RangeCopy::Markdown), w, cx)
                    })),
                );
        }
        bar
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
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
        let hint = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.table.as_ref().ok())
            .and_then(|t| t.rows.get(row))
            .and_then(|item| self.empty_property_hint(item, col));
        let field = field
            .id(("base-range-cell", row * 65536 + col))
            .when_some(hint, |d, hint| {
                d.tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
            })
            .role(Role::Button)
            .aria_label(if let Some(hint) = hint {
                format!("{label} · {hint}")
            } else {
                label
            })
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
                if !e.is_held
                    || !matches!(
                        change,
                        Change::History(_) | Change::Copy(_) | Change::Paste(_) | Change::Links
                    )
                {
                    act(s, change, w, cx)
                }
            }))
    }
}

pub(super) fn valid_range_fields(a: &Value, active: bool) -> bool {
    if (a.get("typedOffset").is_some() || a.get("typedToken").is_some())
        && !(active
            && (a["rangeAction"] == "readTyped"
                || (a["rangeAction"] == "stageTyped" && a.get("typedOffset").is_none())))
    {
        return false;
    }
    if active && a["rangeAction"] == "selectColumns" {
        return a.get("cellColumn").is_some()
            && ["cellRow", "cellPath", "endRow", "endPath"]
                .iter()
                .all(|k| a.get(*k).is_none());
    }
    let rectangle = active && a["rangeAction"] == "rectangle";
    let pick = rectangle
        || active
            && matches!(
                a["rangeAction"].as_str(),
                Some("select" | "extend" | "reveal")
            );
    a.get("rangeAction").is_some() == active
        && ["cellRow", "cellColumn", "cellPath"]
            .iter()
            .all(|k| a.get(*k).is_some() == pick)
        && ["endRow", "endColumn", "endPath"]
            .iter()
            .all(|k| a.get(*k).is_some() == rectangle)
}

impl Desk {
    fn base_property_text(&self, at: Location, typed: bool, cx: &App) -> vault::Result<String> {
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
        if typed {
            self.v
                .clipboard_base_typed(source, doc, &rows, s.columns(), &self.workspace)
        } else {
            self.v.clipboard_base_lists(source, doc, &rows, s.columns())
        }
    }

    pub(super) fn mcp_range(
        &mut self,
        pending: &mut Option<FileRequest>,
        at: Location,
        id: &std::sync::Weak<()>,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let vault = self.v.clone();
        let v = self
            .panel_mut(at, id)
            .filter(|v| id.ptr_eq(&Arc::downgrade(&v.generation)))
            .ok_or("Base changed")?;
        if let Some(action @ ("statistics" | "showStatistics" | "hideStatistics")) =
            a["rangeAction"].as_str()
        {
            if action == "statistics" {
                return Ok(json!({"statistics": v.compute_statistics()?.json()}));
            }
            v.selection_statistics(action == "showStatistics")?;
            cx.notify();
            return Ok(json!({"selection":v.range_state()}));
        }
        if a["rangeAction"] == "exportCsv" {
            return v.start_csv(vault, CsvScope::Selection, cx);
        }
        if let Some(action) = a["rangeAction"].as_str().and_then(files::Action::parse) {
            return self.range_files(at, id, action, Some(pending), w, cx);
        }
        if a["rangeAction"] == "activate" {
            self.activate_range_cell(at, id, true, w, cx)?;
            return Ok(json!({"dispatched":true}));
        }
        if matches!(
            a["rangeAction"].as_str(),
            Some("copyLists" | "copyTyped" | "readTyped" | "stageTyped")
        ) {
            let state = v.range_state();
            let text = self
                .base_property_text(at, a["rangeAction"] != "copyLists", cx)
                .map_err(
                    |_| "Select saved editable properties with supported values on an idle Base",
                )?;
            if a["rangeAction"] == "stageTyped" {
                // Consumed by the session before sending the bounded transfer receipt.
                return Ok(Value::String(text));
            }
            if a["rangeAction"] == "readTyped" {
                let token = crate::mcp_session::digest_hex(&text);
                let offset = a["typedOffset"].as_u64().unwrap_or(0) as usize;
                if (offset > 0 || a.get("typedToken").is_some()) && a["typedToken"] != token {
                    return Err("Supply typedToken from the first page of the current selection");
                }
                let tail = text.get(offset..).ok_or("Expected a UTF-8 byte boundary")?;
                let end = offset + tail.floor_char_boundary(8192.min(tail.len()));
                return Ok(
                    json!({"typedToken":token,"typedOffset":offset,"totalBytes":text.len(),
                    "nextOffset":(end < text.len()).then_some(end),"tsv":&text[offset..end]}),
                );
            }
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            return Ok(json!({"copied":true,"dispatched":true,"selection":state}));
        }
        let change = match a["rangeAction"].as_str() {
            Some("selectColumns") => {
                let index = |v: &Value| {
                    v.as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or("Expected zero-based column index")
                };
                let start = index(&a["cellColumn"])?;
                let end = a.get("endColumn").map(index).transpose()?.unwrap_or(start);
                Change::Header(start, end)
            }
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
                    v.reveal_cell(start, w, cx)?;
                    return Ok(
                        json!({"dispatched":true,"selection":v.range_state(),"found":v.found,"copied":false}),
                    );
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
            Some("copy") => Change::Copy(RangeCopy::Cells),
            Some("copyWithHeaders") => Change::Copy(RangeCopy::WithHeaders),
            Some("copyMarkdown") => Change::Copy(RangeCopy::Markdown),
            _ => return Err("Choose a range action"),
        };
        v.change_range(change, w, cx)?;
        let mut reply = json!({"dispatched":true,"selection":v.range_state(),"copied":matches!(change,Change::Copy(_))});
        if let Change::Copy(format) = change {
            reply["format"] = json!(if matches!(format, RangeCopy::Markdown) {
                "markdown"
            } else {
                "tsv"
            });
            reply["headers"] = json!(!matches!(format, RangeCopy::Cells));
        }
        Ok(reply)
    }
}
