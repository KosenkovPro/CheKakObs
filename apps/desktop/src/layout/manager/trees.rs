use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    Main,
    Editor(usize),
    Blank(usize),
}

#[derive(PartialEq)]
pub(super) struct Tree {
    owner: Owner,
    folds: BTreeSet<String>,
    position: vault::TreePosition,
}

pub(super) fn rows(data: &Layout) -> impl Iterator<Item = Tree> + '_ {
    let main =
        (!data.collapsed.is_empty() || data.main_panel.tree_position.is_some()).then(|| Tree {
            owner: Owner::Main,
            folds: data.collapsed.clone(),
            position: data.main_panel.tree_position.clone().unwrap_or_default(),
        });
    let detached = data
        .window_searches
        .iter()
        .map(|(&i, s)| (Owner::Editor(i + 1), s))
        .chain(
            data.blank_windows
                .iter()
                .enumerate()
                .filter_map(|(i, w)| Some((Owner::Blank(i + 1), w.search.as_ref()?))),
        )
        .filter(|(_, s)| !s.file_folds.is_empty() || s.tree_position.is_some())
        .map(|(owner, s)| Tree {
            owner,
            folds: s.file_folds.iter().cloned().collect(),
            position: s.tree_position.clone().unwrap_or_default(),
        });
    main.into_iter().chain(detached)
}

pub(super) fn differences(before: &Layout, after: &Layout) -> Vec<preview::Change> {
    let mut previous = rows(before)
        .map(|s| (s.owner, s))
        .collect::<BTreeMap<_, _>>();
    let mut changes = Vec::new();
    for state in rows(after) {
        if let Some(old) = previous.remove(&state.owner) {
            if old == state {
                continue;
            }
            changes.push(preview::Change::FileTree {
                added: false,
                state: Box::new(old),
            });
        }
        changes.push(preview::Change::FileTree {
            added: true,
            state: Box::new(state),
        });
    }
    changes.extend(
        previous
            .into_values()
            .map(|state| preview::Change::FileTree {
                added: false,
                state: Box::new(state),
            }),
    );
    changes
}

impl Tree {
    fn visible(&self, d: &Desk, path: &str) -> bool {
        (d.workspace.show_other_files || !d.v.is_other_file(path))
            && tree_selection::selectable(&d.v, path, &self.folds)
    }

    fn top<'a>(&'a self, d: &Desk) -> Option<&'a str> {
        let path = self.position.top.as_deref()?;
        if self.visible(d, path) {
            return Some(path);
        }
        path.trim_end_matches('/')
            .rmatch_indices('/')
            .map(|(i, _)| &path[..=i])
            .find(|parent| self.visible(d, parent))
    }

    pub(super) fn unavailable<'a>(&'a self, d: &'a Desk) -> impl Iterator<Item = &'a String> {
        self.position
            .selected
            .iter()
            .filter(|path| !self.visible(d, path))
    }

    pub(super) fn record(&self, d: &Desk) -> serde_json::Value {
        let (window, leader, blank) = match self.owner {
            Owner::Main => ("main", None, None),
            Owner::Editor(i) => ("editor", Some(i), None),
            Owner::Blank(i) => ("blank", None, Some(i)),
        };
        let p = &self.position;
        let unavailable = self.unavailable(d).collect::<Vec<_>>();
        let target = self.top(d);
        serde_json::json!({
            "kind":"fileTree","window":window,"leaderTab":leader,"blankWindow":blank,
            "folds":self.folds,"cursor":p.cursor,"anchor":p.anchor,"selected":p.selected,
            "top":p.top,"fraction":p.fraction,"scrollY":p.scroll_y,
            "topTarget":target,"topStrategy":match target {
                None => "pixels", Some(t) if Some(t)==p.top.as_deref() => "exact", Some(_) => "ancestor",
            },
            "unavailableSelection":unavailable,"selectionComplete":unavailable.is_empty(),
            "filesEnabled":d.workspace.files_enabled,
        })
    }

    pub(super) fn caption(&self, lang: vault::UiLanguage) -> String {
        let owner = match self.owner {
            Owner::Main => lang.text("Главное окно", "Main window").to_owned(),
            Owner::Editor(i) => format!("{} {i}", lang.text("Окно вкладки", "Tab window")),
            Owner::Blank(i) => format!("{} {i}", lang.text("Окно без файлов", "Pathless window")),
        };
        let p = &self.position;
        let mut line = format!("{} · {owner}", lang.text("Дерево файлов", "File explorer"));
        for (label, set) in [
            (lang.text("выбрано", "selected"), &p.selected),
            (lang.text("свёрнуто", "collapsed"), &self.folds),
        ] {
            if !set.is_empty() {
                let paths = set
                    .iter()
                    .take(3)
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                line.push_str(&format!(" · {label} ({}) {paths}", set.len()));
                if set.len() > 3 {
                    line.push_str(" …");
                }
            }
        }
        if let Some(cursor) = &p.cursor {
            line.push_str(&format!(" · {} {cursor}", lang.text("курсор", "cursor")));
        }
        if let Some(anchor) = &p.anchor {
            line.push_str(&format!(
                " · {} {anchor}",
                lang.text("начало выделения", "anchor")
            ));
        }
        if let Some(top) = &p.top {
            line.push_str(&format!(
                " · {} {top} (+{:.1}%)",
                lang.text("сверху", "top"),
                f32::from(p.fraction) / 10.
            ));
        } else if p.scroll_y > 0 {
            line.push_str(&format!(" · {} px", p.scroll_y));
        }
        line
    }

    pub(super) fn preview(&self, d: &Desk) -> String {
        let lang = d.appearance.language;
        let mut line = self.caption(lang);
        let target = self.top(d);
        if self.position.top.as_deref() != target {
            line = format!(
                "{} · {} · {line}",
                lang.text("Прокрутка к", "Scroll to"),
                target.unwrap_or(lang.text("сохранённой высоте", "saved offset"))
            );
        }
        let mut unavailable = self.unavailable(d);
        if let Some(first) = unavailable.next() {
            line = format!(
                "{} · {} {} · {first} · {line}",
                lang.text("Выделение не восстановится", "Selection will be cleared"),
                lang.text("недоступно", "unavailable"),
                1 + unavailable.count()
            );
        }
        line
    }
}
