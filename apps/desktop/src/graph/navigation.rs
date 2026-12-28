use super::*;
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::DropdownMenu,
};

#[derive(Clone, Copy)]
pub(super) enum Destination {
    Editor(usize),
    New,
}

impl Destination {
    pub(super) fn key(self) -> String {
        match self {
            Self::Editor(id) => editor::key(Some(id)),
            Self::New => "new".into(),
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

    pub(super) fn open_graph_note(
        &mut self,
        destination: Destination,
        path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.jump_busy(cx) || self.mcp_dialog_open() || !self.v.contains_note(&path) {
            return Err("Заметка недоступна или редактор занят");
        }
        let Destination::Editor(id) = destination else {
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
            return Ok(());
        };
        if id == 0 {
            self.action(Cmd::Open(path), w, cx);
            w.activate_window();
            return Ok(());
        }
        let h = self
            .graph_sources()
            .find(|(k, _)| *k == id)
            .and_then(|(_, h)| h)
            .ok_or("Привязанное окно закрыто")?;
        self.open_graph_editor_note(h, path, w, cx)
    }

    pub(super) fn graph_note_menu(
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
                    let mut options = vec![(lang.text("В новом окне", "In new window").to_string(), Destination::New)];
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
                                d.click_graph_note(path.clone(), Some(destination), w, cx);
                            }
                        });
                    }));
                }
                menu
            })
    }

    pub(super) fn click_graph_note(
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
                        parent.open_graph_note(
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
            if let Err(message) = self.open_graph_note(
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
