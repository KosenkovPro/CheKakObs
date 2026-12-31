use super::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    Group(usize),
    Editor(usize),
    Blank(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    owner: Owner,
    back: bool,
}

pub(super) struct Stack<'a> {
    key: Key,
    entries: &'a [vault::Visit],
}

pub(super) fn stacks<'a>(data: &'a Layout) -> Vec<Stack<'a>> {
    let mut result = Vec::new();
    let mut add = |owner, back: &'a [vault::Visit], forward: &'a [vault::Visit]| {
        for (back, entries) in [(true, back), (false, forward)] {
            if !entries.is_empty() {
                result.push(Stack {
                    key: Key { owner, back },
                    entries,
                });
            }
        }
    };
    add(Owner::Group(1), &data.back, &data.ahead);
    for (i, pane) in preview::groups(data).enumerate() {
        add(Owner::Group(i + 2), &pane.back, &pane.ahead);
    }
    for (&index, history) in &data.window_navigation {
        let owner = if index < data.tabs.len() {
            Owner::Editor(index + 1)
        } else {
            Owner::Blank(index - data.tabs.len() + 1)
        };
        add(owner, &history.back, &history.forward);
    }
    result
}

impl Key {
    fn record(self) -> Value {
        let (group, leader, blank) = match self.owner {
            Owner::Group(i) => (Some(i), None, None),
            Owner::Editor(i) => (None, Some(i), None),
            Owner::Blank(i) => (None, None, Some(i)),
        };
        json!({"kind":"navigation","group":group,"leaderTab":leader,"blankWindow":blank,
            "direction":if self.back{"back"}else{"forward"}})
    }
    fn caption(self, l: vault::UiLanguage) -> String {
        let (target, index) = match self.owner {
            Owner::Group(i) => (l.text("Группа", "Group"), i),
            Owner::Editor(i) => (l.text("Окно вкладки", "Tab window"), i),
            Owner::Blank(i) => (l.text("Пустое окно", "Blank window"), i),
        };
        format!(
            "{target} {index} · {}",
            if self.back {
                l.text("Назад", "Back")
            } else {
                l.text("Вперёд", "Forward")
            }
        )
    }
}

fn describe(entry: &vault::Visit, l: vault::UiLanguage) -> String {
    let (view, linked) = match entry {
        vault::Visit::Path(path) => return path.clone(),
        vault::Visit::Linked { view, .. } => (view, true),
        vault::Visit::At(view) => (view, false),
    };
    let mut label = view.path.clone();
    if linked {
        label.push_str(l.text(" · связанная", " · linked"));
    }
    let offset = if view.reading == Some(true) {
        label.push_str(l.text(" · чтение", " · reading"));
        view.reading_anchor.map(|(at, _)| at)
    } else {
        view.selections
            .first()
            .map(|&(a, b, r)| if r { a } else { b })
    };
    if let Some(at) = offset {
        label.push_str(&format!(" · {} {at}", l.text("байт", "byte")));
    }
    label
}

impl Stack<'_> {
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
    pub(super) fn records(&self) -> impl Iterator<Item = Value> + '_ {
        self.entries.iter().rev().enumerate().map(|(i, entry)| {
            let mut item = self.key.record();
            item["distance"] = json!(i + 1);
            item["path"] = json!(entry.path());
            match entry {
                vault::Visit::Path(_) => {}
                vault::Visit::At(view) => item["position"] = json!(view),
                vault::Visit::Linked { linked, view } => {
                    item["linked"] = json!(linked.to_string());
                    item["position"] = json!(view);
                }
            }
            item
        })
    }
    pub(super) fn caption(&self, l: vault::UiLanguage) -> String {
        let names = self
            .entries
            .iter()
            .rev()
            .take(3)
            .map(|v| describe(v, l))
            .collect::<Vec<_>>()
            .join(" → ");
        let tail = if self.len() > 3 { " …" } else { "" };
        format!("{} ({}) · {names}{tail}", self.key.caption(l), self.len())
    }
}

#[derive(PartialEq)]
pub(super) struct Delta {
    key: Key,
    count: usize,
    first: usize,
    entry: Option<vault::Visit>,
    digest: String,
}
impl Delta {
    pub(super) fn caption(&self, l: vault::UiLanguage) -> String {
        let label = self
            .entry
            .as_ref()
            .map(|e| describe(e, l))
            .unwrap_or_else(|| l.text("Нет перехода", "No entry").to_owned());
        format!(
            "{} ({}) · №{} · {label}",
            self.key.caption(l),
            self.count,
            self.first
        )
    }
    pub(super) fn record(&self) -> Value {
        let mut row = self.key.record();
        row["count"] = json!(self.count);
        row["firstChangedDistance"] = json!(self.first);
        row["path"] = json!(self.entry.as_ref().map(vault::Visit::path));
        row["digest"] = json!(self.digest);
        row
    }
}

pub(super) fn differences(before: &Layout, after: &Layout) -> Vec<preview::Change> {
    let mut pairs = BTreeMap::new();
    for (side, data) in [before, after].into_iter().enumerate() {
        for s in stacks(data) {
            pairs.entry(s.key).or_insert([&[][..]; 2])[side] = s.entries;
        }
    }
    let mut result = Vec::new();
    for (key, [old, new]) in pairs {
        if old == new {
            continue;
        }
        let first = old
            .iter()
            .rev()
            .zip(new.iter().rev())
            .take_while(|(a, b)| a == b)
            .count()
            + 1;
        for (added, entries) in [(false, old), (true, new)] {
            if entries.is_empty() {
                continue;
            }
            let state = Delta {
                key,
                count: entries.len(),
                first,
                entry: entries.iter().rev().nth(first - 1).cloned(),
                digest: crate::mcp_session::digest_hex(
                    &serde_json::to_string(entries).expect("serializable navigation"),
                ),
            };
            result.push(preview::Change::Navigation {
                added,
                state: Box::new(state),
            });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn navigation_lists_nearest_first_and_detects_deeper_changes() {
        let old = Layout {
            back: vec!["A.md".into(), "B.md".into()],
            ahead: vec!["C.md".into()],
            ..Layout::default()
        };
        let groups = stacks(&old);
        let records = groups.iter().flat_map(|s| s.records()).collect::<Vec<_>>();
        assert_eq!(records[0]["path"], "B.md");
        assert_eq!(records[1]["distance"], 2);
        assert_eq!(records[2]["direction"], "forward");
        let mut new = old.clone();
        new.back[0] = "D.md".into();
        let changes = differences(&old, &new);
        assert_eq!(changes.len(), 2);
        let preview::Change::Navigation { added: true, state } = &changes[1] else {
            panic!()
        };
        assert_eq!(state.record()["firstChangedDistance"], 2);
        assert_eq!(state.record()["path"], "D.md");
    }
}
