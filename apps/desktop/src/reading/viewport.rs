use super::*;
use gpui_component::input::Rope;
use ropey::{LineType, extra::esoterica::ropes_are_instances};
use std::{cell::RefCell, rc::Rc};

type Position = (usize, u32);

// A rendered child may belong to a nested note. Only the enclosing root
// row is addressable in the owner's editor and survives reloading the layout.
pub(crate) struct Page {
    source: Rope,
    roots: Vec<(usize, usize, usize)>,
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
        Self {
            source: source.clone(),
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
}

#[derive(Clone, Default)]
pub(crate) struct Viewport {
    handle: ScrollHandle,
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
        self.handle.scroll_to_top_of_item(item);
    }

    pub(crate) fn capture(&self, text: &Rope) -> Option<Position> {
        let state = self.state.borrow();
        let page = match &*state {
            State::Empty => return None,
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
        let (byte, clipped) = self.capture(&page.source)?;
        let height = f32::from(self.bounds_for_item(page.item(byte)?)?.size.height);
        if height <= 0. {
            return None;
        }
        Some((byte, ((clipped as f32 / height) * 10000.).min(9999.) as u16))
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
                    let b = self.bounds_for_item(item)?;
                    (b.size.height > px(0.)).then_some((source..=last, b))
                });
            visible.map_or(px(0.), |(source, bounds)| {
                let part = if source.contains(&row) {
                    fraction as f32 / 10000.
                } else {
                    0.
                };
                self.bounds().top() - bounds.top() - bounds.size.height * part
            })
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

    pub(crate) fn attach(&self, page: Div, map: &Option<Rc<Page>>) -> Div {
        let Some(map) = map.clone() else { return page };
        let same = matches!(&*self.state.borrow(),State::Painted(old) if Rc::ptr_eq(old,&map));
        if same {
            return page;
        }
        let pending = self
            .capture(&map.source)
            .and_then(|(byte, clip)| Some((map.item(byte)?, clip)));
        let viewport = self.clone();
        let previous = self.offset().y;
        page.on_children_prepainted(move |_, window, _| {
            *viewport.state.borrow_mut() = State::Painted(map.clone());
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
