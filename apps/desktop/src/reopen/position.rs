use super::*;

enum Anchor {
    Blank(std::rc::Weak<std::cell::RefCell<vault::QuickTab>>),
    Note(String),
    File(String),
    Link(u64),
    Graph(EntityId),
    Page(std::rc::Weak<()>),
}

pub(crate) struct Place {
    group: Arc<()>,
    split: Option<Side>,
    pub(crate) visual: usize,
    // Page headers count for selection after close, but not for determining
    // the insertion point among documents after the page list has changed.
    pub(super) document_slot: usize,
    pub(super) file_pinned: bool,
    left: Option<Anchor>,
    right: Option<Anchor>,
}

impl Place {
    pub(super) fn relocate(&mut self, old: &str, new: &str) {
        for anchor in self.left.iter_mut().chain(&mut self.right) {
            if let Anchor::Note(p) | Anchor::File(p) = anchor
                && let Some(path) = vault::relocated(p, old, new)
            {
                *p = path;
            }
        }
    }
    // A detached strip disappears on close. Anchor its blank slots to the
    // adjacent returning notes when they still belong to the receiving group.
    pub(crate) fn from_window(
        d: &Desk,
        visual: usize,
        left: Option<&str>,
        right: Option<&str>,
    ) -> Self {
        Self {
            group: d.main_links[0].group.clone(),
            split: None,
            file_pinned: false,
            visual,
            document_slot: visual,
            left: left.map(|p| Anchor::Note(p.to_owned())),
            right: right.map(|p| Anchor::Note(p.to_owned())),
        }
    }

    pub(crate) fn beside_slot(
        &mut self,
        visit: Option<u64>,
        quick: Option<&tabs::QuickTab>,
        right: bool,
    ) {
        let anchor = visit
            .map(Anchor::Link)
            .or_else(|| quick.map(|q| Anchor::Blank(std::rc::Rc::downgrade(q))));
        if right {
            self.right = anchor;
        } else {
            self.left = anchor;
        }
    }

    pub(crate) fn capture(d: &Desk, other: bool, index: usize, blank: bool) -> Self {
        let notes = d.strip_tabs(other);
        let row = d.pane_row(notes.len(), other);
        let key = if blank {
            row.blank_start() + index
        } else {
            index
        };
        let keys: Vec<_> = row
            .order
            .iter()
            .copied()
            .filter(|&k| k != row.notes)
            .collect();
        let visual = keys.iter().position(|&k| k == key).unwrap_or(keys.len());
        let is_document = |id: usize| row.document(id) || row.file(id).is_some();
        let document_slot = keys[..visual].iter().filter(|&&id| is_document(id)).count();
        let keys: Vec<_> = keys.into_iter().filter(|&id| is_document(id)).collect();
        let anchor = |k: &usize| {
            if let Some(t) = notes.get(*k) {
                return Some(Anchor::Note(t.n.path.clone()));
            }
            if let Some(i) = row.file(*k) {
                return Some(Anchor::File(row.files[i].0.to_owned()));
            }
            let i = k.checked_sub(row.blank_start())?;
            d.main_links[other as usize]
                .links
                .get(&i)
                .map(|l| Anchor::Link(l.visit_id))
                .or_else(|| {
                    d.main_links[other as usize]
                        .quick_tabs
                        .get(&i)
                        .map(|q| Anchor::Blank(std::rc::Rc::downgrade(q)))
                })
        };
        Self {
            group: d.main_links[other as usize].group.clone(),
            split: d.split.as_ref().map(|p| Side {
                second: p.state.second_active != other,
                down: p.state.down,
                ratio: p.state.ratio,
                stacked: if other { p.state.stacked } else { d.stacked },
            }),
            file_pinned: false,
            visual,
            document_slot,
            left: document_slot
                .checked_sub(1)
                .and_then(|i| keys.get(i))
                .and_then(anchor),
            right: keys.get(document_slot + 1).and_then(anchor),
        }
    }

    // WindowRow follows a group through swaps, including grid branches. A
    // vanished side of a two-way split can be restored without cloning a note.
    pub(crate) fn page(d: &Desk, index: usize) -> Self {
        let group = d.page_owner(index);
        let same = |&i: &usize| Arc::ptr_eq(d.page_owner(i), group);
        let visual = (0..index).filter(same).count();
        let mut place = Self::from_window(d, visual, None, None);
        place.group = group.clone();
        let key = |i| d.web.key(i).map(Anchor::Page);
        place.left = (0..index).rev().find(same).and_then(key);
        place.right = (index + 1..d.web.items.len()).find(same).and_then(key);
        place
    }

    pub(super) fn visual_group(&self, d: &Desk) -> Option<usize> {
        d.graph_groups()
            .iter()
            .position(|g| Arc::ptr_eq(g, &self.group))
            .map(|i| i + 1)
    }

    // Only the reopened instance moves. Other groups can be interleaved in
    // storage and the exact same URL can occur on either side of the gap.
    pub(super) fn page_slot(&self, d: &Desk, appended: usize) -> usize {
        let peers: Vec<_> = (0..appended)
            .filter(|&i| Arc::ptr_eq(d.page_owner(i), &d.main_links[0].group))
            .collect();
        let find = |anchor: &Anchor| {
            let Anchor::Page(key) = anchor else {
                return None;
            };
            d.web.locate(key).filter(|i| peers.contains(i))
        };
        if Arc::ptr_eq(&self.group, &d.main_links[0].group) {
            if let Some(i) = self.right.as_ref().and_then(find) {
                return i;
            }
            if let Some(i) = self.left.as_ref().and_then(find) {
                return i + 1;
            }
        }
        peers.get(self.visual).copied().unwrap_or(appended)
    }

    pub(crate) fn graph(d: &Desk, g: &graph::Graph) -> Self {
        let group = d.graph_owner(g);
        let ids: Vec<_> = d
            .graph_tabs()
            .filter(|tab| Arc::ptr_eq(&d.graph_owner(tab), &group))
            .map(|tab| tab.query.entity_id())
            .collect();
        let visual = ids
            .iter()
            .position(|id| *id == g.query.entity_id())
            .unwrap_or(ids.len());
        let mut place = Self::from_window(d, visual, None, None);
        place.group = group;
        place.left = visual
            .checked_sub(1)
            .and_then(|i| ids.get(i))
            .copied()
            .map(Anchor::Graph);
        place.right = ids.get(visual + 1).copied().map(Anchor::Graph);
        place
    }

    /// The new active graph has just been appended. Only parked graphs
    /// participate in resolving its place, even if the old group disappeared.
    pub(super) fn graph_slot(&self, d: &Desk) -> usize {
        let group = &d.main_links[0].group;
        let peers: Vec<_> = d
            .extra_graphs
            .iter()
            .enumerate()
            .filter(|(_, g)| Arc::ptr_eq(&d.graph_owner(g), group))
            .map(|(slot, g)| (slot, g.query.entity_id()))
            .collect();
        let find = |anchor: &Anchor| {
            let Anchor::Graph(id) = anchor else {
                return None;
            };
            peers
                .iter()
                .find(|(_, other)| id == other)
                .map(|(slot, _)| *slot)
        };
        self.right
            .as_ref()
            .and_then(find)
            .or_else(|| self.left.as_ref().and_then(find).map(|slot| slot + 1))
            .or_else(|| peers.get(self.visual).map(|(slot, _)| *slot))
            .or_else(|| peers.last().map(|(slot, _)| slot + 1))
            .unwrap_or(d.extra_graphs.len())
    }

    pub(super) fn can_restore_split(&self, d: &Desk) -> bool {
        self.split.is_some()
            && d.split.is_none()
            && !Arc::ptr_eq(&self.group, &d.main_links[0].group)
            && !(d.tabs.is_empty()
                && d.empty_tabs.is_empty()
                && d.group_file_slots(false).is_empty())
    }

    pub(super) fn focus(
        &self,
        d: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
        if Arc::ptr_eq(&self.group, &d.main_links[0].group) {
            return Ok(());
        }
        if d.split.is_some() {
            let target = if Arc::ptr_eq(&self.group, &d.main_links[1].group) {
                Some(PaneTarget::Secondary)
            } else {
                d.grid
                    .branches
                    .iter()
                    .find(|(_, p)| Arc::ptr_eq(&self.group, &p.branch_links.group))
                    .map(|(_, p)| PaneTarget::Branch(p.mirror.entity_id()))
            };
            if let Some(target) = target
                && (!target.focus(d, w, cx) || !Arc::ptr_eq(&self.group, &d.main_links[0].group))
            {
                return Err("Не удалось активировать группу вкладок".into());
            }
            return Ok(());
        }
        let Some(side) = &self.split else {
            return Ok(());
        };
        if !self.can_restore_split(d) {
            return Ok(());
        }
        let state = Split {
            current: d.tabs.iter().map(|t| t.n.path.clone()).collect(),
            other: vec![],
            selected: String::new(),
            reading: false,
            shared: vec![],
            selected_file: None,
            file_slots: vec![],
            empty_tabs: vec![true],
            empty_slots: Default::default(),
            second_active: !side.second,
            down: side.down,
            ratio: side.ratio,
            stacked: side.stacked,
            back: vec![],
            ahead: vec![],
        };
        d.main_links[1].group = self.group.clone();
        d.restore_split(state, w, cx);
        d.switch_group(None, w, cx);
        if !Arc::ptr_eq(&self.group, &d.main_links[0].group) {
            return Err("Не удалось восстановить группу".into());
        }
        // Remove the temporary slot before placing the closed item.
        d.empty_tabs.remove(0);
        d.empty_slots.remove(0);
        Ok(())
    }

    pub(super) fn file(d: &Desk, path: &str) -> Self {
        Self::file_in(d, path, false)
    }

    pub(crate) fn file_in(d: &Desk, path: &str, other: bool) -> Self {
        let n = d.strip_tabs(other).len();
        let k = d
            .file_items()
            .iter()
            .position(|(p, _)| *p == path)
            .unwrap_or_default();
        let mut place = Self::capture(d, other, n + 1 + k, false);
        place.file_pinned = d.main_links[other as usize].file_pins.contains(path);
        place
    }

    pub(super) fn insert_file(&self, d: &mut Desk, path: &str) {
        let pos = self.boundary(d);
        let row = d.pane_row(d.group_tabs().len(), false);
        let rank = row.order[..pos]
            .iter()
            .filter(|&&id| row.document(id))
            .count();
        let at = row.order[..pos]
            .iter()
            .filter(|&&id| row.file(id).is_some())
            .count();
        let mut files = row.slots(&row.order);
        files.insert(at, (path.to_owned(), rank));
        d.file_slots = files;
    }

    pub(super) fn insert_rank(&self, d: &mut Desk) -> usize {
        d.blank_boundary(false, d.group_tabs().len(), self.boundary(d), None)
    }

    fn boundary(&self, d: &Desk) -> usize {
        let notes = d.group_tabs();
        let n = notes.len();
        let row = d.pane_row(n, false);
        let find = |a: &Anchor| {
            let key = match a {
                Anchor::Graph(_) | Anchor::Page(_) => return None,
                Anchor::Note(path) => notes.iter().position(|t| t.n.path == *path)?,
                Anchor::File(path) => n + 1 + row.files.iter().position(|(p, _)| *p == path)?,
                Anchor::Blank(slot) => {
                    let slot = slot.upgrade()?;
                    row.blank_start()
                        + *d.main_links[0]
                            .quick_tabs
                            .iter()
                            .find(|(_, q)| std::rc::Rc::ptr_eq(q, &slot))?
                            .0
                }
                Anchor::Link(id) => {
                    row.blank_start()
                        + *d.main_links[0]
                            .links
                            .iter()
                            .find(|(_, l)| l.visit_id == *id)?
                            .0
                }
            };
            row.order.iter().position(|&k| k == key)
        };
        self.right
            .as_ref()
            .and_then(find)
            .or_else(|| self.left.as_ref().and_then(find).map(|i| i + 1))
            .or_else(|| {
                row.order
                    .iter()
                    .enumerate()
                    .filter(|(_, k)| row.document(**k) || row.file(**k).is_some())
                    .nth(self.document_slot)
                    .map(|(i, _)| i)
            })
            .unwrap_or(row.order.len())
    }
}

impl Desk {
    // Prefer the tab that slid into the gap, or the previous one at the end.
    // This is a selection after removal, not a navigation history entry.
    pub(crate) fn select_neighbor(
        &mut self,
        visual: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let notes = self.group_tabs();
        let row = self.pane_row(notes.len(), false);
        // The global strip also lists pages displayed in other groups. Automatic
        // selection must not pull those pages out of their current panes.
        let web_start = row.notes + 1 + row.files.len();
        let local = |key: usize| {
            key < web_start
                || key >= row.blank_start()
                || !self.parked_pages().any(|page| page == key - web_start)
        };
        let keys = row.order.iter().copied().filter(|&k| k != row.notes);
        let Some(key) = keys
            .clone()
            .skip(visual)
            .find(|&k| local(k))
            .or_else(|| keys.rev().find(|&k| local(k)))
        else {
            return false;
        };
        if let Some(t) = notes.get(key) {
            self.open(t.n.path.clone(), w, cx);
        } else if let Some(i) = row.file(key) {
            self.activate_file(row.files[i].0.to_owned(), false, w, cx);
        } else if key >= row.blank_start() {
            self.show_empty(Some(key - row.blank_start()), w, cx);
        } else {
            self.select_web(key - web_start, w, cx);
        }
        true
    }
}
