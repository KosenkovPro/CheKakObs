use super::selection::Layouts;
use super::*;
use gpui_component::input::Rope;
use ropey::{LineType, extra::esoterica::ropes_are_instances};
use std::cell::Cell;
use std::{cell::RefCell, rc::Rc};

type Position = (usize, u32);

// A detached reader can finish rendering after the editor has left the tree.
// Capture the display map now and reject the result if the source or caret moved.
pub(crate) struct EditorTop {
    source: Rope,
    selections: Vec<(std::ops::Range<usize>, bool)>,
    line: usize,
    fraction: u16,
    start: bool,
}

impl EditorTop {
    pub(crate) fn capture(editor: &EditorState) -> Option<Self> {
        if editor.is_composing() || editor.search_session().open {
            return None;
        }
        let start = editor.scroll_y_f64() >= 0.;
        let (byte, fraction) = if start {
            (0, 0)
        } else {
            editor.viewport_block_anchor()?
        };
        let source = editor.text().clone();
        Some(Self {
            line: source.byte_to_line_idx(byte, LineType::LF),
            selections: editor.selections(),
            source,
            fraction,
            start,
        })
    }

    pub(crate) fn enter(
        self,
        editor: &EditorState,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
        scroll: &Viewport,
    ) -> bool {
        if !ropes_are_instances(&self.source, editor.committed_text())
            || editor.is_composing()
            || editor.search_session().open
            || editor.selections() != self.selections
        {
            return false;
        }
        // Never use an embedded note's own row numbers or reopen folded sections.
        let visible = rows.iter().enumerate().rev().find(|(i, row)| {
            row.depth == 0
                && row.source_row as usize <= self.line
                && !hidden.get(*i).copied().unwrap_or(true)
        });
        if !self.start
            && let Some((item, row)) = visible
        {
            let first = row.source_row as usize;
            let last = row.layout.last_source_row.unwrap_or(row.source_row) as usize;
            let fraction = block_fraction(first, last, self.line, self.fraction);
            if fraction > 0. {
                scroll.reveal_first.set(false);
                *scroll.state.borrow_mut() = State::Entering {
                    byte: self.source.line_to_byte_idx(first, LineType::LF),
                    source: self.source,
                    item,
                    fraction,
                };
            } else {
                scroll.scroll_to_top_of_item(item);
            }
        } else {
            scroll.scroll_to_start();
        }
        true
    }
}

fn block_fraction(first: usize, last: usize, line: usize, part: u16) -> f32 {
    if !(first..=last).contains(&line) {
        return 0.;
    }
    ((line - first) as f32 + part.min(9999) as f32 / 10000.) / (last - first + 1) as f32
}

// A rendered child may belong to a nested note. Only the enclosing root
// row is addressable in the owner's editor and survives reloading the layout.
pub(crate) struct Page {
    pub(super) source: Rope,
    pub(super) properties: std::sync::OnceLock<Option<metadata::Fields>>,
    pub(super) yaml: std::sync::OnceLock<Option<metadata::Fields>>,
    roots: Vec<(usize, usize, usize)>,
    serial: u64,
    row_count: usize,
}

impl Page {
    pub(super) fn matches_source(&self, source: &Rope) -> bool {
        ropes_are_instances(&self.source, source)
    }
    pub(crate) fn new(source: &Rope, lines: &[vault::ReadingLine]) -> Rc<Self> {
        Rc::new(Self::build(source, lines))
    }

    pub(crate) fn build(source: &Rope, lines: &[vault::ReadingLine]) -> Self {
        let last = source.byte_to_line_idx(source.len(), LineType::LF);
        let roots = lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| {
                let row = l.source_row as usize;
                (l.depth == 0 && row <= last).then_some((
                    i,
                    row,
                    l.layout.last_source_row.unwrap_or(l.source_row) as usize,
                ))
            })
            .collect();
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            serial: NEXT.fetch_add(1, Ordering::Relaxed),
            row_count: lines.len(),
            source: source.clone(),
            properties: Default::default(),
            yaml: Default::default(),
            roots,
        }
    }

    fn item(&self, byte: usize) -> Option<usize> {
        if byte >= self.source.len() || !self.source.is_char_boundary(byte) {
            return None;
        }
        let row = self.source.byte_to_line_idx(byte, LineType::LF);
        self.roots
            .iter()
            .find(|(_, first, last)| (*first..=*last).contains(&row))
            .map(|(i, _, _)| *i)
    }
}

pub(crate) fn remap(position: Option<Position>, before: &Rope, after: &Rope) -> Option<Position> {
    let (at, clipped) = position?;
    if ropes_are_instances(before, after) || before == after {
        return position;
    }
    let (at, _) = reload::remap_view(
        &before.to_string(),
        &after.to_string(),
        &mut vec![],
        Some((at, 0)),
    )?;
    Some((at, clipped))
}

#[derive(Default)]
enum State {
    #[default]
    Empty,
    Painted(Rc<Page>),
    Restored(Rope, Position),
    Entering {
        source: Rope,
        byte: usize,
        item: usize,
        fraction: f32,
    },
}

#[derive(Clone, Copy)]
struct TextAnchor {
    page: u64,
    row: usize,
    text: (usize, f32),
    offset: Pixels,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Typography {
    size: u8,
    line_height_bits: Option<u32>,
    heading_metrics: [(Option<u32>, Option<u32>, Option<bool>); 6],
    body: &'static str,
    code: &'static str,
    interface: &'static str,
}

impl Typography {
    fn current(appearance: &vault::Appearance) -> Self {
        Self {
            size: appearance.font,
            line_height_bits: appearance.note_line_height().map(f32::to_bits),
            heading_metrics: std::array::from_fn(|i| {
                let style = appearance.theme_colors.tasks(appearance.light);
                (
                    style
                        .heading_size(i + 1, f32::from(appearance.font))
                        .map(f32::to_bits),
                    style.heading_weight(i + 1).map(f32::to_bits),
                    style.heading_italic(i + 1),
                )
            }),
            body: crate::fonts::note(appearance.mono),
            code: crate::fonts::mono(),
            interface: crate::fonts::ui(),
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct Viewport {
    pub(super) folds: Rc<RefCell<super::folds::Folds>>,
    pub(super) typography: Rc<Cell<Option<Typography>>>,
    painted_offset: Rc<Cell<Pixels>>,
    stable: Rc<Cell<Option<TextAnchor>>>,
    handle: ScrollHandle,
    pub(super) properties: metadata::State,
    pub(super) yaml: metadata::State,
    pub(super) header_height: Rc<std::cell::Cell<Pixels>>,
    reveal_first: Rc<std::cell::Cell<bool>>,
    state: Rc<RefCell<State>>,
}
impl std::ops::Deref for Viewport {
    type Target = ScrollHandle;
    fn deref(&self) -> &ScrollHandle {
        &self.handle
    }
}

impl Viewport {
    pub(crate) fn restore(&self, view: &vault::View, text: &Rope) {
        self.queue_folds(view);
        self.reveal_first.set(false);
        self.set_offset(point(px(0.), px(view.reading_y.min(0) as f32)));
        *self.state.borrow_mut() = match view.reading_anchor {
            Some(pos) if pos.0 < text.len() && text.is_char_boundary(pos.0) => {
                State::Restored(text.clone(), pos)
            }
            _ => State::Empty,
        };
    }

    pub(crate) fn scroll_to_top_of_item(&self, item: usize) {
        *self.state.borrow_mut() = State::Empty;
        self.reveal_first.set(item == 0);
        self.handle.scroll_to_top_of_item(item);
    }

    pub(crate) fn scroll_to_start(&self) {
        *self.state.borrow_mut() = State::Empty;
        self.reveal_first.set(false);
        self.handle.scroll_to_top_of_item(0);
    }

    pub(crate) fn at_body_row(&self) -> Option<usize> {
        let (index, dy) = self.logical_scroll_top();
        let header = if index == 0 {
            self.header_height.get()
        } else {
            px(0.)
        };
        ((dy + header).abs() <= px(0.5)).then_some(index)
    }

    pub(crate) fn capture(&self, text: &Rope) -> Option<Position> {
        let state = self.state.borrow();
        let page = match &*state {
            State::Empty => return None,
            State::Entering { source, byte, .. } => return remap(Some((*byte, 0)), source, text),
            State::Restored(rope, pos) => return remap(Some(*pos), rope, text),
            State::Painted(page) => page,
        };
        if self.offset().y >= px(0.) {
            return None;
        }
        let top = self.bounds().top() - self.offset().y;
        let mut i = self.top_item();
        // A collapsed callout can have several zero-height children at this edge.
        while self.bounds_for_item(i)?.bottom() <= top {
            i += 1;
        }
        let n = page.roots.partition_point(|(index, _, _)| *index <= i);
        let (index, row, _) = page.roots[n.checked_sub(1)?];
        let offset = page.source.line_to_byte_idx(row, LineType::LF);
        let clipped = f32::from(top - self.bounds_for_item(index)?.top()).round() as u32;
        remap(Some((offset, clipped)), &page.source, text)
    }

    pub(crate) fn painted_source(&self) -> Option<Rope> {
        match &*self.state.borrow() {
            State::Painted(page) => Some(page.source.clone()),
            _ => None,
        }
    }

    pub(crate) fn sync_anchor(&self) -> Option<(usize, u16)> {
        let state = self.state.borrow();
        let State::Painted(page) = &*state else {
            return None;
        };
        if self.offset().y >= px(0.) {
            return Some((0, 0));
        }
        let (item, _) = self.rendered_top(page)?;
        let end = page.roots.partition_point(|(index, _, _)| *index <= item);
        let (root, first, last) = page.roots[end.checked_sub(1)?];
        let byte = page.source.line_to_byte_idx(first, LineType::LF);
        if root != item {
            // Children belong to a different file. Keep the enclosing embed.
            return Some((byte, 0));
        }
        let (top, height) = self.body_bounds(root)?;
        let clipped = f32::from(self.bounds().top() - self.offset().y - top);
        if clipped < 0. {
            return Some((0, 0));
        }
        let last = last
            .min(
                page.source
                    .byte_to_line_idx(page.source.len(), LineType::LF),
            )
            .max(first);
        let scaled = (clipped / f32::from(height)) * (last - first + 1) as f32;
        let delta = (scaled.floor() as usize).min(last - first);
        let fraction = ((scaled - delta as f32) * 10000.).round().clamp(0., 9999.) as u16;
        Some((
            page.source.line_to_byte_idx(first + delta, LineType::LF),
            fraction,
        ))
    }

    pub(crate) fn follow_anchor(&self, (byte, fraction): (usize, u16)) -> bool {
        let state = self.state.borrow();
        let State::Painted(page) = &*state else {
            return false;
        };
        if byte > page.source.len() || !page.source.is_char_boundary(byte) {
            return false;
        }
        let row = page.source.byte_to_line_idx(byte, LineType::LF);
        let y = if byte == 0 && fraction == 0 {
            px(0.)
        } else {
            // Omitted source lines (frontmatter, folded blocks) follow the nearest
            // preceding visible root. Nested notes never use the parent's row numbers.
            let end = page.roots.partition_point(|(_, source, _)| *source <= row);
            let visible = page.roots[..end]
                .iter()
                .rev()
                .find_map(|&(item, source, last)| {
                    self.body_y(item, block_fraction(source, last, row, fraction))
                });
            visible.unwrap_or(px(0.))
        };
        let mut offset = self.offset();
        let y = y.clamp(-self.max_offset().y, px(0.));
        if (offset.y - y).abs() <= px(0.5) {
            return false;
        }
        offset.y = y;
        self.set_offset(offset);
        true
    }

    // Unlike the persisted source anchor, this position is valid only for
    // this rendering. It can address children of an embedded note directly.
    fn rendered_top(&self, page: &Page) -> Option<(usize, f32)> {
        if self.bounds().size.height <= px(0.) {
            return None;
        }
        let edge = self.bounds().top() - self.offset().y;
        let mut row = self.top_item();
        while row < page.row_count {
            let item = self.bounds_for_item(row)?;
            if item.size.height > px(0.) && item.bottom() > edge {
                let fraction = f32::from(edge - item.top()) / f32::from(item.size.height);
                return Some((row, fraction.clamp(0., 1.)));
            }
            row += 1;
        }
        None
    }

    fn body_bounds(&self, row: usize) -> Option<(Pixels, Pixels)> {
        let item = self.bounds_for_item(row)?;
        let header = if row == 0 {
            self.header_height.get()
        } else {
            px(0.)
        };
        (item.size.height > header).then_some((item.top() + header, item.size.height - header))
    }

    fn body_y(&self, row: usize, fraction: f32) -> Option<Pixels> {
        let (top, height) = self.body_bounds(row)?;
        Some((self.bounds().top() - top - height * fraction).clamp(-self.max_offset().y, px(0.)))
    }

    fn rendered_y(&self, row: usize, fraction: f32) -> Option<Pixels> {
        let item = self.bounds_for_item(row)?;
        if item.size.height <= px(0.) || self.bounds().size.height <= px(0.) {
            return None;
        }
        Some(
            (self.bounds().top() - item.top() - item.size.height * fraction)
                .clamp(-self.max_offset().y, px(0.)),
        )
    }

    pub(crate) fn displays(&self, map: &Option<Rc<Page>>, appearance: &vault::Appearance) -> bool {
        self.typography.get() == Some(Typography::current(appearance))
            && matches!((&*self.state.borrow(), map), (State::Painted(current), Some(expected))
            if Rc::ptr_eq(current, expected))
    }

    fn text_anchor(&self, layouts: &Layouts, page: &Page, row: usize) -> Option<(usize, f32)> {
        // Keep the original byte across a sequence of resize events. Choosing
        // the start of each newly wrapped line would drift toward the beginning.
        if let Some(saved) = self.stable.get()
            && saved.page == page.serial
            && saved.row == row
            && saved.offset == self.offset().y
            && self
                .text_y(layouts, row, saved.text)
                .is_some_and(|y| (y - saved.offset).abs() <= px(0.5))
        {
            return Some(saved.text);
        }
        let edge = self.bounds().top() + self.painted_offset.get() - self.offset().y;
        layouts.anchor(row, edge)
    }

    fn text_y(&self, layouts: &Layouts, row: usize, text: (usize, f32)) -> Option<Pixels> {
        let line = layouts.anchor_y(row, text)?;
        Some(self.painted_offset.get() + self.bounds().top() - line)
    }

    pub(crate) fn reading_position(&self, layouts: &Layouts) -> Option<serde_json::Value> {
        let state = self.state.borrow();
        let State::Painted(page) = &*state else {
            return None;
        };
        let (row, fraction) = self.rendered_top(page)?;
        let mut position =
            serde_json::json!({"page":page.serial.to_string(),"row":row,"fraction":fraction});
        if let Some((byte, clip)) = self.text_anchor(layouts, page, row) {
            position["text"] = serde_json::json!({"byte":byte, "clip":clip});
        }
        Some(position)
    }

    pub(crate) fn scroll_position(
        &self,
        position: &serde_json::Value,
        layouts: &Layouts,
        rows: &[vault::ReadingLine],
    ) -> Result<(), &'static str> {
        let state = self.state.borrow();
        let State::Painted(page) = &*state else {
            return Err("Wait for reading layout");
        };
        if position["page"] != page.serial {
            return Err("Reading page changed. Refresh desktop_reading_selection");
        }
        let row = position["row"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n < page.row_count)
            .ok_or("Unknown reading row")?;
        let fraction = position["fraction"]
            .as_f64()
            .filter(|v| (0.0..=1.0).contains(v))
            .ok_or("Expected a row fraction between zero and one")?;
        let y = self
            .rendered_y(row, fraction as f32)
            .ok_or("Reading row hidden or not measured")?;
        let mut target = y;
        let mut stable = None;
        if let Some(text) = position.get("text") {
            let byte = text["byte"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|&n| {
                    rows.get(row)
                        .is_some_and(|line| line.text.is_char_boundary(n))
                })
                .ok_or("Expected a UTF-8 byte in the rendered row")?;
            let clip = text["clip"]
                .as_f64()
                .filter(|v| (0.0..=1.0).contains(v))
                .ok_or("Expected a line fraction between zero and one")?;
            let text = (byte, clip as f32);
            target = self
                .text_y(layouts, row, text)
                .ok_or("Text position not measured")?
                .clamp(-self.max_offset().y, px(0.));
            stable = Some(TextAnchor {
                page: page.serial,
                row,
                text,
                offset: target,
            });
        }
        self.stable.set(stable);
        self.set_offset(point(self.offset().x, target));
        Ok(())
    }

    pub(crate) fn attach(
        &self,
        page: Div,
        map: &Option<Rc<Page>>,
        layouts: &Layouts,
        appearance: &vault::Appearance,
    ) -> Div {
        let Some(map) = map.clone() else { return page };
        let typography = Typography::current(appearance);
        let same = matches!(&*self.state.borrow(),State::Painted(old) if Rc::ptr_eq(old,&map));
        if same {
            let previous = self.offset().y;
            let top = (previous < px(0.))
                .then(|| self.rendered_top(&map))
                .flatten();
            let text = top.and_then(|(row, _)| self.text_anchor(layouts, &map, row));
            let width = self.bounds().size.width;
            let viewport = self.clone();
            let layouts = layouts.clone();
            return page.on_children_prepainted(move |_, window, _| {
                let fonts_changed = viewport.typography.replace(Some(typography)) != Some(typography);
                viewport.painted_offset.set(viewport.offset().y);
                if viewport.stable.get().is_some_and(|a| a.offset != viewport.offset().y) {
                    viewport.stable.set(None);
                }
                let Some((row, fraction)) = top else { return };
                if (!fonts_changed && viewport.bounds().size.width == width)
                    || viewport.offset().y != previous.clamp(-viewport.max_offset().y, px(0.))
                    || !matches!(&*viewport.state.borrow(), State::Painted(p) if Rc::ptr_eq(p, &map))
                {
                    return;
                }
                let precise = text.and_then(|text| {
                    let y = viewport.text_y(&layouts, row, text)?.clamp(-viewport.max_offset().y, px(0.));
                    viewport.stable.set(Some(TextAnchor {page: map.serial, row, text, offset: y}));
                    Some(y)
                });
                if let Some(y) = precise.or_else(|| viewport.rendered_y(row, fraction))
                    && (viewport.offset().y - y).abs() > px(0.5)
                {
                    viewport.set_offset(point(viewport.offset().x, y));
                    window.on_next_frame(|w, _| w.refresh());
                }
            });
        }
        let pending = self
            .capture(&map.source)
            .and_then(|(byte, clip)| Some((map.item(byte)?, clip)));
        let viewport = self.clone();
        let previous = self.offset().y;
        page.on_children_prepainted(move |_, window, _| {
            viewport.typography.set(Some(typography));
            viewport.painted_offset.set(viewport.offset().y);
            viewport.stable.set(None);
            let previous_state = viewport.state.replace(State::Painted(map.clone()));
            if let State::Entering {
                source,
                item,
                fraction,
                ..
            } = previous_state
            {
                let min = -viewport.max_offset().y;
                if (map.matches_source(&source) || map.source == source)
                    && viewport.offset().y == previous.clamp(min, px(0.))
                    && let Some(y) = viewport.body_y(item, fraction)
                {
                    viewport.set_offset(point(viewport.offset().x, y));
                    window.on_next_frame(|w, _| w.refresh());
                }
                return;
            }
            // The first measured child contains the properties header and the
            // first document row. Explicit row jumps should reveal the latter.
            if viewport.reveal_first.replace(false) {
                let height = viewport.header_height.get();
                if height > px(0.) && viewport.offset().y.abs() <= px(0.5) {
                    let mut offset = viewport.offset();
                    offset.y = -height.min(viewport.max_offset().y);
                    viewport.set_offset(offset);
                    window.on_next_frame(|w, _| w.refresh());
                }
                return;
            }
            let Some((index, clip)) = pending else { return };
            let Some(bounds) = viewport.bounds_for_item(index) else {
                return;
            };
            let mut offset = viewport.offset();
            let min = -viewport.max_offset().y;
            // Do not undo a wheel gesture or explicit navigation in this frame.
            if offset.y != previous.clamp(min, px(0.)) || bounds.size.height <= px(0.) {
                return;
            }
            let y = (viewport.bounds().top() - bounds.top() - px(clip as f32)).clamp(min, px(0.));
            if (offset.y - y).abs() > px(0.5) {
                offset.y = y;
                viewport.set_offset(offset);
                window.on_next_frame(|w, _| w.refresh());
            }
        })
    }
}
