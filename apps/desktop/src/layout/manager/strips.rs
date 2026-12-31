mod restore;
use super::*;
pub(in crate::layout) use restore::StripOrder;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    Group(usize),
    Window(usize),
    Blank(usize),
    File(usize),
}

#[derive(PartialEq)]
pub(super) struct Slot {
    owner: Owner,
    visual: Option<usize>,
    position: usize,
    kind: &'static str,
    path: String,
    stacked: bool,
    selected: bool,
    pinned: bool,
    reading: Option<bool>,
    table_anchor: Option<bool>,
    live_override: Option<bool>,
    quick: Option<vault::QuickTab>,
}

pub(super) struct Forecast<'a> {
    slot: &'a Slot,
    indexed: Option<bool>,
    disabled: bool,
    replacement: Option<&'a Slot>,
}

// Keep file focus local to the saved strip, even for a document shared by
// several panes. Never open a detached document in the main group as fallback.
fn next_file(strip: &[Slot], available: impl Fn(&str) -> bool) -> Option<&Slot> {
    let i = strip.iter().position(|s| s.kind == "file" && s.selected)?;
    if available(&strip[i].path) {
        return None;
    }
    strip[i + 1..]
        .iter()
        .chain(strip[..i].iter().rev())
        .find(|s| s.kind == "file" && available(&s.path))
}

pub(in crate::layout) fn restore_file_focus(data: &mut Layout, unavailable: &BTreeSet<String>) {
    if unavailable.is_empty() {
        return;
    }
    let saved = slots(data);
    for strip in saved.chunk_by(|a, b| a.owner == b.owner) {
        let Some(next) = next_file(strip, |path| !unavailable.contains(path)) else {
            continue;
        };
        match next.owner {
            Owner::Group(1) => {
                for tab in &mut data.boards {
                    tab.active = tab.path == next.path;
                }
                for tab in &mut data.bases {
                    tab.active = tab.path == next.path;
                }
                for tab in &mut data.pdfs {
                    tab.active = tab.path == next.path;
                }
            }
            Owner::Group(n) => {
                let pane = data
                    .split
                    .iter_mut()
                    .chain(
                        data.grid
                            .iter_mut()
                            .flat_map(|grid| grid.branches.iter_mut().map(|(_, pane)| pane)),
                    )
                    .nth(n - 2);
                if let Some(pane) = pane {
                    pane.selected_file = Some(next.path.clone());
                }
            }
            _ => {}
        }
    }
}

pub(super) fn forecast<'a>(
    desk: &Desk,
    slots: &'a [Slot],
    docs: &[preview::Document<'_>],
) -> Vec<Forecast<'a>> {
    let files: BTreeMap<_, _> = docs
        .iter()
        .filter(|d| matches!(d.kind, "canvas" | "base" | "pdf"))
        .map(|d| (d.path, d))
        .collect();
    let mut rows = Vec::with_capacity(slots.len());
    for strip in slots.chunk_by(|a, b| a.owner == b.owner) {
        let fallback = next_file(strip, |path| {
            files
                .get(path)
                .is_some_and(|doc| doc.indexed && !doc.module_disabled(desk))
        });
        let notes: Vec<_> = strip.iter().filter(|s| s.kind == "note").collect();
        let present: Vec<_> = notes
            .iter()
            .map(|s| desk.v.contains_note(&s.path))
            .collect();
        let mut next = 0;
        for slot in strip {
            let mut replacement = None;
            let mut disabled = false;
            let indexed = match slot.kind {
                "note" => {
                    let available = present[next];
                    if slot.selected && !available {
                        replacement =
                            vault::EmptySlots::surviving_note(&present, next).map(|i| notes[i]);
                    }
                    next += 1;
                    Some(available)
                }
                "mirror" => Some(desk.v.contains_note(&slot.path)),
                "file" => files.get(slot.path.as_str()).map(|doc| {
                    disabled = doc.module_disabled(desk);
                    if slot.selected {
                        replacement = fallback;
                    }
                    doc.indexed
                }),
                _ => None,
            };
            rows.push(Forecast {
                slot,
                indexed,
                disabled,
                replacement,
            });
        }
    }
    rows
}

impl Forecast<'_> {
    pub(super) fn record(&self) -> serde_json::Value {
        let mut row = self.slot.record();
        row["indexed"] = serde_json::json!(self.indexed);
        row["moduleDisabled"] = self.disabled.into();
        row["fallbackNote"] = serde_json::Value::Null;
        let key = if self.slot.kind == "file" {
            "fallbackFile"
        } else {
            "fallbackNote"
        };
        row[key] = serde_json::json!(
            self.replacement
                .map(|s| serde_json::json!({"position":s.position,"path":s.path}))
        );
        row
    }

    pub(super) fn caption(&self, lang: vault::UiLanguage) -> String {
        let mut text = self.slot.caption(lang);
        if self.disabled {
            text.insert_str(0, lang.text("Модуль отключён · ", "Module disabled · "));
        }
        if self.indexed == Some(false) {
            text.insert_str(0, lang.text("Нет в индексе · ", "Not indexed · "));
        }
        if self.disabled || self.indexed == Some(false) {
            if let Some(other) = self.replacement {
                text.push_str(&format!(
                    " · {} №{} · {}",
                    lang.text("Возможная замена", "Likely fallback"),
                    other.position,
                    other.path
                ));
            } else if self.slot.kind == "mirror" {
                text.push_str(lang.text(" · без связи", " · unlinked"));
            } else if self.slot.selected && self.slot.kind == "note" {
                text.push_str(lang.text(
                    " · других заметок в индексе нет",
                    " · no other indexed notes here",
                ));
            }
        }
        text
    }
}

impl Slot {
    pub(super) fn note_path(&self) -> Option<&str> {
        (self.kind == "note").then_some(&self.path)
    }

    pub(super) fn record(&self) -> serde_json::Value {
        let (target, id) = match self.owner {
            Owner::Group(n) => ("group", n),
            Owner::Window(n) => ("leaderTab", n),
            Owner::Blank(n) => ("blankWindow", n),
            Owner::File(n) => ("fileWindow", n),
        };
        let mut row = serde_json::json!({
            "kind":"documentTab", "tabKind":self.kind, "path":self.path,
            "visualGroup":self.visual, "position":self.position,
            "stacked":self.stacked, "selected":self.selected,
            "pinned":self.pinned, "reading":self.reading, "liveOverride":self.live_override, "tableAnchorRightOverride":self.table_anchor
        });
        if let Some(q) = &self.quick {
            row["quick"] = serde_json::json!({"query":q.query, "resultNumber":q.offset+q.selected+1, "path":q.path});
        }
        row[target] = serde_json::json!(id);
        row
    }

    pub(super) fn caption(&self, lang: vault::UiLanguage) -> String {
        let (title, n) = match self.owner {
            Owner::Group(n) => (lang.text("Группа", "Group"), self.visual.unwrap_or(n)),
            Owner::Window(n) => (lang.text("Окно вкладки", "Tab window"), n),
            Owner::Blank(n) => (lang.text("Окно без файлов", "Pathless window"), n),
            Owner::File(n) => (lang.text("Окно файла", "File window"), n),
        };
        let label = match self.kind {
            "empty" => lang.text("Новая вкладка", "New tab").to_owned(),
            "switcher" => lang.text("Быстрый переход", "Quick switcher").to_owned(),
            "mirror" => format!(
                "{} · {}",
                lang.text("Связанный вид", "Linked view"),
                self.path
            ),
            _ => self.path.clone(),
        };
        let mut text = format!("{title} {n} · №{} · {label}", self.position);
        if let Some(q) = &self.quick {
            text.push_str(&format!(" «{}» · №{}", q.query, q.offset + q.selected + 1));
            if let Some(path) = &q.path {
                text.push_str(&format!(" · {path}"));
            }
        }
        if let Some(right) = self.table_anchor {
            text.push_str(if right {
                lang.text(
                    " · начало выделения таблицы справа вверху",
                    " · table anchor at top right",
                )
            } else {
                lang.text(
                    " · начало выделения таблицы слева внизу",
                    " · table anchor at bottom left",
                )
            });
        }
        if self.selected {
            text.push_str(lang.text(" · выбрана", " · selected"));
        }
        if self.pinned {
            text.push_str(lang.text(" · закреплена", " · pinned"));
        }
        if self.stacked {
            text.push_str(lang.text(" · стопка", " · stacked"));
        }
        if let Some(live) = self.live_override {
            text.push_str(if live {
                " · Live Preview"
            } else {
                lang.text(" · исходник", " · source mode")
            });
        }
        if let Some(reading) = self.reading {
            text.push_str(if reading {
                lang.text(" · чтение", " · reading")
            } else {
                lang.text(" · редактор", " · editor")
            });
        }
        text
    }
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

#[derive(PartialEq, Clone)]
pub(super) struct Anchor {
    first_document: Option<String>,
    active_document: Option<String>,
    owner: Owner,
    visual: Option<usize>,
    pos: vault::StripPosition,
}

impl Anchor {
    pub(super) fn record(&self) -> serde_json::Value {
        let mut row = serde_json::json!({
            "kind":"stripPosition", "stacked":self.pos.stacked, "visualGroup":self.visual, "headerCount":self.pos.count,
            "firstDocument":self.first_document,"activeDocument":self.active_document,
            "firstHeader":self.pos.first+1, "clippedThousandths":self.pos.clipped,
            "activeHeader":self.pos.active+1, "activeFullyVisible":self.pos.active_visible,
        });
        match self.owner {
            Owner::Group(n) => row["group"] = n.into(),
            Owner::Blank(n) => row["blankWindow"] = n.into(),
            Owner::Window(n) => row["leaderTab"] = n.into(),
            Owner::File(_) => unreachable!(),
        }
        row
    }

    pub(super) fn caption(&self, lang: vault::UiLanguage) -> String {
        let (label, n) = match self.owner {
            Owner::Group(n) => (lang.text("Группа", "Group"), self.visual.unwrap_or(n)),
            Owner::Window(n) => (lang.text("Окно вкладки", "Tab window"), n),
            Owner::Blank(n) => (lang.text("Окно без файлов", "Pathless window"), n),
            Owner::File(_) => unreachable!(),
        };
        let mut caption = self.summary(lang, label, n);
        if let Some(first) = &self.first_document {
            caption.push_str(&format!(" · {} {first}", lang.text("Слева", "Leftmost")));
        }
        if let Some(active) = &self.active_document {
            caption.push_str(&format!(" · {} {active}", lang.text("Открыта", "Active")));
        }
        caption
    }

    fn summary(&self, lang: vault::UiLanguage, label: &str, n: usize) -> String {
        if self.pos.stacked {
            return format!(
                "{label} {n} · {} {} {} {} · {} {}",
                lang.text("Начало стопки", "Stack starts at"),
                self.pos.first + 1,
                lang.text("из", "of"),
                self.pos.count,
                lang.text("Активная вкладка", "Active tab"),
                self.pos.active + 1
            );
        }
        format!(
            "{label} {n} · {} {} {} {} · {} {:.1}%",
            lang.text("Первая видимая вкладка", "First visible tab"),
            self.pos.first + 1,
            lang.text("из", "of"),
            self.pos.count,
            lang.text("скрыто слева", "clipped on left"),
            self.pos.clipped as f32 / 10.
        )
    }
}

pub(super) fn anchors(data: &Layout) -> Vec<Anchor> {
    let panes = preview::panes(data);
    let order = StripOrder::saved(data);
    let anchor = |owner, visual, pos: vault::StripPosition| Anchor {
        first_document: order.document(owner, pos.count, pos.first),
        active_document: order.document(owner, pos.count, pos.active),
        owner,
        visual,
        pos,
    };
    data.group_strips
        .iter()
        .map(|(&i, &pos)| {
            let visual = panes
                .iter()
                .find(|p| p.group == i + 1)
                .map_or(i + 1, |p| p.visual_group);
            anchor(Owner::Group(i + 1), Some(visual), pos)
        })
        .chain(data.window_strips.iter().map(|(&i, &pos)| {
            let owner = if i < data.tabs.len() {
                Owner::Window(i + 1)
            } else {
                Owner::Blank(i - data.tabs.len() + 1)
            };
            anchor(owner, None, pos)
        }))
        .collect()
}

pub(super) fn anchor_changes(before: &Layout, after: &Layout) -> Vec<(bool, Anchor)> {
    let old = anchors(before);
    let new = anchors(after);
    let mut changes = Vec::new();
    for (added, a, b) in [(false, &old, &new), (true, &new, &old)] {
        for entry in a {
            if b.binary_search_by_key(&entry.owner, |other| other.owner)
                .ok()
                .is_none_or(|i| entry != &b[i])
            {
                changes.push((added, entry.clone()));
            }
        }
    }
    changes
}

/// Files with implicit positions precede trailing blanks. That boundary may
/// move when a note disappears, so recover the original ranks before filtering.
pub(in crate::layout) fn main_file_ranks(data: &Layout) -> Vec<(String, usize)> {
    let mut rank = 0;
    let mut files = Vec::new();
    for slot in slots(data)
        .into_iter()
        .take_while(|s| s.owner == Owner::Group(1))
    {
        if slot.kind == "file" {
            files.push((slot.path, rank));
        } else {
            rank += 1;
        }
    }
    files
}

pub(super) fn slots(data: &Layout) -> Vec<Slot> {
    let mut out = Vec::new();
    let panes = preview::panes(data);
    let visual = |n| {
        Some(
            panes
                .iter()
                .find(|p| p.group == n)
                .map_or(n, |p| p.visual_group),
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
    let other_files: BTreeSet<_> = preview::groups(data)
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
        if data.file_windows.contains_key(path) {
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
        preview::graphs(data).any(|g| g.visible && g.group == visual(n))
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
    for (i, p) in preview::groups(data).enumerate() {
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
                        p.selected_file.as_ref() == Some(path),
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
    for (i, path) in data.file_windows.keys().enumerate() {
        out.push(Slot {
            owner: Owner::File(i + 1),
            visual: None,
            position: 1,
            kind: "file",
            path: path.clone(),
            stacked: false,
            selected: true,
            pinned: false,
            reading: None,
            table_anchor: None,
            live_override: None,
            quick: None,
        });
    }
    out
}

pub(super) fn differences(before: &Layout, after: &Layout) -> impl Iterator<Item = (bool, Slot)> {
    let keyed = |layout| {
        slots(layout)
            .into_iter()
            .map(|s| ((s.owner, s.position), s))
            .collect::<BTreeMap<_, _>>()
    };
    let mut old = keyed(before);
    let mut new = keyed(after);
    old.retain(|key, slot| {
        if new.get(key) == Some(slot) {
            new.remove(key);
            false
        } else {
            true
        }
    });
    old.into_values()
        .map(|s| (false, s))
        .chain(new.into_values().map(|s| (true, s)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_focus_skips_unavailable_neighbors_in_strip_order() {
        let tab = |position, kind, path: &str| Slot {
            owner: Owner::Group(2),
            visual: Some(3),
            position,
            kind,
            path: path.into(),
            selected: position == 2,
            pinned: false,
            stacked: false,
            reading: None,
            table_anchor: None,
            live_override: None,
            quick: None,
        };
        let strip = [
            tab(1, "file", "before.pdf"),
            tab(2, "file", "active.canvas"),
            tab(3, "note", "note.md"),
            tab(4, "file", "disabled.base"),
            tab(5, "file", "after.pdf"),
        ];
        let chosen = |available: fn(&str) -> bool| next_file(&strip, available).map(|s| s.position);
        assert_eq!(chosen(|p| p.ends_with(".pdf")), Some(5));
        assert_eq!(chosen(|p| p == "before.pdf"), Some(1));
        assert_eq!(chosen(|_| true), None);
        assert_eq!(chosen(|p| p == "note.md"), None);
    }
}
