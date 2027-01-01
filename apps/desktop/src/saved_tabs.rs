//! One reconstruction of the persisted tab strips for desktop and ckobs.
use std::collections::{BTreeMap, BTreeSet};
use vault::Layout;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Owner {
    Group(usize),
    Window(usize),
    Blank(usize),
    File(usize),
}

#[derive(PartialEq)]
pub(crate) struct Slot {
    pub(crate) owner: Owner,
    pub(crate) visual: Option<usize>,
    pub(crate) position: usize,
    pub(crate) kind: &'static str,
    pub(crate) path: String,
    pub(crate) stacked: bool,
    pub(crate) selected: bool,
    pub(crate) pinned: bool,
    pub(crate) reading: Option<bool>,
    pub(crate) table_anchor: Option<bool>,
    pub(crate) live_override: Option<bool>,
    pub(crate) quick: Option<vault::QuickTab>,
}

pub(crate) struct GroupGraph<'a> {
    pub(crate) state: &'a vault::GraphState,
    pub(crate) group: usize,
    pub(crate) selected: bool,
}

// The primary graph is stored separately from the other graphs. Peer selection
// uses storage indices, while header positions follow the visual insertion slot.
pub(crate) fn group_graphs(data: &Layout) -> impl Iterator<Item = GroupGraph<'_>> {
    let primary = data.graph_slot.unwrap_or(0).min(data.extra_graphs.len());
    let extras = || {
        data.extra_graphs
            .iter()
            .enumerate()
            .map(move |(i, (group, state))| GroupGraph {
                state,
                group: *group,
                selected: data.peer_graphs.contains(&(i + 1)),
            })
    };
    extras()
        .take(primary)
        .chain(data.graph.iter().map(move |state| GroupGraph {
            state,
            group: data.graph_group.unwrap_or_else(|| data.active_group()),
            selected: state.active || data.peer_graphs.contains(&0),
        }))
        .chain(extras().skip(primary))
}

// Saved document order excludes graph and page tabs, which have separate previews.
struct Strip<'a> {
    owner: Owner,
    visual: Option<usize>,
    stacked: bool,
    notes: Vec<(&'a vault::View, bool, bool)>,
    blanks: &'a [bool],
    slots: &'a vault::EmptySlots,
    mirrors: Option<&'a BTreeMap<usize, vault::Visit>>,
    quick: Option<&'a BTreeMap<usize, vault::QuickTab>>,
    files: Vec<(&'a str, usize, bool, bool)>,
    reading: bool,
}

impl Strip<'_> {
    fn append(mut self, out: &mut Vec<Slot>) {
        let total = self.notes.len() + self.blanks.len();
        self.files.sort_by_key(|f| f.1);
        let mut files = self.files.into_iter().peekable();
        let start = out.len();
        let mut push =
            |kind, path: &str, selected, pinned, reading, quick, table_anchor, live_override| {
                out.push(Slot {
                    owner: self.owner,
                    visual: self.visual,
                    position: out.len() - start + 1,
                    kind,
                    path: path.to_owned(),
                    selected,
                    pinned,
                    reading,
                    quick,
                    table_anchor,
                    live_override,
                    stacked: self.stacked,
                });
            };
        for rank in 0..=total {
            while files.peek().is_some_and(|f| f.1.min(total) == rank) {
                let (path, _, selected, pinned) = files.next().unwrap();
                push("file", path, selected, pinned, None, None, None, None);
            }
            if rank == total {
                break;
            }
            let i = self.slots.logical(rank, self.notes.len(), 0);
            if let Some(&(view, selected, pinned)) = self.notes.get(i) {
                push(
                    "note",
                    &view.path,
                    selected,
                    pinned,
                    Some(if matches!(self.owner, Owner::Window(_)) {
                        view.detached_reading.is_some()
                    } else {
                        view.reading.unwrap_or(self.reading)
                    }),
                    None,
                    view.table_anchor_right,
                    view.live_override,
                );
            } else {
                let k = i - self.notes.len();
                let selected = self.blanks[k];
                if let Some(v) = self.mirrors.and_then(|m| m.get(&k)) {
                    let (mode, corner, live) = match v {
                        vault::Visit::At(view) | vault::Visit::Linked { view, .. } => {
                            (view.reading, view.table_anchor_right, view.live_override)
                        }
                        vault::Visit::Path(_) => (None, None, None),
                    };
                    push(
                        "mirror",
                        v.path(),
                        selected,
                        false,
                        mode,
                        None,
                        corner,
                        live,
                    );
                } else if let Some(q) = self.quick.and_then(|m| m.get(&k)) {
                    push(
                        "switcher",
                        "",
                        selected,
                        false,
                        None,
                        Some(q.clone()),
                        None,
                        None,
                    );
                } else {
                    push("empty", "", selected, false, None, None, None, None);
                }
            }
        }
    }
}

pub(crate) fn slots(data: &Layout) -> Vec<Slot> {
    let mut out = Vec::new();
    let visual = |n: usize| Some(data.visual_group(n - 1));
    let groups = || {
        data.split.iter().chain(
            data.grid
                .iter()
                .flat_map(|grid| grid.branches.iter().map(|(_, s)| s)),
        )
    };
    let pinned = |g, path: &str| {
        data.group_file_pins
            .get(&g)
            .is_some_and(|set| set.contains(path))
    };
    let notes: BTreeMap<_, _> = data.tabs.iter().map(|t| (t.path.as_str(), t)).collect();
    let main: Vec<_> = match &data.split {
        Some(split) => split
            .current
            .iter()
            .filter_map(|path| notes.get(path.as_str()).copied())
            .collect(),
        None => data.tabs.iter().collect(),
    };
    let other_files: BTreeSet<_> = groups()
        .flat_map(|p| p.file_slots.iter().map(|f| &f.0))
        .collect();
    let mut files = data
        .file_slots
        .iter()
        .map(|(p, rank)| (p.as_str(), *rank, false, pinned(0, p)))
        .collect::<Vec<_>>();
    let stored: BTreeMap<_, _> = data
        .file_slots
        .iter()
        .enumerate()
        .map(|(i, f)| (&f.0, i))
        .collect();
    let tail = main.len() + data.empty_slots.tail(main.len());
    let mut active_file = false;
    for (path, active) in data
        .boards
        .iter()
        .map(|t| (&t.path, t.active))
        .chain(data.bases.iter().map(|t| (&t.path, t.active)))
        .chain(data.pdfs.iter().map(|t| (&t.path, t.active)))
    {
        if data.detached_file_slot(path, 0) {
            continue;
        }
        if let Some(&i) = stored.get(path) {
            files[i].2 = active;
        } else if !other_files.contains(path)
            || data
                .split
                .as_ref()
                .is_some_and(|s| s.shared.iter().any(|f| f.path() == path))
        {
            files.push((path, tail, active, pinned(0, path)));
        } else {
            continue;
        }
        active_file |= active;
    }
    let busy = |n| {
        (data
            .graph
            .as_ref()
            .is_some_and(|g| g.active || data.peer_graphs.contains(&0))
            && Some(data.graph_group.unwrap_or_else(|| data.active_group())) == visual(n))
            || data.extra_graphs.iter().enumerate().any(|(i, (group, _))| {
                data.peer_graphs.contains(&(i + 1)) && Some(*group) == visual(n)
            })
            || data
                .pages
                .iter()
                .any(|p| p.selected && Some(p.group) == visual(n))
    };
    let selected = !active_file && !busy(1) && !data.empty_tabs.contains(&true);
    Strip {
        owner: Owner::Group(1),
        visual: visual(1),
        stacked: data.stacked,
        notes: main
            .into_iter()
            .map(|v| {
                (
                    v,
                    selected && data.tabs.get(data.active).is_some_and(|a| a.path == v.path),
                    v.pinned,
                )
            })
            .collect(),
        blanks: &data.empty_tabs,
        slots: &data.empty_slots,
        mirrors: Some(&data.main_mirrors),
        quick: data.group_quick_tabs.get(&0),
        files,
        reading: data.reading,
    }
    .append(&mut out);
    // A detached writer has an independent selection in the main group.
    let main_corners = data
        .main_positions
        .iter()
        .filter_map(|(i, visit)| {
            let tab = data.tabs.get(*i)?;
            let corner = match visit {
                vault::Visit::At(view)
                    if view.path == tab.path && view.revision == tab.revision =>
                {
                    view.table_anchor_right
                }
                _ => None,
            };
            Some((tab.path.as_str(), corner))
        })
        .collect::<BTreeMap<_, _>>();
    for slot in &mut out {
        if slot.kind == "note"
            && let Some(&corner) = main_corners.get(slot.path.as_str())
        {
            slot.table_anchor = corner;
        }
    }
    for (i, p) in groups().enumerate() {
        let selected = !busy(i + 2) && p.selected_file.is_none() && !p.empty_tabs.contains(&true);
        Strip {
            owner: Owner::Group(i + 2),
            visual: visual(i + 2),
            stacked: p.stacked,
            notes: p
                .other
                .iter()
                .map(|v| (v, selected && v.path == p.selected, v.pinned))
                .collect(),
            blanks: &p.empty_tabs,
            slots: &p.empty_slots,
            mirrors: if i == 0 {
                Some(&data.secondary_mirrors)
            } else {
                data.branch_mirrors.get(&(i - 1))
            },
            quick: data.group_quick_tabs.get(&(i + 1)),
            files: p
                .file_slots
                .iter()
                .map(|(path, rank)| {
                    (
                        path.as_str(),
                        *rank,
                        p.selected_file.as_ref() == Some(path)
                            && !data.detached_file_slot(path, i + 1),
                        pinned(i + 1, path),
                    )
                })
                .collect(),
            reading: p.reading,
        }
        .append(&mut out);
    }
    let empty = vault::EmptySlots::default();
    let mut windows = BTreeMap::<usize, Vec<_>>::new();
    for (i, t) in data.tabs.iter().enumerate().filter(|(_, t)| t.detached) {
        windows
            .entry(t.window_tab.unwrap_or(i))
            .or_default()
            .push((i, t));
    }
    for (leader, mut members) in windows {
        members.sort_by_key(|(i, t)| t.window_order.unwrap_or(*i));
        let blanks = data
            .window_blanks
            .get(&leader)
            .map_or(&[][..], Vec::as_slice);
        Strip {
            owner: Owner::Window(leader + 1),
            visual: None,
            stacked: data.window_stacked.contains(&leader),
            notes: members
                .into_iter()
                .map(|(i, v)| {
                    (
                        v,
                        i == leader && !blanks.contains(&true),
                        data.window_pins.get(&i).copied().unwrap_or(v.pinned),
                    )
                })
                .collect(),
            blanks,
            slots: data.window_slots.get(&leader).unwrap_or(&empty),
            mirrors: data.window_mirrors.get(&leader),
            quick: data.window_quick_tabs.get(&leader),
            files: vec![],
            reading: data.reading,
        }
        .append(&mut out);
    }
    for (i, w) in data.blank_windows.iter().enumerate() {
        Strip {
            owner: Owner::Blank(i + 1),
            visual: None,
            stacked: w.stacked,
            notes: vec![],
            blanks: &w.tabs,
            slots: &empty,
            mirrors: Some(&w.mirrors),
            quick: Some(&w.quick_tabs),
            files: vec![],
            reading: false,
        }
        .append(&mut out);
    }
    for (i, (path, slot, _)) in data.file_window_slots().enumerate() {
        out.push(Slot {
            owner: Owner::File(i + 1),
            visual: None,
            position: 1,
            kind: "file",
            path: path.clone(),
            stacked: false,
            selected: true,
            pinned: data
                .group_file_pins
                .get(&slot.unwrap_or(0))
                .is_some_and(|pins| pins.contains(path)),
            reading: None,
            table_anchor: None,
            live_override: None,
            quick: None,
        });
    }
    out
}
