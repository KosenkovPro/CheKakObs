use super::*;
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub(crate) enum ResultsScroll<'a> {
    Main(&'a ScrollHandle),
    Window(&'a ListState),
}

pub(crate) enum Movement {
    Pixels(f32),
    Row(usize),
}

impl ResultsScroll<'_> {
    pub fn apply(self, movement: Movement) {
        match (self, movement) {
            (Self::Main(scroll), Movement::Pixels(y)) => scroll.set_offset(point(px(0.), -px(y))),
            (Self::Window(scroll), Movement::Pixels(y)) => {
                scroll.set_offset_from_scrollbar(point(px(0.), -px(y)))
            }
            (Self::Main(scroll), Movement::Row(i)) => scroll.scroll_to_top_of_item(i),
            (Self::Window(scroll), Movement::Row(i)) => scroll.scroll_to(ListOffset {
                item_ix: i,
                offset_in_item: px(0.),
            }),
        }
    }

    fn bounds(self, row: usize) -> Option<Bounds<Pixels>> {
        match self {
            Self::Main(s) => {
                let mut b = s.bounds_for_item(row)?;
                b.origin.y += s.offset().y;
                Some(b)
            }
            Self::Window(s) => s.bounds_for_item(row),
        }
    }
}

// Physical rows include the heading above each expanded group. Keyboard choices
// skip those headings. Measure actual layout, since long excerpts wrap.
pub(crate) struct Viewport {
    pub headers: Vec<usize>,
    pub first_choices: Vec<usize>,
    count: usize,
    range: Option<[usize; 2]>,
    clipped: [f32; 2],
    offset: f32,
    pub max: f32,
    width: f32,
    height: f32,
    estimated: bool,
}

impl Viewport {
    pub fn measure(
        scroll: ResultsScroll<'_>,
        results: &vault::Results,
        closed: &dyn Fn(&str) -> bool,
    ) -> Self {
        let mut count = 0;
        let mut choices = 0;
        let mut first_choices = Vec::with_capacity(results.groups.len());
        let headers = results
            .groups
            .iter()
            .map(|g| {
                let header = count;
                let folded = closed(&g.path);
                first_choices.push(choices);
                choices += super::navigation::group_rows(g, folded);
                count += 1 + if folded { 0 } else { g.lines.len() };
                header
            })
            .collect();
        let (bounds, offset, max, start) = match scroll {
            ResultsScroll::Main(s) => (s.bounds(), -s.offset().y, s.max_offset().y, s.top_item()),
            ResultsScroll::Window(s) => (
                s.viewport_bounds(),
                -s.scroll_px_offset_for_scrollbar().y,
                s.max_offset_for_scrollbar().y,
                s.logical_scroll_top().item_ix,
            ),
        };
        let mut range = None;
        let mut clipped = [0.; 2];
        // Layout may still describe the page before a fold or reload.
        let current = count > 0
            && match scroll {
                ResultsScroll::Main(s) => {
                    s.bounds_for_item(count - 1).is_some() && s.bounds_for_item(count).is_none()
                }
                ResultsScroll::Window(s) => s.item_count() == count,
            };
        if current && bounds.size.height > px(0.) && bounds.size.width > px(0.) {
            for i in start..count {
                let Some(b) = scroll.bounds(i) else { break };
                if b.top() >= bounds.bottom() {
                    break;
                }
                if b.bottom() > bounds.top() && b.size.height > px(0.) {
                    if range.is_none() {
                        clipped[0] = f32::from(bounds.top() - b.top()).max(0.);
                    }
                    clipped[1] = f32::from(b.bottom() - bounds.bottom()).max(0.);
                    range.get_or_insert([i, i])[1] = i;
                }
            }
        }
        Self {
            headers,
            first_choices,
            count,
            range,
            clipped,
            offset: if current { offset.into() } else { 0. },
            max: if current { f32::from(max).max(0.) } else { 0. },
            width: bounds.size.width.into(),
            height: bounds.size.height.into(),
            estimated: matches!(scroll, ResultsScroll::Window(_)),
        }
    }

    pub fn contains(&self, row: usize) -> Option<bool> {
        self.range.map(|[start, end]| (start..=end).contains(&row))
    }

    pub fn visible_rows(&self) -> std::ops::Range<usize> {
        self.range.map_or(0..0, |[start, end]| start..end + 1)
    }

    pub fn group(&self, row: usize) -> usize {
        self.headers.partition_point(|start| *start <= row) - 1
    }

    fn address(&self, results: &vault::Results, row: usize) -> Value {
        let group = self.group(row);
        let g = &results.groups[group];
        let hit = (row - self.headers[group])
            .checked_sub(1)
            .map(|i| g.line_offset + i);
        json!({"row":row,"path":g.path,"hit":hit})
    }

    pub fn measured(&self) -> bool {
        self.range.is_some()
    }

    pub fn describe(&self, results: &vault::Results) -> Value {
        json!({
            "rowCount":self.count, "widthPx":self.width,"heightPx":self.height,
            "clippedTopPx":self.clipped[0], "clippedBottomPx":self.clipped[1],
            "scrollY":self.offset, "maxScrollY":self.max,"estimated":self.estimated,
            "first":self.range.map(|r| self.address(results,r[0])),
            "last":self.range.map(|r| self.address(results,r[1]))
        })
    }
}

use std::{cell::Cell, rc::Rc};

impl ResultsScroll<'_> {
    pub fn snapshot(
        self,
        results: &vault::Results,
        closed: &dyn Fn(&str) -> bool,
    ) -> Option<vault::SearchViewport> {
        if results.error.is_some() {
            return None;
        }
        let view = Viewport::measure(self, results, closed);
        let row = view.visible_rows().next()?;
        let i = view.group(row);
        let group = &results.groups[i];
        let heading = view.headers[i] == row;
        // A heading also remembers which excerpt page was displayed below it.
        let hit = if heading {
            group.lines.first()
        } else {
            group.lines.get(row - view.headers[i] - 1)
        };
        Some(vault::SearchViewport {
            position: vault::SearchPosition::new(&group.path, hit),
            heading,
            inset: view.clipped[0]
                .round()
                .min(vault::OutlineState::MAX_SCROLL as f32) as u32,
        })
    }
}

// Keep the hint through asynchronous partial results, redirects and snapshots
// before first paint. Only a complete page can bind it to a physical row.
#[derive(Default)]
pub(crate) struct Restore {
    saved: Option<vault::SearchViewport>,
    row: Option<usize>,
    pending: Rc<Cell<bool>>,
}

impl Drop for Restore {
    fn drop(&mut self) {
        self.pending.set(false);
    }
}

impl Restore {
    pub fn new(saved: Option<vault::SearchViewport>) -> Self {
        Self {
            pending: Rc::new(Cell::new(saved.is_some())),
            saved,
            row: None,
        }
    }

    pub fn saved(&self) -> Option<vault::SearchViewport> {
        self.saved.as_ref().filter(|_| self.pending.get()).cloned()
    }

    pub fn resolve(
        &mut self,
        results: &vault::Results,
        closed: impl Fn(&str) -> bool,
    ) -> Option<usize> {
        let mut saved = self.saved()?;
        self.pending.set(false);
        let mut row = 0;
        for g in &results.groups {
            let folded = closed(&g.path);
            if g.path == saved.position.path() {
                if !saved.heading && !folded {
                    let hit = saved.position.resolve(results)?.1?;
                    row += 1 + g.lines.iter().position(|h| h.same_location(&hit))?;
                } else if !saved.heading {
                    saved.inset = 0;
                }
                self.saved = Some(saved);
                self.row = Some(row);
                self.pending = Rc::new(Cell::new(true));
                return Some(row);
            }
            row += 1 + if folded { 0 } else { g.lines.len() };
        }
        None
    }

    fn target(&self) -> Option<(usize, f32)> {
        if !self.pending.get() {
            return None;
        }
        Some((self.row?, self.saved.as_ref()?.inset as f32))
    }

    pub fn main(&self, list: Div, scroll: &ScrollHandle) -> Div {
        let Some((row, inset)) = self.target() else {
            return list;
        };
        let scroll = scroll.clone();
        let pending = self.pending.clone();
        list.on_children_prepainted(move |_, w, _| {
            let Some(b) = scroll.bounds_for_item(row) else {
                return;
            };
            let bounds = scroll.bounds();
            if bounds.size.height <= px(0.) || !pending.replace(false) {
                return;
            }
            let dy = px(inset).min((b.size.height - px(1.)).max(px(0.)));
            let y = (b.top() - bounds.top() + dy).clamp(px(0.), scroll.max_offset().y);
            scroll.set_offset(point(px(0.), -y));
            w.request_animation_frame();
        })
    }

    pub fn window(&self, panel: Div, scroll: &ListState) -> Div {
        let Some((row, inset)) = self.target() else {
            return panel;
        };
        let pending = self.pending.clone();
        let scroll = scroll.clone();
        panel.on_children_prepainted(move |_, w, _| {
            if scroll.viewport_bounds().size.height <= px(0.) || !pending.replace(false) {
                return;
            }
            let Some(b) = scroll.bounds_for_item(row) else {
                return;
            };
            let dy = px(inset).min((b.size.height - px(1.)).max(px(0.)));
            scroll.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: dy,
            });
            w.request_animation_frame();
        })
    }
}
