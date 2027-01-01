mod restore;
use super::*;
pub(in crate::layout) use restore::StripOrder;
use std::collections::{BTreeMap, BTreeSet};

use crate::saved_tabs::Owner;
pub(super) use crate::saved_tabs::{Slot, slots};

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
