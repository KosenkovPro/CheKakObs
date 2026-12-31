use super::*;

pub(super) struct Caption {
    app: &'static str,
    displayed: String,
}

pub(super) fn app_name(mcp: bool) -> &'static str {
    if mcp { "CheKakObs · MCP" } else { "CheKakObs" }
}

impl Caption {
    pub(super) fn new(mcp: bool) -> Self {
        let app = app_name(mcp);
        Self {
            app,
            displayed: app.into(),
        }
    }
}

pub(crate) fn view_name(kind: &str, lang: vault::UiLanguage) -> &'static str {
    match kind {
        "localGraph" => lang.text("Локальный граф", "Local graph"),
        "graph" => lang.text("Граф", "Graph"),
        "image" => lang.text("Изображение", "Image"),
        "audio" => lang.text("Аудио", "Audio"),
        "video" => lang.text("Видео", "Video"),
        "web" => lang.text("Веб-страница", "Web page"),
        "linked" => lang.text("Связанная заметка", "Linked note"),
        "quickSwitcher" => lang.text("Быстрый переход", "Quick switcher"),
        "empty" => lang.text("Новая вкладка", "New tab"),
        "pdf" => "PDF",
        "canvas" => "Canvas",
        "base" => "Bases",
        "markdown" => "Markdown",
        _ => lang.text("Нет активной вкладки", "No active tab"),
    }
}

// Names are untrusted. Keep the application and MCP suffix outside bidi overrides.
fn component(s: &str) -> String {
    s.rsplit(['/', '\\']).next().unwrap_or_default().chars()
        .filter(|c| !c.is_control() && !matches!(*c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .collect()
}

impl Desk {
    // Shared with the extension snapshot. The foreground group is always slot zero.
    pub(crate) fn active_main_document(&self) -> (&'static str, Option<String>) {
        let d = self;
        if let Some(g) = &d.graph {
            if let Some(anchor) = &g.options.local {
                ("localGraph", Some(anchor.clone()))
            } else {
                ("graph", None)
            }
        } else if let Some(i) = d.web.active {
            if let Some(path) = d.web.items.get(i).and_then(|p| p.video.as_ref()) {
                let kind = match d.v.local_media(path) {
                    Some(vault::LocalMedia::Picture) => "image",
                    Some(vault::LocalMedia::Audio) => "audio",
                    _ => "video",
                };
                (kind, Some(path.clone()))
            } else {
                ("web", None)
            }
        } else if let Some(i) = d.empty_index() {
            if let Some(link) = d.selected_link(false) {
                ("linked", Some(link.path(d).to_owned()))
            } else if d.main_links[0].quick_tabs.contains_key(&i) {
                ("quickSwitcher", None)
            } else {
                ("empty", None)
            }
        } else if let Some(pdf) = &d.pdf.active {
            ("pdf", Some(pdf.path.clone()))
        } else if let Some(board) = &d.board {
            ("canvas", Some(board.path.clone()))
        } else if let Some(base) = &d.base {
            ("base", Some(base.path.clone()))
        } else if let Some(tab) = d.tabs.get(d.active).filter(|t| t.popout.is_none()) {
            ("markdown", Some(tab.n.path.clone()))
        } else {
            ("none", None)
        }
    }

    pub(super) fn main_window_title(&self) -> Option<String> {
        let app = self.main_caption.as_ref()?.app;
        if self.appearance.hide_main_window_title {
            return Some(app.into());
        }
        let Some(vault) = self.v.name() else {
            return Some(app.into());
        };
        let vault = component(&vault);
        let (kind, path) = self.active_main_document();
        let name = view_name(kind, self.appearance.language);
        let tab = match path.as_deref().map(component).filter(|s| !s.is_empty()) {
            Some(file) if kind == "localGraph" => format!("{name} · {file}"),
            Some(file) if matches!(kind, "markdown" | "linked") => {
                file.strip_suffix(".md").unwrap_or(&file).to_owned()
            }
            Some(file) => file,
            None if kind == "none" => return Some(format!("{vault} — {app}")),
            None => name.to_owned(),
        };
        Some(format!("{tab} — {vault} — {app}"))
    }

    pub(super) fn refresh_main_caption(&mut self, w: &mut Window) {
        if let Some(title) = self.main_window_title()
            && let Some(cache) = &mut self.main_caption
            && title != cache.displayed
        {
            w.set_window_title(&title);
            cache.displayed = title;
        }
    }
}
