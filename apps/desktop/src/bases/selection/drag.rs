use super::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};
use std::time::Instant;

#[derive(Default)]
pub(super) struct Geometry {
    // Coordinates without the grid scroll offset. Headers, folded rows and
    // summary lines never register as data cells.
    idle: Option<WeakEntity<Sweep>>,
    edge: Option<(bool, f32)>,
    rows: BTreeMap<usize, (Pixels, Pixels)>,
    columns: Vec<(Pixels, Pixels)>,
}

impl Geometry {
    pub(super) fn record(
        &mut self,
        row: usize,
        children: &[Bounds<Pixels>],
        offset: Point<Pixels>,
    ) {
        let Some(first) = children.first() else {
            return;
        };
        self.rows
            .insert(row, (first.top() - offset.y, first.bottom() - offset.y));
        self.columns.clear();
        self.columns.extend(
            children
                .iter()
                .map(|b| (b.left() - offset.x, b.right() - offset.x)),
        );
    }

    fn hit(&self, p: Point<Pixels>) -> Option<Cell> {
        let distance = |x: Pixels, (lo, hi): (Pixels, Pixels)| (lo - x).max(x - hi).max(px(0.));
        let row = self
            .rows
            .iter()
            .min_by_key(|(_, bounds)| distance(p.y, **bounds))?
            .0;
        let col = self
            .columns
            .iter()
            .enumerate()
            .min_by_key(|(_, bounds)| distance(p.x, **bounds))?
            .0;
        Some((*row, col))
    }
}

#[derive(Clone)]
pub(super) struct Sweep {
    owner: WeakEntity<Desk>,
    at: Location,
    generation: std::sync::Weak<()>,
    geometry: Weak<RefCell<Geometry>>,
    origin: Cell,
}

impl Render for Sweep {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Sweep {
    pub(super) fn new(
        view: &View,
        selection: &Selection,
        at: Location,
        origin: Cell,
        cx: &Context<Desk>,
    ) -> Self {
        Self {
            owner: cx.weak_entity(),
            at,
            generation: Arc::downgrade(&view.generation),
            geometry: Rc::downgrade(&selection.geometry),
            origin,
        }
    }

    pub(super) fn start(&self, w: &mut Window, cx: &mut App) -> Entity<Self> {
        let preview = cx.new(|_| self.clone());
        let started = self
            .owner
            .update(cx, |desk, cx| {
                self.advance(desk, w, cx, Some(w.modifiers().shift), 0.)
            })
            .unwrap_or(false);
        if started && let Some(layout) = self.geometry.upgrade() {
            layout.borrow_mut().idle = None;
            Self::tick(preview.downgrade(), Instant::now(), w);
        }
        preview
    }

    pub(super) fn matches(&self, at: Location, layout: &Weak<RefCell<Geometry>>) -> bool {
        self.at == at && self.geometry.ptr_eq(layout)
    }

    pub(super) fn resume(&self, w: &Window) {
        if let Some(layout) = self.geometry.upgrade()
            && let Some(preview) = layout.borrow_mut().idle.take()
        {
            Self::tick(preview, Instant::now(), w);
        }
    }

    fn tick(preview: WeakEntity<Self>, last: Instant, w: &Window) {
        w.on_next_frame(move |w, cx| {
            if !cx.has_active_drag() || !w.is_window_active() {
                return;
            }
            let Some(active) = preview.upgrade() else {
                return;
            };
            let sweep = active.read(cx).clone();
            let now = Instant::now();
            let dt = now.duration_since(last).as_secs_f32().min(0.05);
            if sweep
                .owner
                .update(cx, |desk, cx| sweep.advance(desk, w, cx, None, dt))
                .unwrap_or(false)
            {
                Self::tick(preview, now, w)
            } else if let Some(layout) = sweep.geometry.upgrade() {
                // Keep no live frame loop when the pointer is stationary away
                // from an edge or the grid has reached its scroll limit.
                layout.borrow_mut().idle = Some(preview);
            }
        });
    }

    pub(super) fn finish(
        &self,
        desk: &mut Desk,
        at: Location,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        if self.at == at && self.owner.entity_id() == cx.entity_id() {
            self.advance(desk, w, cx, None, 0.);
        }
    }

    fn advance(
        &self,
        desk: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
        start: Option<bool>,
        dt: f32,
    ) -> bool {
        let Some(view) = desk.panel_mut(self.at, &self.generation) else {
            return false;
        };
        if !self.generation.ptr_eq(&Arc::downgrade(&view.generation))
            || view.source
            || !view.mcp_idle()
            || view.checking
        {
            return false;
        }
        let Some(s) = view.selection.as_mut() else {
            return false;
        };
        if !self.geometry.ptr_eq(&Rc::downgrade(&s.geometry)) {
            return false;
        }
        if let Some(shift) = start {
            s.statistics = None;
            if !shift {
                s.anchor = self.origin
            }
            s.geometry.borrow_mut().edge = None;
            s.head = self.origin;
            s.cursor = s.head;
            s.focus.focus(w, cx);
            s.reveal.set(false);
            cx.notify();
        } else if !s.focus.is_focused(w) {
            return false;
        }
        let bounds = view.scroll.bounds();
        let pointer = w.mouse_position();
        if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
            return false;
        }
        let point_in_grid = point(
            pointer.x.clamp(bounds.left(), bounds.right()),
            pointer.y.clamp(bounds.top(), bounds.bottom()),
        );
        let velocity = |x: Pixels, extent: Pixels| {
            px(crate::drag_scroll::edge_speed(x.into(), extent.into()) * dt)
        };
        let offset = view.scroll.offset();
        let max = view.scroll.max_offset();
        let next = point(
            (offset.x + velocity(point_in_grid.x - bounds.left(), bounds.size.width))
                .clamp(-max.x, px(0.)),
            (offset.y + velocity(point_in_grid.y - bounds.top(), bounds.size.height))
                .clamp(-max.y, px(0.)),
        );
        if offset != next {
            view.scroll.set_offset(next);
            w.refresh();
        }
        if let Some(head) = s.geometry.borrow().hit(point_in_grid - next)
            && head != s.head
        {
            s.statistics = None;
            s.head = head;
            s.cursor = head;
            cx.notify();
        }
        // A brief dwell separates reaching the last visible row from
        // deliberately carrying the selection across a page boundary.
        let margin = px(14.).min(bounds.size.height * 0.2);
        let direction = if pointer.x < bounds.left() - px(32.)
            || pointer.x > bounds.right() + px(32.)
            || dt == 0.
        {
            None
        } else if pointer.y >= bounds.bottom() - margin && next.y == -max.y {
            Some(true)
        } else if pointer.y <= bounds.top() + margin && next.y == px(0.) {
            Some(false)
        } else {
            None
        };
        let destination = direction.and_then(|forward| {
            s.visible
                .adjacent(s.head.0, forward)
                .map(|row| (row, forward))
        });
        if let Some((row, forward)) = destination {
            let mut geometry = s.geometry.borrow_mut();
            let elapsed = geometry
                .edge
                .filter(|(dir, _)| *dir == forward)
                .map_or(0., |(_, seconds)| seconds)
                + dt;
            if elapsed < 0.45 {
                geometry.edge = Some((forward, elapsed));
                return true;
            }
            // Keep the drag identity, but discard all positions from the old layout.
            *geometry = Geometry::default();
            drop(geometry);
            s.statistics = None;
            s.head.0 = row;
            s.cursor = s.head;
            let selected = view.selection.take();
            view.move_page(row / PAGE * PAGE);
            view.selection = selected;
            view.scroll.set_offset(point(next.x, px(0.)));
            if !forward {
                view.scroll.scroll_to_bottom()
            }
            cx.notify();
            return true;
        }
        s.geometry.borrow_mut().edge = None;
        start.is_some() || next != offset
    }
}
