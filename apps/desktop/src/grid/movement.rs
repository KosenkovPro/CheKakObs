use super::*;
use crate::popout::linked::SlotIdentity;
mod close;
mod reorder;

/// A branch can trade roles while retaining its position. Reject an old
/// gesture if that happened, even when both headers have the same title.
#[derive(Clone)]
pub(crate) struct BranchDrag {
    branch: usize,
    mirror: EntityId,
    index: usize,
    key: Pick,
    title: String,
    identity: SlotIdentity,
}
impl BranchDrag {
    pub(super) fn new(branch: usize, p: &Pane, index: usize, key: Pick, title: String) -> Self {
        Self {
            branch,
            mirror: p.mirror.entity_id(),
            identity: Self::identity(p, &key),
            index,
            key,
            title,
        }
    }
    pub(crate) fn tear(
        &self,
        s: &mut Desk,
        at: &vault::Placement,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        if !self.valid(s) {
            return;
        }
        match &self.key {
            Pick::File(path) => {
                let group = Arc::downgrade(&s.grid.branches[self.branch].1.branch_links.group);
                s.detach_from_strip(path.clone(), group, Some(at), w, cx);
            }
            Pick::Note(path) => s.tear_note(path, at, w, cx),
            Pick::Blank(k) => {
                let side = s.split.as_ref().map(|p| p.state.second_active);
                s.pick_branch(self.branch, self.key.clone(), w, cx);
                if s.split
                    .as_ref()
                    .is_some_and(|p| Some(p.state.second_active) != side)
                    && s.empty_index() == Some(*k)
                {
                    s.detach_group(vec![], Some(at), Default::default(), w, cx)
                }
            }
            _ => {}
        }
    }
    fn identity(p: &Pane, key: &Pick) -> SlotIdentity {
        match key {
            Pick::Blank(i) => SlotIdentity::at(&p.branch_links, *i),
            _ => SlotIdentity::default(),
        }
    }

    fn valid(&self, s: &Desk) -> bool {
        s.grid.branches.get(self.branch).is_some_and(|(_, p)| {
            p.mirror.entity_id() == self.mirror
                && self.identity == Self::identity(p, &self.key)
                && s.branch_items(&p.state)
                    .get(self.index)
                    .is_some_and(|(_, _, key)| *key == self.key)
        })
    }
}
impl Render for BranchDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .child(self.title.clone())
    }
}

#[derive(Default)]
struct Slots {
    notes: Vec<String>,
    blanks: Vec<bool>,
    slots: vault::EmptySlots,
    files: Vec<(String, usize)>,
}
impl Slots {
    fn pack(row: &[Pick], selected: Option<&Pick>) -> Self {
        let mut out = Self::default();
        for key in row {
            match key {
                Pick::Note(path) => out.notes.push(path.clone()),
                Pick::Blank(_) => {
                    out.slots.insert(out.notes.len());
                    out.blanks.push(Some(key) == selected);
                }
                Pick::File(p) => out
                    .files
                    .push((p.clone(), out.notes.len() + out.blanks.len())),
                _ => unreachable!(),
            }
        }
        out.slots.retain_notes(out.notes.len());
        out
    }
    fn remove_other(state: &mut Split, key: &Pick, mut row: Vec<Pick>, from: usize) {
        let selected = state
            .empty_tabs
            .iter()
            .position(|&b| b)
            .map(Pick::Blank)
            .or_else(|| state.selected_file.clone().map(Pick::File))
            .unwrap_or_else(|| Pick::Note(state.selected.clone()));
        row.remove(from);
        let next = if &selected == key {
            row.get(from).or_else(|| row.last())
        } else {
            Some(&selected)
        };
        let out = Self::pack(&row, next);
        state.empty_slots = out.slots;
        state.empty_tabs = out.blanks;
        state.file_slots = out.files;
        state.selected_file = match next {
            Some(Pick::File(p)) => Some(p.clone()),
            _ => None,
        };
        if let Pick::Note(p) = key {
            state.other.retain(|v| v.path != *p);
        }
        if let Some(Pick::Note(path)) = next {
            state.selected.clone_from(path);
        }
        if !out.notes.contains(&state.selected) {
            state.selected = out.notes.last().cloned().unwrap_or_default();
        }
        state.reading = state
            .other
            .iter()
            .find(|v| v.path == state.selected)
            .is_some_and(|v| v.reading == Some(true));
    }
}

// Blank IDs are local to a strip. A blank from another group never
// replaces a blank already present there. Files and notes have stable paths.
fn insert(row: &mut Vec<Pick>, mut at: usize, key: &Pick, crossing: bool) -> Pick {
    let moved = if crossing && matches!(key, Pick::Blank(_)) {
        Pick::Blank(usize::MAX)
    } else {
        key.clone()
    };
    if let Some(old) = row.iter().position(|k| k == &moved) {
        row.remove(old);
        at -= usize::from(old < at);
    }
    row.insert(at, moved.clone());
    moved
}

impl Desk {
    pub(super) fn branch_strip(
        &self,
        i: usize,
        p: &Pane,
        active: Option<usize>,
        positions: Option<Vec<Option<usize>>>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let row = &p.branch_strip;
        let strip = if let Some(positions) = positions {
            tabs::track_spines(
                div(),
                p.branch_links.spines.clone(),
                positions,
                &p.branch_links,
            )
            .id("nested-stack")
            .min_h_0()
            .overflow_hidden()
        } else {
            let count = p.state.other.len() + p.state.empty_tabs.len() + p.state.file_slots.len();
            row.select(
                self.selected_graph_header(
                    &p.branch_links,
                    count + self.group_pages(&p.branch_links).len(),
                )
                .map(|(id, i)| (id, if self.branch_stacked(p) { 0 } else { i }))
                .or_else(|| active.map(|j| (None, j))),
            );
            row.row(self.branch_stacked(p))
                .id("nested-tabs")
                .overflow_x_scroll()
                .track_scroll(&row.scroll)
        };
        strip
            .flex()
            .min_w_0()
            .flex_1()
            .capture_any_mouse_up(tabs::outside)
            .on_mouse_up_out(MouseButton::Left, tabs::outside)
            .on_drop(cx.listener(move |s, d: &BranchDrag, w, cx| {
                if d.valid(s) {
                    s.drop_on_branch(i, d.branch + 2, d.key.clone(), w, cx);
                }
            }))
            .on_drop(cx.listener(move |s, d: &tabs::DragTab, w, cx| {
                if let Some((other, path)) = d.grid_origin(s) {
                    s.drop_on_branch(i, s.pane_role(other), Pick::Note(path), w, cx);
                }
            }))
            .on_drop(cx.listener(move |s, d: &empty_tabs::EmptyDrag, w, cx| {
                if let Some((other, k)) = d.grid_origin(s) {
                    s.drop_on_branch(i, s.pane_role(other), Pick::Blank(k), w, cx);
                }
            }))
            .on_drop(cx.listener(move |s, d: &file_tabs::Drag, w, cx| {
                if let Some((other, path)) = d.grid_origin(s) {
                    s.drop_on_branch(i, s.pane_role(other), Pick::File(path), w, cx);
                }
            }))
    }
    fn branch_boundary(&self, pane: &Pane, point: Point<Pixels>) -> Option<usize> {
        let s = &pane.state;
        let count = s.other.len() + s.empty_tabs.len() + s.file_slots.len();
        if self.branch_stacked(pane) {
            pane.branch_links.spine_boundary(point, count)
        } else {
            tabs::boundary(&pane.branch_strip.scroll, point, count)
        }
    }

    pub(crate) fn window_drop_at(&self, local: Point<Pixels>) -> Option<(usize, usize)> {
        for (i, (_, p)) in self.grid.branches.iter().enumerate() {
            if let Some(pos) = self.branch_boundary(p, local) {
                return Some((i + 2, pos));
            }
        }
        let site = self.pane_drop(local, false).or_else(|| {
            self.split
                .as_ref()
                .and_then(|_| self.pane_drop(local, true))
        })?;
        Some((self.pane_role(site.other), self.grid_boundary(&site)))
    }

    pub(crate) fn prepare_blank_drop(
        &mut self,
        local: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        if self.picker.is_some() || !self.guard_group_bases(cx) || !self.guard_file_edit(cx) {
            return None;
        }
        if let Some(site) = self.local_drop(local) {
            // The active strip needs no remapping across web tabs or spacers.
            return Some(site.pos);
        }
        let Some(site) = self.window_drop_at(local) else {
            return Some(self.pane_row(self.group_tabs().len(), false).order.len());
        };
        self.prepare_window_site(site, None, w, cx)
            .map(|site| site.pos)
    }

    // Group roles may rotate twice: first to activate the destination, then
    // to bring a detached editor's main placeholder into the adjacent role.
    // Check both the group identity and visual sequence before taking the tab.
    pub(crate) fn prepare_window_site(
        &mut self,
        (role, at): (usize, usize),
        note: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<tabs::DropSite> {
        if self.picker.is_some() || !self.guard_group_bases(cx) || !self.guard_file_edit(cx) {
            return None;
        }
        let (target, group) = if role == self.pane_role(false) {
            (PaneTarget::Active, self.main_links[0].group.clone())
        } else if role == self.pane_role(true) {
            self.split.as_ref()?;
            (PaneTarget::Secondary, self.main_links[1].group.clone())
        } else {
            let (_, pane) = self.grid.branches.get(role.checked_sub(2)?)?;
            (
                PaneTarget::Branch(pane.mirror.entity_id()),
                pane.branch_links.group.clone(),
            )
        };
        let expected = self.visual_keys(role);
        if at > expected.len()
            || !target.focus(self, w, cx)
            || !Arc::ptr_eq(&group, &self.main_links[0].group)
        {
            return None;
        }
        if let Some(path) = note
            && !self.group_tabs().iter().any(|t| t.n.path == path)
            && !self
                .split
                .as_ref()
                .is_some_and(|p| p.state.other.iter().any(|v| v.path == path))
        {
            let i = self
                .grid
                .branches
                .iter()
                .position(|(_, p)| p.state.other.iter().any(|v| v.path == path))?;
            self.sync_mirror(w, cx);
            self.stage_secondary(i, w, cx)?;
        }
        if !Arc::ptr_eq(&group, &self.main_links[0].group)
            || self.visual_keys(self.pane_role(false)) != expected
        {
            return None;
        }
        self.window_site(self.pane_role(false), at)
    }

    pub(crate) fn window_site(&self, role: usize, at: usize) -> Option<tabs::DropSite> {
        let other = role != self.pane_role(false);
        if other && (self.split.is_none() || role != self.pane_role(true)) {
            return None;
        }
        let notes = self.strip_tabs(other).len();
        let row = self.pane_row(notes, other);
        let pos = row
            .order
            .iter()
            .enumerate()
            .filter_map(|(i, &key)| (row.document(key) || row.file(key).is_some()).then_some(i))
            .chain(std::iter::once(row.order.len()))
            .nth(at)?;
        Some(tabs::DropSite {
            other,
            pos,
            notes,
            count: self.blank_order(other).0.len(),
        })
    }

    pub(crate) fn send_branch_blank(
        &mut self,
        drag: &BranchDrag,
        source: AnyWindowHandle,
        target: AnyWindowHandle,
        screen: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Pick::Blank(slot) = &drag.key else {
            return;
        };
        if source != w.window_handle()
            || !self.has_window(target)
            || !drag.valid(self)
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return;
        }
        let side = self.split.as_ref().map(|p| p.state.second_active);
        self.pick_branch(drag.branch, drag.key.clone(), w, cx);
        if self
            .split
            .as_ref()
            .is_none_or(|p| Some(p.state.second_active) == side)
            || self.empty_index() != Some(*slot)
            || drag.identity != SlotIdentity::at(&self.main_links[0], *slot)
        {
            return;
        }
        let Some(origin) = self.prepare_window_blank(target, cx) else {
            return;
        };
        let quick = self.main_links[0].quick_tabs.remove(slot);
        let link = self.main_links[0].remove_link(*slot);
        if let Some(l) = &link {
            l.park(&self.v, &self.tabs, &self.linked_sources, cx);
        }
        self.receive_window_blank(target, screen - origin, link, quick);
        self.take_blank(*slot, w, cx);
        cx.notify();
    }

    fn pane_role(&self, other: bool) -> usize {
        usize::from(other ^ self.split.as_ref().is_some_and(|p| p.state.second_active))
    }
    fn drop_on_branch(
        &mut self,
        i: usize,
        source: usize,
        key: Pick,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, pane)) = self.grid.branches.get(i) else {
            return;
        };
        if let Some(pos) = self.branch_boundary(pane, w.mouse_position()) {
            self.transfer_grid((source, i + 2), key, pos, None, w, cx);
        }
    }
    pub(crate) fn drop_from_branch(
        &mut self,
        d: &BranchDrag,
        other: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !d.valid(self) {
            return;
        }
        let Some(site) = self.pane_drop(w.mouse_position(), other) else {
            return;
        };
        let pos = self.grid_boundary(&site);
        self.transfer_grid(
            (d.branch + 2, self.pane_role(other)),
            d.key.clone(),
            pos,
            None,
            w,
            cx,
        );
    }

    fn grid_boundary(&self, site: &tabs::DropSite) -> usize {
        let row = self.pane_row(site.notes, site.other);
        row.order
            .iter()
            .take(site.pos)
            .filter(|&&id| row.document(id) || row.file(id).is_some())
            .count()
    }
    pub(crate) fn grid_file_owner(&self, path: &str) -> Option<usize> {
        let key = Pick::File(path.into());
        let roles = if self.split.is_some() {
            self.grid.group_order()
        } else {
            vec![0]
        };
        let mut owners = roles
            .into_iter()
            .filter(|&i| self.visual_keys(i).contains(&key));
        let first = owners.next()?;
        owners.next().is_none().then_some(first)
    }

    pub(crate) fn parked_role(&self, slot: usize) -> usize {
        if slot < 2 {
            self.pane_role(slot == 1)
        } else {
            slot
        }
    }

    fn strip_for_role(&self, role: usize) -> Option<&tabs::WindowRow> {
        if self.split.is_none() {
            return (role == 0).then_some(&self.main_links[0]);
        }
        match role {
            0 | 1 => Some(&self.main_links[usize::from(role != self.pane_role(false))]),
            i => self
                .grid
                .branches
                .get(i - 2)
                .map(|(_, pane)| &pane.branch_links),
        }
    }

    pub(crate) fn file_dock_available(
        &self,
        path: &str,
        window: AnyWindowHandle,
        role: usize,
    ) -> bool {
        let Some(row) = self.strip_for_role(role) else {
            return false;
        };
        let Some(link) = self.files_out.window(path, window) else {
            return false;
        };
        let owner = self.link_row(path, link);
        Arc::ptr_eq(&owner.group, &row.group)
            || !self.visual_keys(role).contains(&Pick::File(path.into()))
    }

    pub(crate) fn reorder_parked_file(
        &mut self,
        role: usize,
        path: &str,
        at: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        self.reorder_in_place(role, &Pick::File(path.into()), at, cx)
            .is_ok()
    }

    pub(crate) fn move_parked_file(
        &mut self,
        (file, window): (FileView, AnyWindowHandle),
        source: usize,
        (target, pos): (usize, usize),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let path = file.path();
        if source == target || !self.file_dock_available(path, window, target) {
            self.status = self
                .appearance
                .language
                .text(
                    "В этой группе уже есть вкладка документа",
                    "This group already contains a view of the document",
                )
                .into();
            cx.notify();
            return false;
        }
        self.transfer_grid(
            (source, target),
            Pick::File(path.into()),
            pos,
            Some((file, window)),
            w,
            cx,
        )
    }

    pub(crate) fn return_grid_file(
        &mut self,
        (file, window): (FileView, AnyWindowHandle),
        (target, pos): (usize, usize),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(source) = self.grid_file_owner(file.path()) else {
            return false;
        };
        self.transfer_grid(
            (source, target),
            Pick::File(file.path().into()),
            pos,
            Some((file, window)),
            w,
            cx,
        )
    }
    #[cfg(all(test, windows))]
    pub(crate) fn grid_labels(&self, id: usize) -> Vec<String> {
        self.visual_keys(id)
            .into_iter()
            .map(|k| match k {
                Pick::File(p) | Pick::Note(p) => p,
                Pick::Blank(_) => "_".into(),
                _ => unreachable!(),
            })
            .collect()
    }
    fn visual_keys(&self, id: usize) -> Vec<Pick> {
        if id >= 2 {
            return self
                .branch_items(&self.grid.branches[id - 2].1.state)
                .into_iter()
                .map(|(_, _, key)| key)
                .collect();
        }
        let other = id != self.pane_role(false);
        let tabs = self.strip_tabs(other);
        let row = self.pane_row(tabs.len(), other);
        row.order
            .iter()
            .filter_map(|&id| {
                if let Some(tab) = tabs.get(id) {
                    Some(Pick::Note(tab.n.path.clone()))
                } else if let Some(k) = row.file(id) {
                    Some(Pick::File(row.files[k].0.into()))
                } else {
                    id.checked_sub(row.blank_start()).map(Pick::Blank)
                }
            })
            .collect()
    }

    // The positions in desktop_views omit web pages and the drop spacer,
    // just like nested strips. Resolve before changing the active group.
    pub(crate) fn move_main_view(
        &mut self,
        (source, target): (usize, usize),
        key: Pick,
        boundary: Option<(Pick, bool)>,
        merge: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let source_row = self.visual_keys(source);
        let from = source_row
            .iter()
            .position(|k| k == &key)
            .ok_or("Source no longer open")?;
        let dest = self.visual_keys(target);
        let at = match boundary {
            Some((anchor, after)) => {
                dest.iter()
                    .position(|k| k == &anchor)
                    .ok_or("Anchor no longer open")?
                    + usize::from(after)
            }
            None => dest.len(),
        };
        let duplicate = source != target && !matches!(key, Pick::Blank(_)) && dest.contains(&key);
        if duplicate != merge {
            return Err(if duplicate {
                "Destination already has this document. Confirm with merge=true"
            } else {
                "No duplicate view to merge"
            });
        }
        if source == target && (at == from || at == from + 1) {
            return Err("Tab already at that position");
        }
        match &key {
            Pick::File(path) if self.files_out.contains_key(path) => {
                return Err("File is in a separate window");
            }
            Pick::Note(path)
                if self
                    .tabs
                    .iter()
                    .any(|t| t.n.path == *path && (t.opening || t.conflict.is_some())) =>
            {
                return Err("Finish loading or resolve the note conflict first");
            }
            _ => {}
        }
        if source == target && self.reorder_behind_graph(source) {
            return self.reorder_in_place(source, &key, at, cx);
        }
        if source >= 2
            || target >= 2
            || self.reorder_behind_graph(source)
            || self.reorder_behind_graph(target)
        {
            return self
                .transfer_grid((source, target), key, at, None, w, cx)
                .then_some(())
                .ok_or("Tab transfer unavailable. Refresh desktop_views and check pending edits");
        }
        if !self.guard_group_bases(cx) || !self.guard_file_edit(cx) {
            return Err("Finish editing the file first");
        }
        let from_other = source != self.pane_role(false);
        let site = self
            .window_site(target, at)
            .ok_or("Destination strip changed")?;
        let (other, pos) = (site.other, site.pos);
        match key {
            Pick::Note(path) => {
                let index = self
                    .tabs
                    .iter()
                    .position(|t| t.n.path == path)
                    .ok_or("Note no longer open")?;
                if self.tabs.get(self.active).is_none() {
                    return Err("No active editor");
                }
                self.move_note_to_boundary(index, from_other, other, pos, w, cx);
            }
            Pick::Blank(index) => self.move_blank_to_boundary(index, from_other, other, pos, w, cx),
            Pick::File(path) => {
                let k = self
                    .file_items()
                    .iter()
                    .position(|(p, _)| *p == path)
                    .ok_or("File no longer open")?;
                if !self.move_file_to_site(&path, k, from_other, site, w, cx) {
                    return Err("Could not synchronize file edits");
                }
            }
            _ => return Err("Unsupported tab kind"),
        }
        Ok(())
    }
    fn transfer_grid(
        &mut self,
        (source, target): (usize, usize),
        key: Pick,
        pos: usize,
        returning: Option<(FileView, AnyWindowHandle)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.guard_group_bases(cx) || !self.guard_file_edit(cx) {
            return false;
        }
        let order = self.grid.group_order();
        if self.split.is_none()
            || source >= order.len()
            || target >= order.len()
            || self.graph_tabs().any(|g| g.busy(cx))
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return false;
        }
        // A tab sequence alone cannot identify a group when the same
        // documents are open side by side. Keep both identities through staging.
        let Some(origin) = self
            .strip_for_role(source)
            .map(|r| Arc::downgrade(&r.group))
        else {
            return false;
        };
        let Some(destination) = self
            .strip_for_role(target)
            .map(|r| Arc::downgrade(&r.group))
        else {
            return false;
        };
        let source_row = self.visual_keys(source);
        let Some(from) = source_row.iter().position(|k| k == &key) else {
            return false;
        };
        let parked = returning
            .as_ref()
            .and_then(|(file, window)| self.files_out.window(file.path(), *window))
            .and_then(|link| link.owner_group.clone());
        let mut dest = self.visual_keys(target);
        if pos > dest.len()
            || (returning.is_some() && source != target && dest.contains(&key))
            || (returning.is_none() && source == target && (pos == from || pos == from + 1))
        {
            return false;
        }
        if matches!(&key,Pick::File(path) if self.files_out.contains_key(path) != returning.is_some())
        {
            return false;
        }
        if returning.is_none() && source == target && self.reorder_behind_graph(source) {
            return self.reorder_in_place(source, &key, pos, cx).is_ok();
        }
        if (matches!(key, Pick::File(_)) || self.graph.is_some()) && !self.sync(w, cx) {
            return false;
        }
        self.sync_mirror(w, cx);
        // Keep physical slots fixed. Make the destination active first, then
        // bring the source into the secondary role without activating it.
        // A two-pane split has no explicit grid.order. Resolve both using
        // visual positions, which stay stable when a branch changes roles.
        let Some(src_slot) = order.iter().position(|&id| id == source) else {
            return false;
        };
        let Some(dst_slot) = order.iter().position(|&id| id == target) else {
            return false;
        };
        if target >= 2 && self.stage_secondary(target - 2, w, cx).is_none() {
            return false;
        }
        if self.grid.group_order().get(dst_slot) != Some(&self.pane_role(false)) {
            self.switch_group(None, w, cx);
            if self.split.is_none()
                || self.grid.group_order().get(dst_slot) != Some(&self.pane_role(false))
            {
                return false;
            }
        }
        let Some(&src_id) = self.grid.group_order().get(src_slot) else {
            return false;
        };
        if src_id >= 2 && self.stage_secondary(src_id - 2, w, cx).is_none() {
            return false;
        }
        // The indices used by Slots::pack belong to the original strips.
        // Never consume a detached view if staging changed either sequence.
        let crossing = source != target;
        let staged = self.grid.group_order();
        if staged.get(dst_slot) != Some(&self.pane_role(false))
            || staged.get(src_slot) != Some(&self.pane_role(crossing))
            || self.visual_keys(self.pane_role(false)) != dest
            || (crossing && self.visual_keys(self.pane_role(true)) != source_row)
            || !destination.ptr_eq(&Arc::downgrade(&self.main_links[0].group))
            || !origin.ptr_eq(&Arc::downgrade(
                &self.main_links[usize::from(crossing)].group,
            ))
            || parked
                .as_ref()
                .is_some_and(|group| !crossing || !group.ptr_eq(&origin))
        {
            return false;
        }
        let Some(mut state) = self.capture_split(cx) else {
            return false;
        };
        let moved = insert(&mut dest, pos, &key, crossing);
        let out = Slots::pack(&dest, Some(&moved));
        let blank = out.blanks.iter().position(|&b| b);
        // Staging has made the destination active. Slot IDs from the old
        // strips remain valid until pack's renumbered rows are installed.
        if let (Pick::Blank(old), Some(new)) = (&key, blank) {
            let quick = self.main_links[usize::from(crossing)]
                .quick_tabs
                .remove(old);
            let link = self.main_links[usize::from(crossing)].remove_link(*old);
            self.main_links[0].insert_link(new, link);
            if let Some(q) = quick {
                self.main_links[0].quick_tabs.insert(new, q);
            }
        }
        if crossing {
            if let Pick::Note(path) = &key
                && let Some(view) = state.other.iter().find(|t| t.path == *path)
                && let Some(t) = self.tabs.iter_mut().find(|t| t.n.path == *path)
            {
                // Keep the source pin and avoid moving a detached writer's cursor.
                t.restore_group_view(view.clone(), cx);
            }
            if let Pick::File(path) = &key
                && let Some(i) = state.shared.iter().position(|v| v.path() == path)
            {
                self.leave_board();
                self.leave_base();
                state
                    .shared
                    .remove(i)
                    .put(&mut self.boards, &mut self.bases, &mut self.pdf.tabs);
            }
            Slots::remove_other(&mut state, &key, source_row, from);
        }
        // Keep the child window alive until the destination and both groups
        // have been validated. Its view supersedes the parked snapshot.
        if let Some((file, window)) = returning {
            self.finish_file_return(file, window, parked.is_some(), cx);
            w.activate_window();
        }
        if crossing && let Pick::File(path) = &key {
            self.move_file_state(path, true);
        }
        self.split = None;
        self.file_slots = out.files;
        self.empty_tabs = out.blanks;
        self.empty_slots = out.slots;
        state.current = out.notes;
        if let Pick::Note(path) = &key {
            self.open(path.clone(), w, cx);
        }
        self.restore_split(state, w, cx);
        if let Some(i) = blank {
            self.show_empty(Some(i), w, cx);
        }
        if let Pick::File(path) = key {
            self.action(Cmd::Open(path), w, cx);
        }
        cx.notify();
        true
    }
}

impl Desk {
    // Deletion retires every view of the same editor. Keep the remaining
    // mixed tab order and choose a neighbour only where the note was selected.
    pub(crate) fn remove_trashed_panes(
        &mut self,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = Pick::Note(path.to_owned());
        let update = |desk: &Desk, pane: &Pane, cx: &mut Context<Desk>| {
            if !pane.state.other.iter().any(|v| v.path == path) {
                return None;
            }
            let mut state = desk
                .capture_pane(pane, cx)
                .unwrap_or_else(|| pane.state.clone());
            let row = desk
                .branch_items(&state)
                .into_iter()
                .map(|(_, _, k)| k)
                .collect::<Vec<_>>();
            let index = row.iter().position(|k| k == &key)?;
            Slots::remove_other(&mut state, &key, row, index);
            state.current.retain(|p| p != path);
            if state.other.is_empty() && state.file_slots.is_empty() && state.empty_tabs.is_empty()
            {
                state.empty_tabs.push(true);
            }
            Some(state)
        };
        if let Some(pane) = &self.split {
            if let Some(state) = update(self, pane, cx) {
                self.split = Some(self.make_pane(state, w, cx));
            } else if let Some(pane) = &mut self.split {
                pane.state.current.retain(|p| p != path);
            }
        }
        for i in 0..self.grid.branches.len() {
            if let Some(state) = update(self, &self.grid.branches[i].1, cx) {
                let mut next = self.make_pane(state, w, cx);
                let old = &mut self.grid.branches[i].1;
                next.branch_links = std::mem::take(&mut old.branch_links);
                *old = next;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Pick, Slots, insert};
    #[test]
    fn mixed_insert_keeps_local_blanks_and_merges_duplicate_paths() {
        let a = Pick::Note("A.md".into());
        let b = Pick::File("B.pdf".into());
        let mut row = vec![Pick::Blank(0), b.clone(), a.clone()];
        let moved = insert(&mut row, 2, &Pick::Blank(0), true);
        let slots = Slots::pack(&row, Some(&moved));
        assert_eq!(slots.blanks, [false, true]);
        assert_eq!(slots.files, [("B.pdf".into(), 1)]);
        assert_eq!(slots.slots.before(0), 0..2);
        insert(&mut row, 4, &b, true);
        insert(&mut row, 0, &a, true);
        assert_eq!(row, [a, Pick::Blank(0), moved, b]);
        let slots = Slots::pack(&row, None);
        assert_eq!(slots.slots.tail(1), 0);
        assert_eq!(slots.files, [("B.pdf".into(), 3)]);
    }
}
