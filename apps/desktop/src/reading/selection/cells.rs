use super::*;

pub(super) struct Rectangle {
    table: Weak<[vault::ColumnAlignment]>,
    pub(super) anchor: (usize, usize),
    pub(super) head: (usize, usize),
}

impl Rectangle {
    fn new(table: &vault::ReadingRow, anchor: (usize, usize), head: (usize, usize)) -> Self {
        Self {
            table: Arc::downgrade(&table.original.align),
            anchor,
            head,
        }
    }

    pub(super) fn same(&self, table: &vault::ReadingRow) -> bool {
        self.table.ptr_eq(&Arc::downgrade(&table.original.align))
    }

    pub(super) fn corners(&self) -> [(usize, usize); 2] {
        let ((y, x), (v, u)) = (self.anchor, self.head);
        [(y.min(v), x.min(u)), (y.max(v), x.max(u))]
    }

    fn query(&self, rows: &[vault::ReadingLine], hidden: &[bool]) -> Option<String> {
        let [(top, left), (bottom, right)] = self.corners();
        let mut terms = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut remaining = 4096usize;
        for (dy, line) in rows.get(top..=bottom)?.iter().enumerate() {
            let table = line.table.as_ref()?;
            if !self.same(table) || hidden[top + dy] {
                return None;
            }
            for cell in table.cells.get(left..=right)? {
                let value = line.text.get(cell.clone())?;
                if !value.trim().is_empty() && seen.insert(value) {
                    remaining = remaining.checked_sub(value.len())?;
                    terms.push(value.to_owned());
                }
            }
        }
        vault::selected_query(&terms, true)
    }

    pub(super) fn visit_text(
        &self,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
        emit: &mut impl FnMut(&str) -> Option<()>,
    ) -> Option<()> {
        let [(top, left), (bottom, right)] = self.corners();
        let mut empty_row = true;
        for (dy, line) in rows.get(top..=bottom)?.iter().enumerate() {
            let table = line.table.as_ref()?;
            if !self.same(table) || *hidden.get(top + dy)? {
                return None;
            }
            if dy > 0 {
                emit("\n")?;
            }
            empty_row = true;
            for (dx, cell) in table.cells.get(left..=right)?.iter().enumerate() {
                if dx > 0 {
                    emit("\t")?;
                    empty_row = false;
                }
                let value = line.text.get(cell.clone())?;
                empty_row &= value.is_empty();
                vault::visit_tsv_cell(value, &mut *emit)?;
            }
        }
        if empty_row {
            emit("\n")?;
        }
        Some(())
    }
}

impl Selection {
    pub(crate) fn has_cells(&self, page: &Arc<Page>) -> bool {
        self.rectangle(page).is_some()
    }

    pub(super) fn html_cells(
        &self,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<vault::TableClipboard> {
        const LIMIT: usize = 4 * 1024 * 1024;
        let [(top, left), (bottom, right)] = self.rectangle(page)?.corners();
        // Validate every row against the original table and current folds before copying.
        let tsv = self.text(page, rows, hidden, LIMIT)?;
        let html = vault::reading_cells_html(rows.get(top..=bottom)?, left..=right, LIMIT)?;
        Some(vault::TableClipboard { html, tsv })
    }

    pub(crate) fn query(
        &self,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<String> {
        if let Some(rect) = self.rectangle(page) {
            return rect.query(rows, hidden);
        }
        vault::selected_query(&[self.text(page, rows, hidden, 4096)?], true)
    }

    pub(super) fn rectangle(&self, page: &Arc<Page>) -> Option<&Rectangle> {
        if self.page.ptr_eq(&Arc::downgrade(page)) {
            self.cells.as_ref()
        } else {
            None
        }
    }

    pub(super) fn select_part(
        &mut self,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
        row: usize,
        part: TablePart,
    ) -> Result<(), &'static str> {
        let line = rows.get(row).ok_or("Unknown reading row")?;
        let table = line.table.as_ref().ok_or("Expected a table row")?;
        let width = table.cells.len();
        let same = |i: usize| {
            rows.get(i).is_some_and(|other| {
                other.depth == line.depth
                    && matches!((&other.origin, &line.origin),
                        (Some(a), Some(b)) if Arc::ptr_eq(a,b))
                    && other
                        .table
                        .as_ref()
                        .is_some_and(|t| Arc::ptr_eq(&t.original.align, &table.original.align))
            })
        };
        if self.dragging || !same(row) || width == 0 {
            return Err("Finish dragging and choose a rendered table");
        }
        let (left, right) = match part {
            TablePart::Cell(x) | TablePart::Column(x) => (x, x),
            TablePart::Row | TablePart::Table => (0, width - 1),
        };
        let (mut top, mut bottom) = (row, row);
        if matches!(part, TablePart::Column(_) | TablePart::Table) {
            while top > 0 && same(top - 1) {
                top -= 1;
            }
            while same(bottom + 1) {
                bottom += 1;
            }
            if matches!(part, TablePart::Table)
                && rows[top..=bottom]
                    .iter()
                    .any(|r| r.table.as_ref().is_none_or(|t| t.cells.len() != width))
            {
                return Err("Select a rectangular table");
            }
        }
        self.select_cells(page, rows, hidden, (top, left), (bottom, right))
    }

    pub(super) fn select_cells(
        &mut self,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
        anchor: (usize, usize),
        head: (usize, usize),
    ) -> Result<(), &'static str> {
        let table = rows
            .get(anchor.0)
            .and_then(|r| r.table.as_ref())
            .ok_or("Expected table row")?;
        let rect = Rectangle::new(table, anchor, head);
        let [(top, _), (bottom, right)] = rect.corners();
        for (dy, line) in rows
            .get(top..=bottom)
            .ok_or("Invalid table rows")?
            .iter()
            .enumerate()
        {
            if hidden.get(top + dy) != Some(&false)
                || !line
                    .table
                    .as_ref()
                    .is_some_and(|t| rect.same(t) && right < t.cells.len())
            {
                return Err("Choose visible cells within a single table");
            }
        }
        *self = Self {
            page: Arc::downgrade(page),
            cells: Some(rect),
            layouts: self.layouts.clone(),
            ..Default::default()
        };
        Ok(())
    }

    fn paint_cell(
        &self,
        cell: Stateful<Div>,
        page: &Arc<Page>,
        table: &vault::ReadingRow,
        row: usize,
        col: usize,
        color: Rgba,
    ) -> Stateful<Div> {
        let selected = self.rectangle(page).is_some_and(|rect| {
            let [(a, x), (b, y)] = rect.corners();
            rect.same(table) && (a..=b).contains(&row) && (x..=y).contains(&col)
        });
        let range = &table.cells[col];
        let cell = if range.is_empty() {
            self.measure_empty_cell(cell, page, row, col, range.start)
        } else {
            cell
        };
        let head = selected
            && self
                .rectangle(page)
                .is_some_and(|rect| rect.head == (row, col));
        cell.when(selected, |c| {
            c.bg(if head {
                Rgba {
                    a: (color.a * 1.5).min(1.),
                    ..color
                }
            } else {
                color
            })
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn bind_cell<T: 'static>(
        &self,
        cell: Stateful<Div>,
        page: &Arc<Page>,
        table: &vault::ReadingRow,
        row: usize,
        col: usize,
        focus: FocusHandle,
        color: Rgba,
        get: impl Fn(&mut T) -> Option<&mut Selection> + Copy + 'static,
        cx: &Context<T>,
    ) -> Stateful<Div> {
        let cell = self.paint_cell(cell, page, table, row, col, color);
        let generation = Arc::downgrade(page);
        let table_id = Arc::downgrade(&table.original.align);
        let at = (row, col);
        let initial = generation.clone();
        let initial_id = table_id.clone();
        let empty = table.cells[col].is_empty();
        let offset = table.cells[col].start;
        let cell = if self.dragging && self.page.ptr_eq(&generation) {
            match &self.cells {
                Some(r) if r.same(table) => self.motion.track(cell, row, col, None),
                None if empty => self.motion.track(cell, row, offset, None),
                _ => cell,
            }
        } else {
            cell
        };
        let update = move |s: &mut Self| {
            if !s.dragging || !s.page.ptr_eq(&generation) {
                return false;
            }
            if let Some(rect) = &mut s.cells {
                if rect.table.ptr_eq(&table_id) && rect.head != at {
                    rect.head = at;
                    return true;
                }
            } else if empty && s.head != (row, offset) {
                s.head = (row, offset);
                return true;
            }
            false
        };
        let drag = update.clone();
        cell.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |owner, e: &MouseDownEvent, w, cx| {
                if !e.modifiers.alt && !empty {
                    return;
                }
                let Some(s) = get(owner) else { return };
                if e.modifiers.alt {
                    let anchor = if e.modifiers.shift && initial.ptr_eq(&s.page) {
                        s.cells
                            .as_ref()
                            .filter(|r| r.table.ptr_eq(&initial_id))
                            .map_or(at, |r| r.anchor)
                    } else {
                        at
                    };
                    s.cells = Some(Rectangle {
                        table: initial_id.clone(),
                        anchor,
                        head: at,
                    });
                } else {
                    if !e.modifiers.shift || !initial.ptr_eq(&s.page) || s.cells.is_some() {
                        s.anchor = (row, offset);
                    }
                    s.cells = None;
                    s.head = (row, offset);
                }
                s.multiple.clear();
                s.requested_ranges = None;
                s.begin_drag(e.position);
                s.page = initial.clone();
                focus.focus(w, cx);
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |owner, e: &MouseMoveEvent, _, cx| {
            if e.pressed_button == Some(MouseButton::Left) && get(owner).is_some_and(&drag) {
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |owner, _, _, cx| {
                let Some(s) = get(owner) else { return };
                if s.dragging {
                    update(s);
                    s.end_drag();
                    cx.notify();
                }
            }),
        )
    }
}

/// Positions are byte offsets in the rendered row, but the synthetic bar
/// between cells is a layout aid. Preserve literal bars inside cells.
pub(super) fn fragment(
    line: &vault::ReadingLine,
    left: usize,
    right: usize,
    emit: &mut impl FnMut(&str) -> Option<()>,
) -> Option<()> {
    let table = line.table.as_ref()?;
    let mut first = true;
    for cell in &table.cells {
        if cell.end < left || cell.start > right {
            continue;
        }
        if !first {
            emit("\t")?;
        }
        first = false;
        emit(line.text.get(left.max(cell.start)..right.min(cell.end))?)?;
    }
    Some(())
}
