use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    Main,
    Editor(usize),
    Blank(usize),
}

// Keep file tree and bookmark state out of search comparisons. A WindowSearch
// may exist solely to remember those panels, even with no search session.
#[derive(PartialEq)]
pub(super) struct Search {
    owner: Owner,
    query: String,
    visible: bool,
    focus: Option<bool>,
    case_sensitive: bool,
    offset: usize,
    selected: Option<usize>,
    position: Option<vault::SearchPosition>,
    viewport: Option<vault::SearchViewport>,
    collapsed: Option<bool>,
    exceptions: BTreeSet<String>,
}

fn owners(data: &Layout) -> impl Iterator<Item = (Owner, &vault::WindowSearch)> {
    data.window_searches
        .iter()
        .map(|(&i, s)| (Owner::Editor(i + 1), s))
        .chain(
            data.blank_windows
                .iter()
                .enumerate()
                .filter_map(|(i, w)| Some((Owner::Blank(i + 1), w.search.as_ref()?))),
        )
        .filter(|(_, s)| {
            s.visible
                || !s.query.is_empty()
                || s.case_sensitive
                || s.position.is_some()
                || s.viewport.is_some()
                || !s.exceptions.is_empty()
        })
}

fn main_present(data: &Layout) -> bool {
    data.shows_search()
        || data.search_focus
        || !data.query.is_empty()
        || data.case_sensitive
        || data.main_search.is_some()
}

pub(super) fn count(data: &Layout) -> usize {
    usize::from(main_present(data)) + owners(data).count()
}

pub(super) fn matches(data: &Layout, query: &str) -> bool {
    data.query.to_lowercase().contains(query)
        || owners(data).any(|(_, s)| s.query.to_lowercase().contains(query))
        || data
            .group_reading_searches
            .values()
            .chain(data.window_reading_searches.values())
            .any(|s| s.query.to_lowercase().contains(query))
}

pub(super) fn rows(data: &Layout) -> impl Iterator<Item = Search> + '_ {
    let main = main_present(data).then(|| {
        let s = data.main_search.as_ref();
        Search {
            owner: Owner::Main,
            query: data.query.clone(),
            visible: data.shows_search(),
            focus: Some(data.search_focus),
            case_sensitive: data.case_sensitive,
            offset: s.map_or(0, |s| s.offset),
            selected: None,
            position: s.and_then(|s| s.position.clone()),
            viewport: s.and_then(|s| s.viewport.clone()),
            collapsed: s.map(|s| s.collapsed),
            exceptions: s.map(|s| s.exceptions.clone()).unwrap_or_default(),
        }
    });
    main.into_iter()
        .chain(owners(data).map(|(owner, s)| Search {
            owner,
            query: s.query.clone(),
            visible: s.visible,
            focus: None,
            case_sensitive: s.case_sensitive,
            offset: s.offset,
            selected: (!s.query.trim().is_empty()).then_some(s.selected),
            position: s.position.clone(),
            viewport: s.viewport.clone(),
            collapsed: s.collapsed,
            exceptions: s.exceptions.clone(),
        }))
}

pub(super) fn differences(before: &Layout, after: &Layout) -> Vec<preview::Change> {
    let mut old = rows(before)
        .map(|s| (s.owner, s))
        .collect::<BTreeMap<_, _>>();
    let mut changes = Vec::new();
    for state in rows(after) {
        let mut fields = Vec::new();
        if let Some(previous) = old.remove(&state.owner) {
            if state == previous {
                continue;
            }
            fields = [
                ("query", previous.query != state.query),
                ("visible", previous.visible != state.visible),
                ("focused", previous.focus != state.focus),
                (
                    "caseSensitive",
                    previous.case_sensitive != state.case_sensitive,
                ),
                ("offset", previous.offset != state.offset),
                ("rowNumber", previous.selected != state.selected),
                ("position", previous.position != state.position),
                ("viewport", previous.viewport != state.viewport),
                ("collapsed", previous.collapsed != state.collapsed),
                ("exceptions", previous.exceptions != state.exceptions),
            ]
            .into_iter()
            .filter_map(|(name, changed)| changed.then_some(name))
            .collect();
            changes.push(preview::Change::VaultSearch {
                fields: fields.clone(),
                added: false,
                state: Box::new(previous),
            });
        }
        changes.push(preview::Change::VaultSearch {
            fields,
            added: true,
            state: Box::new(state),
        });
    }
    changes.extend(old.into_values().map(|s| preview::Change::VaultSearch {
        added: false,
        fields: Vec::new(),
        state: Box::new(s),
    }));
    changes
}

impl Search {
    pub(super) fn change_caption(&self, lang: vault::UiLanguage, fields: &[&str]) -> String {
        if fields.is_empty() {
            return self.caption(lang);
        }
        let labels = fields
            .iter()
            .map(|field| match *field {
                "query" => lang.text("запрос", "query"),
                "visible" => lang.text("видимость", "visibility"),
                "focused" => lang.text("фокус", "focus"),
                "caseSensitive" => lang.text("регистр", "case sensitivity"),
                "offset" => lang.text("страница", "page"),
                "rowNumber" => lang.text("строка", "row"),
                "position" => lang.text("выбранное совпадение", "selected match"),
                "viewport" => lang.text("прокрутка", "scroll position"),
                "collapsed" => lang.text("группировка", "group folding"),
                "exceptions" => lang.text("исключения", "exceptions"),
                other => other,
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "{} ({labels}) · {}",
            lang.text("Изменено", "Changed"),
            self.caption(lang)
        )
    }

    pub(super) fn record(&self) -> serde_json::Value {
        let (window, leader, blank) = match self.owner {
            Owner::Main => ("main", None, None),
            Owner::Editor(i) => ("editor", Some(i), None),
            Owner::Blank(i) => ("blank", None, Some(i)),
        };
        serde_json::json!({
            "kind":"vaultSearch", "window":window, "leaderTab":leader, "blankWindow":blank,
            "query":self.query, "visible":self.visible, "focused":self.focus,
            "caseSensitive":self.case_sensitive, "offset":self.offset,
            "rowNumber":self.selected.map(|i| i+1),
            "position":self.position, "viewport":self.viewport, "collapsed":self.collapsed,
            "exceptions":self.exceptions,
        })
    }

    pub(super) fn caption(&self, lang: vault::UiLanguage) -> String {
        let owner = match self.owner {
            Owner::Main => lang.text("Главное окно", "Main window").to_owned(),
            Owner::Editor(i) => format!("{} {i}", lang.text("Окно вкладки", "Tab window")),
            Owner::Blank(i) => format!("{} {i}", lang.text("Окно без файлов", "Pathless window")),
        };
        let mut line = format!(
            "{} · {owner} · «{}»",
            lang.text("Поиск по хранилищу", "Vault search"),
            self.query
        );
        if !self.visible {
            line.push_str(lang.text(" · скрыт", " · hidden"));
        }
        if self.focus == Some(true) {
            line.push_str(lang.text(" · в фокусе", " · focused"));
        }
        if self.case_sensitive {
            line.push_str(" · Aa");
        }
        if self.offset > 0 {
            line.push_str(&format!(
                " · {} {}",
                lang.text("смещение", "offset"),
                self.offset
            ));
        }
        if let Some(i) = self.selected {
            line.push_str(&format!(" · №{}", i + 1));
        }
        if let Some(p) = &self.position {
            line.push_str(&format!(
                " · {} {}",
                lang.text("выбор", "selection"),
                p.path()
            ));
        }
        if let Some(v) = &self.viewport {
            let label = if v.heading {
                lang.text("заголовок", "heading")
            } else {
                lang.text("результат", "result")
            };
            line.push_str(&format!(
                " · {} {label} {} (+{} px)",
                lang.text("сверху", "top"),
                v.position.path(),
                v.inset
            ));
        }
        if let Some(collapsed) = self.collapsed {
            line.push_str(if collapsed {
                lang.text(" · группы свёрнуты", " · groups collapsed")
            } else {
                lang.text(" · группы раскрыты", " · groups expanded")
            });
        }
        if !self.exceptions.is_empty() {
            line.push_str(&format!(
                " · {} ({}) {}",
                lang.text("исключения", "exceptions"),
                self.exceptions.len(),
                self.exceptions
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if self.exceptions.len() > 3 {
            line.push_str(" …");
        }
        line
    }
}
