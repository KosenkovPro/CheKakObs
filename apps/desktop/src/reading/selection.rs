use super::*;
mod cells;
mod return_cells;
pub(crate) use return_cells::{ReadingReturn, ReadingReturns};
mod chunk;
mod keyboard;
mod paging;
use paging::ScrollStep;
mod refresh;
mod transfer;
pub(crate) use transfer::MovedSelection;
mod source;
mod visual;
use keyboard::Direction;
pub(crate) use visual::Layouts;
mod motion;
mod multiple;
use std::ops::Range;
use std::sync::Weak;

type Page = vault::ReadingSources;
type PointInText = (usize, usize);

#[derive(Default)]
pub(crate) struct Selection {
    page: Weak<Page>,
    token_page: Weak<Page>,
    hovered_link: Option<(Weak<Page>, usize, usize, usize)>,
    generation: u64,
    anchor: PointInText,
    head: PointInText,
    multiple: Vec<multiple::Span>,
    requested_ranges: Option<Arc<multiple::RequestedRanges>>,
    dragging: bool,
    pub(crate) layouts: Layouts,
    preferred_x: Option<Pixels>,
    trailing: bool,
    preferred_column: Option<(usize, usize)>,
    motion: motion::Motion,
    cells: Option<cells::Rectangle>,
}

impl Selection {
    pub(crate) fn link_at(&self, page: &Arc<Page>, line: usize, run: usize) -> Option<usize> {
        self.hovered_link
            .as_ref()
            .and_then(|(owner, i, start, byte)| {
                (*i == line && *start == run && owner.ptr_eq(&Arc::downgrade(page)))
                    .then_some(*byte)
            })
    }

    pub(crate) fn hover_link(
        &mut self,
        page: &Weak<Page>,
        line: usize,
        run: usize,
        byte: Option<usize>,
    ) -> bool {
        let current = self
            .hovered_link
            .as_ref()
            .and_then(|(owner, i, start, byte)| {
                (*i == line && *start == run && owner.ptr_eq(page)).then_some(*byte)
            });
        if current == byte {
            return false;
        }
        self.hovered_link = byte.map(|at| (page.clone(), line, run, at));
        true
    }

    fn bounds(&self, page: &Arc<Page>) -> Option<(PointInText, PointInText)> {
        if self.cells.is_some()
            || self.head == self.anchor
            || !self.page.ptr_eq(&Arc::downgrade(page))
        {
            return None;
        }
        Some((self.anchor.min(self.head), self.anchor.max(self.head)))
    }

    pub(crate) fn end_drag(&mut self) {
        if self.dragging {
            self.dragging = false;
            self.motion = Default::default();
        }
    }

    pub(crate) fn dragging(&self) -> bool {
        self.dragging
    }

    pub(crate) fn keep_drag(&mut self, current: Option<&Arc<Page>>) {
        if self.dragging && !current.is_some_and(|p| self.page.ptr_eq(&Arc::downgrade(p))) {
            self.end_drag();
        }
    }

    pub(crate) fn active(&self, page: &Arc<Page>) -> bool {
        self.rectangle(page).is_some() || self.bounds(page).is_some()
    }

    pub(crate) fn find_text(
        &self,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<String> {
        self.text(page, rows, hidden, 4096)
            .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
    }

    pub(crate) fn text(
        &self,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
        limit: usize,
    ) -> Option<String> {
        let mut text = String::new();
        self.visit_text(page, rows, hidden, |part| {
            if text.len().checked_add(part.len())? > limit {
                return None;
            }
            text.push_str(part);
            Some(())
        })?;
        (!text.is_empty()).then_some(text)
    }

    /// The clipboard and the word counter must see exactly the same bytes,
    /// including the synthetic separators between rendered rows and cells.
    pub(crate) fn visit_text(
        &self,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
        mut emit: impl FnMut(&str) -> Option<()>,
    ) -> Option<()> {
        if let Some(rect) = self.rectangle(page) {
            return rect.visit_text(rows, hidden, &mut emit);
        }
        let primary = self.bounds(page)?;
        if self.multiple.is_empty() {
            return Self::visit_span(primary, rows, hidden, &mut emit);
        }
        for (index, &span) in self.multiple.iter().enumerate() {
            let ((first, _), (last, _)) = span;
            if hidden.get(first..=last)?.contains(&true) {
                return None;
            }
            if index != 0 {
                emit("\n")?;
            }
            Self::visit_span(span, rows, hidden, &mut emit)?;
        }
        Some(())
    }

    fn visit_span(
        ((a, start), (b, end)): multiple::Span,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
        mut emit: impl FnMut(&str) -> Option<()>,
    ) -> Option<()> {
        for (index, line) in rows.get(a..=b)?.iter().enumerate() {
            let i = a + index;
            if *hidden.get(i)? || !selectable(line) {
                if i == a || i == b {
                    return None;
                }
                continue;
            }
            let left = if i == a { start } else { prefix(line) };
            let right = if i == b { end } else { line.text.len() };
            if i != a {
                emit("\n")?;
            }
            if line.table.is_some() {
                cells::fragment(line, left, right, &mut emit)?;
            } else {
                emit(line.text.get(left..right)?)?;
            }
        }
        Some(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn bind<T: 'static>(
        &self,
        div: Stateful<Div>,
        page: &Arc<Page>,
        row: usize,
        range: Range<usize>,
        layout: TextLayout,
        focus: FocusHandle,
        get: impl Fn(&mut T) -> Option<&mut Selection> + Copy + 'static,
        cx: &Context<T>,
    ) -> Stateful<Div> {
        let div =
            if self.dragging && self.cells.is_none() && self.page.ptr_eq(&Arc::downgrade(page)) {
                self.motion
                    .track(div, row, range.start, Some(layout.clone()))
            } else {
                div
            };
        let page = Arc::downgrade(page);
        let at = move |pos| {
            (
                row,
                range.start
                    + layout
                        .index_for_position(pos)
                        .unwrap_or_else(|i| i)
                        .min(range.len()),
            )
        };
        let down = at.clone();
        let initial = page.clone();
        let release = at.clone();
        let finish = page.clone();
        div.cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |owner, e: &MouseDownEvent, w, cx| {
                    let Some(s) = get(owner) else { return };
                    if e.modifiers.alt {
                        return;
                    }
                    let point = down(e.position);
                    if !e.modifiers.shift || !initial.ptr_eq(&s.page) || s.cells.is_some() {
                        s.anchor = point;
                    }
                    s.cells = None;
                    s.multiple.clear();
                    s.requested_ranges = None;
                    s.page = initial.clone();
                    s.head = point;
                    s.begin_drag(e.position);
                    s.pointer_edge(e.position.y);
                    focus.focus(w, cx);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |owner, e: &MouseMoveEvent, _, cx| {
                let Some(s) = get(owner) else { return };
                if s.cells.is_some() || !s.dragging || !s.page.ptr_eq(&page) {
                    return;
                }
                if e.pressed_button != Some(MouseButton::Left) {
                    s.end_drag();
                    cx.notify();
                    return;
                }
                let previous = (s.head, s.trailing);
                s.head = at(e.position);
                s.pointer_edge(e.position.y);
                if previous != (s.head, s.trailing) {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |owner, e: &MouseUpEvent, _, cx| {
                    let Some(s) = get(owner) else { return };
                    if s.cells.is_none() && s.dragging && s.page.ptr_eq(&finish) {
                        s.head = release(e.position);
                        s.pointer_edge(e.position.y);
                        s.end_drag();
                        cx.notify();
                    }
                }),
            )
    }
}

fn prefix(line: &vault::ReadingLine) -> usize {
    if line.code.is_some() {
        0
    } else if line.task.is_some() {
        "☐  ".len()
    } else {
        line.layout.prefix_bytes
    }
}
pub(crate) fn selectable(line: &vault::ReadingLine) -> bool {
    line.code.is_some()
        || (line.media.is_none()
            && line.base.is_none()
            && line.pdf.is_none()
            && line.picture.is_none()
            && !line.layout.rule)
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum TablePart {
    Cell(usize),
    Row,
    Column(usize),
    Table,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Command {
    Table(usize, TablePart),
    All,
    MoveCell(Direction),
    Extend(Direction),
    ExtendPage(bool),
    Scroll(ScrollStep),
    Reveal(bool),
    Copy,
    CopyHtml,
    Clear,
}

impl Command {
    pub(crate) fn scroll_only(self, scroll: &Viewport) -> bool {
        if let Self::Scroll(step) = self {
            let _ = step.apply(scroll);
            return true;
        }
        false
    }

    pub(crate) fn repeats(self) -> bool {
        matches!(
            self,
            Self::MoveCell(_) | Self::Extend(_) | Self::ExtendPage(_) | Self::Scroll(_)
        )
    }

    pub(crate) fn failure(self, d: &Desk) -> &'static str {
        let lang = d.appearance.language;
        match self {
            Self::Table(..) | Self::MoveCell(_) => lang.text(
                "Выберите видимые ячейки одной таблицы",
                "Choose visible cells in one table",
            ),
            Self::CopyHtml => lang.text(
                "Не удалось скопировать ячейки в HTML. Проверьте выделение, лимит 4 МиБ и доступ к буферу",
                "Cannot copy HTML. Check the cell selection, 4 MiB limit and clipboard access",
            ),
            Self::Copy => lang.text(
                "Выберите видимый текст объёмом до 4 МиБ",
                "Select visible text up to 4 MiB",
            ),
            _ => lang.text("Нет текста для выделения", "No visible text to select"),
        }
    }
}

impl Selection {
    pub(crate) fn shortcut(&self, e: &KeyDownEvent, page: &Arc<Page>) -> Option<Command> {
        if e.keystroke.key == "escape" && (self.active(page) || self.dragging) {
            return Some(Command::Clear);
        }
        if !self.dragging
            && !e.keystroke.modifiers.shift
            && self.rectangle(page).is_some()
            && let Some(direction) = Direction::shortcut(e)
        {
            return Some(Command::MoveCell(direction));
        }
        if !self.dragging
            && let Some(step) = ScrollStep::key(e)
        {
            if e.keystroke.modifiers.shift
                && self.page.ptr_eq(&Arc::downgrade(page))
                && matches!(e.keystroke.key.as_str(), "pageup" | "pagedown")
            {
                return Some(Command::ExtendPage(step == ScrollStep::PageDown));
            }
            return Some(Command::Scroll(step));
        }
        if !self.dragging
            && e.keystroke.modifiers.shift
            && self.page.ptr_eq(&Arc::downgrade(page))
            && let Some(direction) = Direction::shortcut(e)
        {
            return Some(Command::Extend(direction));
        }
        match hotkeys::chord(&e.keystroke).as_deref() {
            Some("Ctrl+A") => Some(Command::All),
            Some("Ctrl+C") if self.active(page) => Some(Command::Copy),
            _ => None,
        }
    }

    pub(crate) fn apply(
        &mut self,
        command: Command,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
        scroll: &Viewport,
        cx: &mut App,
    ) -> Result<(), &'static str> {
        match command {
            Command::Table(row, part) => self.select_part(page, rows, hidden, row, part)?,
            Command::Reveal(end) => {
                self.reveal_endpoint(scroll, page, hidden, end)?;
            }
            Command::Scroll(step) => {
                if self.dragging {
                    return Err("Finish dragging before scrolling");
                }
                step.apply(scroll)?;
            }
            Command::ExtendPage(down) => self.extend_page(down, page, rows, hidden, scroll)?,
            Command::MoveCell(dir) => {
                self.step_cell(dir, false, page, rows, hidden)?;
                self.reveal_head(scroll);
            }
            Command::Extend(dir) => {
                self.extend(dir, page, rows, hidden)?;
                self.reveal_head(scroll);
            }
            Command::All => {
                // A table's display padding is not a valid selection endpoint.
                let mut spans = rows.iter().enumerate().filter_map(|(i, line)| {
                    if hidden[i] || !selectable(line) {
                        return None;
                    }
                    let (left, right) = match &line.table {
                        Some(table) => (table.cells.first()?.start, table.cells.last()?.end),
                        None => (prefix(line), line.text.len()),
                    };
                    line.text.get(left..right)?;
                    (left < right).then_some(((i, left), (i, right)))
                });
                let (anchor, end) = spans.next().ok_or("No visible text to select")?;
                let head = spans.next_back().map_or(end, |(_, end)| end);
                *self = Self {
                    page: Arc::downgrade(page),
                    anchor,
                    head,
                    layouts: self.layouts.clone(),
                    ..Default::default()
                };
            }
            Command::Clear => {
                *self = Self {
                    layouts: self.layouts.clone(),
                    ..Default::default()
                }
            }
            Command::CopyHtml => {
                let data = self
                    .html_cells(page, rows, hidden)
                    .ok_or("Select visible cells in one table up to 4 MiB per format")?;
                crate::live_table::write_html_cells(data, cx)
                    .map_err(|_| "Cannot write HTML to clipboard")?;
            }
            Command::Copy => {
                let text = self
                    .text(page, rows, hidden, 4 * 1024 * 1024)
                    .ok_or("Select visible text up to 4 MiB")?;
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        }
        Ok(())
    }

    pub(crate) fn select_hit(
        &mut self,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
        scroll: &Viewport,
        (row, start, end): (usize, usize, usize),
    ) -> Result<(), &'static str> {
        let line = rows.get(row).ok_or("Reading page changed")?;
        if self.dragging
            || hidden.get(row) != Some(&false)
            || !selectable(line)
            || start < prefix(line)
            || start >= end
            || line.text.get(start..end).is_none()
            || line.table.as_ref().is_some_and(|table| {
                !table
                    .cells
                    .iter()
                    .any(|cell| cell.start <= start && end <= cell.end)
            })
        {
            return Err("Reveal a selectable body match first");
        }
        *self = Self {
            page: Arc::downgrade(page),
            anchor: (row, start),
            head: (row, end),
            layouts: self.layouts.clone(),
            ..Default::default()
        };
        self.reveal_endpoint(scroll, page, hidden, false)?;
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The request needs both source identity and the current view snapshot"
    )]
    pub(crate) fn request(
        &mut self,
        id: EntityId,
        scroll: &Viewport,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
        name: &str,
        a: &serde_json::Value,
        cx: &mut App,
    ) -> chekakobs_mcp::Reply {
        use serde_json::json;
        use sha2::{Digest, Sha256};
        // An allocator may recycle an old page address after multiple renders.
        // Equal visible text can still point at different Markdown source offsets.
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let current = Arc::downgrade(page);
        if !self.token_page.ptr_eq(&current) {
            self.token_page = current;
            self.generation = NEXT.fetch_add(1, Ordering::Relaxed);
        }
        let mut hash = Sha256::new();
        hash.update(format!(
            "{id:?}:{}:{:?}",
            self.generation,
            self.bounds(page)
        ));
        let fragments = self.fragment_count(page);
        if fragments > 1 {
            hash.update(format!("{:?}:{:?}", self.multiple, self.requested_ranges));
        }
        let cell_selection = self.rectangle(page).map(|r| r.corners());
        let endpoints = self.page.ptr_eq(&Arc::downgrade(page)).then(|| {
            self.rectangle(page)
                .map_or([self.anchor, self.head], |r| [r.anchor, r.head])
        });
        let visual_head = self.visual_head(page);
        hash.update(format!(
            "{:?}:{}:{visual_head:?}:{:?}",
            self.preferred_x,
            self.trailing,
            (scroll.bounds().size, scroll.typography.get())
        ));
        hash.update(format!(
            "{cell_selection:?}:{endpoints:?}:{}:{:?}",
            self.dragging, self.preferred_column
        ));
        let read = name == "desktop_reading_selection";
        let selected_text = read && a["selectedText"].as_bool() == Some(true);
        if !selected_text && a.get("chunkBytes").is_some() {
            return Err("Use chunkBytes only with selectedText=true");
        }
        let mut indices = Vec::new();
        for (i, line) in rows.iter().enumerate() {
            if hidden[i] || !selectable(line) {
                continue;
            }
            let Some(text) = line.text.get(prefix(line)..) else {
                continue;
            };
            hash.update(i.to_le_bytes());
            hash.update(prefix(line).to_le_bytes());
            if let Some(table) = &line.table {
                hash.update(table.original.header.to_le_bytes());
                for cell in &table.cells {
                    hash.update(cell.start.to_le_bytes());
                    hash.update(cell.end.to_le_bytes());
                }
            }
            if let Some(code) = &line.code {
                hash.update(code.info.language.as_bytes());
            }
            hash.update(text.len().to_le_bytes());
            hash.update(text.as_bytes());
            if !selected_text {
                indices.push(i);
            }
        }
        let token: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        let offset = match a.get("offset") {
            None => 0,
            Some(n) => n
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .ok_or("Invalid offset")?,
        };
        if (!read || offset > 0 || a.get("token").is_some() || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err("Reading selection changed. Refresh desktop_reading_selection");
        }
        if selected_text {
            return self.text_chunk(page, rows, hidden, a, offset, token);
        }
        if read {
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            if offset > indices.len() {
                return Err("Offset exceeds visible row count");
            }
            let records = indices.iter().skip(offset).take(limit).map(|&row| {
                let line = &rows[row];
                let start = prefix(line);
                let source = line.origin.as_ref().map(|origin| {
                    let runs = line.source_map.iter().filter_map(|(range, byte)| {
                        let left = range.start.max(start);
                        (left < range.end).then(|| [left, range.end, byte + (left - range.start)])
                    }).collect::<Vec<_>>();
                    json!({"path":origin.path,"embedded":line.depth != 0,"literalRuns":runs})
                });
                json!({"row":row,"start":start,"end":line.text.len(),"text":&line.text[start..],"source":source,
                    "selectedRuns":self.highlights(page, row, 0..line.text.len()),
                    "codeLanguage":line.code.as_ref().map(|c|c.info.language.as_ref()),
                    "cells":line.table.as_ref().map(|t|&t.cells)})
            });
            let (items, next) = mcp_session::record_page(a, offset, indices.len(), records)?;
            let literal = self.origin_selection(page, rows, hidden);
            let source = literal
                .filter(|(first, _)| rows[*first].depth == 0)
                .map(|(_, s)| json!({"anchor":s.anchor,"head":s.head}));
            let origin = literal.and_then(|(first,s)| {
                let owner = rows[first].origin.as_ref()?;
                Some(json!({"path":owner.path,"revision":owner.revision,"anchor":s.anchor,"head":s.head,
                    "embedded":rows[first].depth != 0}))
            });
            let cell_origin = self.cell_source(page, rows, hidden).and_then(|(first,s)| {
                let owner = rows[first].origin.as_ref()?;
                Some(json!({"path":owner.path,"revision":owner.revision,"anchor":s.anchor,"head":s.head,
                    "embedded":rows[first].depth != 0}))
            });
            let query = self.query(page, rows, hidden);
            return Ok(
                json!({"token":token,"items":items,"nextOffset":next,"total":indices.len(),
                "sourceSelection":source,"originSelection":origin,"originCells":cell_origin,"selection":self.bounds(page),"selectedFragments":fragments,"cellSelection":cell_selection,"endpoints":endpoints,"visualHead":visual_head,"viewport":ScrollStep::describe(scroll, &self.layouts),"dragging":self.dragging,"query":query}),
            );
        }
        let positions = ["anchorRow", "anchor", "headRow", "head"];
        let count = positions
            .iter()
            .filter(|key| a.get(**key).is_some())
            .count();
        if a.get("ranges").is_some() && a["operation"] != "selectRanges" {
            return Err("Use ranges only with selectRanges");
        }
        if a.get("direction").is_some()
            && !matches!(
                a["operation"].as_str(),
                Some("moveCell" | "extend" | "scroll")
            )
        {
            return Err("Use direction only with moveCell, extend or scroll");
        }
        if (a.get("position").is_some() || a.get("y").is_some()) && a["operation"] != "scrollTo" {
            return Err("Use position or y only with scrollTo");
        }
        if a.get("trailing").is_some() && a["operation"] != "revealPosition" {
            return Err("Use trailing only with revealPosition");
        }
        let number = |key: &str| {
            a[key]
                .as_u64()
                .map(|n| n as usize)
                .ok_or("Expected row and byte offsets")
        };
        let point = |row: usize, at: usize| {
            let line = rows.get(row).ok_or("Invalid reading row")?;
            if indices.binary_search(&row).is_err()
                || at < prefix(line)
                || !line.text.is_char_boundary(at)
                || line.table.as_ref().is_some_and(|table| {
                    !table
                        .cells
                        .iter()
                        .any(|cell| cell.start <= at && at <= cell.end)
                })
            {
                return Err("Select a visible UTF-8 byte boundary");
            }
            Ok((row, at))
        };
        match a["operation"].as_str() {
            Some("revealPosition") if count == 2 => {
                if self.dragging {
                    return Err("Finish dragging before scrolling");
                }
                let target = point(number("headRow")?, number("head")?)?;
                let trailing = match a.get("trailing") {
                    None => false,
                    Some(value) => value.as_bool().ok_or("Expected boolean trailing")?,
                };
                let visual = self.reveal_position(scroll, page, target, trailing);
                return Ok(json!({"done":true,"row":target.0,"byte":target.1,
                    "measured":visual.is_some(),"visual":visual}));
            }
            // The window host opens the panel only after validating this selection token.
            Some("find") if count == 0 => {}
            Some("openSelection") if count == 0 => {
                self.editor_target(page, rows, hidden)
                    .ok_or("Select literal text or cells in one complete table")?;
            }
            Some("selectRanges") if count == 0 => {
                if self.dragging {
                    return Err("Finish dragging before replacing the selection");
                }
                let text = scroll
                    .painted_source()
                    .ok_or("Wait for the reading page to paint")?;
                self.select_ranges(&a["ranges"], &text, page, rows, hidden)?;
                return Ok(
                    json!({"done":true,"selectedFragments":self.fragment_count(page),
                    "endpoints":[self.anchor,self.head]}),
                );
            }
            Some("selectMarkdown")
                if count == 2 && a.get("anchorRow").is_none() && a.get("headRow").is_none() =>
            {
                // All hosts verify displays() against the current page before dispatch.
                let text = scroll
                    .painted_source()
                    .ok_or("Wait for the reading page to paint")?;
                let source = source::Source {
                    anchor: number("anchor")?,
                    head: number("head")?,
                };
                let (anchor, head) = Self::markdown_bounds(source, &text, rows, hidden)
                    .ok_or("Select visible Markdown with complete inline formatting, up to 128 lines and 64 KiB")?;
                *self = Self {
                    page: Arc::downgrade(page),
                    anchor,
                    head,
                    layouts: self.layouts.clone(),
                    ..Default::default()
                };
            }
            Some("selectSource")
                if count == 2 && a.get("anchorRow").is_none() && a.get("headRow").is_none() =>
            {
                let offset = |key: &str| {
                    a[key]
                        .as_u64()
                        .and_then(|v| usize::try_from(v).ok())
                        .ok_or("Expected absolute UTF-8 byte offsets")
                };
                self.select_source(
                    source::Source {
                        anchor: offset("anchor")?,
                        head: offset("head")?,
                    },
                    page,
                    rows,
                    hidden,
                )
                .ok_or("Select a nonempty literal range visible in this note")?;
            }
            Some("scrollTo") if count == 0 => {
                if self.dragging || scroll.bounds().size.height <= px(0.) {
                    return Err("Wait for layout and finish dragging before scrolling");
                }
                match (a.get("position"), a.get("y")) {
                    (Some(position), None) => {
                        scroll.scroll_position(position, &self.layouts, rows)?
                    }
                    (None, Some(value)) => {
                        let y = value
                            .as_f64()
                            .filter(|v| v.is_finite() && *v >= 0.)
                            .ok_or("Expected nonnegative y")?;
                        let y = y.min(f32::from(scroll.max_offset().y) as f64);
                        scroll.set_offset(gpui::point(scroll.offset().x, -px(y as f32)));
                    }
                    _ => return Err("Supply exactly one of position or y"),
                }
                return Ok(
                    json!({"done":true,"viewport":ScrollStep::describe(scroll, &self.layouts)}),
                );
            }
            Some("scroll") if count == 0 => {
                let step = a["direction"]
                    .as_str()
                    .and_then(ScrollStep::parse)
                    .ok_or("Choose up, down, pageUp, pageDown, home or end")?;
                self.apply(Command::Scroll(step), page, rows, hidden, scroll, cx)?;
                return Ok(
                    json!({"done":true,"viewport":ScrollStep::describe(scroll, &self.layouts)}),
                );
            }
            Some("moveCell") if count == 0 => {
                let dir = a["direction"]
                    .as_str()
                    .and_then(Direction::parse)
                    .ok_or("Choose a cell direction, row edge or table corner")?;
                self.apply(Command::MoveCell(dir), page, rows, hidden, scroll, cx)?;
                let (row, column) = self.rectangle(page).ok_or("Table changed")?.head;
                return Ok(json!({"done":true,"row":row,"column":column}));
            }
            Some("extend") if count == 0 => {
                let dir = a["direction"].as_str().ok_or("Choose a direction")?;
                let command = match dir {
                    "pageUp" | "pageDown" => Command::ExtendPage(dir == "pageDown"),
                    _ => Command::Extend(Direction::parse(dir).ok_or("Choose a direction")?),
                };
                self.apply(command, page, rows, hidden, scroll, cx)?;
            }
            Some(op @ ("revealStart" | "revealEnd")) if count == 0 => {
                let row = self.reveal_endpoint(scroll, page, hidden, op == "revealEnd")?;
                return Ok(json!({"done":true,"row":row}));
            }
            Some(op @ ("selectAll" | "clear" | "copy" | "copyHtml")) if count == 0 => {
                let command = match op {
                    "selectAll" => Command::All,
                    "clear" => Command::Clear,
                    "copyHtml" => Command::CopyHtml,
                    _ => Command::Copy,
                };
                self.apply(command, page, rows, hidden, scroll, cx)?;
            }
            Some(op @ ("selectCell" | "selectRow" | "selectColumn" | "selectTable")) => {
                let row = a["anchorRow"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or("Specify anchorRow in the rendered table")?;
                let part = match op {
                    "selectRow" if count == 1 => TablePart::Row,
                    "selectTable" if count == 1 => TablePart::Table,
                    "selectCell" | "selectColumn" if count == 2 => {
                        let x = a["anchor"]
                            .as_u64()
                            .and_then(|n| usize::try_from(n).ok())
                            .ok_or("Specify anchor as a zero-based column")?;
                        if op == "selectCell" {
                            TablePart::Cell(x)
                        } else {
                            TablePart::Column(x)
                        }
                    }
                    _ => {
                        return Err(
                            "Use anchorRow only for row/table, plus anchor for cell/column",
                        );
                    }
                };
                self.apply(Command::Table(row, part), page, rows, hidden, scroll, cx)?;
            }
            Some("selectCells") if count == 4 => {
                let number = |key: &str| {
                    a[key]
                        .as_u64()
                        .map(|n| n as usize)
                        .ok_or("Expected row and column indices")
                };
                self.select_cells(
                    page,
                    rows,
                    hidden,
                    (number("anchorRow")?, number("anchor")?),
                    (number("headRow")?, number("head")?),
                )?;
            }
            Some("select") if count == 4 => {
                let anchor = point(number("anchorRow")?, number("anchor")?)?;
                let head = point(number("headRow")?, number("head")?)?;
                *self = Self {
                    page: Arc::downgrade(page),
                    anchor,
                    head,
                    layouts: self.layouts.clone(),
                    ..Default::default()
                };
            }
            _ => {
                return Err(
                    "Use selectRanges with ranges, selectSource or selectMarkdown with absolute byte offsets, revealPosition with headRow and head, select or selectCells with two positions, selectCell/Column with anchorRow and anchor, selectRow/Table with anchorRow, selectAll, find, openSelection, moveCell, extend, scroll, scrollTo, revealStart, revealEnd, clear, copy or copyHtml without positions",
                );
            }
        }
        Ok(json!({"done":true}))
    }
}

impl Desk {
    pub(super) fn selection_focus(&self, target: PaneTarget) -> FocusHandle {
        target
            .pane(self)
            .map_or_else(|| self.view_focus.clone(), |p| p.selection_focus.clone())
    }

    pub(crate) fn split_selection_key(
        &mut self,
        e: &KeyDownEvent,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let focused = self.split_readers().find_map(|(target, p)| {
            if !p.state.reading || !p.selection_focus.is_focused(w) {
                return None;
            }
            let tab = self
                .tabs
                .iter()
                .find(|t| t.n.path == p.state.selected && !t.opening)?;
            if !p.embeds.media_ready(tab, cx) {
                return None;
            }
            Some((target, p.selection.shortcut(e, &p.embeds.sources)?))
        });
        let Some((target, command)) = focused else {
            return false;
        };
        if !e.is_held || command.repeats() {
            self.split_selection_command(target, command, cx);
        }
        true
    }

    pub(super) fn selection_for(&mut self, target: PaneTarget) -> Option<&mut Selection> {
        if target == PaneTarget::Active {
            return Some(&mut self.reader_selection);
        }
        Some(&mut target.pane_mut(self)?.selection)
    }

    pub(super) fn page_selection(&self, target: PaneTarget) -> (&Selection, &Arc<Page>) {
        match target.pane(self) {
            Some(pane) => (&pane.selection, &pane.embeds.sources),
            None => (&self.reader_selection, &self.embeds.sources),
        }
    }

    pub(super) fn split_selection_command(
        &mut self,
        target: PaneTarget,
        command: Command,
        cx: &mut App,
    ) {
        let Some(pane) = target.pane(self).filter(|p| p.state.reading) else {
            return;
        };
        if command.scroll_only(&pane.scroll) {
            return;
        }
        let hidden = self.selection_hidden(&pane.page);
        let Some(pane) = target.pane_mut(self) else {
            return;
        };
        if pane
            .selection
            .apply(
                command,
                &pane.embeds.sources,
                &pane.page,
                &hidden,
                &pane.scroll,
                cx,
            )
            .is_err()
        {
            self.status = command.failure(self).into();
        }
    }

    pub(crate) fn reading_selection_command(&mut self, command: Command, cx: &mut App) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if command.scroll_only(&tab.reading_scroll) {
            return;
        }
        let hidden = self.selection_hidden(&self.page);
        if self
            .reader_selection
            .apply(
                command,
                &self.embeds.sources,
                &self.page,
                &hidden,
                &tab.reading_scroll,
                cx,
            )
            .is_err()
        {
            self.status = command.failure(self).into();
        }
    }

    /// A rendered widget replaces the whole fence, including continuation rows
    /// that no longer carry a CodeHeader. Never expose its hidden source as text.
    pub(crate) fn selection_hidden(&self, rows: &[vault::ReadingLine]) -> Vec<bool> {
        let mut hidden = lists::hidden_rows(rows);
        let mut replaced = false;
        for (i, line) in rows.iter().enumerate() {
            let Some(code) = &line.code else {
                replaced = false;
                continue;
            };
            if let Some(header) = &code.header {
                replaced = (self.workspace.search_enabled && header.language == "query")
                    || (self.workspace.bases && line.base.is_some())
                    || header
                        .diagram
                        .as_ref()
                        .is_some_and(|key| self.figures.ready(key));
            }
            hidden[i] |= replaced;
            if code.last {
                replaced = false;
            }
        }
        hidden
    }
}
