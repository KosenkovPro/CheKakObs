use super::*;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default, Clone)]
pub(crate) struct Layouts(Rc<RefCell<Frame>>);

impl Layouts {
    pub(crate) fn anchor(&self, row: usize, edge: Pixels) -> Option<(usize, f32)> {
        let frame = self.0.borrow();
        frame
            .rows
            .range((row, 0)..=(row, usize::MAX))
            .find_map(|(_, run)| {
                // Search wrapped lines without walking the entire paragraph on resize.
                let (mut lo, mut hi) = (0, run.last() + 1);
                while lo < hi {
                    let mid = lo + (hi - lo) / 2;
                    if run.top(mid) <= edge {
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
                let n = lo.checked_sub(1)?;
                let clip = edge - run.top(n);
                let height = run.height(n);
                if clip < px(0.) || clip >= height || run.start(n) == run.end(n) {
                    return None;
                }
                Some((run.start(n), f32::from(clip) / f32::from(height)))
            })
    }

    pub(crate) fn anchor_y(&self, row: usize, (byte, clip): (usize, f32)) -> Option<Pixels> {
        let frame = self.0.borrow();
        let run = frame.at((row, byte))?;
        let n = run.line(byte, false);
        Some(run.top(n) + run.height(n) * clip)
    }
}

#[derive(Default)]
struct Frame {
    page: Weak<Page>,
    blocks: code::Blocks,
    rows: BTreeMap<PointInText, Paragraph>,
}

impl Frame {
    // All byte offsets exposed to the user refer to the displayed row.
    // Use the cell's actual start so the synthetic separators never become targets.
    fn at(&self, point: PointInText) -> Option<&Paragraph> {
        let (&(row, _), p) = self.rows.range(..=point).next_back()?;
        (row == point.0 && point.1 >= p.start(0) && point.1 <= p.end(p.last())).then_some(p)
    }
}

fn location(
    row: usize,
    line: &vault::ReadingLine,
    span: &Range<usize>,
) -> Option<(PointInText, Option<usize>)> {
    if let Some(table) = &line.table {
        let col = table.cells.partition_point(|c| c.end < span.start);
        let cell = table.cells.get(col)?;
        (cell.start <= span.start && span.end <= cell.end).then_some(((row, cell.start), Some(col)))
    } else {
        (span.start >= prefix(line) && span.end <= line.text.len())
            .then_some(((row, prefix(line)), None))
    }
}

struct Run {
    offset: usize,
    shaped: Arc<WrappedLineLayout>,
}

impl Run {
    fn start(&self, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        let Some(boundary) = self.shaped.wrap_boundaries.get(n - 1) else {
            return self.shaped.len();
        };
        self.shaped.unwrapped_layout.runs[boundary.run_ix].glyphs[boundary.glyph_ix].index
    }
    fn start_x(&self, n: usize) -> Pixels {
        if n == 0 {
            return px(0.);
        }
        let Some(b) = self.shaped.wrap_boundaries.get(n - 1) else {
            return self.shaped.unwrapped_layout.width;
        };
        self.shaped.unwrapped_layout.runs[b.run_ix].glyphs[b.glyph_ix]
            .position
            .x
    }
    fn last(&self) -> usize {
        self.shaped.wrap_boundaries.len()
    }
    fn x(&self, n: usize, byte: usize) -> Pixels {
        let layout = &self.shaped.unwrapped_layout;
        layout.x_for_index(byte - self.offset) - layout.x_for_index(self.start(n))
    }
    fn nearest(&self, n: usize, x: Pixels, text: &str) -> Option<(usize, bool)> {
        let layout = &self.shaped.unwrapped_layout;
        let start = self.start(n);
        let end = self.start(n + 1);
        if start > end {
            return None;
        }
        let pos = layout
            .closest_index_for_x(layout.x_for_index(start) + x)
            .clamp(start, end);
        let mut at = self.offset + pos;
        let segment = text.get(self.offset + start..self.offset + end)?;
        if !text.is_char_boundary(at) {
            return None;
        }
        // Shaping may expose individual glyphs of a combining sequence.
        if pos < end && pos > start {
            at = self.offset
                + start
                + segment
                    .grapheme_indices(true)
                    .take_while(|(i, _)| *i <= pos - start)
                    .last()?
                    .0;
        }
        Some((at, at == self.offset + end))
    }
}

mod paragraph;
use paragraph::Paragraph;

impl Selection {
    pub(super) fn begin_frame(&self, page: &Arc<Page>, blocks: &code::Blocks) {
        let mut frame = self.layouts.0.borrow_mut();
        frame.page = Arc::downgrade(page);
        frame.blocks = blocks.clone();
        frame.rows.clear();
    }

    // Measure each text child. A wrapping flex container can place several
    // of these, separated by pictures or equations, on one visual line.
    pub(crate) fn measured_label(
        &self,
        page: &Arc<Page>,
        row: usize,
        line: &vault::ReadingLine,
        range: &Range<usize>,
        layout: &TextLayout,
    ) -> Div {
        if range.is_empty() {
            return div();
        }
        let Some((key, column)) = location(row, line, range) else {
            return div();
        };
        let page = Arc::downgrade(page);
        let offset = range.start;
        let len = range.len();
        let layout = layout.clone();
        let frame = self.layouts.0.clone();
        div().on_children_prepainted(move |_, _, _| {
            let mut frame = frame.borrow_mut();
            if frame.page.ptr_eq(&page)
                && let Some(shaped) = layout.line_layout_for_index(0)
                && shaped.len() == len
                && layout.line_height() > px(0.)
            {
                let paragraph = frame.rows.entry(key).or_default();
                paragraph.column = column;
                paragraph.text(Run { offset, shaped }, &layout);
            }
        })
    }

    pub(super) fn measure_empty_cell(
        &self,
        cell: Stateful<Div>,
        page: &Arc<Page>,
        row: usize,
        column: usize,
        offset: usize,
    ) -> Stateful<Div> {
        let frame = self.layouts.0.clone();
        let page = Arc::downgrade(page);
        cell.relative().child(
            canvas(
                move |bounds, _, _| {
                    let mut frame = frame.borrow_mut();
                    if frame.page.ptr_eq(&page) {
                        let mut paragraph = Paragraph::default();
                        paragraph.column = Some(column);
                        paragraph.widget(offset..offset, bounds);
                        frame.rows.insert((row, offset), paragraph);
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
    }

    pub(crate) fn measured_flow(
        &self,
        flow: Div,
        page: &Arc<Page>,
        row: usize,
        line: &vault::ReadingLine,
        items: Vec<(usize, Range<usize>)>,
        color: Rgba,
    ) -> Div {
        if items.is_empty() {
            return flow;
        }
        let Some((key, column)) = location(row, line, &items[0].1) else {
            return flow;
        };
        let selected: Vec<_> = items
            .iter()
            .filter_map(|(i, range)| {
                (!self.highlights(page, row, range.clone()).is_empty()).then_some(*i)
            })
            .collect();
        let marks = Rc::new(RefCell::new(Vec::<Bounds<Pixels>>::new()));
        let flow = if selected.is_empty() {
            flow
        } else {
            let marks = marks.clone();
            flow.relative().child(
                canvas(
                    |_, _, _| (),
                    move |_, _, w, _| {
                        for &bounds in marks.borrow().iter() {
                            w.paint_quad(fill(bounds, color).corner_radii(px(2.)));
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
        };
        let page = Arc::downgrade(page);
        let frame = self.layouts.0.clone();
        flow.on_children_prepainted(move |children, _, _| {
            let mut frame = frame.borrow_mut();
            if !frame.page.ptr_eq(&page) {
                return;
            }
            if items.iter().any(|(i, _)| *i >= children.len()) {
                frame.rows.remove(&key);
                return;
            }
            if !selected.is_empty() {
                let mut marks = marks.borrow_mut();
                marks.clear();
                marks.extend(selected.iter().filter_map(|&i| children.get(i).copied()));
            }
            let paragraph = frame.rows.entry(key).or_default();
            paragraph.column = column;
            paragraph.clear_objects();
            for (index, range) in &items {
                if let Some(bounds) = children.get(*index) {
                    paragraph.widget(range.clone(), *bounds);
                }
            }
            paragraph.arrange();
            if !paragraph.contiguous() {
                frame.rows.remove(&key);
            }
        })
    }

    // GPUI maps a byte at a soft wrap to the end of the preceding line.
    // Pointer Y distinguishes that edge from the beginning of the next one.
    pub(super) fn pointer_edge(&mut self, y: Pixels) {
        let frame = self.layouts.0.borrow();
        self.trailing = frame.page.ptr_eq(&self.page)
            && frame.at(self.head).is_some_and(|run| {
                let n = run.line(self.head.1, true);
                n < run.last() && self.head.1 == run.start(n + 1) && y < run.top(n + 1)
            });
    }

    pub(super) fn visual_head(&self, page: &Arc<Page>) -> Option<serde_json::Value> {
        if self.cells.is_some() || !self.page.ptr_eq(&Arc::downgrade(page)) {
            return None;
        }
        self.visual_position(page, self.head, self.trailing)
    }

    fn visual_position(
        &self,
        page: &Arc<Page>,
        (row, at): PointInText,
        trailing: bool,
    ) -> Option<serde_json::Value> {
        let frame = self.layouts.0.borrow();
        if !frame.page.ptr_eq(&Arc::downgrade(page)) {
            return None;
        }
        let run = frame.at((row, at))?;
        if at < run.start(0) || at > run.end(run.last()) {
            return None;
        }
        let n = run.line(at, trailing);
        Some(
            serde_json::json!({"row":row,"column":run.column,"line":n,"lines":run.last()+1,
            "start":run.start(n),"end":run.end(n),"objects":run.objects(n),
            "x":f32::from(run.x(n,at)),"width":f32::from(run.width(n)),
            "height":f32::from(run.height(n))}),
        )
    }

    pub(super) fn word_edge(&self, pos: usize, forward: bool) -> usize {
        let frame = self.layouts.0.borrow();
        if !frame.page.ptr_eq(&self.page) {
            return pos;
        }
        frame
            .at((self.head.0, pos))
            .map_or(pos, |run| run.snap_inside_object(pos, forward))
    }

    pub(super) fn visual_step(
        &mut self,
        dir: Direction,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> bool {
        use Direction::*;
        let frame = self.layouts.0.borrow();
        if !frame.page.ptr_eq(&self.page) {
            return false;
        }
        let (r, b) = self.head;
        let Some(run) = frame.at(self.head) else {
            return false;
        };
        if matches!(dir, Left | Right) {
            if let Some(edge) = run.object_edge(b, dir == Right) {
                self.head.1 = edge;
                self.trailing = dir == Right;
                return true;
            }
            return false;
        }
        let n = run.line(b, self.trailing);
        if matches!(dir, Home | End) {
            self.trailing = dir == End;
            self.head.1 = if self.trailing {
                run.end(n)
            } else {
                run.start(n)
            };
            return true;
        }
        if !matches!(dir, Up | Down) {
            return false;
        }
        let x = *self.preferred_x.get_or_insert_with(|| run.x(n, b));
        let down = dir == Down;
        let (row, dest, target) = if down && n < run.last() {
            (r, run, n + 1)
        } else if !down && n > 0 {
            (r, run, n - 1)
        } else {
            let mut j = r;
            loop {
                if down {
                    j += 1
                } else if j == 0 {
                    return true;
                } else {
                    j -= 1
                }
                let Some(line) = rows.get(j) else { return true };
                if hidden[j] || !selectable(line) {
                    continue;
                }
                let start = if let Some(table) = &line.table {
                    let Some(cell) = table
                        .cells
                        .get(run.column.unwrap_or(0))
                        .or_else(|| table.cells.last())
                    else {
                        continue;
                    };
                    cell.start
                } else {
                    prefix(line)
                };
                let Some(next) = frame.at((j, start)) else {
                    return false;
                };
                break (j, next, if down { 0 } else { next.last() });
            }
        };
        let Some((at, trailing)) = dest.nearest(target, x, &rows[row].text) else {
            return false;
        };
        self.trailing = trailing;
        self.head = (row, at);
        true
    }

    pub(super) fn page_y(&self, point: PointInText, cell: bool) -> Option<Pixels> {
        let frame = self.layouts.0.borrow();
        if !frame.page.ptr_eq(&self.page) {
            return None;
        }
        if cell {
            return frame
                .rows
                .range((point.0, 0)..=(point.0, usize::MAX))
                .find_map(|(_, run)| (run.column == Some(point.1)).then(|| run.top(0)));
        }
        let run = frame.at(point)?;
        Some(run.top(run.line(point.1, self.trailing)))
    }

    pub(super) fn reveal_visual(&self, scroll: &Viewport) -> bool {
        if let Some(rect) = &self.cells {
            self.reveal_point(
                scroll,
                &self.page,
                rect.head,
                true,
                rect.head.0 > rect.anchor.0,
            )
        } else {
            self.reveal_point(scroll, &self.page, self.head, false, self.trailing)
        }
    }

    pub(super) fn reveal_cell_head(&self, scroll: &Viewport, page: &Arc<Page>) -> bool {
        let Some(rect) = self.rectangle(page) else {
            return false;
        };
        if !self.reveal_point(scroll, &self.page, rect.head, true, rect.head > rect.anchor) {
            scroll.scroll_to_top_of_item(rect.head.0);
        }
        true
    }

    pub(super) fn reveal_endpoint(
        &mut self,
        scroll: &Viewport,
        page: &Arc<Page>,
        hidden: &[bool],
        end: bool,
    ) -> Result<usize, &'static str> {
        let (point, cell) = if let Some(rect) = self.rectangle(page) {
            (rect.corners()[usize::from(end)], true)
        } else {
            let (start, finish) = self.bounds(page).ok_or("Select text or cells first")?;
            (if end { finish } else { start }, false)
        };
        if hidden.get(point.0) != Some(&false) {
            return Err("Selection row hidden");
        }
        self.end_drag();
        if !self.reveal_point(scroll, &self.page, point, cell, end) {
            scroll.scroll_to_top_of_item(point.0);
        }
        Ok(point.0)
    }

    pub(super) fn reveal_position(
        &self,
        scroll: &Viewport,
        page: &Arc<Page>,
        point: PointInText,
        trailing: bool,
    ) -> Option<serde_json::Value> {
        // An arbitrary destination belongs to the displayed page. The current
        // selection may be empty or still refer to a previous page.
        if self.reveal_point(scroll, &Arc::downgrade(page), point, false, trailing) {
            self.visual_position(page, point, trailing)
        } else {
            scroll.scroll_to_top_of_item(point.0);
            None
        }
    }

    fn reveal_point(
        &self,
        scroll: &Viewport,
        page: &Weak<Page>,
        point: PointInText,
        cell: bool,
        trailing: bool,
    ) -> bool {
        let frame = self.layouts.0.borrow();
        if !frame.page.ptr_eq(page) {
            return false;
        }
        let run = if cell {
            frame
                .rows
                .range((point.0, 0)..=(point.0, usize::MAX))
                .find_map(|(_, p)| (p.column == Some(point.1)).then_some(p))
        } else {
            frame.at(point)
        };
        let Some(run) = run else { return false };
        let n = if cell {
            if trailing { run.last() } else { 0 }
        } else {
            run.line(point.1, trailing)
        };
        if !cell && frame.blocks.horizontal(point.0).is_some() {
            let x = run.x(n, point.1);
            frame.blocks.reveal(point.0, x - px(2.), x + px(2.));
        }
        let height = run.height(n);
        let y = run.top(n);
        let bounds = scroll.bounds();
        if bounds.size.height <= px(0.) {
            return false;
        }
        let dy = if bounds.size.height < height {
            if trailing {
                bounds.bottom() - y - height
            } else {
                bounds.top() - y
            }
        } else if y < bounds.top() {
            bounds.top() - y
        } else if y + height > bounds.bottom() {
            bounds.bottom() - y - height
        } else {
            return true;
        };
        let mut offset = scroll.offset();
        offset.y = (offset.y + dy).clamp(-scroll.max_offset().y, px(0.));
        scroll.set_offset(offset);
        true
    }
}
