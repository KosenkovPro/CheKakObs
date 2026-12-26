use super::*;
mod movement;
mod navigation;
use file_window::FileState;
use groups::Pane;
pub(super) use movement::BranchDrag;
pub(super) use navigation::Direction;
use vault::{FileView, Split};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PaneTarget {
    Active,
    Secondary,
    // Indices can change while a background render is running.
    Branch(EntityId),
}
impl PaneTarget {
    pub fn pane(self, desk: &Desk) -> Option<&Pane> {
        match self {
            Self::Active => None,
            Self::Secondary => desk.split.as_ref(),
            Self::Branch(id) => desk
                .grid
                .branches
                .iter()
                .map(|(_, p)| p)
                .find(|p| p.mirror.entity_id() == id),
        }
    }
    pub fn pane_mut(self, desk: &mut Desk) -> Option<&mut Pane> {
        match self {
            Self::Active => None,
            Self::Secondary => desk.split.as_mut(),
            Self::Branch(id) => desk
                .grid
                .branches
                .iter_mut()
                .map(|(_, p)| p)
                .find(|p| p.mirror.entity_id() == id),
        }
    }
    pub fn focus(self, desk: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) -> bool {
        match self {
            Self::Active => true,
            Self::Secondary => {
                let Some(p) = &desk.split else { return false };
                let side = p.state.second_active;
                desk.action(Cmd::SwitchGroup, w, cx);
                desk.split
                    .as_ref()
                    .is_some_and(|p| p.state.second_active != side)
            }
            Self::Branch(id) => {
                let Some(i) = desk
                    .grid
                    .branches
                    .iter()
                    .position(|(_, p)| p.mirror.entity_id() == id)
                else {
                    return false;
                };
                let slot = desk.grid.position(i + 2);
                desk.pick_branch(i, Pick::Current, w, cx);
                desk.split.as_ref().is_some_and(|p| {
                    desk.grid.order.get(slot) == Some(&(p.state.second_active as usize))
                })
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Grid {
    pub branches: Vec<(usize, Pane)>,
    order: Vec<usize>,
}
impl Grid {
    pub fn contains(&self, path: &str) -> bool {
        self.branches
            .iter()
            .any(|(_, p)| p.state.other.iter().any(|v| v.path == path))
    }
    pub fn file(&self, path: &str) -> Option<&FileView> {
        self.branches
            .iter()
            .find_map(|(_, p)| p.state.shared_view(path))
    }
    pub(super) fn position(&self, id: usize) -> usize {
        self.order.iter().position(|&x| x == id).unwrap()
    }
}

// Cuts are in creation order, including the original two-way split.
// Remove the last cut involving the closed slot. Its sibling takes the
// space, including any subtree that was subsequently attached to it.
fn collapse(
    order: &mut Vec<usize>,
    cuts: &mut Vec<(usize, bool, u16)>,
    removed: usize,
) -> (usize, usize, usize) {
    let dead = order.iter().position(|&x| x == removed).unwrap();
    let i = cuts
        .iter()
        .enumerate()
        .rfind(|(i, c)| c.0 == dead || i + 1 == dead)
        .unwrap()
        .0;
    let (parent, _, _) = cuts.remove(i);
    if dead == parent {
        order[parent] = order[i + 1];
    }
    order.remove(i + 1);
    for (slot, _, _) in cuts {
        if *slot == i + 1 {
            *slot = parent;
        } else if *slot > i + 1 {
            *slot -= 1;
        }
    }
    let last = order.len();
    for x in order {
        if *x == last {
            *x = removed;
        }
    }
    (dead, i + 1, parent)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Pick {
    Note(String),
    File(String),
    Blank(usize),
    Current,
    New,
    Close,
}

impl Desk {
    pub(super) fn capture_grid(&self, cx: &App) -> Option<vault::GroupGrid> {
        if self.grid.branches.is_empty() || self.split.is_none() {
            return None;
        }
        let branches = self
            .grid
            .branches
            .iter()
            .map(|(slot, p)| {
                let mut s = self.capture_pane(p, cx)?;
                s.current.clear();
                Some((*slot, s))
            })
            .collect::<Option<_>>()?;
        Some(vault::GroupGrid {
            order: self.grid.order.clone(),
            branches,
        })
    }
    pub(super) fn restore_grid(
        &mut self,
        grid: vault::GroupGrid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.split.is_none() {
            return;
        }
        self.grid.order = grid.order;
        for (slot, mut state) in grid.branches {
            state
                .other
                .retain(|v| self.tabs.iter().any(|t| t.n.path == v.path));
            state.empty_slots.retain_notes(state.other.len());
            state
                .file_slots
                .retain(|(p, _)| self.file_items().iter().any(|(file, _)| file == p));
            state
                .shared
                .retain(|v| state.file_slots.iter().any(|(p, _)| p == v.path()));
            if state.other.is_empty() && state.file_slots.is_empty() && state.empty_tabs.is_empty()
            {
                state.empty_tabs.push(true);
            }
            let pane = self.make_pane(state, w, cx);
            let target = PaneTarget::Branch(pane.mirror.entity_id());
            self.grid.branches.push((slot, pane));
            self.reload_reader(target, cx);
        }
    }
    pub(super) fn add_branch(&mut self, down: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.split else { return };
        let side = p.state.second_active as usize;
        let file = self.active_file_path();
        if file
            .as_ref()
            .is_some_and(|p| self.files_out.contains_key(p))
        {
            return;
        }
        let note = self
            .tabs
            .get(self.active)
            .filter(|_| file.is_none() && self.empty_index().is_none());
        let state = Split {
            current: vec![],
            other: note.map(|t| t.capture_main(cx)).into_iter().collect(),
            selected: note.map(|t| t.n.path.clone()).unwrap_or_default(),
            reading: note.is_some_and(|t| t.reading),
            stacked: false,
            second_active: false,
            ratio: 500,
            down,
            empty_tabs: if note.is_none() && file.is_none() {
                vec![true]
            } else {
                vec![]
            },
            empty_slots: Default::default(),
            back: vec![],
            ahead: vec![],
            file_slots: file.iter().map(|p| (p.clone(), 0)).collect(),
            shared: file
                .iter()
                .filter_map(|path| FileView::get(self, path))
                .collect(),
            selected_file: file,
        };
        let mut pane = self.make_pane(state, w, cx);
        if pane.state.empty_tabs.contains(&true)
            && self.selected_link(false).is_some()
            && let Some(link) = self.duplicate_main_link(cx)
        {
            pane.branch_links.links.insert(0, link);
        }
        self.append_branch(side, pane, cx);
    }

    fn append_branch(&mut self, side: usize, pane: Pane, cx: &mut Context<Self>) {
        self.file_slots = self.group_file_slots(false);
        if self.grid.order.is_empty() {
            self.grid.order = vec![0, 1];
        }
        let slot = self.grid.position(side);
        self.grid.order.push(self.grid.order.len());
        let target = PaneTarget::Branch(pane.mirror.entity_id());
        self.grid.branches.push((slot, pane));
        self.reload_reader(target, cx);
        cx.notify();
    }
    pub(super) fn note_to_right(
        &mut self,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self.jump_busy(cx) || !self.guard_file_edit(cx) || !self.sync(w, cx) {
            return Err("Завершите правку перед открытием группы".into());
        }
        // Keep one writer even if the selected note is already open in another group.
        let visit = if let Some(t) = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .find(|t| t.n.path == path)
        {
            let source = t.e.entity_id();
            let from = self.selected_link(false).filter(|l| l.source == source);
            let view = self
                .duplicate_view(source, from.map(|l| l.as_ref()), cx)
                .ok_or("Дождитесь открытия исходной заметки")?;
            vault::Visit::At(Box::new(view))
        } else {
            let tab = self.tab(self.v.read(path)?, w, cx);
            self.linked_sources.insert(tab.e.entity_id(), tab);
            vault::Visit::Path(path.to_owned())
        };
        let link = self
            .restore_mirrors([(0, visit)].into(), 1)
            .remove(&0)
            .ok_or("Источник заметки недоступен")?;
        self.dismiss_picker(w, cx);
        let mut state = Split {
            current: vec![],
            other: vec![],
            selected: String::new(),
            shared: vec![],
            selected_file: None,
            file_slots: vec![],
            empty_tabs: vec![true],
            empty_slots: Default::default(),
            stacked: false,
            reading: false,
            ratio: 500,
            down: false,
            second_active: false,
            back: vec![],
            ahead: vec![],
        };
        if let Some(p) = &self.split {
            let side = usize::from(p.state.second_active);
            let mut pane = self.make_pane(state, w, cx);
            pane.branch_links.links.insert(0, link.clone());
            let i = self.grid.branches.len();
            self.append_branch(side, pane, cx);
            self.pick_branch(i, Pick::Current, w, cx);
        } else {
            state.current = self.tabs.iter().map(|t| t.n.path.clone()).collect();
            self.file_slots = self.group_file_slots(false);
            self.main_links[1].links.insert(0, link.clone());
            self.restore_split(state, w, cx);
            self.switch_group(None, w, cx);
        }
        if self
            .selected_link(false)
            .is_some_and(|l| l.visit_id == link.visit_id)
        {
            if let Some(input) = link.prepare(self, cx) {
                let editor = link.sync_editor(input, w, cx);
                editor.update(cx, |e, cx| e.focus(w, cx));
            }
            self.visit_document(path);
        }
        cx.notify();
        Ok(())
    }

    // Move the two fully interactive pane roles among physical leaves.
    // The active pane remains intact until the incoming group is ready.
    fn install_secondary(
        &mut self,
        mut incoming: Split,
        base: &Split,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        incoming.current.clone_from(&base.current);
        incoming.second_active = base.second_active;
        incoming.down = base.down;
        incoming.ratio = base.ratio;
        incoming.shared.retain(|v| {
            if self.file_slots.iter().any(|(p, _)| p == v.path()) {
                true
            } else {
                v.clone()
                    .put(&mut self.boards, &mut self.bases, &mut self.pdf.tabs);
                false
            }
        });
        self.restore_split(incoming, w, cx);
    }
    pub(super) fn promote_branch(
        &mut self,
        mut base: Split,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut cuts = vec![(0, base.down, base.ratio)];
        cuts.extend(
            self.grid
                .branches
                .iter()
                .map(|(slot, p)| (*slot, p.state.down, p.state.ratio)),
        );
        let (dead, removed, parent) = collapse(
            &mut self.grid.order,
            &mut cuts,
            usize::from(!base.second_active),
        );
        for tab in &mut self.linked_backlinks {
            tab.slot = tab.slot.and_then(|slot| {
                if slot == dead {
                    None
                } else if slot == removed {
                    Some(parent)
                } else {
                    Some(slot - usize::from(slot > removed))
                }
            });
        }
        let (_, pane) = self.grid.branches.pop().unwrap();
        let incoming = self.capture_pane(&pane, cx).unwrap_or(pane.state);
        (_, base.down, base.ratio) = cuts[0];
        for ((target, p), (slot, down, ratio)) in
            self.grid.branches.iter_mut().zip(cuts.into_iter().skip(1))
        {
            *target = slot;
            p.state.down = down;
            p.state.ratio = ratio;
        }
        if self.grid.branches.is_empty() {
            base.second_active = self.grid.position(base.second_active as usize) == 1;
            self.grid.order.clear();
        }
        self.main_links[1] = pane.branch_links;
        self.install_secondary(incoming, &base, w, cx);
        if let Some(p) = &mut self.split {
            reading::retain_folds(&pane.page, &mut p.page);
        }
    }
    fn stage_secondary(
        &mut self,
        i: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(usize, Option<String>)> {
        let (_, pane) = self.grid.branches.get(i)?;
        let incoming = self.capture_pane(pane, cx)?;
        let mut old = self.capture_split(cx)?;
        let side = usize::from(!old.second_active);
        self.file_slots = self.group_file_slots(false);
        old.shared = old
            .file_slots
            .iter()
            .filter_map(|(path, _)| {
                old.shared_view(path)
                    .cloned()
                    .or_else(|| FileView::get(self, path))
            })
            .collect();
        let mut parked = old.clone();
        parked.current.clear();
        parked.down = incoming.down;
        parked.ratio = incoming.ratio;
        let mut replacement = self.make_pane(parked, w, cx);
        replacement.branch_links = std::mem::take(&mut self.main_links[1]);
        let target = PaneTarget::Branch(replacement.mirror.entity_id());
        let previous = std::mem::replace(&mut self.grid.branches[i].1, replacement);
        self.reload_reader(target, cx);
        if let Some(p) = &self.split {
            reading::retain_folds(&p.page, &mut self.grid.branches[i].1.page);
        }
        let (a, b) = (self.grid.position(side), self.grid.position(i + 2));
        self.grid.order.swap(a, b);
        let resume = incoming.selected_file.clone();
        self.main_links[1] = previous.branch_links;
        self.install_secondary(incoming, &old, w, cx);
        if let Some(p) = &mut self.split {
            reading::retain_folds(&previous.page, &mut p.page);
        }
        Some((side, resume))
    }
    // A pin follows the editor. Prefer its local view when the file is
    // mirrored, otherwise activate an existing group without inserting a tab.
    pub(super) fn visit_panel_note(
        &mut self,
        path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .split
            .as_ref()
            .is_none_or(|p| p.state.current.contains(&path))
        {
            self.navigate(path, w, cx);
        } else if self
            .split
            .as_ref()
            .is_some_and(|p| p.state.other.iter().any(|v| v.path == path))
        {
            self.switch_group(Some(path), w, cx);
        } else if let Some(i) = self
            .grid
            .branches
            .iter()
            .position(|(_, p)| p.state.other.iter().any(|v| v.path == path))
        {
            self.pick_branch(i, Pick::Note(path), w, cx);
        }
    }

    pub(super) fn pick_branch(
        &mut self,
        i: usize,
        pick: Pick,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_file_edit(cx) {
            return;
        }
        if self.review.is_some()
            || self.move_progress.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
            || !self.sync(w, cx)
        {
            return;
        }
        self.sync_mirror(w, cx);
        let Some((side, resume)) = self.stage_secondary(i, w, cx) else {
            return;
        };
        match pick {
            Pick::File(path) => self.activate_file(path, true, w, cx),
            Pick::Note(path) => self.switch_group(Some(path), w, cx),
            Pick::Blank(k) => self.activate_other_empty(Some(k), w, cx),
            Pick::New => self.activate_other_empty(None, w, cx),
            Pick::Current | Pick::Close => {
                if let Some(page) = self.peer_web() {
                    self.action(Cmd::SwitchGroup, w, cx);
                    if self.web.active != Some(page) {
                        return;
                    }
                } else if let Some(path) = resume {
                    self.activate_file(path, true, w, cx)
                } else {
                    self.switch_group(None, w, cx);
                }
                if matches!(pick, Pick::Close)
                    && self
                        .split
                        .as_ref()
                        .is_some_and(|p| p.state.second_active as usize == side)
                {
                    self.action(Cmd::Close, w, cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn branch_items(s: &Split) -> Vec<(String, bool, Pick)> {
        let blank = s.empty_tabs.contains(&true);
        let mut files = s.file_slots.iter().peekable();
        let mut items = vec![];
        let notes = s.other.len();
        let total = notes + s.empty_tabs.len();
        for rank in 0..=total {
            while let Some((path, _)) = files.next_if(|(_, at)| *at <= rank || rank == total) {
                items.push((
                    path.clone(),
                    s.selected_file.as_ref() == Some(path),
                    Pick::File(path.clone()),
                ));
            }
            if rank < total {
                let j = s.empty_slots.logical(rank, notes, 0);
                if j < notes {
                    let path = &s.other[j].path;
                    items.push((
                        path.clone(),
                        !blank && s.selected_file.is_none() && *path == s.selected,
                        Pick::Note(path.clone()),
                    ));
                } else {
                    items.push((
                        "Новая вкладка".into(),
                        s.empty_tabs[j - notes],
                        Pick::Blank(j - notes),
                    ));
                }
            }
        }
        items
    }
    fn branch_panel(&self, i: usize, p: &Pane, cx: &Context<Self>) -> Div {
        let s = &p.state;
        let blank = s.empty_tabs.contains(&true);
        let items = Self::branch_items(s);
        let web = self.row_web(&p.branch_links);
        let selected = items
            .iter()
            .position(|(_, active, _)| *active && web.is_none());
        let mut tabs = self.branch_strip(i, p, selected, cx);
        let button = |id: usize, title: String, active: bool, pick: Pick| {
            let highlight = self.chrome_hover();
            div()
                .id(("branch-tab", id))
                .flex_none()
                .max_w(px(188.))
                .truncate()
                .mt_1()
                .h(px(36.))
                .py_2()
                .px_2()
                .cursor_pointer()
                .rounded_t_md()
                .when(active, |d| d.bg(self.tab_surface()))
                .when(!active, |d| {
                    d.text_color(self.muted_text())
                        .hover(move |d| d.bg(highlight))
                })
                .child(title)
                .on_click(
                    cx.listener(move |desk, _, w, cx| desk.pick_branch(i, pick.clone(), w, cx)),
                )
        };
        let count = items.len();
        for (index, (title, active, pick)) in items.into_iter().enumerate() {
            let linked = match &pick {
                Pick::Blank(slot) => p.branch_links.links.get(slot),
                _ => None,
            };
            let title = linked.map_or(title, |l| l.path(self).to_owned());
            let name = if let Some(link) = linked {
                format!(
                    "{}↗ {}",
                    if link.pinned.get() { "◆ " } else { "" },
                    title
                        .rsplit('/')
                        .next()
                        .unwrap_or_default()
                        .trim_end_matches(".md")
                )
            } else if matches!(pick, Pick::File(_)) {
                file_tabs::file_title(&title)
            } else {
                title
                    .rsplit('/')
                    .next()
                    .unwrap()
                    .trim_end_matches(".md")
                    .to_owned()
            };
            let name = if matches!(&pick, Pick::Note(path) if s.other.iter().any(|v|v.path == *path && v.pinned))
            {
                format!("◆ {name}")
            } else {
                name
            };
            let drag = BranchDrag::new(i, p, index, pick.clone(), name.clone());
            let desk = cx.weak_entity();
            let attachment = if let Pick::File(path) = &pick {
                Some(path.clone())
            } else {
                None
            };
            let header = button(index, name, active && web.is_none(), pick)
                .on_drag(drag, move |d, _, w, cx| {
                    tabs::begin_drag(d, desk.clone(), w.window_handle(), w, cx)
                })
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(title.clone()).build(w, cx)
                });
            #[cfg(all(test, windows))]
            let header = if index == 0 {
                smoke::toolbar_point(header, 188100 + i)
            } else {
                header
            };
            if let Some(path) = attachment {
                let owner = cx.weak_entity();
                let id = p.mirror.entity_id();
                tabs = tabs.child(header.context_menu(move |menu, _, cx| {
                    let Some(desk) = owner.upgrade() else {
                        return menu;
                    };
                    let linked = desk.read(cx).files_out.contains_key(&path);
                    let label = if linked {
                        "Перейти в отдельное окно"
                    } else {
                        "Открыть в новом окне"
                    };
                    let path = path.clone();
                    menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                        desk.update(cx, |s, cx| {
                            if s.review.is_none()
                                && s.move_progress.is_none()
                                && s.grid.branches.get(i).is_some_and(|(_, p)| {
                                    p.mirror.entity_id() == id
                                        && p.state.shared_view(&path).is_some()
                                })
                                && s.sync(w, cx)
                            {
                                s.detach_file(path.clone(), None, w, cx);
                            }
                        });
                    }))
                }));
            } else {
                tabs = tabs.child(header);
            }
        }
        let target = PaneTarget::Branch(p.mirror.entity_id());
        let bar = div()
            .flex()
            .flex_none()
            .h(px(40.))
            .items_center()
            .bg(self.panel())
            .px_1()
            .child(tabs)
            .when(
                !self.workspace.header && web.is_none() && !blank && p.file.is_none(),
                |d| d.child(self.note_actions(target, s.reading, cx)),
            )
            .child(button(count, "＋".into(), false, Pick::New))
            .child(button(count + 1, "×".into(), false, Pick::Close));
        let body = div()
            .flex()
            .min_w_0()
            .min_h_0()
            .flex_1()
            .overflow_hidden()
            .relative();
        let body = if let Some(page) = web {
            body.child(self.peer_web_view(page, target, cx))
        } else if blank {
            body.child(self.empty_view(target, cx))
        } else if let Some(view) = &p.file {
            let content = self.file_content(view, cx);
            body.child(div().absolute().inset_0().child(content)).child(
                div()
                    .id("branch-cover")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .cursor_pointer()
                    .on_click(
                        cx.listener(move |s, _, w, cx| s.pick_branch(i, Pick::Current, w, cx)),
                    ),
            )
        } else {
            self.inactive_note(p, target, cx)
        };
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(
                div()
                    .id(("branch", i))
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(bar)
                    .child(body),
            )
    }
    pub(super) fn branch_views(&self, active: Div, other: Div, cx: &Context<Self>) -> (Div, Div) {
        let side = self.split.as_ref().unwrap().state.second_active as usize;
        if self.grid.branches.is_empty() {
            return (
                self.with_linked_slot(active, side, cx),
                self.with_linked_slot(other, 1 - side, cx),
            );
        }
        let mut leaves = vec![Some(active), Some(other)];
        leaves.swap(side, 0);
        leaves.extend(
            self.grid
                .branches
                .iter()
                .enumerate()
                .map(|(i, (_, p))| Some(self.branch_panel(i, p, cx))),
        );
        let mut slots: Vec<_> = self
            .grid
            .order
            .iter()
            .enumerate()
            .map(|(slot, &id)| {
                leaves[id]
                    .take()
                    .map(|d| self.with_linked_slot(d, slot, cx))
            })
            .collect();
        for (i, (parent, p)) in self.grid.branches.iter().enumerate().rev() {
            let first = slots[*parent].take().unwrap();
            let second = slots[i + 2].take().unwrap();
            let ratio = p.state.ratio as f32 / 1000.;
            let bounds = p.bounds.clone();
            let divider = div()
                .id(("branch-divider", i))
                .flex_none()
                .bg(self.chrome_line())
                .hover(|d| d.bg(self.accent()))
                .when(p.state.down, |d| d.h(px(5.)).cursor(CursorStyle::ResizeRow))
                .when(!p.state.down, |d| {
                    d.w(px(5.)).cursor(CursorStyle::ResizeColumn)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                        if let Some((_, pane)) = s.grid.branches.get_mut(i) {
                            pane.resizing =
                                (e.click_count == 1).then_some((e.position, pane.state.ratio));
                            if e.click_count == 2 {
                                pane.state.ratio = 500;
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }),
                );
            slots[*parent] = Some(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .when(p.state.down, |d| d.flex_col())
                    .child(
                        canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                            .absolute()
                            .inset_0(),
                    )
                    .child(first.flex_basis(relative(ratio)))
                    .child(divider)
                    .child(second.flex_basis(relative(1. - ratio))),
            );
        }
        slots.swap(side, 0);
        (slots[0].take().unwrap(), slots[1].take().unwrap())
    }
}
#[cfg(test)]
mod tests {
    use super::collapse;
    #[test]
    fn closing_any_leaf_preserves_a_valid_split_sequence() {
        for a in 0..2 {
            for b in 0..3 {
                for c in 0..4 {
                    for id in 0..2 {
                        let mut cuts = vec![
                            (0, false, 600),
                            (a, true, 450),
                            (b, false, 320),
                            (c, true, 500),
                        ];
                        let mut order = vec![3, 4, 0, 2, 1];
                        collapse(&mut order, &mut cuts, id);
                        assert!(cuts.iter().enumerate().all(|(i, c)| c.0 <= i));
                        order.sort();
                        assert_eq!(order, [0, 1, 2, 3]);
                    }
                }
            }
        }
    }
}
