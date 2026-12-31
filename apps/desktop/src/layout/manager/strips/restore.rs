//! Reconcile ordinal strip positions with the documents that actually reopened.
use super::*;
use vault::StripPosition;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Document(String),
    Blank(usize),
    Page(String),
    Graph(usize),
}

// Duplicate web destinations are distinguished by occurrence within the group.
fn positions(keys: &[Key]) -> BTreeMap<(&Key, usize), usize> {
    let mut seen = BTreeMap::new();
    keys.iter()
        .enumerate()
        .map(|(i, k)| {
            let n = seen.entry(k).or_insert(0);
            *n += 1;
            ((k, *n), i)
        })
        .collect()
}

fn remap(mut pos: StripPosition, old: &[Key], new: &[Key]) -> Option<StripPosition> {
    if old.len() != pos.count || pos.first >= old.len() || pos.active >= old.len() || new.len() < 2
    {
        return None;
    }
    if old == new {
        return Some(pos);
    }
    let current = positions(new);
    let mut mapped = vec![None; old.len()];
    for (key, index) in positions(old) {
        mapped[index] = current.get(&key).copied();
    }
    // A replacement active tab should use the default reveal policy.
    let active = mapped[pos.active]?;
    let first = (pos.first..old.len())
        .chain((0..pos.first).rev())
        .find_map(|i| mapped[i].filter(|&j| !pos.stacked || j <= active))?;
    if mapped[pos.first] != Some(first) {
        pos.clipped = 0;
    }
    pos.active = active;
    pos.first = first;
    pos.count = new.len();
    Some(pos)
}

#[derive(Default)]
pub(in crate::layout) struct StripOrder(BTreeMap<Owner, Vec<Key>>);

impl StripOrder {
    pub(in crate::layout) fn saved(data: &Layout) -> Self {
        let mut order = Self::default();
        if data.group_strips.is_empty() && data.window_strips.is_empty() {
            return order;
        }
        let mut blanks = BTreeMap::new();
        for slot in slots(data) {
            match slot.owner {
                Owner::Group(n) if data.group_strips.contains_key(&(n - 1)) => {}
                Owner::Window(n) if data.window_strips.contains_key(&(n - 1)) => {}
                _ => continue,
            }
            let key = match slot.kind {
                "note" | "file" => Key::Document(slot.path),
                _ => {
                    let i = blanks.entry(slot.owner).or_insert(0);
                    *i += 1;
                    Key::Blank(*i - 1)
                }
            };
            order.0.entry(slot.owner).or_default().push(key);
        }
        let panes = preview::panes(data);
        for &i in data.group_strips.keys() {
            let group = i + 1;
            let visual = panes
                .iter()
                .find(|p| p.group == group)
                .map_or(group, |p| p.visual_group);
            let keys = order.0.entry(Owner::Group(group)).or_default();
            let pages = data
                .pages
                .iter()
                .filter(|p| p.group == visual)
                .map(|p| Key::Page(p.target.clone()));
            // The main strip places web tabs ahead of trailing pathless slots.
            let at = if i == 0 {
                let notes = data
                    .split
                    .as_ref()
                    .map_or(data.tabs.len(), |s| s.current.len());
                let tail = data.empty_slots.tail(notes);
                keys.iter()
                    .position(|k| *k == Key::Blank(tail))
                    .unwrap_or(keys.len())
            } else {
                keys.len()
            };
            keys.splice(at..at, pages);
            let graphs = preview::graphs(data)
                .filter(|g| g.group == Some(visual))
                .count();
            keys.extend((0..graphs).map(Key::Graph));
        }
        order
    }

    pub(super) fn document(&self, owner: Owner, count: usize, index: usize) -> Option<String> {
        let keys = self.0.get(&owner).filter(|keys| keys.len() == count)?;
        match keys.get(index)? {
            Key::Document(path) => Some(path.clone()),
            _ => None,
        }
    }

    pub(in crate::layout) fn window<'a>(
        &self,
        leader: usize,
        pos: StripPosition,
        paths: impl Iterator<Item = &'a str>,
    ) -> Option<StripPosition> {
        let keys = self.0.get(&Owner::Window(leader + 1))?;
        let kept: BTreeSet<_> = paths.collect();
        // EmptySlots::compact_window preserves the relative order of every
        // surviving member, including pathless slots between missing notes.
        let current = keys
            .iter()
            .filter(|k| match k {
                Key::Document(path) => kept.contains(path.as_str()),
                _ => true,
            })
            .cloned()
            .collect::<Vec<_>>();
        remap(pos, keys, &current)
    }

    pub(in crate::layout) fn restore_groups(
        &self,
        desk: &Desk,
        anchors: &mut BTreeMap<usize, StripPosition>,
    ) {
        self.reconcile(desk, anchors, false);
    }

    // The session may omit unremembered pages. Do not retain their positions
    // or store their destinations in a layout, even as scroll anchors.
    pub(in crate::layout) fn capture_groups(desk: &Desk, data: &mut Layout) {
        if data.group_strips.is_empty() || desk.web.items.len() == data.pages.len() {
            return;
        }
        Self::saved(data).reconcile(desk, &mut data.group_strips, true);
    }

    fn reconcile(&self, desk: &Desk, anchors: &mut BTreeMap<usize, StripPosition>, capture: bool) {
        anchors.retain(|&i, pos| {
            let Some(saved) = self.0.get(&Owner::Group(i + 1)) else {
                return false;
            };
            let page = |n: usize| Key::Page(desk.web.items[n].destination().into());
            let (mut current, row) = if i < 2 {
                let other = i == 1;
                if other && desk.split.is_none() {
                    return false;
                }
                let notes = desk.strip_tabs(other).len();
                let keys = desk
                    .spines(other)
                    .into_iter()
                    .map(|item| {
                        if let Some(n) = item.page {
                            page(n)
                        } else if let Some(n) = item.document.filter(|&n| n >= notes) {
                            Key::Blank(n - notes)
                        } else {
                            Key::Document(item.title.into())
                        }
                    })
                    .collect::<Vec<_>>();
                (keys, &desk.main_links[i])
            } else {
                let Some((_, pane)) = desk.grid.branches.get(i - 2) else {
                    return false;
                };
                let mut keys = desk
                    .branch_items(&pane.state)
                    .into_iter()
                    .map(|(title, _, pick)| {
                        if let grid::Pick::Blank(n) = pick {
                            Key::Blank(n)
                        } else {
                            Key::Document(title)
                        }
                    })
                    .collect::<Vec<_>>();
                keys.extend(desk.group_pages(&pane.branch_links).into_iter().map(page));
                (keys, &pane.branch_links)
            };
            current.extend((0..desk.group_graphs(&row.group).count()).map(Key::Graph));
            let next = if capture {
                remap(*pos, &current, saved)
            } else {
                remap(*pos, saved, &current)
            };
            let Some(next) = next else {
                return false;
            };
            *pos = next;
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tab(path: &str) -> Key {
        Key::Document(path.into())
    }
    fn original() -> StripPosition {
        StripPosition {
            stacked: false,
            count: 4,
            active: 3,
            first: 1,
            clipped: 312,
            active_visible: false,
        }
    }

    #[test]
    fn edges_follow_paths_instead_of_ordinals() {
        let saved = [
            tab("A/X.md"),
            tab("B/X.md"),
            Key::Blank(0),
            tab("Board.canvas"),
        ];
        let now = [tab("B/X.md"), Key::Blank(0), tab("Board.canvas")];
        let pos = remap(original(), &saved, &now).unwrap();
        assert_eq!(
            (pos.first, pos.active, pos.count, pos.clipped),
            (0, 2, 3, 312)
        );
        let reordered = [
            tab("B/X.md"),
            tab("Board.canvas"),
            Key::Blank(0),
            tab("A/X.md"),
        ];
        let pos = remap(original(), &saved, &reordered).unwrap();
        assert_eq!((pos.first, pos.active, pos.clipped), (0, 1, 312));
        assert!(remap(original(), &saved, &saved[..3]).is_none());
    }

    #[test]
    fn removed_first_tab_does_not_transfer_clipping() {
        let old = [tab("a"), Key::Page("temporary".into()), tab("b"), tab("c")];
        let new = [tab("a"), tab("b"), tab("c")];
        let pos = remap(original(), &old, &new).unwrap();
        assert_eq!((pos.first, pos.active, pos.clipped), (1, 2, 0));
        let stack = StripPosition {
            stacked: true,
            active_visible: true,
            clipped: 0,
            ..original()
        };
        let reversed = [tab("c"), tab("b"), tab("a")];
        let pos = remap(stack, &old, &reversed).unwrap();
        assert_eq!((pos.first, pos.active), (0, 0));
    }
}
