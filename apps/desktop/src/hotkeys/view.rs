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
    ribbon: Option<bool>,
    note_sidebar: Option<bool>,
    graph: bool,
    pdf: Option<(bool, bool, bool, bool)>,
    pdf_search: Option<crate::pdf::SearchOptions>,
    pdf_adapt: bool,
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
            "find-in-note" if self.pdf.is_some() => {
                ("findPdf", "PDF · Найти текст…", "PDF · Find text…")
            }
            "pdf-search-options" if self.pdf_search?.expanded => (
                "disablePdfSearchOptions",
                "PDF · Свернуть настройки поиска",
                "PDF · Collapse search options",
            ),
            "pdf-search-options" if self.pdf_search.is_some() => (
                "enablePdfSearchOptions",
                "PDF · Развернуть настройки поиска",
                "PDF · Expand search options",
            ),
            "pdf-match-case" if self.pdf_search?.search.case_sensitive => (
                "disablePdfMatchCase",
                "PDF · Игнорировать регистр",
                "PDF · Ignore case",
            ),
            "pdf-match-case" if self.pdf_search.is_some() => (
                "enablePdfMatchCase",
                "PDF · Учитывать регистр",
                "PDF · Match case",
            ),
            "pdf-whole-words" if self.pdf_search?.search.whole_words => (
                "disablePdfWholeWords",
                "PDF · Искать части слов",
                "PDF · Allow partial matches",
            ),
            "pdf-whole-words" if self.pdf_search.is_some() => (
                "enablePdfWholeWords",
                "PDF · Искать слова целиком",
                "PDF · Match whole words",
            ),
            "pdf-diacritics" if self.pdf_search?.search.diacritics => (
                "disablePdfDiacritics",
                "PDF · Игнорировать диакритику",
                "PDF · Ignore diacritics",
            ),
            "pdf-diacritics" if self.pdf_search.is_some() => (
                "enablePdfDiacritics",
                "PDF · Учитывать диакритику",
                "PDF · Match diacritics",
            ),
            "pdf-highlight-all" if self.pdf_search?.highlight_all => (
                "disablePdfHighlightAll",
                "PDF · Подсветить только текущее совпадение",
                "PDF · Highlight current match only",
            ),
            "pdf-highlight-all" if self.pdf_search.is_some() => (
                "enablePdfHighlightAll",
                "PDF · Подсветить все совпадения",
                "PDF · Highlight all matches",
            ),
            "pdf-adapt-theme" if self.pdf.is_some() && self.pdf_adapt => (
                "disablePdfTheme",
                "PDF · Показывать исходные цвета",
                "PDF · Show original colors",
            ),
            "pdf-adapt-theme" if self.pdf.is_some() => (
                "enablePdfTheme",
                "PDF · Адаптировать к теме",
                "PDF · Adapt to theme",
            ),
            "pdf-continuous" if self.pdf?.3 => {
                ("singlePagePdf", "PDF · Одна страница", "PDF · Single page")
            }
            "pdf-continuous" if self.pdf.is_some() => (
                "continuousPdf",
                "PDF · Непрерывная прокрутка",
                "PDF · Continuous scrolling",
            ),
            "pdf-sidebar" if self.pdf?.0 => (
                "hidePdfSidebar",
                "PDF · Скрыть боковую панель",
                "PDF · Hide sidebar",
            ),
            "pdf-sidebar" if self.pdf.is_some() => (
                "showPdfSidebar",
                "PDF · Показать боковую панель",
                "PDF · Show sidebar",
            ),
            "pdf-annotations" if self.pdf?.1 => (
                "hidePdfAnnotations",
                "PDF · Скрыть аннотации",
                "PDF · Hide annotations",
            ),
            "pdf-annotations" if self.pdf.is_some() => (
                "showPdfAnnotations",
                "PDF · Показать аннотации",
                "PDF · Show annotations",
            ),
            "pdf-region" if self.pdf?.2 => (
                "cancelPdfRegion",
                "PDF · Отменить выделение области",
                "PDF · Cancel region selection",
            ),
            "pdf-region" if self.pdf.is_some() => (
                "selectPdfRegion",
                "PDF · Выделить область",
                "PDF · Select region",
            ),
            "toggle-ribbon" if self.ribbon? => ("hideRibbon", "Скрыть ленту", "Hide ribbon"),
            "toggle-ribbon" => ("showRibbon", "Показать ленту", "Show ribbon"),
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
        view.ribbon = Some(self.ribbon_shown());
        view.pdf = self.pdf.command_toggles();
        view.pdf_adapt = self.appearance.pdf_adapt_theme;
        view.pdf_search = self.pdf.find.as_ref().map(|f| f.search_options());
        view.window(self.stacked, self.workspace.sync_scroll)
            .sidebars(self.left, self.right_panel_open())
            .graph(self.graph.is_some())
    }
}
