use super::*;
use std::{cell::Cell, rc::Rc};

type SpineBounds = Rc<std::cell::RefCell<Vec<(Bounds<Pixels>, usize)>>>;
#[derive(Default)]
pub(super) struct Strip {
    pub scroll: ScrollHandle,
    spines: SpineBounds,
    selected: Cell<Option<(Option<EntityId>, usize)>>,
    geometry: Rc<Cell<Option<(Pixels, Pixels, Pixels)>>>,
    moving: drag_scroll::Motion,
}

pub(super) fn dragging(w: &Window, cx: &App) -> bool {
    active::<DragTab>(w, cx)
        || active::<empty_tabs::EmptyDrag>(w, cx)
        || active::<file_tabs::Drag>(w, cx)
        || active::<grid::BranchDrag>(w, cx)
}
fn active<T: 'static>(w: &Window, cx: &App) -> bool {
    cx.try_global::<DragSession<T>>().is_some_and(|s| {
        s.source.window_id() == w.window_handle().window_id() && s.preview.upgrade().is_some()
    })
}

pub(crate) type QuickTab = Rc<std::cell::RefCell<vault::QuickTab>>;

#[derive(Default)]
pub(super) struct WindowRow {
    // Session-only. The row survives mirror rebuilds and follows its grid slot.
    pub web: Option<std::rc::Weak<()>>,
    pub quick_tabs: std::collections::BTreeMap<usize, QuickTab>,
    pub group: Arc<()>,
    pub links: std::collections::BTreeMap<usize, std::rc::Rc<crate::popout::linked::Linked>>,
    pub scroll: ScrollHandle,
    pub slots: vault::EmptySlots,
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

    pub fn row(&self) -> Div {
        let scroll = self.scroll.clone();
        let geometry = self.geometry.clone();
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
                let Some((_, index)) = selected else {
                    return;
                };
                let Some(tab) = scroll.bounds_for_item(index) else {
                    return;
                };
                let row = scroll.bounds();
                let metrics = (row.size.width, tab.left() - row.left(), tab.size.width);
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
                    branch_motion.start(&branch_scroll, drag_scroll::Axis::Tabs, w);
                }
            })
            .on_drag_move::<file_tabs::Drag>(move |event, w, _| {
                if event.bounds.contains(&event.event.position) {
                    file_motion.start(&file_scroll, drag_scroll::Axis::Tabs, w);
                }
            })
            .on_drag_move::<empty_tabs::EmptyDrag>(move |event, w, _| {
                if event.bounds.contains(&event.event.position) {
                    blank_motion.start(&blank_scroll, drag_scroll::Axis::Tabs, w);
                }
            })
            .on_drag_move::<DragTab>(move |event, w, _| {
                if event.bounds.contains(&event.event.position) {
                    moving.start(&drag_scroll, drag_scroll::Axis::Tabs, w);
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

// Windows routes mouse-up to the window holding capture. Only allow the
// actual topmost destination, and never export the path to another process.
#[cfg(windows)]
pub(super) fn destination(
    source: &Window,
    position: Point<Pixels>,
    cx: &mut App,
) -> Option<AnyWindowHandle> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::WindowFromPoint};
    // Use the release event, even if the pointer has already moved again.
    let screen = source.bounds().origin + position;
    let physical = |v: Pixels| (f32::from(v) * source.scale_factor()).round() as i32;
    let point = POINT {
        x: physical(screen.x),
        y: physical(screen.y),
    };
    // SAFETY: HWND is only compared, never dereferenced.
    let target = unsafe { WindowFromPoint(point) };
    cx.windows().into_iter().find(|h|{
        if h.window_id()==source.window_handle().window_id(){return false;}
        h.update(cx,|_,w,_|{
            let Ok(handle)=HasWindowHandle::window_handle(w) else{return false;};
            matches!(handle.as_raw(),RawWindowHandle::Win32(native) if native.hwnd.get()==target as isize)
        }).unwrap_or(false)
    })
}
#[cfg(not(windows))]
pub(super) fn destination(_: &Window, _: Point<Pixels>, _: &mut App) -> Option<AnyWindowHandle> {
    None
}

mod tear;
pub(super) fn outside(event: &MouseUpEvent, w: &mut Window, cx: &mut App) {
    if event.button != MouseButton::Left || !cx.has_active_drag() {
        return;
    }
    if !Bounds::new(point(px(0.), px(0.)), w.viewport_size()).contains(&event.position)
        && destination(w, event.position, cx).is_none()
    {
        tear::outside(event.position, w, cx);
        return;
    }
    if active::<empty_tabs::EmptyDrag>(w, cx) {
        release(event, w, cx, Desk::transfer_empty)
    } else if active::<grid::BranchDrag>(w, cx) {
        release(event, w, cx, Desk::send_branch_blank)
    } else if active::<file_window::ReturnDrag>(w, cx) {
        release(event, w, cx, Desk::transfer_file)
    } else {
        release(event, w, cx, Desk::transfer_tab)
    }
}
fn release<T: Clone + 'static>(
    event: &MouseUpEvent,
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
    let Some(target) = destination(w, event.position, cx) else {
        return;
    };
    let screen = w.bounds().origin + event.position;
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
    pub(super) fn main_drop(&self, local: Point<Pixels>) -> Option<DropSite> {
        for other in [false, true] {
            if other && self.split.is_none() {
                break;
            }
            if self.is_stack(other) {
                continue;
            }
            let side = other ^ self.split.as_ref().is_some_and(|p| p.state.second_active);
            let row = &self.strips[side as usize].scroll;
            let notes = self.strip_tabs(other).len();
            let count = self.blank_order(other).0.len();
            let extra = self.pane_row(notes, other).order.len() - notes - count;
            let Some(pos) = tabs::boundary(row, local, notes + count + extra) else {
                continue;
            };

            return Some(DropSite {
                other,
                pos,
                notes,
                count,
            });
        }
        None
    }
    pub(super) fn local_drop(&self, point: Point<Pixels>) -> Option<DropSite> {
        self.pane_drop(point, false)
    }
    pub(super) fn pane_drop(&self, point: Point<Pixels>, other: bool) -> Option<DropSite> {
        if !self.is_stack(other) {
            return self.main_drop(point).filter(|site| site.other == other);
        }
        let side = other ^ self.split.as_ref().is_some_and(|p| p.state.second_active);
        let bounds = self.strips[side as usize].spines.borrow();
        let (rect, position) = bounds.iter().find(|(rect, _)| rect.contains(&point))?;
        let notes = self.strip_tabs(other).len();
        let row = self.pane_row(notes, other);
        // Spines omit the horizontal spacer and web pages.
        let (index, _) = row
            .order
            .iter()
            .enumerate()
            .filter(|&(_, &id)| row.document(id) || row.file(id).is_some())
            .nth(*position)?;
        Some(DropSite {
            other,
            notes,
            count: self.blank_order(other).0.len(),
            pos: index + usize::from(point.x >= rect.center().x),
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
            let site = self.main_drop(screen - w.bounds().origin);
            self.dock_window_note(index, source, site, w, cx);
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
                .and_then(|row| boundary(&row.scroll, local, count));
            self.place_window_note(index, target, pos, w, cx);
        }
    }

    pub(super) fn dock_window_note(
        &mut self,
        index: usize,
        source: AnyWindowHandle,
        site: Option<DropSite>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drag = DragTab::detached(&self.tabs[index]);
        if !self.sync(w, cx) {
            cx.notify();
            return;
        }
        // Switching panes can restore the read-only mirror over the detached
        // editor. The dragged view owns its selection and editing mode.
        let mut view = self.tabs[index].capture(&self.tabs[index].e, cx);
        view.reading = Some(false);
        if site.as_ref().is_some_and(|s| s.other) {
            let side = self.split.as_ref().map(|p| p.state.second_active);
            self.switch_group(None, w, cx);
            if self.split.as_ref().map(|p| p.state.second_active) == side {
                return;
            }
        }
        let Some(index) = self
            .tabs
            .iter()
            .position(|t| t.e.entity_id() == drag.editor)
        else {
            return;
        };
        self.leaving_window(source, drag.editor);
        let t = &mut self.tabs[index];
        if t.popout_selected {
            let _ = source.update(cx, |_, child, cx| child.blur(cx));
        }
        t.clear_popout();
        t.reading = false;
        if let Some(site) = site {
            self.place_returned_note(site, index, drag.path.clone(), w, cx);
        } else {
            self.navigate(drag.path.clone(), w, cx);
        }
        if let Some(t) = self.tabs.get_mut(self.active)
            && t.e.entity_id() == drag.editor
        {
            let was_reading = t.reading;
            t.restore_view(&view, cx);
            if was_reading {
                self.reload_page(cx);
            }
            self.focus_document(w, cx);
        }
        w.activate_window();
        cx.notify();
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

pub(super) fn tab_names(tabs: &[&Tab]) -> Vec<String> {
    let mut names = std::collections::HashMap::new();
    let stem = |t: &&Tab| {
        t.n.path
            .rsplit('/')
            .next()
            .unwrap()
            .trim_end_matches(".md")
            .to_owned()
    };
    for t in tabs {
        *names.entry(stem(t)).or_insert(0) += 1;
    }
    tabs.iter()
        .map(|t| {
            let name = stem(t);
            if names[&name] > 1 {
                t.n.path.trim_end_matches(".md").to_owned()
            } else {
                name
            }
        })
        .collect()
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
        if !vertical {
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
            } else if self.graph.is_some() {
                // Graph follows the free drop area at the end of the strip.
                Some((
                    None,
                    tabs.len()
                        + 1
                        + self.boards.len()
                        + self.bases.len()
                        + self.pdf.tabs.len()
                        + self.web.items.len()
                        + self.empty_tabs.len(),
                ))
            } else {
                let path = self.tabs.get(self.active).map(|t| &t.n.path);
                tabs.iter()
                    .position(|t| Some(&t.n.path) == path)
                    .map(|i| (Some(tabs[i].e.entity_id()), if stacked { 0 } else { i }))
            };
            row.select(selected.map(|(id, index)| {
                (
                    id,
                    if stacked {
                        0
                    } else {
                        files
                            .order
                            .iter()
                            .position(|&i| i == index)
                            .unwrap_or(files.order.len())
                    },
                )
            }));
        }
        let spines = vertical.then(|| self.spines(other));
        let spine_drop = vertical && !other;
        let mut strip = if vertical {
            let rects = row.spines.clone();
            let mut indices = vec![];
            for (position, item) in spines.as_ref().unwrap().iter().enumerate() {
                if self.labels.visible(other, position) {
                    indices.push(Some(position));
                    if item.active {
                        indices.push(None);
                    }
                }
            }
            div().on_children_prepainted(move |children, _, _| {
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
        } else {
            row.row()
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
        let names = tab_names(&tabs);
        let (blanks, _) = self.blank_order(other);
        let mixed = (!stacked).then_some(&files);
        if mixed.is_some() || spine_drop {
            strip =
                strip.on_drop(cx.listener(move |s, drag: &file_tabs::Drag, w, cx| {
                    s.drop_file(drag, other, w, cx)
                }));
        }
        if spine_drop {
            strip = strip
                .on_drop(cx.listener(|s, drag: &DragTab, w, cx| {
                    if s.local_drop(w.mouse_position()).is_some() {
                        s.drop_tab(drag, false, None, w, cx);
                    }
                }))
                .on_drop(cx.listener(|s, drag: &empty_tabs::EmptyDrag, w, cx| {
                    if s.local_drop(w.mouse_position()).is_some() {
                        s.drop_empty(drag, false, None, w, cx);
                    }
                }));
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
                if m.file(i).is_some() {
                    strip = strip.child(m.header(self, i, true, cx).on_drop(cx.listener(
                        move |s, drag: &DragTab, w, cx| {
                            cx.stop_propagation();
                            s.drop_tab(drag, other, None, w, cx);
                        },
                    )));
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
                let Some(i) = item.document else {
                    let m = &files;
                    let index =
                        m.notes + 1 + m.files.iter().position(|(p, _)| *p == item.title).unwrap();
                    strip = strip.child(m.draggable(
                        self.file_spine(item, position, other, cx),
                        self,
                        index,
                        item.title,
                        cx,
                    ));
                    if item.active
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
                    && let Some(body) = area.take()
                {
                    strip = stack_body(strip, body, other, position);
                }
                continue;
            };
            let active = if other {
                self.peer_web().is_none()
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
            let tip = path.clone();
            let target = path.clone();
            let action = if other {
                Cmd::GroupTab(path.clone())
            } else {
                Cmd::Open(path.clone())
            };
            let menu = action.clone();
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
                    .when(!vertical, |d| {
                        d.mt_1()
                            .rounded_t_md()
                            .min_w(px(92.))
                            .max_w(px(226.))
                            .h(px(36.))
                            .gap_2()
                            .px_2()
                    })
                    .when(vertical, |d| {
                        d.flex_col()
                            .w(px(32.))
                            .h_full()
                            .pt_3()
                            .gap_2()
                            .bg(self.panel())
                            .border_r_1()
                            .border_color(self.chrome_line())
                            .overflow_hidden()
                    })
                    .whitespace_nowrap()
                    .when(active, |d| {
                        d.bg(if vertical {
                            self.panel_active()
                        } else {
                            self.tab_surface()
                        })
                    })
                    .when(!active, |d| {
                        d.text_color(self.muted_text()).hover(move |d| d.bg(hover))
                    })
                    .when(
                        if other {
                            self.split
                                .as_ref()
                                .and_then(|p| p.state.other.iter().find(|v| v.path == t.n.path))
                                .is_some_and(|v| v.pinned)
                        } else {
                            t.pinned
                        },
                        |d| d.child("◆ "),
                    )
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .when(vertical, |d| d.child(self.labels.title(&path, position)))
                    .when(!vertical, |d| {
                        d.child(div().flex_1().min_w_0().truncate().child(names[i].clone()))
                            .when(active && !other, |d| {
                                let close = div().id(("close-current-tab", editor_id));
                                #[cfg(all(test, windows))]
                                let close = smoke::toolbar_point(close, 14);
                                d.child(
                                    close
                                        .flex_none()
                                        .size(px(20.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_sm()
                                        .hover(move |d| d.bg(hover))
                                        .child(self.glyph(Icon::Close, 14.))
                                        .tooltip(|w, cx| {
                                            gpui_component::tooltip::Tooltip::new("Закрыть вкладку")
                                                .build(w, cx)
                                        })
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            cx.stop_propagation();
                                            if s.tabs
                                                .get(s.active)
                                                .is_some_and(|t| t.e.entity_id() == editor_id)
                                                && !s.special_view()
                                                && s.graph.is_none()
                                            {
                                                s.action(Cmd::Close, w, cx)
                                            }
                                        })),
                                )
                            })
                    })
                    .on_click(cx.listener(move |s, _, w, cx| s.action(action.clone(), w, cx)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |s, _, w, cx| {
                            s.action(menu.clone(), w, cx);
                            s.tab_menu = true;
                            cx.notify()
                        }),
                    )
                    .when(vertical || !stacked, |d| {
                        d.drag_over::<empty_tabs::EmptyDrag>(move |d, _, _, _| {
                            d.border_l_2().border_color(accent)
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
                    .drag_over::<DragTab>(move |d, _, _, _| d.border_l_2().border_color(accent))
                    .on_drop(cx.listener(move |s, drag: &DragTab, w, cx| {
                        cx.stop_propagation();
                        s.drop_tab(drag, other, Some(&target), w, cx);
                    })),
            );
            if active && let Some(body) = area.take() {
                strip = stack_body(strip, body, other, position);
            }
        }
        if vertical {
            return strip;
        }
        if stacked && let Some(i) = blanks.iter().position(|&a| a) {
            strip = self.empty_items(strip, other, i..i + 1, None, cx);
        }
        if mixed.is_some() {
            return strip;
        }
        strip = self.tab_gap(strip, other, cx);
        {
            let m = files;
            for &i in m.order.iter() {
                if let Some(k) = m.file(i)
                    && m.files[k].1
                {
                    strip = strip.child(m.header(self, i, false, cx));
                }
            }
            for i in 0..if other { 0 } else { self.web.items.len() } {
                strip = strip.child(self.web_header(i, cx));
            }
        }
        strip
    }
    fn tab_gap(&self, strip: Stateful<Div>, other: bool, cx: &Context<Self>) -> Stateful<Div> {
        let accent = self.accent();
        let trailing_tabs = !self.boards.is_empty()
            || !self.bases.is_empty()
            || !self.pdf.tabs.is_empty()
            || !self.web.items.is_empty()
            || !self.empty_tabs.is_empty()
            || self.graph.is_some()
            || self.graph_tab.is_some();
        strip.child(
            div()
                .id(if other { "other-tab-end" } else { "tab-end" })
                .when(
                    if other {
                        self.split.as_ref().unwrap().state.empty_tabs.is_empty()
                            && self.split.as_ref().unwrap().state.file_slots.is_empty()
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
            t.capture_main(cx)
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
