use super::{Hit, Icon, Pick, Place};
use std::collections::BTreeSet;

const FILTERS: [(&str, &str, &str); 5] = [
    ("is:pinned", "Закреплённые", "Pinned"),
    ("is:linked", "Связанные", "Linked"),
    ("is:conflict", "Конфликты", "Conflicts"),
    ("is:main", "Главное окно", "Main window"),
    ("is:window", "Другие окна", "Other windows"),
];

const TYPES: &[(&str, &str, &str)] = &[
    ("note", "Заметки", "Notes"),
    ("canvas", "Холсты", "Canvas"),
    ("base", "Базы", "Bases"),
    ("pdf", "PDF", "PDF"),
    ("graph", "Графы", "Graphs"),
    ("web", "Веб", "Web"),
    ("video", "Видео", "Video"),
    ("attachment", "Вложения", "Attachments"),
    ("search", "Поиск", "Search"),
    ("blank", "Пустые", "Blank"),
];

impl Hit {
    pub(super) fn document_type(&self) -> &'static str {
        match &self.pick {
            Pick::Note(_) => "note",
            Pick::Blank(_) if self.linked_path.is_some() => "note",
            Pick::Blank(_) if matches!(self.icon, Icon::Search) => "search",
            Pick::File(path) => match path.rsplit_once('.').map(|(_, ext)| ext) {
                Some(ext) if ext.eq_ignore_ascii_case("canvas") => "canvas",
                Some(ext) if ext.eq_ignore_ascii_case("base") => "base",
                Some(ext) if ext.eq_ignore_ascii_case("pdf") => "pdf",
                _ => "attachment",
            },
            Pick::Current if self.place == Place::Graph => "graph",
            Pick::Current if self.media_kind == Some(vault::LocalMedia::Video) => "video",
            Pick::Current if self.video_path.is_some() => "attachment",
            Pick::Current => "web",
            _ => "blank",
        }
    }

    pub(crate) fn picker_details(&self) -> serde_json::Value {
        serde_json::json!({
            "documentType": self.document_type(), "path": self.document_path(),
            "group": self.group_number, "windowNumber": self.window_number,
            "main": self.in_main(), "linked": self.linked_path.is_some(),
            "conflict": self.conflict, "title":self.title,"details":self.details,
            "match": self.marks.as_deref().map(|marks|marks.describe())
        })
    }

    // Only used to restore selection after rebuilding the list. Never authorize
    // opening or pinning a tab using a relaxed identity match.
    pub(crate) fn same_content(&self, other: &Self) -> bool {
        if let (Some(a), Some(b)) = (&self.slot, &other.slot) {
            return a.same_content(b);
        }
        if let (Some(a), Some(b)) = (&self.web, &other.web) {
            return a.ptr_eq(b);
        }
        if self.slot.is_some() || other.slot.is_some() || self.web.is_some() || other.web.is_some()
        {
            return false;
        }
        if let (Some(a), Some(b)) = (self.editor, other.editor) {
            return a == b;
        }
        matches!((&self.pick,&other.pick),(Pick::File(a),Pick::File(b)) if a==b)
    }

    fn containing_folder(&self) -> Option<&str> {
        let path = self.document_path()?;
        let folder = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        (!folder.contains('\\') && !folder.chars().any(char::is_control)).then_some(folder)
    }

    pub(super) fn document_path(&self) -> Option<&str> {
        match &self.pick {
            Pick::Note(path) | Pick::File(path) => Some(path),
            Pick::Blank(_) => self.linked_path.as_deref(),
            _ => self.video_path.as_deref(),
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct TabQuery {
    flags: [bool; FILTERS.len()],
    types: BTreeSet<&'static str>,
    group: Option<usize>,
    window: Option<usize>,
    file: Option<String>,
    folder: Option<String>,
    text: String,
}

impl TabQuery {
    pub(crate) fn parse(mut input: &str) -> Self {
        let mut query = Self::default();
        input = input.trim_start();
        while !input.is_empty() {
            let (word, mut rest) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
            let lower = word.to_ascii_lowercase();
            if let Some(i) = FILTERS.iter().position(|(key, ..)| *key == lower) {
                query.flags[i] = true;
            } else if let Some(key) = lower.strip_prefix("type:")
                && let Some(&(kind, ..)) = TYPES.iter().find(|(name, ..)| *name == key)
            {
                query.types.insert(kind);
            } else if let Some(number) = lower
                .strip_prefix("group:")
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|n| *n > 0)
            {
                query.group = Some(number);
            } else if let Some(number) = lower
                .strip_prefix("window:")
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|n| *n > 0)
            {
                query.window = Some(number);
            } else if let Some((file, tail)) = vault::quick::file_prefix(input) {
                query.file = Some(file);
                rest = tail;
            } else if let Some((folder, tail)) = vault::quick::folder_prefix(input) {
                query.folder = Some(folder);
                rest = tail;
            } else {
                break;
            }
            input = rest.trim_start();
        }
        query.text = input.to_owned();
        query
    }

    pub(super) fn normalized(mut self) -> Self {
        self.text = self.text.trim().to_lowercase().replace('ё', "е");
        self
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn matches(&self, hit: &Hit) -> bool {
        let states = [
            hit.pinned == Some(true),
            hit.linked_path.is_some(),
            hit.conflict,
            hit.in_main(),
            !hit.in_main(),
        ];
        if self
            .flags
            .iter()
            .zip(states)
            .any(|(required, actual)| *required && !actual)
            || self
                .file
                .as_deref()
                .is_some_and(|path| hit.document_path() != Some(path))
            || self.group.is_some_and(|n| Some(n) != hit.group_number)
            || self.window.is_some_and(|n| Some(n) != hit.window_number)
            || !self.types.is_empty() && !self.types.contains(hit.document_type())
        {
            return false;
        }
        if let Some(folder) = &self.folder {
            let Some(path) = hit.document_path() else {
                return false;
            };
            return vault::quick::in_folder(path, folder);
        }
        true
    }

    fn render(&self) -> String {
        let mut query = String::new();
        for ((key, ..), enabled) in FILTERS.into_iter().zip(self.flags) {
            if enabled {
                query.push_str(key);
                query.push(' ');
            }
        }
        for kind in &self.types {
            query.push_str(&format!("type:{kind} "));
        }
        if let Some(n) = self.group {
            query.push_str(&format!("group:{n} "));
        }
        if let Some(n) = self.window {
            query.push_str(&format!("window:{n} "));
        }
        if let Some(folder) = &self.folder {
            query.push_str(&vault::quick::folder_filter(folder));
        }
        if let Some(file) = &self.file {
            query.push_str(&format!("file:\"{}\" ", file.replace('"', "\"\"")));
        }
        query.push_str(&self.text);
        query
    }

    pub(crate) fn can_filter_file(path: &str) -> bool {
        // file:"…" plus a space, with each embedded quote doubled.
        if path.is_empty() || path.starts_with('/') || path.ends_with('/') {
            return false;
        }
        let mut length = 8;
        for ch in path.chars() {
            length += 1 + usize::from(ch == '"');
            if length > 4096 || ch == '\\' || ch.is_control() {
                return false;
            }
        }
        true
    }

    pub(crate) fn exact_file(path: &str) -> Option<String> {
        Self::can_filter_file(path).then(|| {
            Self {
                file: Some(path.to_owned()),
                ..Self::default()
            }
            .render()
        })
    }

    fn for_window(&self, n: usize) -> Self {
        let mut next = self.clone();
        next.flags[3] = false;
        next.group = None;
        next.window = Some(n);
        next
    }

    pub(super) fn in_window_of(&self, hit: &Hit) -> Option<String> {
        let query = self.for_window(hit.window_number?).render();
        (query.chars().count() <= 4096).then_some(query)
    }

    pub(super) fn in_folder_of(&self, hit: &Hit) -> Option<String> {
        let mut next = self.clone();
        next.file = None;
        next.folder = Some(hit.containing_folder()?.to_owned());
        let query = next.render();
        (query.chars().count() <= 4096).then_some(query)
    }

    pub(crate) fn controls(
        &self,
        lang: vault::UiLanguage,
        types: &BTreeSet<&'static str>,
        groups: usize,
        windows: usize,
        selected: Option<&Hit>,
    ) -> Vec<(String, bool, String)> {
        let mut buttons = Vec::new();
        if self.file.is_some()
            || self.folder.is_some()
            || self.window.is_some()
            || self.group.is_some()
            || self.flags.iter().any(|flag| *flag)
            || !self.types.is_empty()
        {
            buttons.push((
                lang.text("Сбросить фильтры", "Clear filters").to_owned(),
                false,
                self.text.clone(),
            ));
        }
        for (i, &(_, ru, en)) in FILTERS.iter().enumerate() {
            let mut next = self.clone();
            next.flags[i] = !next.flags[i];
            if next.flags[i] && i >= 3 {
                next.flags[if i == 3 { 4 } else { 3 }] = false;
                next.window = None;
                if i == 4 {
                    next.group = None;
                }
            }
            buttons.push((lang.text(ru, en).to_owned(), self.flags[i], next.render()));
        }
        let mut numbers = (1..=windows).collect::<BTreeSet<_>>();
        numbers.extend(self.window);
        for n in numbers {
            let active = self.window == Some(n);
            let mut next = self.for_window(n);
            if active {
                next.window = None;
            }
            buttons.push((
                format!("{} {n}", lang.text("Окно", "Window")),
                active,
                next.render(),
            ));
        }
        if let Some(file) = &self.file {
            let mut next = self.clone();
            next.file = None;
            buttons.push((
                format!("{} /{file} ×", lang.text("Файл", "File")),
                true,
                next.render(),
            ));
        } else if let Some(path) = selected.and_then(Hit::document_path) {
            let mut next = self.clone();
            next.file = Some(path.to_owned());
            let query = next.render();
            if query.chars().count() <= 4096 && Self::can_filter_file(path) {
                buttons.push((
                    lang.text("Только этот файл", "Only this file").into(),
                    false,
                    query,
                ));
            }
        }
        if self.folder.is_some() {
            let mut next = self.clone();
            let folder = next.folder.take().unwrap();
            if let Some((parent, _)) = folder.rsplit_once('/') {
                let mut up = self.clone();
                up.folder = Some(parent.to_owned());
                buttons.push((format!("↑ /{parent}"), false, up.render()));
            }
            buttons.push((
                format!("{} /{folder} ×", lang.text("Папка", "Folder")),
                true,
                next.render(),
            ));
        }
        if let Some(hit) = selected
            && let Some(folder) = hit.containing_folder()
            && self.folder.as_deref() != Some(folder)
            && let Some(query) = self.in_folder_of(hit)
        {
            buttons.push((
                format!("{} /{folder}", lang.text("Только в", "Only in")),
                false,
                query,
            ));
        }
        for &(kind, ru, en) in TYPES {
            let active = self.types.contains(kind);
            if !active && (types.len() < 2 || !types.contains(kind)) {
                continue;
            }
            let mut next = self.clone();
            if active {
                next.types.remove(kind);
            } else {
                next.types.insert(kind);
            }
            buttons.push((lang.text(ru, en).to_owned(), active, next.render()));
        }
        let mut numbers = BTreeSet::new();
        if groups > 1 {
            numbers.extend(1..=groups);
        }
        numbers.extend(self.group);
        for n in numbers {
            let mut next = self.clone();
            let active = self.group == Some(n);
            next.group = (!active).then_some(n);
            if !active {
                next.flags[4] = false;
                next.window = None;
            }
            buttons.push((
                format!("{} {n}", lang.text("Группа", "Group")),
                active,
                next.render(),
            ));
        }
        buttons
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::PaneTarget;

    #[test]
    fn file_filter_matches_only_exact_path_and_its_linked_views() {
        let path = "Мой \"план\"/Ёлка.md";
        let query = TabQuery::exact_file(path).unwrap();
        let filter = TabQuery::parse(&query).normalized();
        assert_eq!(filter.render(), query);
        let place = Place::Main(PaneTarget::Active);
        let note = |file: &str| Hit::new(place, Pick::Note(file.into()), file, "Main");
        assert!(filter.matches(&note(path)));
        assert!(!filter.matches(&note("Копия/Ёлка.md")));
        assert!(!filter.matches(&note("Мой \"план\"/Елка.md")));
        let mut linked = Hit::new(place, Pick::Blank(1), path, "Linked");
        assert!(!filter.matches(&linked));
        linked.linked_path = Some(path.to_owned());
        let only_linked = TabQuery::parse(&format!("is:linked {query}"));
        assert!(only_linked.matches(&linked));
        assert!(!only_linked.matches(&note(path)));
        assert!(TabQuery::exact_file("bad\nname.md").is_none());
        assert_eq!(
            TabQuery::exact_file(&"ё".repeat(4088))
                .unwrap()
                .chars()
                .count(),
            4096
        );
        assert!(!TabQuery::can_filter_file(&format!(
            "{}\"",
            "ё".repeat(4087)
        )));
    }
}
