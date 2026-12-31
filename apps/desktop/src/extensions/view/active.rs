use super::*;

/// Match the main tab history, including distinct views of the same file.
/// No page titles, URLs, query text or machine paths enter extension state.
#[derive(PartialEq)]
pub(super) struct Active {
    identity: Option<crate::tab_search::MainVisit>,
    pub kind: &'static str,
    pub path: Option<String>,
}

impl Active {
    pub fn read(d: &Desk) -> Self {
        let (kind, path) = d.active_main_document();
        Self {
            identity: d.main_visit(false),
            kind,
            path,
        }
    }

    pub fn label(&self, lang: vault::UiLanguage) -> String {
        let name = crate::window_caption::view_name(self.kind, lang);
        self.path
            .as_ref()
            .map_or_else(|| name.to_owned(), |path| format!("{name} · {path}"))
    }
}

#[derive(PartialEq)]
pub(super) struct Workspace {
    pub groups: usize,
    pub active: usize,
    pub left: bool,
    pub right: bool,
    pub stacked: bool,
}

impl Workspace {
    pub fn read(d: &Desk) -> Self {
        let groups = d.graph_groups();
        Self {
            active: groups
                .iter()
                .position(|g| Arc::ptr_eq(g, &d.main_links[0].group))
                .unwrap_or(0),
            groups: groups.len(),
            left: d.left,
            right: d.sidebar_visible(),
            stacked: d.is_stack(false),
        }
    }

    pub fn label(&self, lang: vault::UiLanguage) -> String {
        let state = |visible| {
            if visible {
                lang.text("открыта", "open")
            } else {
                lang.text("скрыта", "hidden")
            }
        };
        format!(
            "{} {} / {} · {} · {} {} · {} {}",
            lang.text("Группа", "Group"),
            self.active + 1,
            self.groups,
            if self.stacked {
                lang.text("Стопка", "Stacked")
            } else {
                lang.text("Вкладки", "Tabs")
            },
            lang.text("Слева", "Left"),
            state(self.left),
            lang.text("Справа", "Right"),
            state(self.right)
        )
    }
}
