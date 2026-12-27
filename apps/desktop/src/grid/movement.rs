use super::*;
use crate::popout::linked::SlotIdentity;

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
            Pick::File(path) => s.detach_file(path.clone(), Some(at), w, cx),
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
                && Desk::branch_items(&p.state)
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
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let row = &p.branch_strip;
        row.select(active.map(|j| (None, j)));
        row.row()
            .id("nested-tabs")
            .flex()
            .min_w_0()
            .flex_1()
            .overflow_x_scroll()
            .track_scroll(&row.scroll)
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
    // Resolve the physical strip before switching groups. Only detach the
    // source after the receiving group and its original order are confirmed.
    pub(crate) fn prepare_blank_drop(
        &mut self,
        local: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        if self.picker.is_some() || !self.guard_file_edit(cx) {
            return None;
        }
        let branch = self
            .grid
            .branches
            .iter()
            .enumerate()
            .find_map(|(i, (_, p))| {
                let count =
                    p.state.other.len() + p.state.empty_tabs.len() + p.state.file_slots.len();
                tabs::boundary(&p.branch_strip.scroll, local, count).map(|pos| {
                    (
                        PaneTarget::Branch(p.mirror.entity_id()),
                        i + 2,
                        p.branch_links.group.clone(),
                        pos,
                    )
                })
            });
        let (target, role, group, at) = if let Some(site) = branch {
            site
        } else {
            let site = self.pane_drop(local, false).or_else(|| {
                self.split
                    .as_ref()
                    .and_then(|_| self.pane_drop(local, true))
            });
            let Some(site) = site else {
                return Some(self.pane_row(self.group_tabs().len(), false).order.len());
            };
            if !site.other {
                return Some(site.pos);
            }
            let row = self.pane_row(site.notes, true);
            let at = row
                .order
                .iter()
                .take(site.pos)
                .filter(|&&key| row.document(key) || row.file(key).is_some())
                .count();
            (
                PaneTarget::Secondary,
                self.pane_role(true),
                self.main_links[1].group.clone(),
                at,
            )
        };
        let expected = self.visual_keys(role);
        if at > expected.len()
            || !target.focus(self, w, cx)
            || !Arc::ptr_eq(&group, &self.main_links[0].group)
            || self.visual_keys(self.pane_role(false)) != expected
        {
            return None;
        }
        // The active strip also contains a spacer and possibly web tabs.
        let row = self.pane_row(self.group_tabs().len(), false);
        Some(
            row.order
                .iter()
                .enumerate()
                .filter(|&(_, &key)| row.document(key) || row.file(key).is_some())
                .nth(at)
                .map_or(row.order.len(), |(pos, _)| pos),
        )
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
        let s = &pane.state;
        let count = s.other.len() + s.empty_tabs.len() + s.file_slots.len();
        if let Some(pos) = tabs::boundary(&pane.branch_strip.scroll, w.mouse_position(), count) {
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
        let mut owners = (0..self.grid.order.len()).filter(|&i| self.visual_keys(i).contains(&key));
        let first = owners.next()?;
        owners.next().is_none().then_some(first)
    }

    pub(crate) fn return_grid_file(
        &mut self,
        file: FileView,
        local: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.grid_file_owner(file.path()) else {
            return;
        };
        let destination = self
            .grid
            .branches
            .iter()
            .enumerate()
            .find_map(|(i, (_, p))| {
                let count =
                    p.state.other.len() + p.state.empty_tabs.len() + p.state.file_slots.len();
                tabs::boundary(&p.branch_strip.scroll, local, count).map(|pos| (i + 2, pos))
            })
            .or_else(|| {
                let site = self
                    .pane_drop(local, false)
                    .or_else(|| self.pane_drop(local, true))?;
                Some((self.pane_role(site.other), self.grid_boundary(&site)))
            });
        let Some((target, pos)) = destination else {
            return;
        };
        self.transfer_grid(
            (source, target),
            Pick::File(file.path().into()),
            pos,
            Some(file),
            w,
            cx,
        );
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
            return Self::branch_items(&self.grid.branches[id - 2].1.state)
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
        before: Option<Pick>,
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
        let at = match before {
            Some(anchor) => dest
                .iter()
                .position(|k| k == &anchor)
                .ok_or("Anchor no longer open")?,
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
        if source >= 2 || target >= 2 {
            return self
                .transfer_grid((source, target), key, at, None, w, cx)
                .then_some(())
                .ok_or("Nested tab transfer unavailable");
        }
        if !self.guard_file_edit(cx) {
            return Err("Finish editing the file first");
        }
        let from_other = source != self.pane_role(false);
        let other = target != self.pane_role(false);
        let notes = self.strip_tabs(other).len();
        let row = self.pane_row(notes, other);
        let pos = row
            .order
            .iter()
            .enumerate()
            .filter(|&(_, &id)| row.document(id) || row.file(id).is_some())
            .nth(at)
            .map_or(row.order.len(), |(i, _)| i);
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
                let k = row
                    .files
                    .iter()
                    .position(|(p, _)| *p == path)
                    .ok_or("File no longer open")?;
                let site = tabs::DropSite {
                    other,
                    pos,
                    notes,
                    count: self.blank_order(other).0.len(),
                };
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
        returning: Option<FileView>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.guard_file_edit(cx) {
            return false;
        }
        if self.split.is_none()
            || self.grid.branches.is_empty()
            || source >= self.grid.order.len()
            || target >= self.grid.order.len()
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return false;
        }
        let source_row = self.visual_keys(source);
        let Some(from) = source_row.iter().position(|k| k == &key) else {
            return false;
        };
        let mut dest = self.visual_keys(target);
        if pos > dest.len()
            || (returning.is_none() && source == target && (pos == from || pos == from + 1))
        {
            return false;
        }
        if matches!(&key,Pick::File(path) if self.files_out.contains_key(path) != returning.is_some())
        {
            return false;
        }
        if matches!(key, Pick::File(_)) && !self.sync(w, cx) {
            return false;
        }
        self.sync_mirror(w, cx);
        // Keep physical slots fixed. Make the destination active first, then
        // bring the source into the secondary role without activating it.
        let src_slot = self.grid.position(source);
        let dst_slot = self.grid.position(target);
        if target >= 2 && self.stage_secondary(target - 2, w, cx).is_none() {
            return false;
        }
        if self.grid.order[dst_slot] != self.pane_role(false) {
            self.switch_group(None, w, cx);
            if self.grid.order[dst_slot] != self.pane_role(false) {
                return false;
            }
        }
        let src_id = self.grid.order[src_slot];
        if src_id >= 2 && self.stage_secondary(src_id - 2, w, cx).is_none() {
            return false;
        }
        let Some(mut state) = self.capture_split(cx) else {
            return false;
        };
        let crossing = source != target;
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
        if let Some(file) = returning {
            self.finish_file_return(file, cx);
            w.activate_window();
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
