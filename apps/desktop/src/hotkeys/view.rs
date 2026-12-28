use super::Desk;
use vault::UiLanguage;

#[derive(Clone, Copy)]
enum Read {
    Here,
    Return,
    Preview,
    Edit,
}

#[derive(Default, Clone, Copy)]
pub(crate) struct CommandView {
    read: Option<Read>,
    pinned: Option<bool>,
    stacked: Option<bool>,
    synced: Option<bool>,
    navigation: Option<bool>,
    note_sidebar: Option<bool>,
    graph: bool,
}

impl CommandView {
    pub(crate) fn linked(pin: bool) -> Self {
        Self {
            read: Some(Read::Here),
            pinned: Some(pin),
            ..Self::default()
        }
    }

    pub(crate) fn note(pin: bool, reading: bool) -> Self {
        Self {
            read: Some(if reading { Read::Edit } else { Read::Preview }),
            pinned: Some(pin),
            ..Self::default()
        }
    }

    pub(crate) fn window(mut self, stacked: bool, synced: bool) -> Self {
        self.stacked = Some(stacked);
        self.synced = Some(synced);
        self
    }

    pub(crate) fn sidebars(mut self, navigation: bool, note: bool) -> Self {
        self.navigation = Some(navigation);
        self.note_sidebar = Some(note);
        self
    }

    pub(crate) fn graph(mut self, active: bool) -> Self {
        self.graph = active;
        self
    }

    // Labels and MCP preconditions describe the same transition.
    fn transition(self, id: &str) -> Option<(&'static str, &'static str, &'static str)> {
        Some(match id {
            "left" if self.navigation? => (
                "hideNavigation",
                "Скрыть панель навигации",
                "Hide navigation sidebar",
            ),
            "left" => (
                "showNavigation",
                "Показать панель навигации",
                "Show navigation sidebar",
            ),
            "right" if self.graph && self.note_sidebar? => (
                "hideGraphSettings",
                "Скрыть настройки графа",
                "Hide graph settings",
            ),
            "right" if self.graph => (
                "showGraphSettings",
                "Показать настройки графа",
                "Show graph settings",
            ),
            "right" if self.note_sidebar? => (
                "hideNoteSidebar",
                "Скрыть панель заметки",
                "Hide note sidebar",
            ),
            "right" => (
                "showNoteSidebar",
                "Показать панель заметки",
                "Show note sidebar",
            ),
            "read" => match self.read? {
                Read::Here => ("editHere", "Редактировать здесь", "Edit here"),
                Read::Return => (
                    "returnToWindow",
                    "Вернуть вкладку в окно",
                    "Return tab to this window",
                ),
                Read::Edit => ("edit", "Редактировать заметку", "Edit note"),
                Read::Preview => ("read", "Режим чтения", "Reading view"),
            },
            "pin" if self.pinned? => ("unpin", "Открепить вкладку", "Unpin tab"),
            "pin" => ("pin", "Закрепить вкладку", "Pin tab"),
            "stack-tabs" if self.stacked? => ("unstack", "Развернуть вкладки", "Unstack tabs"),
            "stack-tabs" => ("stack", "Сложить вкладки в стопку", "Stack tabs"),
            "sync-scroll" if self.synced? => (
                "disableSync",
                "Отключить синхронную прокрутку",
                "Disable synced scrolling",
            ),
            "sync-scroll" => (
                "enableSync",
                "Включить синхронную прокрутку",
                "Enable synced scrolling",
            ),
            _ => return None,
        })
    }

    pub(super) fn title(self, id: &str, language: UiLanguage) -> Option<&'static str> {
        self.transition(id).map(|(_, ru, en)| language.text(ru, en))
    }

    pub(crate) fn next(self, id: &str) -> Option<&'static str> {
        self.transition(id).map(|(key, _, _)| key)
    }

    pub(crate) fn check(self, id: &str, args: &serde_json::Value) -> Result<(), &'static str> {
        if let Some(expected) = args.get("expectedAction")
            && !self
                .next(id)
                .is_some_and(|action| expected.as_str() == Some(action))
        {
            return Err("Command action changed or unavailable. Refresh desktop_commands.");
        }
        Ok(())
    }
}

impl Desk {
    pub(crate) fn command_view(&self) -> CommandView {
        let mut view = CommandView::default();
        if let Some(graph) = &self.graph {
            view.pinned = Some(graph.tab_pinned);
        } else if let Some(page) = self.web.active.and_then(|i| self.web.items.get(i)) {
            view.pinned = Some(page.pinned);
        } else if let Some(path) = self.active_file_path() {
            view.pinned = Some(self.main_links[0].file_pins.contains(&path));
        } else if let Some(link) = self.selected_link(false) {
            view = CommandView::linked(link.pinned.get());
        } else if let Some(t) = self.visible_note() {
            view = CommandView::note(t.pinned, t.reading);
            if t.popout.is_some() {
                view.read = Some(Read::Return);
            }
        }
        view.window(self.stacked, self.workspace.sync_scroll)
            .sidebars(self.left, self.right)
            .graph(self.graph.is_some())
    }
}
