use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
struct PageDrag {
    source: std::sync::Weak<()>,
    start: usize,
    key: std::rc::Weak<()>,
    title: String,
}

impl Render for PageDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .max_w(px(280.))
            .truncate()
            .child(self.title.clone())
    }
}

pub(super) fn file_label(s: &Desk, path: &str) -> Div {
    let stem = s.labels.captions.stem(path);
    let ext = path.rsplit_once('.').map_or("", |(_, ext)| ext);
    let label = div().flex().flex_1().min_w_0().items_center().gap_1();
    match ext.to_ascii_lowercase().as_str() {
        "canvas" => label.child(s.glyph(Icon::Canvas, 15.)),
        "base" => label.child(s.glyph(Icon::Table, 15.)),
        _ => label.child(div().flex_none().text_xs().child("PDF")),
    }
    .child(div().min_w_0().truncate().child(stem.to_owned()))
}

pub(super) fn file_title(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap();
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let prefix = match ext.to_ascii_lowercase().as_str() {
        "canvas" => "▦",
        "base" => "▤",
        _ => "PDF",
    };
    format!("{prefix}  {stem}")
}

#[derive(Clone)]
pub(super) struct Drag {
    epoch: Arc<()>,
    other: bool,
    side: Option<bool>,
    path: String,
    index: usize,
    order: Arc<Vec<usize>>,
}
impl Drag {
    pub(super) fn grid_origin(&self, s: &Desk) -> Option<(bool, String)> {
        let side = s.split.as_ref().map(|p| p.state.second_active);
        if self.other && side.is_none() {
            return None;
        }
        let row = s.pane_row(s.strip_tabs(self.other).len(), self.other);
        let k = row.file(self.index)?;
        (self.side == side
            && Arc::ptr_eq(&s.window_epoch, &self.epoch)
            && self.order == row.order
            && row.order.contains(&self.index)
            && row.files[k].0 == self.path)
            .then(|| (self.other, self.path.clone()))
    }
}
impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .child(self.path.rsplit('/').next().unwrap().to_owned())
    }
}

// Logical indices are notes, the drop spacer, files, web tabs, then blanks.
// Only paths and the number of preceding notes/blanks go into the profile.
pub(super) struct Row<'a> {
    pub order: Arc<Vec<usize>>,
    pub notes: usize,
    pub files: Vec<(&'a str, bool)>,
    web: usize,
    other: bool,
}

impl Row<'_> {
    pub fn file(&self, index: usize) -> Option<usize> {
        index
            .checked_sub(self.notes + 1)
            .filter(|&i| i < self.files.len())
    }
    pub fn blank_start(&self) -> usize {
        self.notes + 1 + self.files.len() + self.web
    }
    pub fn document(&self, index: usize) -> bool {
        index < self.notes || index >= self.blank_start()
    }
    pub fn keys(&self) -> Vec<usize> {
        self.order
            .iter()
            .copied()
            .filter(|&i| i != self.notes)
            .map(|i| i - usize::from(i > self.notes))
            .collect()
    }
    // Resolve against the old row, before either logical index is removed.
    pub(super) fn select_peer_neighbor(&self, state: &mut vault::Split, at: usize) {
        let next = self.order[at + 1..]
            .iter()
            .chain(self.order[..at].iter().rev())
            .copied()
            .find(|&k| k != self.notes);
        state.empty_tabs.fill(false);
        state.selected_file = None;
        if let Some(key) = next {
            if let Some(view) = state.other.get(key) {
                state.selected = view.path.clone();
                state.reading = view.reading.unwrap_or(state.reading);
            } else if let Some(i) = self.file(key) {
                state.selected_file = Some(self.files[i].0.to_owned());
            } else if let Some(i) = key.checked_sub(self.blank_start()) {
                state.empty_tabs[i] = true;
            }
        }
    }

    pub(super) fn place_document(
        &self,
        boundary: usize,
        from: Option<usize>,
    ) -> (usize, Vec<(String, usize)>) {
        let mut order = (*self.order).clone();
        let mut at = boundary.min(order.len());
        let rank = order[..at].iter().filter(|&&id| self.document(id)).count();
        if let Some(i) = from.and_then(|id| order.iter().position(|&n| n == id)) {
            order.remove(i);
            at -= usize::from(i < at);
        }
        // Only the distinction between documents and attachments matters here.
        order.insert(at, usize::MAX);
        (rank, self.slots(&order))
    }

    pub fn slots(&self, order: &[usize]) -> Vec<(String, usize)> {
        let mut rank = 0;
        let mut result = vec![];
        for &i in order {
            if let Some(k) = self.file(i) {
                result.push((self.files[k].0.to_owned(), rank));
            } else if self.document(i) {
                rank += 1;
            }
        }
        result
    }
    pub fn header(
        &self,
        s: &Desk,
        index: usize,
        enabled: bool,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let k = self.file(index).unwrap();
        let (path, active) = self.files[k];
        let active = active && (!self.other || s.row_graph(&s.main_links[1]).is_none());
        let title = path.to_owned();
        let tip = title.clone();
        let other = self.other;
        let d = s
            .horizontal_tab(
                div().id(("file-tab", k)).aria_label(title.clone()),
                active,
                !other,
            )
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
            .when(s.main_links[other as usize].file_pins.contains(path), |d| {
                d.child(s.glyph(Icon::PinView, 14.))
            })
            .child(file_label(s, path))
            .when(
                !s.file_parked_in(path, &s.main_links[other as usize]),
                |d| {
                    d.child(s.group_close_button(
                        div().id(("close-file-tab", k)),
                        &s.main_links[other as usize],
                        grid::Pick::File(path.into()),
                        active,
                        cx,
                    ))
                },
            )
            .on_click(cx.listener(move |s, _, w, cx| s.activate_file(title.clone(), other, w, cx)));
        if !enabled {
            return d;
        }
        self.draggable(d, s, index, path, cx)
    }
    pub fn draggable(
        &self,
        d: Stateful<Div>,
        s: &Desk,
        index: usize,
        path: &str,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let desk = cx.weak_entity();
        d.on_mouse_down(
            MouseButton::Middle,
            s.middle_close(
                &s.main_links[self.other as usize],
                grid::Pick::File(path.into()),
                cx,
            ),
        )
        .on_drag(
            Drag {
                epoch: s.window_epoch.clone(),
                other: self.other,
                side: s.split.as_ref().map(|p| p.state.second_active),
                index,
                path: path.into(),
                order: self.order.clone(),
            },
            move |drag, _, w, cx| tabs::begin_drag(drag, desk.clone(), w.window_handle(), w, cx),
        )
    }
}
impl Desk {
    pub(super) fn file_context(
        &self,
        tab: Stateful<Div>,
        path: &str,
        other: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let owner = cx.weak_entity();
        let group = Arc::downgrade(&self.main_links[other as usize].group);
        let path = path.to_owned();
        tab.context_menu(move |menu, w, cx| Self::file_pin_menu(menu, &owner, &group, &path, w, cx))
    }

    // Repeated document tabs own separate pin sets even when the file is shared.
    pub(super) fn detached_file_row(&self, path: &str) -> &tabs::WindowRow {
        if let Some(row) = self.parked_file_row(path) {
            return row;
        }
        if let Some((_, pane)) = self
            .grid
            .branches
            .iter()
            .find(|(_, p)| p.state.file_slots.iter().any(|(s, _)| s == path))
        {
            return &pane.branch_links;
        }
        let other = self
            .split
            .as_ref()
            .is_some_and(|p| p.state.file_slots.iter().any(|(s, _)| s == path));
        &self.main_links[other as usize]
    }
    pub(super) fn set_file_pin(
        &mut self,
        group: &Arc<()>,
        path: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(row) = self
            .main_links
            .iter_mut()
            .chain(
                self.grid
                    .branches
                    .iter_mut()
                    .map(|(_, p)| &mut p.branch_links),
            )
            .find(|r| Arc::ptr_eq(&r.group, group))
        else {
            return false;
        };
        if enabled {
            row.file_pins.insert(path.to_owned());
        } else {
            row.file_pins.remove(path);
        }
        if let Some(link) = self.files_out.for_group(path, Some(&Arc::downgrade(group))) {
            link.view.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
        true
    }

    pub(super) fn move_file_state(&mut self, path: &str, from_other: bool) {
        if self.v.is_board(path) {
            self.move_canvas_group(path, from_other);
        }
        if self.main_links[from_other as usize].file_pins.remove(path) {
            self.main_links[(!from_other) as usize]
                .file_pins
                .insert(path.to_owned());
        }
    }

    pub(super) fn file_items(&self) -> Vec<(&str, bool)> {
        self.boards
            .iter()
            .map(|b| (b.path.as_str(), b.active))
            .chain(self.bases.iter().map(|b| (b.path.as_str(), b.active)))
            .chain(self.pdf.tabs.iter().map(|b| (b.path.as_str(), b.active)))
            .collect()
    }
    pub(super) fn saved_file_slots(&self) -> Vec<(String, usize)> {
        if self.file_slots.is_empty() {
            return vec![];
        }
        let mut paths: HashSet<_> = self.file_items().into_iter().map(|(p, _)| p).collect();
        let limit = self.group_tabs().len() + self.empty_tabs.len();
        self.file_slots
            .iter()
            .filter(|(p, _)| paths.remove(p.as_str()))
            .map(|(p, n)| (p.clone(), (*n).min(limit)))
            .collect()
    }
    pub(super) fn file_row(&self, notes: usize) -> Row<'_> {
        let files = self.file_items();
        self.make_file_row(notes, false, files)
    }
    pub(super) fn pane_row(&self, notes: usize, other: bool) -> Row<'_> {
        self.make_file_row(notes, other, self.file_items())
    }
    pub(super) fn group_file_slots(&self, other: bool) -> Vec<(String, usize)> {
        let row = self.pane_row(self.strip_tabs(other).len(), other);
        row.slots(&row.order)
    }
    pub(super) fn file_in_strip(
        &self,
        path: &str,
        other: bool,
        assigned: bool,
        stored: bool,
    ) -> bool {
        if other {
            assigned
        } else {
            self.shared_file(path) || (!assigned && (stored || self.grid.file(path).is_none()))
        }
    }

    fn make_file_row<'a>(
        &'a self,
        notes: usize,
        other: bool,
        mut files: Vec<(&'a str, bool)>,
    ) -> Row<'a> {
        if other {
            let selected = self.other_file_path();
            for (p, active) in &mut files {
                *active = Some(*p) == selected;
            }
        }
        let web = if other { 0 } else { self.web.items.len() };
        let (blanks, slots) = self.blank_order(other);
        let total = notes + blanks.len();
        let tail = notes + slots.tail(notes);
        let opposite = self
            .split
            .as_ref()
            .map(|p| p.state.file_slots.as_slice())
            .unwrap_or_default();
        let assigned: HashSet<_> = opposite.iter().map(|(p, _)| p.as_str()).collect();
        let ranks = if other { opposite } else { &self.file_slots };
        let stored: HashMap<_, _> = ranks
            .iter()
            .enumerate()
            .map(|(i, (p, rank))| (p.as_str(), ((*rank).min(total), i)))
            .collect();
        let mut positions = files
            .iter()
            .enumerate()
            .filter(|(_, (path, _))| {
                self.file_in_strip(
                    path,
                    other,
                    assigned.contains(path),
                    stored.contains_key(path),
                )
            })
            .map(|(i, (path, _))| {
                let (rank, sequence) = stored.get(path).copied().unwrap_or((tail, ranks.len() + i));
                (rank, sequence, notes + 1 + i)
            })
            .collect::<Vec<_>>();
        positions.sort_unstable();
        let mut items = positions.into_iter().peekable();
        let mut order = Vec::with_capacity(total + 1 + files.len() + web);
        for rank in 0..=total {
            if rank == tail {
                order.push(notes);
            }
            while items.peek().is_some_and(|t| t.0 == rank) {
                order.push(items.next().unwrap().2);
            }
            if rank == tail {
                // Preserve global logical indices when filtering the current group.
                order.extend(
                    (0..web)
                        .filter(|&i| Arc::ptr_eq(self.page_owner(i), &self.main_links[0].group))
                        .map(|i| notes + 1 + files.len() + i),
                );
            }
            if rank < total {
                let i = slots.logical(rank, notes, 0);
                order.push(if i < notes {
                    i
                } else {
                    i + 1 + files.len() + web
                });
            }
        }
        Row {
            other,
            notes,
            files,
            web,
            order: Arc::new(order),
        }
    }
    pub(super) fn page_drop_target(
        &self,
        nav: Stateful<Div>,
        group: &Arc<()>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let over = Arc::downgrade(group);
        let target = group.clone();
        let accent = self.accent();
        nav.drag_over::<PageDrag>(move |d, drag, _, _| {
            if drag.source.ptr_eq(&over) {
                d
            } else {
                d.border_b_2().border_color(accent)
            }
        })
        .on_drop(cx.listener(move |s, drag: &PageDrag, w, cx| {
            cx.stop_propagation();
            let Some(i) = s.web.locate(&drag.key) else {
                return;
            };
            if drag.source.ptr_eq(&Arc::downgrade(s.page_owner(i)))
                && !Arc::ptr_eq(s.page_owner(i), &target)
                && let Err(message) = s.place_page(i, &target, w, cx)
            {
                s.status = message.into();
                cx.notify();
            }
        }))
    }

    pub(super) fn page_title(&self, i: usize) -> &str {
        let p = &self.web.items[i];
        if p.title.is_empty() { &p.url } else { &p.title }
    }

    pub(super) fn web_header(
        &self,
        i: usize,
        spine: Option<usize>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let p = &self.web.items[i];
        let name = self.page_title(i);
        let key = self.web.key(i).unwrap();
        let target = key.clone();
        let owner = cx.weak_entity();
        let drag = PageDrag {
            source: Arc::downgrade(self.page_owner(i)),
            start: i,
            key: key.clone(),
            title: name.chars().take(48).collect(),
        };
        let accent = self.selected();
        let select_key = key.clone();
        let label = name.chars().take(256).collect::<String>();
        let tip = label.clone();
        let close_key = key.clone();
        let host = p.host;
        let active = self.web.active == Some(i) || self.parked_pages().any(|page| page == i);
        let close = move |s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>| {
            if tab_search::Views::guard_tabs(s, cx).is_err()
                || s.move_progress.is_some()
                || !s.guard_file_edit(cx)
            {
                return;
            }
            if let Some(page) = s.web.locate(&close_key)
                && s.web.items[page].host == host
            {
                s.page_op(page, web::Op::Close, w, cx);
            }
        };
        let middle = close.clone();
        let close_button = self
            .tab_close_button(div().id(("close-web", i)), active, false)
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                close(s, w, cx);
            }));
        let hover = self.chrome_hover();
        let tab = if spine.is_some() {
            let d = div()
                .id(("web-spine", i))
                .role(Role::Button)
                .aria_label(label.clone())
                .flex_none()
                .flex()
                .flex_col()
                .items_center()
                .h_full()
                .pt_3()
                .gap_2()
                .overflow_hidden()
                .cursor_pointer();
            self.labels
                .palette
                .spine(d, active, self.web.active == Some(i))
                .when(!active, |d| d.hover(move |d| d.bg(hover)))
        } else {
            self.horizontal_tab(div().id(("web-tab", i)), active, self.web.active == Some(i))
        };
        tab.on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                w.prevent_default();
                middle(s, w, cx);
            }),
        )
        .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
        .drag_over::<PageDrag>(move |d, drag, _, _| match drag.start.cmp(&i) {
            std::cmp::Ordering::Less => d.border_r_2().border_color(accent),
            std::cmp::Ordering::Greater => d.border_l_2().border_color(accent),
            _ => d,
        })
        .on_drop(cx.listener(move |s, drag: &PageDrag, w, cx| {
            cx.stop_propagation();
            if let (Some(from), Some(to)) = (s.web.locate(&drag.key), s.web.locate(&target)) {
                if !drag.source.ptr_eq(&Arc::downgrade(s.page_owner(from))) {
                    return;
                }
                let group = s.page_owner(to).clone();
                if !Arc::ptr_eq(s.page_owner(from), &group)
                    && s.place_page(from, &group, w, cx).is_err()
                {
                    return;
                }
                let (Some(from), Some(to)) = (s.web.locate(&drag.key), s.web.locate(&target))
                else {
                    return;
                };
                s.web.move_page(from, to);
                cx.notify();
            }
        }))
        .when(p.pinned, |d| d.child(self.glyph(Icon::PinView, 14.)))
        .when(p.video.is_none(), |d| d.child(self.glyph(Icon::Globe, 15.)))
        .when(p.video.is_some(), |d| {
            d.child(match p.media_kind() {
                Some(vault::LocalMedia::Picture) => "▧",
                Some(vault::LocalMedia::Audio) => "♫",
                None => "◇",
                _ => "▶",
            })
        })
        .map(|d| {
            if let Some(pos) = spine {
                d.child(close_button).child(self.labels.caption(
                    name,
                    pos,
                    active,
                    self.web.active == Some(i),
                ))
            } else {
                d.child(div().flex_1().min_w_0().truncate().child(label))
                    .child(close_button)
            }
        })
        .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
        .on_click(cx.listener(move |s, _, w, cx| {
            if let Some(page) = s.web.locate(&select_key) {
                s.action(Cmd::WebTab(page), w, cx);
            }
        }))
        .context_menu(move |menu, w, cx| Self::page_pin_menu(menu, &owner, &key, w, cx))
        .into_any_element()
    }
    fn forget_rank(&mut self, rank: usize) {
        for (_, n) in &mut self.file_slots {
            if *n > rank {
                *n -= 1;
            }
        }
    }
    pub(super) fn forget_blank_rank(&mut self, i: usize) {
        if !self.file_slots.is_empty() {
            let n = self.group_tabs().len();
            self.forget_rank(self.empty_slots.visual(n + i, n, 0));
        }
    }
    pub(super) fn forget_note_rank(&mut self, i: usize) {
        if !self.file_slots.is_empty() {
            self.forget_rank(self.empty_slots.visual(i, self.group_tabs().len(), 0));
        }
    }
    pub(super) fn mixed_files(&self) -> bool {
        !self.boards.is_empty() || !self.bases.is_empty() || !self.pdf.tabs.is_empty()
    }

    /// Translate the pointer boundary to a document boundary before removing
    /// the dragged item. Record new file ranks without touching their views.
    pub(super) fn position_document(
        &mut self,
        notes: usize,
        boundary: usize,
        from: Option<usize>,
    ) -> usize {
        let row = self.file_row(notes);
        let (rank, files) = row.place_document(boundary, from);
        self.file_slots = files;
        rank
    }

    pub(super) fn focus_file_group(
        &mut self,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.guard_file_edit(cx) {
            return false;
        }
        if self.grid.file(path).is_some()
            && self
                .split
                .as_ref()
                .is_some_and(|p| !p.state.file_slots.iter().any(|(file, _)| file == path))
            && !self.file_slots.iter().any(|(file, _)| file == path)
        {
            self.file_slots.push((
                path.to_owned(),
                self.group_tabs().len() + self.empty_tabs.len(),
            ));
        }
        if !self.shared_file(path)
            && self
                .split
                .as_ref()
                .is_some_and(|p| p.state.file_slots.iter().any(|(file, _)| file == path))
        {
            let side = self.split.as_ref().unwrap().state.second_active;
            self.switch_group(None, w, cx);
            return self
                .split
                .as_ref()
                .is_none_or(|p| p.state.second_active != side);
        }
        true
    }

    pub(super) fn drop_file(
        &mut self,
        drag: &Drag,
        other: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_file_edit(cx) {
            return;
        }
        if !Arc::ptr_eq(&self.window_epoch, &drag.epoch)
            || drag.side != self.split.as_ref().map(|p| p.state.second_active)
            || (self.split.is_none() && (drag.other || other))
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return;
        }
        let source = self.pane_row(self.strip_tabs(drag.other).len(), drag.other);
        let Some(k) = source.file(drag.index) else {
            return;
        };
        if source.order != drag.order
            || source.files[k].0 != drag.path
            || !source.order.contains(&drag.index)
        {
            return;
        }
        let Some(site) = self.pane_drop(w.mouse_position(), other) else {
            return;
        };
        self.move_file_to_site(&drag.path, k, drag.other, site, w, cx);
    }
    pub(super) fn move_file_to_site(
        &mut self,
        path: &str,
        k: usize,
        from_other: bool,
        site: tabs::DropSite,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let crossing = site.other != from_other;
        if crossing && self.files_out.contains_key(path) {
            return false;
        }
        if let Some(ok) = self.move_graph_document(
            (from_other, site.other),
            grid::Pick::File(path.into()),
            site.pos,
            w,
            cx,
        ) {
            return ok;
        }
        if crossing && !self.sync(w, cx) {
            return false;
        }
        if crossing {
            self.move_file_state(path, from_other);
        }
        if crossing && let Some(p) = &mut self.split {
            p.state.shared.retain(|v| v.path() != path);
        }
        self.place_file(path, k, site);
        if crossing {
            self.action(Cmd::Open(path.to_owned()), w, cx);
            self.settle_groups(w, cx);
        }
        cx.notify();
        true
    }
    pub(super) fn place_file(&mut self, path: &str, k: usize, site: tabs::DropSite) {
        let other = site.other;
        let row = self.pane_row(site.notes, other);
        let mut order = (*row.order).clone();
        let mut pos = site.pos.min(order.len());
        let index = row.notes + 1 + k;
        if let Some(from) = order.iter().position(|&id| id == index) {
            order.remove(from);
            pos -= usize::from(pos > from);
        }
        order.insert(pos, index);
        let slots = row.slots(&order);
        if other {
            if !self.shared_file(path) {
                self.file_slots.retain(|(p, _)| p != path);
            }
            self.split.as_mut().unwrap().state.file_slots = slots;
        } else {
            if !self.shared_file(path)
                && let Some(p) = &mut self.split
            {
                p.state.file_slots.retain(|(p, _)| p != path);
            }
            self.file_slots = slots;
        }
    }
}
