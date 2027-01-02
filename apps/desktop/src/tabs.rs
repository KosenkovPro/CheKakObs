use super::*;
mod captions;
mod curve;
pub(super) use curve::shoulders;
pub(crate) mod overflow;
pub(crate) mod position;
pub(super) use captions::Captions;
use std::{cell::Cell, rc::Rc};

type SpineBounds = Rc<std::cell::RefCell<Vec<(Bounds<Pixels>, usize)>>>;
#[derive(Default)]
pub(super) struct Strip {
    pub scroll: ScrollHandle,
    spines: SpineBounds,
    selected: Cell<Option<(Option<EntityId>, usize)>>,
    gap: Cell<Option<usize>>,
    geometry: Rc<Cell<Option<(Pixels, Pixels, Pixels)>>>,
    moving: drag_scroll::Motion,
    arrows: overflow::Edges,
    restore_position: Rc<Cell<Option<vault::StripPosition>>>,
}

pub(super) fn dragging(w: &Window, cx: &App) -> bool {
    active::<DragTab>(w, cx)
        || active::<empty_tabs::EmptyDrag>(w, cx)
        || active::<file_tabs::Drag>(w, cx)
        || active::<grid::BranchDrag>(w, cx)
}
pub(super) fn active<T: 'static>(w: &Window, cx: &App) -> bool {
    cx.try_global::<DragSession<T>>().is_some_and(|s| {
        s.source.window_id() == w.window_handle().window_id() && s.preview.upgrade().is_some()
    })
}

pub(crate) type QuickTab = Rc<std::cell::RefCell<vault::QuickTab>>;

#[derive(Default)]
pub(super) struct WindowRow {
    pub stacked: bool,
    pub spines: SpineBounds,
    pub stack_view: Rc<Cell<Option<stack::StackView>>>,
    pub stack_wheel: Rc<Cell<Option<(std::time::Instant, f32)>>>,
    pub stack_anchor: Rc<Cell<Option<vault::StripPosition>>>,
    pub graph_editor_id: usize,
    // Session-only. The row survives mirror rebuilds and follows its grid slot.
    pub web: Option<std::rc::Weak<()>>,
    pub graph: Option<EntityId>,
    pub quick_tabs: std::collections::BTreeMap<usize, QuickTab>,
    pub file_pins: std::collections::BTreeSet<String>,
    pub group: Arc<()>,
    pub links: std::collections::BTreeMap<usize, std::rc::Rc<crate::popout::linked::Linked>>,
    pub scroll: ScrollHandle,
    pub slots: vault::EmptySlots,
}

impl WindowRow {
    pub fn drop_boundary(&self, point: Point<Pixels>, count: usize) -> Option<usize> {
        if !self.stacked {
            return boundary(&self.scroll, point, count);
        }
        self.spine_boundary(point, count)
    }

    pub fn spine_boundary(&self, point: Point<Pixels>, count: usize) -> Option<usize> {
        let bounds = self.spines.borrow();
        let (rect, index) = bounds
            .iter()
            .find(|(rect, i)| *i < count && rect.contains(&point))?;
        Some(*index + usize::from(point.x >= rect.center().x))
    }
}

pub(super) fn spine_hint(
    d: Stateful<Div>,
    rects: &SpineBounds,
    accent: Rgba,
    main: bool,
) -> Stateful<Div> {
    fn hint<T: 'static>(
        rects: &SpineBounds,
        accent: Rgba,
    ) -> impl Fn(StyleRefinement, &T, &mut Window, &mut App) -> StyleRefinement + 'static {
        let rects = rects.clone();
        move |style, _, w, _| {
            let point = w.mouse_position();
            let bounds = rects.borrow();
            let Some((rect, _)) = bounds.iter().find(|(rect, _)| rect.contains(&point)) else {
                return style;
            };
            let style = if point.x >= rect.center().x {
                style.border_r_2()
            } else {
                style.border_l_2()
            };
            style.border_color(accent)
        }
    }
    d.group("workspace-tab")
        .drag_over::<DragTab>(hint(rects, accent))
        .drag_over::<empty_tabs::EmptyDrag>(hint(rects, accent))
        .when(main, |d| {
            d.drag_over::<file_tabs::Drag>(hint(rects, accent))
                .drag_over::<grid::BranchDrag>(hint(rects, accent))
        })
}

pub(super) fn track_spines(
    strip: Div,
    rects: SpineBounds,
    indices: Vec<Option<usize>>,
    row: &WindowRow,
) -> Div {
    let measured = rects.clone();
    let view = row.stack_view.clone();
    let anchor = row.stack_anchor.clone();
    let wheel = row.stack_wheel.clone();
    strip
        .on_scroll(move |event: &ScrollEvent, w, cx| {
            let Some(current) = view.get() else { return };
            // The editor is a sibling of the spines. Only intercept its neighbours.
            if event.source != ScrollSource::Pointer
                || event.modifiers.control
                || event.modifiers.platform
                || event.modifiers.alt
                || cx.has_active_drag()
                || !measured
                    .borrow()
                    .iter()
                    .any(|(b, _)| b.contains(&event.position))
            {
                return;
            }
            let steps = stack::wheel_steps(event.delta, &wheel);
            if let Some(next) = current.shift(steps) {
                next.pan(&view, &anchor);
                w.refresh();
            }
        })
        .on_children_prepainted(move |children, _, _| {
            let mut out = rects.borrow_mut();
            out.clear();
            if children.len() == indices.len() {
                out.extend(
                    children
                        .iter()
                        .zip(&indices)
                        .filter_map(|(rect, i)| i.map(|p| (*rect, p))),
                );
            }
        })
}

pub(super) fn boundary(row: &ScrollHandle, p: Point<Pixels>, len: usize) -> Option<usize> {
    if !row.bounds().contains(&p) {
        return None;
    }
    let x = p.x - row.offset().x;
    for i in 0..len {
        if x < row.bounds_for_item(i)?.center().x {
            return Some(i);
        }
    }
    Some(len)
}

pub(crate) type StripViewport = (
    ScrollHandle,
    Option<usize>,
    Option<usize>,
    Option<[bool; 2]>,
);

impl Strip {
    pub fn with_scroll(scroll: ScrollHandle) -> Self {
        Self {
            scroll,
            ..Default::default()
        }
    }

    pub fn select(&self, selected: Option<(Option<EntityId>, usize)>) {
        if self.selected.replace(selected) != selected
            && let Some((_, index)) = selected
        {
            self.scroll.scroll_to_item(index);
        }
    }

    pub(crate) fn viewport(&self) -> StripViewport {
        (
            self.scroll.clone(),
            self.selected.get().map(|(_, i)| i),
            self.gap.get(),
            self.arrows.get(),
        )
    }

    pub fn row(&self, stacked: bool) -> Div {
        let arrows = self.arrows.clone();
        let shown = !stacked && arrows.get().is_some();
        let gutter = if shown { overflow::ARROW } else { 0. };
        let gap = self.gap.get();
        let scroll = self.scroll.clone();
        let geometry = self.geometry.clone();
        let pending = self.restore_position.clone();
        let selected = self.selected.get();
        let moving = self.moving.clone();
        let drag_scroll = self.scroll.clone();
        let blank_scroll = drag_scroll.clone();
        let blank_motion = moving.clone();
        let file_motion = moving.clone();
        let file_scroll = drag_scroll.clone();
        let branch_scroll = drag_scroll.clone();
        let branch_motion = moving.clone();
        div()
            .on_children_prepainted(move |_, w, cx| {
                let count = scroll
                    .children_count()
                    .saturating_sub(usize::from(gap.is_some()));
                overflow::measure(
                    overflow::Direction::Horizontal,
                    &scroll,
                    &arrows,
                    shown,
                    !stacked && count > 1,
                    gap,
                    w,
                );
                let Some((_, index)) = selected else {
                    return;
                };
                let Some(tab) = scroll.bounds_for_item(index) else {
                    return;
                };
                let row = scroll.bounds();
                let metrics = (row.size.width, tab.left() - row.left(), tab.size.width);
                if pending.get().is_some() && row.size.width > px(0.) {
                    if stacked || cx.has_active_drag() {
                        pending.set(None);
                    } else if arrows.get().is_some() != shown {
                        // Wait for the arrow gutters to take their final width.
                        return;
                    } else if let Some(anchor) = pending.take()
                        && position::restore(anchor, &scroll, index, gap)
                    {
                        geometry.set(Some(metrics));
                        w.on_next_frame(|w, _| w.refresh());
                        return;
                    }
                }
                // Recheck after a resize or title change, without undoing manual wheel scrolling.
                if geometry.replace(Some(metrics)) != Some(metrics) && !cx.has_active_drag() {
                    let x = tab.left() + scroll.offset().x;
                    if x < row.left() || x + tab.size.width > row.right() {
                        scroll.scroll_to_item(index);
                        w.request_animation_frame();
                    }
                }
            })
            .on_drag_move::<grid::BranchDrag>(move |event, w, _| {
                if event.bounds.contains(&event.event.position) {
                    branch_motion.start(&branch_scroll, drag_scroll::Axis::Tabs(gutter), w);
                }
            })
            .on_drag_move::<file_tabs::Drag>(move |event, w, _| {
                if event.bounds.contains(&event.event.position) {
                    file_motion.start(&file_scroll, drag_scroll::Axis::Tabs(gutter), w);
                }
            })
            .on_drag_move::<empty_tabs::EmptyDrag>(move |event, w, _| {
                if event.bounds.contains(&event.event.position) {
                    blank_motion.start(&blank_scroll, drag_scroll::Axis::Tabs(gutter), w);
                }
            })
            .on_drag_move::<DragTab>(move |event, w, _| {
                if event.bounds.contains(&event.event.position) {
                    moving.start(&drag_scroll, drag_scroll::Axis::Tabs(gutter), w);
                }
            })
    }
}

#[derive(Clone)]
pub(super) struct DragTab {
    path: String,
    pub(super) editor: EntityId,
    other: bool,
    side: Option<bool>,
}
struct DragSession<T: 'static> {
    preview: WeakEntity<T>,
    desk: WeakEntity<Desk>,
    owner: AnyWindowHandle,
    source: AnyWindowHandle,
}
impl<T: 'static> Global for DragSession<T> {}

impl DragTab {
    pub(super) fn grid_origin(&self, s: &Desk) -> Option<(bool, String)> {
        let side = s.split.as_ref().map(|p| p.state.second_active);
        if self.other && side.is_none() {
            return None;
        }
        (self.side == side
            && s.strip_tabs(self.other)
                .iter()
                .any(|t| t.e.entity_id() == self.editor && t.n.path == self.path))
        .then(|| (self.other, self.path.clone()))
    }
    pub(super) fn detached(t: &Tab) -> Self {
        Self {
            path: t.n.path.clone(),
            editor: t.e.entity_id(),
            other: false,
            side: None,
        }
    }

    pub(super) fn begin(
        &self,
        desk: WeakEntity<Desk>,
        owner: AnyWindowHandle,
        w: &Window,
        cx: &mut App,
    ) -> Entity<Self> {
        begin_drag(self, desk, owner, w, cx)
    }
}
pub(super) fn begin_drag<T: Clone + 'static>(
    drag: &T,
    desk: WeakEntity<Desk>,
    owner: AnyWindowHandle,
    w: &Window,
    cx: &mut App,
) -> Entity<T> {
    let preview = cx.new(|_| drag.clone());
    cx.set_global(DragSession {
        preview: preview.downgrade(),
        desk,
        owner,
        source: w.window_handle(),
    });
    preview
}

mod hit;

pub(super) fn search_outside(event: &MouseUpEvent, w: &mut Window, cx: &mut App) {
    if event.button == MouseButton::Left
        && cx.has_active_drag()
        && active::<popout::WindowSearchDrag>(w, cx)
        && let Some(hit) = hit::at(w, event.position, cx)
    {
        release(hit, w, cx, Desk::transfer_search_cards);
    } else if event.button == MouseButton::Left
        && cx.has_active_drag()
        && active::<search_panel::SearchCards>(w, cx)
        && let Some(hit) = hit::at(w, event.position, cx)
    {
        release(hit, w, cx, Desk::transfer_main_search_cards);
    }
}

pub(super) fn explorer_outside(event: &MouseUpEvent, w: &mut Window, cx: &mut App) {
    if event.button == MouseButton::Left
        && cx.has_active_drag()
        && popout::files_dragging(w, cx)
        && let Some(hit) = hit::at(w, event.position, cx)
    {
        let Some(session) = cx.try_global::<DragSession<popout::ExplorerDrag>>() else {
            return;
        };
        let Some(preview) = session.preview.upgrade() else {
            return;
        };
        let drag = preview.read(cx).clone();
        let desk = session.desk.clone();
        let main = session.owner;
        if drop_text::links::across(
            &desk,
            main,
            hit,
            event.modifiers.alt,
            |d, cx| drag.note_paths(d, w, cx),
            cx,
        ) {
            cx.stop_active_drag(w);
            cx.stop_propagation();
            return;
        }
        release(hit, w, cx, Desk::transfer_explorer);
    }
}

pub(super) fn tree_hit(
    source: &Window,
    position: Point<Pixels>,
    cx: &mut App,
) -> Option<(AnyWindowHandle, Point<Pixels>)> {
    hit::at(source, position, cx)
}

#[cfg(all(test, windows))]
pub(super) fn destination(
    source: &Window,
    position: Point<Pixels>,
    cx: &mut App,
) -> Option<AnyWindowHandle> {
    hit::at(source, position, cx).map(|(target, _)| target)
}

mod tear;
pub(super) fn outside(event: &MouseUpEvent, w: &mut Window, cx: &mut App) {
    if event.button != MouseButton::Left || !cx.has_active_drag() {
        return;
    }
    if !dragging(w, cx) && !active::<file_window::ReturnDrag>(w, cx) {
        return;
    }
    let Some(hit) = hit::at(w, event.position, cx) else {
        if !Bounds::new(point(px(0.), px(0.)), w.viewport_size()).contains(&event.position) {
            tear::outside(event.position, w, cx);
        }
        return;
    };
    if active::<empty_tabs::EmptyDrag>(w, cx) {
        release(hit, w, cx, Desk::transfer_empty)
    } else if active::<grid::BranchDrag>(w, cx) {
        release(hit, w, cx, Desk::send_branch_blank)
    } else if active::<file_window::ReturnDrag>(w, cx) {
        release(hit, w, cx, Desk::transfer_file)
    } else {
        release(hit, w, cx, Desk::transfer_tab)
    }
}
fn release<T: Clone + 'static>(
    (target, screen): hit::Hit,
    w: &mut Window,
    cx: &mut App,
    transfer: impl FnOnce(
        &mut Desk,
        &T,
        AnyWindowHandle,
        AnyWindowHandle,
        Point<Pixels>,
        &mut Window,
        &mut Context<Desk>,
    ) + 'static,
) {
    let Some(session) = cx.try_global::<DragSession<T>>() else {
        return;
    };
    let source = session.source;
    if source.window_id() != w.window_handle().window_id() {
        return;
    }
    let Some(preview) = session.preview.upgrade() else {
        return;
    };
    let drag = preview.read(cx).clone();
    let owner = session.owner;
    let desk = session.desk.clone();
    cx.stop_active_drag(w);
    cx.stop_propagation();
    cx.defer(move |cx| {
        let _ = owner.update(cx, |_, main, cx| {
            let _ = desk.update(cx, |d, cx| {
                transfer(d, &drag, source, target, screen, main, cx)
            });
        });
    });
}

pub(super) struct DropSite {
    pub other: bool,
    pub pos: usize,
    pub notes: usize,
    pub count: usize,
}
impl Desk {
    pub(super) fn main_spine_hint(&self, d: Stateful<Div>, other: bool) -> Stateful<Div> {
        let side = other ^ self.split.as_ref().is_some_and(|p| p.state.second_active);
        spine_hint(d, &self.strips[side as usize].spines, self.accent(), true)
    }

    pub(super) fn local_drop(&self, point: Point<Pixels>) -> Option<DropSite> {
        self.pane_drop(point, false)
    }
    pub(super) fn pane_drop(&self, point: Point<Pixels>, other: bool) -> Option<DropSite> {
        if other && self.split.is_none() {
            return None;
        }
        let side = other ^ self.split.as_ref().is_some_and(|p| p.state.second_active);
        let strip = &self.strips[side as usize];
        let notes = self.strip_tabs(other).len();
        let row = self.pane_row(notes, other);
        let pos = if self.is_stack(other) {
            let bounds = strip.spines.borrow();
            let (rect, position) = bounds.iter().find(|(rect, _)| rect.contains(&point))?;
            // The spacer has no vertical header. Pages occupy a slot but
            // cannot be used as document drop targets.
            let (index, _) = row
                .order
                .iter()
                .enumerate()
                .filter(|&(_, &id)| id != notes)
                .nth(*position)?;
            let id = row.order[index];
            if !row.document(id) && row.file(id).is_none() {
                return None;
            }
            index + usize::from(point.x >= rect.center().x)
        } else {
            boundary(&strip.scroll, point, row.order.len())?
        };
        Some(DropSite {
            other,
            pos,
            notes,
            count: self.blank_order(other).0.len(),
        })
    }
    fn place_returned_note(
        &mut self,
        site: DropSite,
        index: usize,
        path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(from) = self.group_tabs().iter().position(|t| t.n.path == path) else {
            // The editor's placeholder belongs to the opposite group. Resolve
            // both strips before changing either one.
            self.move_note_to_boundary(index, true, false, site.pos, w, cx);
            return;
        };
        let rank = self.position_document(site.notes, site.pos, Some(from));
        let at = self
            .empty_slots
            .place_note(Some(from), rank, site.notes, 0, site.count);
        if let Some(p) = &mut self.split {
            let moved = p.state.current.remove(from);
            p.state.current.insert(at, moved);
        } else {
            let active = self.tabs[self.active].e.entity_id();
            let moved = self.tabs.remove(from);
            self.tabs.insert(at, moved);
            self.active = self
                .tabs
                .iter()
                .position(|t| t.e.entity_id() == active)
                .unwrap();
        }
        self.navigate(path, w, cx);
    }

    pub(super) fn transfer_tab(
        &mut self,
        drag: &DragTab,
        source: AnyWindowHandle,
        target: AnyWindowHandle,
        screen: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_file_edit(cx) {
            return;
        }
        let Some(index) = self
            .tabs
            .iter()
            .position(|t| t.e.entity_id() == drag.editor && t.n.path == drag.path)
        else {
            return;
        };
        let main = w.window_handle().window_id();
        if source.window_id() != main
            && self.tabs[index]
                .popout
                .is_none_or(|h| h.window_id() != source.window_id())
        {
            return;
        }
        if source.window_id() == target.window_id()
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return;
        }
        if target.window_id() == main {
            let at = self.window_drop_at(screen - w.bounds().origin);
            self.return_editor_at(drag.editor, source, at, w, cx);
        } else if self.has_window(target) {
            let Ok(local) = target.update(cx, |_, other, _| screen - other.bounds().origin) else {
                return;
            };
            let count = self.window_tabs(target).len()
                + self
                    .window_blanks
                    .get(&target.window_id())
                    .map_or(0, Vec::len);
            let pos = self
                .window_rows
                .get(&target.window_id())
                .and_then(|row| row.drop_boundary(local, count));
            self.place_window_note(index, target, pos, w, cx);
        }
    }

    pub(super) fn return_editor_at(
        &mut self,
        editor: EntityId,
        source: AnyWindowHandle,
        at: Option<(usize, usize)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.guard_move_note(editor, cx) {
            return false;
        }
        let eligible = |t: &Tab| {
            t.e.entity_id() == editor && t.in_window(source) && !t.opening && t.conflict.is_none()
        };
        let Some(tab) = self.tabs.iter().find(|t| eligible(t)) else {
            return false;
        };
        // Activating a group may restore its mirror. Keep the selection of
        // the detached editor before rotating any panes.
        let path = tab.n.path.clone();
        let Some(view) = tab.moving_view(cx) else {
            return false;
        };
        let search = self.moving_reader_search(tab, &view, cx);
        let selection = self.moving_selection(tab, cx);
        let site = if let Some(at) = at {
            let Some(site) = self.prepare_window_site(at, Some(&path), w, cx) else {
                return false;
            };
            Some(site)
        } else {
            None
        };
        if !self.sync(w, cx) {
            cx.notify();
            return false;
        }
        let Some(index) = self
            .tabs
            .iter()
            .position(|t| eligible(t) && t.n.path == path)
        else {
            return false;
        };
        if site.is_some() && !self.group_tabs().iter().any(|t| t.n.path == path) {
            self.sync_mirror(w, cx);
            if !self
                .capture_split(cx)
                .is_some_and(|state| state.other.iter().any(|v| v.path == path))
            {
                return false;
            }
        }
        self.leaving_window(source, editor);
        let t = &mut self.tabs[index];
        if t.popout_selected {
            let _ = source.update(cx, |_, child, cx| child.blur(cx));
        }
        t.clear_popout();
        t.reading = false;
        if let Some(site) = site {
            self.place_returned_note(site, index, path, w, cx);
        } else {
            self.navigate(path, w, cx);
        }
        if let Some(t) = self.tabs.get_mut(self.active)
            && t.e.entity_id() == editor
        {
            let was_reading = t.reading;
            t.restore_view(&view, cx);
            if was_reading || t.reading {
                self.reload_page(cx);
            }
            self.focus_document(w, cx);
            self.accept_moved_selection(selection);
            self.accept_reader_search(search, w, cx);
        }
        w.activate_window();
        cx.notify();
        self.tabs
            .iter()
            .any(|t| t.e.entity_id() == editor && t.popout.is_none())
    }

    pub(super) fn place_window_note(
        &mut self,
        index: usize,
        target: AnyWindowHandle,
        pos: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drag = DragTab::detached(&self.tabs[index]);
        let ids = self
            .window_tabs(target)
            .iter()
            .map(|t| t.e.entity_id())
            .collect::<Vec<_>>();
        let from = ids.iter().position(|&id| id == drag.editor);
        let count = self
            .window_blanks
            .get(&target.window_id())
            .map_or(0, Vec::len);
        if from.is_some() {
            self.detach_editor(drag.editor, None, w, cx);
        } else {
            self.send_editor(index, target, w, cx);
        }
        if let Some(pos) = pos
            && self.tabs[index]
                .popout
                .is_some_and(|h| h.window_id() == target.window_id())
            && let Some(row) = self.window_rows.get_mut(&target.window_id())
        {
            let at = row.slots.place_note(from, pos, ids.len(), 0, count);
            let before = ids.into_iter().filter(|&id| id != drag.editor).nth(at);
            self.reorder_window(target, drag.editor, before, cx);
        }
    }
}

impl Desk {
    /// Share the available strip width until every horizontal tab reaches
    /// the minimum. The strip handles overflow and drag scrolling after that.
    pub(super) fn tab_warning(&self) -> impl IntoElement {
        let color = rgb(if self.appearance.light {
            0xa54200
        } else {
            0xffbd66
        });
        Self::colored_glyph(Icon::SaveConflict, 16., color)
    }

    pub(super) fn horizontal_tab(
        &self,
        tab: Stateful<Div>,
        active: bool,
        current: bool,
    ) -> Stateful<Div> {
        self.horizontal_tab_with_palette(tab, active, current, self.labels.palette)
    }

    pub(super) fn style_tab<T: Styled>(
        mut tab: T,
        active: bool,
        metrics: vault::theme_colors::TabMetrics,
        outline: u32,
    ) -> T {
        if let Some(size) = metrics.font_size {
            tab = tab.text_size(px(size));
        }
        if let Some(weight) = metrics.font_weight {
            tab = tab.font_weight(FontWeight(weight));
        }
        if let Some(radius) = if active {
            metrics.active_radius
        } else {
            metrics.radius
        } {
            tab = tab.rounded_tl(px(radius)).rounded_tr(px(radius));
        } else {
            tab = tab.rounded_t_md();
        }
        if active && metrics.outline_width > 0. {
            let width = px(metrics.outline_width);
            tab = tab
                .border_t(width)
                .border_l(width)
                .border_r(width)
                .border_color(rgba(outline));
        }
        tab
    }

    pub(super) fn horizontal_tab_with_palette(
        &self,
        tab: Stateful<Div>,
        active: bool,
        current: bool,
        palette: stack::TabPalette,
    ) -> Stateful<Div> {
        let hover = self.chrome_hover();
        let colors = &self.appearance.theme_colors;
        let metrics = colors.tasks(self.appearance.light).tab_metrics();
        let outline = colors
            .get(self.appearance.light, "--tab-outline-color")
            .unwrap_or(palette.divider);
        Self::style_tab(tab, active, metrics, outline)
            .group("workspace-tab")
            .role(Role::Button)
            .flex()
            .items_center()
            .flex_1()
            .flex_basis(px(metrics.width))
            .min_w(px(metrics.min_width))
            .max_w(px(metrics.max_width))
            .mt_1()
            .h(px(36.))
            .gap_1()
            .pl_2()
            .pr_1()
            .whitespace_nowrap()
            .cursor_pointer()
            .text_color(rgba(palette.ink(active, current)))
            .when(active, |d| {
                d.bg(rgba(palette.selected)).when(metrics.curve > 0., |d| {
                    d.child(shoulders(metrics, palette.selected, outline))
                })
            })
            .when(!active, |d| {
                d.border_r_1()
                    .border_color(rgba(palette.divider))
                    .hover(move |d| d.bg(hover).text_color(rgba(palette.highlighted_text)))
            })
    }

    /// Reserve the hit area even while hidden so tab widths and drag targets
    /// stay fixed as the pointer crosses the strip.
    pub(super) fn tab_close_button(
        &self,
        button: Stateful<Div>,
        active: bool,
        detached: bool,
    ) -> Stateful<Div> {
        let lang = self.appearance.language;
        let label = if detached {
            lang.text("Закрыть вкладку в этом окне", "Close tab in this window")
        } else {
            lang.text("Закрыть вкладку", "Close tab")
        };
        button
            .role(Role::Button)
            .aria_label(label)
            .flex_none()
            .size(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .cursor_pointer()
            .when(!active, |d| {
                d.invisible().group_hover("workspace-tab", |d| d.visible())
            })
            .hover(|d| d.bg(rgba(0x98989a44)))
            .child(self.glyph(Icon::Close, 14.))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, w, cx| {
                cx.stop_propagation();
                w.prevent_default();
            })
    }

    pub(super) fn group_close_button(
        &self,
        button: Stateful<Div>,
        row: &WindowRow,
        key: grid::Pick,
        active: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.tab_close_button(button, active, false)
            .on_click(self.tab_close_handler(row, key, cx))
    }
}

impl Render for DragTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .max_w(px(280.))
            .truncate()
            .child(self.path.clone())
    }
}

impl Desk {
    pub(super) fn order_tabs(&mut self, paths: impl IntoIterator<Item = String>) {
        let Some(active) = self.tabs.get(self.active).map(|t| t.e.entity_id()) else {
            return;
        };
        let mut order = std::collections::HashMap::new();
        for (i, path) in paths.into_iter().enumerate() {
            order.entry(path).or_insert(i);
        }
        self.tabs
            .sort_by_key(|t| order.get(&t.n.path).copied().unwrap_or(usize::MAX));
        self.active = self
            .tabs
            .iter()
            .position(|t| t.e.entity_id() == active)
            .unwrap();
    }
    pub(super) fn merge_groups(&mut self, cx: &mut Context<Self>) {
        if self.split.is_none() {
            return;
        }
        if self.tabs.iter().any(|t| t.e.read(cx).is_composing()) {
            self.status = "Завершите ввод перед объединением групп".into();
            return;
        }
        // Capture every mirror before dropping any pane, including the hidden
        // views whose selections may have moved since the last editor event.
        let Some(secondary) = self.capture_split(cx) else {
            self.status = "Не удалось получить позиции второй группы".into();
            return;
        };
        let Some(branches) = self
            .grid
            .branches
            .iter()
            .map(|(_, pane)| self.capture_pane(pane, cx))
            .collect::<Option<Vec<_>>>()
        else {
            self.status = "Не удалось получить позиции дополнительных групп".into();
            return;
        };
        let mut files = self.group_file_slots(false);
        let mut seen_files: std::collections::HashSet<_> =
            files.iter().map(|(path, _)| path.clone()).collect();
        let mut paths = secondary.current.clone();
        let mut seen: std::collections::HashSet<_> = paths.iter().cloned().collect();
        self.empty_slots.retain_notes(paths.len());
        // The active strip's trailing slots become explicit before more notes
        // are appended. Otherwise they would move past all incoming groups.
        for _ in self.empty_slots.tail(paths.len())..self.empty_tabs.len() {
            self.empty_slots.insert(paths.len());
        }
        self.split = None;
        let secondary_row = std::mem::take(&mut self.main_links[1]);
        let rows = std::mem::take(&mut self.grid)
            .branches
            .into_iter()
            .map(|(_, pane)| pane.branch_links);
        for (state, row) in
            std::iter::once((secondary, secondary_row)).chain(branches.into_iter().zip(rows))
        {
            let offset = self.empty_tabs.len();
            self.main_links[0].file_pins.extend(row.file_pins);
            self.main_links[0]
                .quick_tabs
                .extend(row.quick_tabs.into_iter().map(|(i, q)| (i + offset, q)));
            self.main_links[0]
                .links
                .extend(row.links.into_iter().map(|(i, l)| (i + offset, l)));

            // A shared note only survives once. Map each old file boundary
            // to the count of surviving documents before it, including blanks.
            let notes = state.other.len();
            let total = notes + state.empty_tabs.len();
            let mut ranks = Vec::with_capacity(total + 1);
            let mut views = state.other.into_iter();
            for rank in 0..total {
                ranks.push(paths.len() + self.empty_tabs.len());
                if state.empty_slots.logical(rank, notes, 0) >= notes {
                    self.empty_slots.insert(paths.len());
                    self.empty_tabs.push(false);
                } else if let Some(view) = views.next()
                    && seen.insert(view.path.clone())
                    && let Some(t) = self.tabs.iter_mut().find(|t| t.n.path == view.path)
                {
                    paths.push(view.path.clone());
                    t.restore_group_view(view, cx);
                }
            }
            ranks.push(paths.len() + self.empty_tabs.len());
            for (file, rank) in state.file_slots {
                if seen_files.insert(file.clone()) {
                    files.push((file, ranks[rank.min(total)]));
                }
            }
        }
        self.file_slots = files;
        self.empty_slots.retain_notes(paths.len());
        self.order_tabs(paths);
    }
    pub(super) fn group_tabs(&self) -> Vec<&Tab> {
        if let Some(p) = &self.split {
            p.state
                .current
                .iter()
                .filter_map(|path| self.tabs.iter().find(|t| t.n.path == *path))
                .collect()
        } else {
            self.tabs.iter().collect()
        }
    }
    pub(super) fn strip_tabs(&self, other: bool) -> Vec<&Tab> {
        if other {
            self.split
                .as_ref()
                .unwrap()
                .state
                .other
                .iter()
                .filter_map(|v| self.tabs.iter().find(|t| t.n.path == v.path))
                .collect()
        } else {
            self.group_tabs()
        }
    }
    pub(super) fn tab_strip(
        &self,
        other: bool,
        mut area: Option<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let vertical = area.is_some();
        let stacked = self.is_stack(other);
        let side = other ^ self.split.as_ref().is_some_and(|p| p.state.second_active);
        let row = &self.strips[side as usize];
        let tabs = self.strip_tabs(other);
        let files = self.pane_row(tabs.len(), other);
        let owner = &self.main_links[other as usize];
        let page = if other {
            self.peer_web()
        } else {
            self.web.active
        };
        let peer_pages = if other {
            self.group_pages(owner)
        } else {
            Vec::new()
        };
        let graph = self.selected_graph_header(owner, files.order.len() + peer_pages.len());
        let showing_graph = graph.is_some();
        if !vertical {
            // The drop gap is a real scroll child. In a stack it precedes the
            // sole file header, but follows a note or an empty tab.
            let stacked_file = stacked && files.files.iter().any(|(_, active)| *active);
            row.gap.set(if !stacked {
                files.order.iter().position(|&i| i == tabs.len())
            } else if showing_graph || page.is_some() {
                None
            } else {
                Some(usize::from(!stacked_file))
            });
            let selected = if other {
                let state = &self.split.as_ref().unwrap().state;
                if let Some(i) = files.files.iter().position(|(_, active)| *active) {
                    Some((None, tabs.len() + 1 + i))
                } else if let Some(i) = state.empty_tabs.iter().position(|&a| a) {
                    Some((None, files.blank_start() + i))
                } else {
                    tabs.iter()
                        .position(|t| t.n.path == state.selected)
                        .map(|i| (Some(tabs[i].e.entity_id()), if stacked { 0 } else { i }))
                }
            } else if let Some(i) = self.boards.iter().position(|b| b.active) {
                Some((None, tabs.len() + 1 + i))
            } else if let Some(i) = self.bases.iter().position(|b| b.active) {
                Some((None, tabs.len() + 1 + self.boards.len() + i))
            } else if let Some(i) = self.pdf.tabs.iter().position(|p| p.active) {
                Some((
                    None,
                    tabs.len() + 1 + self.boards.len() + self.bases.len() + i,
                ))
            } else if let Some(i) = self.web.active {
                Some((
                    None,
                    tabs.len() + 1 + self.boards.len() + self.bases.len() + self.pdf.tabs.len() + i,
                ))
            } else if let Some(i) = self.empty_index() {
                Some((
                    None,
                    tabs.len()
                        + 1
                        + self.boards.len()
                        + self.bases.len()
                        + self.pdf.tabs.len()
                        + self.web.items.len()
                        + i,
                ))
            } else {
                let path = self.tabs.get(self.active).map(|t| &t.n.path);
                tabs.iter()
                    .position(|t| Some(&t.n.path) == path)
                    .map(|i| (Some(tabs[i].e.entity_id()), if stacked { 0 } else { i }))
            };
            let peer = peer_pages
                .iter()
                .position(|&i| Some(i) == page)
                .map(|pos| (None, if stacked { 0 } else { files.order.len() + pos }));
            row.select(
                graph
                    .map(|(id, i)| (id, if stacked { 0 } else { i }))
                    .or(peer)
                    .or_else(|| {
                        selected.map(|(id, index)| {
                            (
                                id,
                                if stacked {
                                    usize::from(stacked_file)
                                } else {
                                    files
                                        .order
                                        .iter()
                                        .position(|&i| i == index)
                                        .unwrap_or(files.order.len())
                                },
                            )
                        })
                    }),
            );
        }
        let spines = vertical.then(|| self.spines(other));
        let graphs = if vertical {
            self.group_graphs(&owner.group).collect::<Vec<_>>()
        } else {
            vec![]
        };
        let mut strip = if vertical {
            let rects = row.spines.clone();
            let mut indices = vec![];
            for (position, item) in spines.as_ref().unwrap().iter().enumerate() {
                if self.labels.visible(other, position) {
                    indices.push(Some(position));
                    if item.active && !showing_graph {
                        indices.push(None);
                    }
                }
            }
            for (offset, (_, g)) in graphs.iter().enumerate() {
                let position = spines.as_ref().unwrap().len() + offset;
                if self.labels.visible(other, position) {
                    indices.push(Some(position));
                    if self.graph_visible(g.query.entity_id()) {
                        indices.push(None);
                    }
                }
            }
            track_spines(div(), rects, indices, owner)
        } else {
            row.row(stacked)
        }
        .id(match (vertical, other) {
            (true, true) => "other-stack",
            (true, false) => "stack",
            (_, true) => "other-tabs",
            _ => "tabs",
        })
        .flex()
        .capture_any_mouse_up(outside)
        .on_mouse_up_out(MouseButton::Left, outside)
        .flex_1()
        .min_w_0()
        .min_h_0()
        .when(!vertical, |d| {
            d.overflow_x_scroll().track_scroll(&row.scroll)
        })
        .when(vertical, |d| d.overflow_hidden())
        .on_drop(cx.listener(move |s, drag: &grid::BranchDrag, w, cx| {
            s.drop_from_branch(drag, other, w, cx)
        }));
        let accent = self.accent();
        let (blanks, _) = self.blank_order(other);
        let mixed = (!stacked).then_some(&files);
        if mixed.is_some() || vertical {
            strip =
                strip.on_drop(cx.listener(move |s, drag: &file_tabs::Drag, w, cx| {
                    s.drop_file(drag, other, w, cx)
                }));
        }
        if vertical {
            strip = strip
                .on_drop(cx.listener(move |s, drag: &DragTab, w, cx| {
                    if s.pane_drop(w.mouse_position(), other).is_some() {
                        s.drop_tab(drag, other, None, w, cx);
                    }
                }))
                .on_drop(cx.listener(move |s, drag: &empty_tabs::EmptyDrag, w, cx| {
                    if s.pane_drop(w.mouse_position(), other).is_some() {
                        s.drop_empty(drag, other, None, w, cx);
                    }
                }));
        }
        if stacked && !vertical {
            if showing_graph {
                return strip;
            }
            if let Some(i) = page {
                return strip.child(self.web_header(i, None, cx));
            }
        }
        let count = mixed.map_or_else(
            || spines.as_ref().map_or(tabs.len(), Vec::len),
            |m| m.order.len(),
        );
        for position in 0..count {
            let i = if let Some(m) = mixed {
                let i = m.order[position];
                if i == tabs.len() {
                    strip = self.tab_gap(strip, other, cx);
                    continue;
                }
                if let Some(k) = m.file(i) {
                    let tab = m.header(self, i, true, cx).on_drop(cx.listener(
                        move |s, drag: &DragTab, w, cx| {
                            cx.stop_propagation();
                            s.drop_tab(drag, other, None, w, cx);
                        },
                    ));
                    strip = strip.child(self.file_context(tab, m.files[k].0, other, cx));
                    continue;
                }
                if i >= m.blank_start() {
                    let k = i - m.blank_start();
                    strip = self.empty_items(strip, other, k..k + 1, None, cx);
                    continue;
                }
                if i > tabs.len() {
                    strip = strip.child(self.web_header(
                        i - tabs.len()
                            - 1
                            - self.boards.len()
                            - self.bases.len()
                            - self.pdf.tabs.len(),
                        None,
                        cx,
                    ));
                    continue;
                }
                i
            } else if let Some(spines) = &spines {
                if !self.labels.visible(other, position) {
                    continue;
                }
                let item = &spines[position];
                if let Some(page) = item.page {
                    strip = strip.child(self.web_header(page, Some(position), cx));
                    if item.active
                        && let Some(body) = area.take()
                    {
                        strip = stack_body(strip, body, other, position);
                    }
                    continue;
                }
                let Some(i) = item.document else {
                    let m = &files;
                    let index =
                        m.notes + 1 + m.files.iter().position(|(p, _)| *p == item.title).unwrap();
                    let tab = m.draggable(
                        self.file_spine(item, position, other, cx),
                        self,
                        index,
                        item.title,
                        cx,
                    );
                    strip = strip.child(self.file_context(tab, item.title, other, cx));
                    if item.active
                        && !showing_graph
                        && let Some(body) = area.take()
                    {
                        strip = stack_body(strip, body, other, position);
                    }
                    continue;
                };
                i
            } else {
                position
            };
            let Some(t) = tabs.get(i) else {
                let k = i - tabs.len();
                strip = self.empty_items(strip, other, k..k + 1, Some(position), cx);
                if blanks[k]
                    && !showing_graph
                    && page.is_none()
                    && let Some(body) = area.take()
                {
                    strip = stack_body(strip, body, other, position);
                }
                continue;
            };
            let active = if other {
                self.row_graph(&self.main_links[1]).is_none()
                    && self.peer_web().is_none()
                    && self.other_file_path().is_none()
                    && self.split.as_ref().unwrap().state.selected == t.n.path
                    && !self
                        .split
                        .as_ref()
                        .unwrap()
                        .state
                        .empty_tabs
                        .contains(&true)
            } else {
                self.tabs[self.active].n.path == t.n.path
                    && self.graph.is_none()
                    && !self.special_view()
            };
            if stacked && !vertical && !active {
                continue;
            }

            let path = t.n.path.clone();
            let tip = self.save_tooltip(t, cx);
            let target = path.clone();
            let action = if other {
                Cmd::GroupTab(path.clone())
            } else {
                Cmd::Open(path.clone())
            };
            let owner = cx.weak_entity();
            let group = Arc::downgrade(&self.main_links[other as usize].group);
            let menu_path = path.clone();
            let editor_id = t.e.entity_id();
            let hover = self.chrome_hover();
            let desk = cx.weak_entity();
            let drag = DragTab {
                editor: t.e.entity_id(),
                path: path.clone(),
                other,
                side: self.split.as_ref().map(|p| p.state.second_active),
            };
            strip = strip.child(
                div()
                    .id((if other { "other-tab" } else { "tab" }, t.e.entity_id()))
                    .role(Role::Button)
                    .aria_label(tip.clone())
                    .on_mouse_down(
                        MouseButton::Middle,
                        self.middle_close(
                            &self.main_links[other as usize],
                            grid::Pick::Note(path.clone()),
                            cx,
                        ),
                    )
                    .when(!other, |d| {
                        #[cfg(all(test, windows))]
                        let d = if vertical && t.n.path == "A.md" {
                            smoke::toolbar_point(d, 185100)
                        } else if t.n.path == "Лоцман.md" {
                            smoke::toolbar_point(d, if vertical { 80206 } else { 80203 })
                        } else {
                            d
                        };
                        d
                    })
                    .flex_none()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .when(!vertical, |d| self.horizontal_tab(d, active, !other))
                    .when(vertical, |d| {
                        d.flex_col()
                            .h_full()
                            .pt_3()
                            .gap_2()
                            .map(|d| self.labels.palette.spine(d, active, !other))
                            .overflow_hidden()
                    })
                    .whitespace_nowrap()
                    .when(vertical && !active, |d| d.hover(move |d| d.bg(hover)))
                    .when(
                        if other {
                            self.split
                                .as_ref()
                                .and_then(|p| p.state.other.iter().find(|v| v.path == t.n.path))
                                .is_some_and(|v| v.pinned)
                        } else {
                            t.pinned
                        },
                        |d| d.child(self.glyph(Icon::PinView, 14.)),
                    )
                    .when(t.conflict.is_some(), |d| d.child(self.tab_warning()))
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .when(!vertical, |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(self.labels.captions.title(&path).to_owned()),
                        )
                    })
                    .when(t.popout.is_none() || (active && !other), |d| {
                        let close = div().id((
                            if vertical {
                                "close-note-spine"
                            } else {
                                "close-current-tab"
                            },
                            editor_id,
                        ));
                        if active && !other {
                            #[cfg(test)]
                            let close = if vertical {
                                close
                            } else {
                                smoke::toolbar_point(close, 14)
                            };
                            d.child(self.tab_close_button(close, true, false).on_click(
                                cx.listener(move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    if s.tabs
                                        .get(s.active)
                                        .is_some_and(|t| t.e.entity_id() == editor_id)
                                        && !s.special_view()
                                        && s.graph.is_none()
                                    {
                                        s.action(Cmd::Close, w, cx)
                                    }
                                }),
                            ))
                        } else {
                            d.child(self.group_close_button(
                                close,
                                &self.main_links[other as usize],
                                grid::Pick::Note(path.clone()),
                                active,
                                cx,
                            ))
                        }
                    })
                    .when(vertical, |d| {
                        d.child(self.labels.title(&path, position, active, !other))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| s.action(action.clone(), w, cx)))
                    .when(vertical || !stacked, |d| {
                        d.when(!vertical, |d| {
                            d.drag_over::<empty_tabs::EmptyDrag>(move |d, _, _, _| {
                                d.border_l_2().border_color(accent)
                            })
                        })
                        .on_drop(cx.listener(
                            move |s, drag: &empty_tabs::EmptyDrag, w, cx| {
                                cx.stop_propagation();
                                s.drop_empty(drag, other, Some(i), w, cx);
                            },
                        ))
                    })
                    .on_drag(drag, move |drag, _, w, cx| {
                        drag.begin(desk.clone(), w.window_handle(), w, cx)
                    })
                    .when(vertical, |d| self.main_spine_hint(d, other))
                    .when(!vertical, |d| {
                        d.drag_over::<DragTab>(move |d, _, _, _| {
                            d.border_l_2().border_color(accent)
                        })
                    })
                    .on_drop(cx.listener(move |s, drag: &DragTab, w, cx| {
                        cx.stop_propagation();
                        s.drop_tab(drag, other, Some(&target), w, cx);
                    }))
                    .context_menu(move |menu, w, cx| {
                        Self::note_tab_menu(menu, &owner, &group, &menu_path, editor_id, w, cx)
                    }),
            );
            if active && let Some(body) = area.take() {
                strip = stack_body(strip, body, other, position);
            }
        }
        if vertical {
            for (offset, (index, g)) in graphs.into_iter().enumerate() {
                let position = count + offset;
                if self.labels.visible(other, position) {
                    strip = strip.child(self.graph_header(index, g, Some(position), cx));
                    if self.graph_visible(g.query.entity_id())
                        && let Some(body) = area.take()
                    {
                        strip = stack_body(strip, body, other, position);
                    }
                }
            }
            return self.group_drop_target(strip, &owner.group, cx);
        }
        if stacked && let Some(i) = blanks.iter().position(|&a| a) {
            strip = self.empty_items(strip, other, i..i + 1, None, cx);
        }
        if mixed.is_some() {
            for i in peer_pages {
                strip = strip.child(self.web_header(i, None, cx));
            }
            return strip;
        }
        strip = self.tab_gap(strip, other, cx);
        {
            let m = files;
            for &i in m.order.iter() {
                if let Some(k) = m.file(i)
                    && m.files[k].1
                {
                    strip = strip.child(self.file_context(
                        m.header(self, i, false, cx),
                        m.files[k].0,
                        other,
                        cx,
                    ));
                }
            }
        }
        strip
    }
    fn tab_gap(&self, strip: Stateful<Div>, other: bool, cx: &Context<Self>) -> Stateful<Div> {
        let accent = self.accent();
        let trailing_tabs = !self.boards.is_empty()
            || !self.bases.is_empty()
            || !self.pdf.tabs.is_empty()
            || !self.group_pages(&self.main_links[0]).is_empty()
            || !self.empty_tabs.is_empty()
            || self
                .graph_tabs()
                .any(|g| Arc::ptr_eq(&self.graph_owner(g), &self.main_links[0].group));
        strip.child(
            div()
                .id(if other { "other-tab-end" } else { "tab-end" })
                .when(
                    if other {
                        self.split.as_ref().unwrap().state.empty_tabs.is_empty()
                            && self.split.as_ref().unwrap().state.file_slots.is_empty()
                            && self.group_pages(&self.main_links[1]).is_empty()
                            && !self.graph_tabs().any(|g| {
                                Arc::ptr_eq(&self.graph_owner(g), &self.main_links[1].group)
                            })
                    } else {
                        !trailing_tabs
                    },
                    |d| d.flex_1(),
                )
                .min_w(px(14.))
                .h(px(36.))
                .drag_over::<DragTab>(move |d, _, _, _| d.border_l_2().border_color(accent))
                .on_drop(cx.listener(move |s, drag: &DragTab, w, cx| {
                    s.drop_tab(drag, other, None, w, cx)
                })),
        )
    }

    fn drop_tab(
        &mut self,
        drag: &DragTab,
        other: bool,
        before: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_file_edit(cx) {
            return;
        }
        if drag.side != self.split.as_ref().map(|p| p.state.second_active)
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return;
        }
        let Some(index) = self
            .tabs
            .iter()
            .position(|t| t.e.entity_id() == drag.editor && t.n.path == drag.path)
        else {
            return;
        };
        if (other || drag.other)
            && self.is_stack(other)
            && let Some(site) = self.pane_drop(w.mouse_position(), other)
        {
            self.move_note_to_boundary(index, drag.other, other, site.pos, w, cx);
            return;
        }
        if !other
            && !drag.other
            && (self.mixed_files() || self.is_stack(false))
            && let Some(site) = self.local_drop(w.mouse_position())
            && self.group_tabs().iter().any(|t| t.n.path == drag.path)
        {
            let mut site = site;
            if !self.is_stack(false)
                && let Some(target) =
                    before.and_then(|path| self.group_tabs().iter().position(|t| t.n.path == path))
                && let Some(boundary) = self
                    .file_row(site.notes)
                    .order
                    .iter()
                    .position(|&id| id == target)
            {
                site.pos = boundary;
            }
            if self
                .move_graph_document(
                    (false, false),
                    grid::Pick::Note(drag.path.clone()),
                    site.pos,
                    w,
                    cx,
                )
                .is_some()
            {
                return;
            }
            self.place_returned_note(site, index, drag.path.clone(), w, cx);
            cx.notify();
            return;
        }
        self.move_tab(index, drag.other, other, before, w, cx);
    }

    pub(super) fn move_tab(
        &mut self,
        index: usize,
        from_other: bool,
        to_other: bool,
        before: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if to_other && self.split.is_none() {
            return;
        }
        let tabs = self.strip_tabs(to_other);
        let target = match before {
            Some(path) => {
                let Some(i) = tabs.iter().position(|t| t.n.path == path) else {
                    return;
                };
                i
            }
            None => tabs.len(), // drop spacer
        };
        let row = self.pane_row(tabs.len(), to_other);
        let Some(boundary) = row.order.iter().position(|&i| i == target) else {
            return;
        };
        self.move_note_to_boundary(index, from_other, to_other, boundary, w, cx);
    }

    pub(super) fn move_note_to_boundary(
        &mut self,
        index: usize,
        from_other: bool,
        to_other: bool,
        boundary: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.tabs.get(index) else {
            return;
        };
        if (from_other || to_other) && self.split.is_none() {
            return;
        }
        let path = t.n.path.clone();
        if self
            .move_graph_document(
                (from_other, to_other),
                grid::Pick::Note(path.clone()),
                boundary,
                w,
                cx,
            )
            .is_some()
        {
            return;
        }
        let active = self.tabs[self.active].n.path.clone();
        let source = self.strip_tabs(from_other);
        let Some(src) = source.iter().position(|v| v.n.path == path) else {
            return;
        };
        let dest = self.strip_tabs(to_other);
        let existing = dest.iter().position(|v| v.n.path == path);
        let notes = dest.len();
        let row = self.pane_row(notes, to_other);
        if boundary > row.order.len()
            || (from_other == to_other && row.order.get(boundary) == Some(&src))
        {
            return;
        }
        let (rank, files) = row.place_document(boundary, existing);
        let (blanks, slots) = self.blank_order(to_other);
        let mut slots = slots.clone();
        let at = slots.place_note(existing, rank, notes, 0, blanks.len());

        if self.split.is_none() {
            self.empty_slots = slots;
            self.file_slots = files;
            let tab = self.tabs.remove(index);
            self.tabs.insert(at, tab);
            self.active = self.tabs.iter().position(|t| t.n.path == active).unwrap();
            cx.notify();
            return;
        }
        self.sync_mirror(w, cx);
        let Some(mut state) = self.capture_split(cx) else {
            return;
        };
        let mut neighbor = None;
        let outgoing = (from_other != to_other).then(|| self.pane_row(source.len(), from_other));
        if let Some(row) = &outgoing {
            let Some(pos) = row.order.iter().position(|&i| i == src) else {
                return;
            };
            if from_other {
                if state.selected == path
                    && state.selected_file.is_none()
                    && !state.empty_tabs.contains(&true)
                    && self.peer_web().is_none()
                {
                    row.select_peer_neighbor(&mut state, pos);
                }
            } else if active == path && !self.special_view() {
                neighbor = Some(row.order[..pos].iter().filter(|&&i| i != row.notes).count());
            }
        }
        let view = if from_other {
            state.other.remove(src)
        } else {
            state.current.remove(src);
            self.tabs[index].capture_main(cx)
        };
        if let Some(row) = outgoing {
            // Remove only the source occurrence. A duplicate in the destination
            // has already been accounted for by place_document and place_note.
            let order: Vec<_> = row.order.iter().copied().filter(|&i| i != src).collect();
            if from_other {
                state.file_slots = row.slots(&order);
                state.empty_slots.close_note(src);
                state.empty_slots.retain_notes(state.other.len());
            } else {
                self.file_slots = row.slots(&order);
                self.empty_slots.close_note(src);
                self.empty_slots.retain_notes(state.current.len());
            }
        }
        if to_other {
            state.file_slots = files;
            state.empty_slots = slots;
            state.other.retain(|v| v.path != path);
            state.other.insert(at, view);
            if !from_other {
                self.main_links[1].web = None;
                state.empty_tabs.fill(false);
                state.selected_file = None;
                state.selected = path.clone();
            }
        } else {
            self.file_slots = files;
            self.empty_slots = slots;
            state.current.retain(|v| v != &path);
            state.current.insert(at, path.clone());
            if from_other {
                self.tabs[index].restore_group_view(view, cx);
            }
        }
        let mut focus = if from_other && !to_other {
            path.clone()
        } else {
            active
        };
        if let Some(visual) = neighbor {
            if let Some(i) = state
                .current
                .get(src)
                .or_else(|| state.current.last())
                .and_then(|next| self.tabs.iter().position(|t| t.n.path == *next))
            {
                self.active = i;
            }
            self.split = None;
            self.restore_split(state, w, cx);
            if !self.select_neighbor(visual, w, cx) {
                self.settle_groups(w, cx);
            }
            cx.notify();
            return;
        }
        if state.current.is_empty() {
            // Reuse group activation so links, quick tabs, file views and
            // navigation history follow the surviving strip during collapse.
            self.split = None;
            self.restore_split(state, w, cx);
            self.settle_groups(w, cx);
            return;
        }
        if !state.current.contains(&focus) {
            focus = state.current.last().unwrap().clone();
        }
        self.split = None;
        if self.tabs[self.active].n.path != focus || (from_other && !to_other) {
            self.open(focus, w, cx);
        }
        self.restore_split(state, w, cx);
        cx.notify();
    }
}

fn stack_body(strip: Stateful<Div>, body: Div, other: bool, i: usize) -> Stateful<Div> {
    strip.child(
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(body.relative().with_animation(
                (if other { "other-slide" } else { "slide" }, i),
                Animation::new(std::time::Duration::from_millis(150)),
                |d, p| d.left(relative((1. - p).powi(3) * 0.45)),
            )),
    )
}
