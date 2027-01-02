use super::*;
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::DropdownMenu,
};

#[derive(Clone, Copy)]
pub(super) enum Destination {
    Editor(usize),
    Tab,
    Split { down: bool },
    LocalGraph,
    New,
}

impl Destination {
    pub(super) fn choices(lang: vault::UiLanguage) -> [(&'static str, Self); 5] {
        [
            (lang.text("Открыть во вкладке", "Open in tab"), Self::Tab),
            (
                lang.text("Открыть справа", "Open to the right"),
                Self::Split { down: false },
            ),
            (
                lang.text("Открыть снизу", "Open below"),
                Self::Split { down: true },
            ),
            (
                lang.text("Открыть в новом окне", "Open in new window"),
                Self::New,
            ),
            (
                lang.text("Локальный граф в новом окне", "Local graph in new window"),
                Self::LocalGraph,
            ),
        ]
    }

    pub(super) fn placement(self) -> Option<&'static str> {
        Some(match self {
            Self::Editor(_) => return None,
            Self::Tab => "tab",
            Self::Split { down: false } => "right",
            Self::Split { down: true } => "down",
            Self::New => "new",
            Self::LocalGraph => "localGraph",
        })
    }

    pub(super) fn from_placement(key: &str) -> Option<Self> {
        Self::choices(vault::UiLanguage::En)
            .into_iter()
            .map(|(_, destination)| destination)
            .find(|destination| destination.placement() == Some(key))
    }

    pub(super) fn key(self) -> String {
        match self {
            Self::Editor(id) => editor::key(Some(id)),
            _ => self.placement().expect("graph placement").into(),
        }
    }
}

// A detached graph has its own Desk. File ownership always belongs to the main one.
pub(super) struct Files {
    vault: Arc<vault::Vault>,
    pub(super) bookmarks: bool,
    pub(super) file_menu: bool,
    pub(super) explorer: bool,
    canvas: bool,
    bases: bool,
    detached: std::collections::BTreeSet<String>,
    unavailable_tabs: std::collections::BTreeSet<String>,
    groups: serde_json::Value,
    opening: std::collections::BTreeSet<String>,
}

impl Files {
    pub(super) fn capture(d: &Desk) -> Self {
        Self {
            vault: d.v.clone(),
            bookmarks: d.workspace.bookmarks_enabled,
            file_menu: d.workspace.quick_switcher,
            explorer: d.workspace.files_enabled,
            canvas: d.workspace.canvas,
            bases: d.workspace.bases,
            opening: d.file_openings.keys().cloned().collect(),
            groups: d.document_pane_signature(),
            unavailable_tabs: d
                .files_out
                .keys()
                .filter(|path| !d.can_open_document_tab(path))
                .cloned()
                .collect(),
            detached: d
                .files_out
                .keys()
                .filter(|path| !d.can_split_quick_file(path))
                .cloned()
                .collect(),
        }
    }

    pub(super) fn for_graph(d: &Desk, cx: &App) -> Option<Self> {
        match &d.graph_host {
            Some(host) => host
                .parent
                .read_with(cx, |parent, _| Self::capture(parent))
                .ok(),
            None => Some(Self::capture(d)),
        }
    }

    pub(super) fn stamp(&self) -> serde_json::Value {
        serde_json::json!([
            format!("{:p}", Arc::as_ptr(&self.vault)),
            self.bookmarks,
            self.file_menu,
            self.explorer,
            self.canvas,
            self.bases,
            self.detached,
            self.unavailable_tabs,
            self.groups,
            self.opening,
        ])
    }

    pub(super) fn source_editors(&self, path: &str) -> Vec<&'static str> {
        if self.vault.contains_note(path) {
            return vec!["tab", "right", "down", "new"];
        }
        ["tab", "right", "down", "new"]
            .into_iter()
            .filter(|key| {
                Destination::from_placement(key).is_some_and(|dest| self.supports(path, dest))
            })
            .collect()
    }

    pub(super) fn choice_editors(&self, paths: &[Arc<str>]) -> Vec<&'static str> {
        if paths.len() < 2 {
            return vec![];
        }
        let (mut tab, mut split, mut window) = (true, true, true);
        for path in paths {
            if self.vault.contains_note(path) {
                continue;
            }
            tab = tab && self.supports(path, Destination::Tab);
            split = split && self.supports(path, Destination::Split { down: false });
            window = window && self.supports(path, Destination::New);
            if !tab && !split && !window {
                break;
            }
        }
        let mut keys = Vec::new();
        if tab {
            keys.push("tab");
        }
        if split {
            keys.extend(["right", "down"]);
        }
        if window {
            keys.push("new");
        }
        keys
    }

    pub(super) fn supports(&self, path: &str, destination: Destination) -> bool {
        if self.opening.contains(path) {
            return false;
        }
        let media = self.vault.local_media(path);
        let document = (self.canvas && self.vault.is_board(path))
            || (self.bases && self.vault.is_base(path))
            || media == Some(vault::LocalMedia::Pdf);
        match destination {
            Destination::Split { .. } => {
                (document || media.is_some()) && !self.detached.contains(path)
            }
            Destination::Tab => {
                self.vault.indexed_page_source(path)
                    || (document && !self.unavailable_tabs.contains(path))
            }
            Destination::New => document || media.is_some(),
            _ => false,
        }
    }
}

// Capture the editor and selected view before leaving the graph window.
// Different linked views of the same file have different visit IDs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NoteRoute {
    editor: usize,
    selected: Option<(EntityId, Option<u64>)>,
    blank: Option<usize>,
}

impl NoteRoute {
    pub(super) fn destination(&self) -> Destination {
        Destination::Editor(self.editor)
    }
}

impl Desk {
    pub(super) fn graph_note_route(&self, g: &Graph) -> NoteRoute {
        let editor = if g.follow_note {
            g.follow_editor.unwrap_or_else(|| {
                self.graph_editor
                    .get()
                    .and_then(|h| self.window_rows.get(&h.window_id()))
                    .map_or(0, |row| row.graph_editor_id)
            })
        } else {
            0
        };
        let handle = self
            .graph_sources()
            .find(|(id, _)| *id == editor)
            .and_then(|(_, h)| h);
        let selected = match handle {
            Some(h) => self
                .selected_window_note(h)
                .map(|(t, visit)| (t.e.entity_id(), visit)),
            None if editor == 0 => self.graph_editor_note(None).map(|t| {
                (
                    t.e.entity_id(),
                    self.selected_link(false).map(|l| l.visit_id),
                )
            }),
            None => None,
        };
        let blank = handle.and_then(|h| {
            self.window_blanks
                .get(&h.window_id())?
                .iter()
                .position(|v| *v)
        });
        NoteRoute {
            editor,
            selected,
            blank,
        }
    }

    pub(super) fn open_graph_document(
        &mut self,
        destination: Destination,
        path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<String>, &'static str> {
        if self.jump_busy(cx) || self.mcp_dialog_open() {
            return Err("Редактор занят");
        }
        if !self.v.contains_note(&path) {
            let result = match destination {
                Destination::Tab => self.open_document_tab(&path, w, cx),
                Destination::Split { down } if self.can_split_quick_file(&path) => {
                    self.quick_file_split(&path, down, w, cx)
                }
                Destination::New if self.tree_window_available(&path) => {
                    self.open_quick_file(&path, true, w, cx)
                }
                _ => return Err("Файл или место открытия недоступны"),
            };
            return result.map(|_| None).map_err(|message| {
                self.status = message;
                cx.notify();
                "Не удалось открыть файл из графа"
            });
        }
        let id = match destination {
            Destination::Tab | Destination::Split { .. } => {
                let result = if let Destination::Split { down } = destination {
                    self.note_in_split(&path, down, w, cx)
                } else {
                    self.new_note_tab(path, w, cx)
                };
                if let Err(message) = result {
                    self.status = message;
                    cx.notify();
                    return Err("Не удалось открыть представление заметки");
                }
                w.activate_window();
                return Ok(None);
            }
            Destination::LocalGraph => {
                // Fix the new center to the clicked node, independent of editor focus.
                return self
                    .local_graph_window_at(None, path, false, w, cx)
                    .map(Some);
            }
            Destination::Editor(id) => id,
            Destination::New => {
                // Each accepted asynchronous editor open holds a lease until the OS responds.
                let before = Rc::weak_count(&self.window_openings);
                if let Some(t) = self
                    .tabs
                    .iter()
                    .chain(self.linked_sources.values())
                    .find(|t| t.n.path == path)
                {
                    if t.opening || t.conflict.is_some() || t.e.read(cx).is_composing() {
                        return Err("Исходная вкладка занята");
                    }
                    self.open_linked_window(t.e.entity_id(), None, w, cx);
                } else {
                    self.open_in_window(path, w, cx);
                }
                if Rc::weak_count(&self.window_openings) == before {
                    return Err("Не удалось начать открытие окна заметки");
                }
                return Ok(None);
            }
        };
        if id == 0 {
            self.action(Cmd::Open(path), w, cx);
            w.activate_window();
            return Ok(None);
        }
        let h = self
            .graph_sources()
            .find(|(k, _)| *k == id)
            .and_then(|(_, h)| h)
            .ok_or("Привязанное окно закрыто")?;
        self.open_graph_editor_note(h, path, w, cx).map(|_| None)
    }

    pub(super) fn graph_document_menu(
        &self,
        graph: &Graph,
        index: usize,
        path: String,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let desk = cx.weak_entity();
        let owner = self
            .graph_host
            .as_ref()
            .map(|h| h.parent.clone())
            .unwrap_or_else(|| desk.clone());
        let job = Arc::downgrade(&graph.cancel);
        let lang = self.appearance.language;
        Button::new("graph-note-open")
            .ghost()
            .label(lang.text("Открыть ▾", "Open ▾"))
            .dropdown_menu(move |mut menu, _, cx| {
                let Ok(options) = owner.read_with(cx, |parent, _| {
                    let files = Files::capture(parent);
                    let note = parent.v.contains_note(&path);
                    let mut options: Vec<_> = Destination::choices(lang)
                        .into_iter()
                        .filter(|(_, dest)| note || files.supports(&path, *dest))
                        .map(|(label, destination)| (label.to_owned(), destination))
                        .collect();
                    if !note {
                        return options;
                    }
                    for (id, h) in parent.graph_sources() {
                        let mut text = if id == 0 {
                            lang.text("В главном окне", "In main window").into()
                        } else {
                            format!("{} {id}", lang.text("Редактор", "Editor"))
                        };
                        if let Some(tab) = parent.graph_editor_note(h) {
                            text.push_str(" · ");
                            text.push_str(&tab.n.path);
                        }
                        options.push((text, Destination::Editor(id)));
                    }
                    options
                }) else {
                    return menu;
                };
                for (label, destination) in options {
                    let desk = desk.clone();
                    let path = path.clone();
                    let job = job.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                        let _ = desk.update(cx, |d, cx| {
                            if d.graph.as_ref().is_some_and(|g| {
                                g.focused == Some(index)
                                    && !g.loading
                                    && !g.busy(cx)
                                    && job.ptr_eq(&Arc::downgrade(&g.cancel))
                            }) {
                                d.click_graph_document(path.clone(), Some(destination), w, cx);
                            }
                        });
                    }));
                }
                menu
            })
    }

    pub(super) fn click_graph_document(
        &mut self,
        path: String,
        destination: Option<Destination>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(graph) = &self.graph else { return };
        if let Some(host) = &self.graph_host {
            let Ok(route) = host
                .parent
                .read_with(cx, |parent, _| parent.graph_note_route(graph))
            else {
                return;
            };
            let job = Arc::downgrade(&graph.cancel);
            let key = host.key.clone();
            host.route(
                move |parent, w, cx| {
                    let Some(link) = parent.graph_windows.get(&key) else {
                        return;
                    };
                    let child = link.view.clone();
                    let valid = child.read(cx).graph.as_ref().is_some_and(|g| {
                        job.ptr_eq(&Arc::downgrade(&g.cancel))
                            && parent.graph_note_route(g) == route
                    });
                    let result = if valid {
                        parent.open_graph_document(
                            destination.unwrap_or_else(|| route.destination()),
                            path,
                            w,
                            cx,
                        )
                    } else {
                        Err("Граф или вкладка редактора изменились")
                    };
                    if let Err(message) = result {
                        child.update(cx, |d, cx| {
                            d.status = message.into();
                            cx.notify()
                        });
                    }
                },
                cx,
            );
        } else {
            let route = self.graph_note_route(graph);
            if let Err(message) = self.open_graph_document(
                destination.unwrap_or_else(|| route.destination()),
                path,
                w,
                cx,
            ) {
                self.status = message.into();
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn graph_file_destinations_respect_modules_and_window_ownership() {
        let dir = tempfile::tempdir().unwrap();
        for path in [
            "Board.canvas",
            "Notes.base",
            "Read.pdf",
            "Image.png",
            "Audio.wav",
            "Video.mp4",
            "A.md",
        ] {
            std::fs::write(dir.path().join(path), b"").unwrap();
        }
        let mut files = Files {
            vault: Arc::new(vault::Vault::open(dir.path()).unwrap()),
            canvas: true,
            bases: true,
            bookmarks: true,
            explorer: true,
            file_menu: true,
            detached: Default::default(),
            unavailable_tabs: Default::default(),
            groups: serde_json::Value::Null,
            opening: Default::default(),
        };
        let right = Destination::Split { down: false };
        let down = Destination::Split { down: true };
        for path in ["Board.canvas", "Notes.base", "Read.pdf"] {
            assert!(files.supports(path, right));
            assert!(files.supports(path, down));
            assert!(files.supports(path, Destination::New));
            assert!(!files.supports(path, Destination::LocalGraph));
            assert!(files.supports(path, Destination::Tab));
            files.unavailable_tabs.insert(path.into());
            assert!(!files.supports(path, Destination::Tab));
            assert!(files.supports(path, right));
            files.unavailable_tabs.remove(path);
            files.detached.insert(path.into());
            assert!(!files.supports(path, right));
            assert!(files.supports(path, Destination::New));
            files.detached.remove(path);
            assert!(files.supports(path, right));
        }
        files.canvas = false;
        files.bases = false;
        assert!(!files.supports("Board.canvas", right));
        assert!(!files.supports("Notes.base", Destination::New));
        assert!(files.supports("Read.pdf", down));
        for path in ["Image.png", "Audio.wav", "Video.mp4"] {
            assert!(files.supports(path, Destination::Tab));
            assert!(files.supports(path, right));
            assert!(files.supports(path, down));
            assert!(files.supports(path, Destination::New));
            files.opening.insert(path.into());
            assert!(!files.supports(path, Destination::Tab));
            files.opening.remove(path);
        }
        assert!(!files.supports("A.md", right));
        assert!(!files.supports("Missing.pdf", Destination::New));
    }

    #[test]
    fn graph_note_choices_round_trip_without_overriding_editor_ids() {
        let options = Destination::choices(vault::UiLanguage::En);
        let keys = options.map(|(_, dest)| dest.placement().unwrap());
        assert_eq!(keys, ["tab", "right", "down", "new", "localGraph"]);
        for key in keys {
            assert_eq!(Destination::from_placement(key).unwrap().key(), key);
        }
        for key in ["active", "main", "editor-2", ""] {
            assert!(Destination::from_placement(key).is_none());
        }
    }
}
