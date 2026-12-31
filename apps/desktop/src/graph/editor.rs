use super::*;
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::DropdownMenu,
};
use std::sync::atomic::AtomicUsize;

pub(crate) fn next_id() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(super) fn key(id: Option<usize>) -> String {
    match id {
        None => "active".into(),
        Some(0) => "main".into(),
        Some(n) => format!("editor-{n}"),
    }
}

fn label(id: Option<usize>, lang: vault::UiLanguage) -> String {
    match id {
        None => lang.text("Активное окно", "Active window").into(),
        Some(0) => lang.text("Главное окно", "Main window").into(),
        Some(n) => format!("{} {n}", lang.text("Редактор", "Editor")),
    }
}

impl Desk {
    pub(super) fn graph_sources(
        &self,
    ) -> impl Iterator<Item = (usize, Option<AnyWindowHandle>)> + '_ {
        std::iter::once((0, None)).chain(self.popouts.iter().filter_map(|&h| {
            let id = self.window_rows.get(&h.window_id())?.graph_editor_id;
            (id != 0).then_some((id, Some(h)))
        }))
    }

    pub(super) fn graph_bound_note(&self, binding: Option<usize>) -> Option<&Tab> {
        let handle = match binding {
            None => self.graph_editor.get().filter(|h| self.has_window(*h)),
            Some(id) => self.graph_sources().find(|(k, _)| *k == id)?.1,
        };
        self.graph_editor_note(handle)
    }

    pub(super) fn graph_search_expression(&self, cx: &App) -> Option<String> {
        let q = self.q.read(cx);
        if !self.workspace.search_enabled || q.is_composing() {
            return None;
        }
        let text = q.value();
        if text.trim().is_empty() || text.contains(['\n', '\r', '\0']) {
            return None;
        }
        // A bare graph term is a legacy path filter. Force search syntax.
        let prefix = if self.case_sensitive {
            "match-case:"
        } else {
            ""
        };
        let expression = format!("{prefix}({text})");
        (expression.len() <= 4096).then_some(expression)
    }

    pub(super) fn graph_filter_field(
        &self,
        g: &Graph,
        input: &Entity<InputState>,
        cx: &Context<Self>,
    ) -> Div {
        use crate::search_panel::Operator;
        let desk = cx.weak_entity();
        let owner = self
            .graph_host
            .as_ref()
            .map(|host| host.parent.clone())
            .unwrap_or_else(|| desk.clone());
        let graph_id = g.query.entity_id();
        let field = input.clone();
        let lang = self.appearance.language;
        let button = Button::new(("graph-filter-menu", input.entity_id()))
            .ghost()
            .label("▾")
            .tooltip(lang.text("Операторы поиска", "Search operators"))
            .dropdown_menu(move |mut menu, _, cx| {
                let source = owner
                    .read_with(cx, |d, cx| d.graph_search_expression(cx))
                    .ok()
                    .flatten();
                let before = field.read(cx).value();
                let range = field.read(cx).selected_range();
                for op in source
                    .as_ref()
                    .map(|_| None)
                    .into_iter()
                    .chain(Operator::all().map(Some))
                {
                    let label = op.map(|o| o.label(lang)).unwrap_or_else(|| {
                        lang.text("Взять запрос из поиска", "Use vault search query")
                    });
                    let desk = desk.clone();
                    let owner = owner.clone();
                    let field = field.clone();
                    let source = source.clone();
                    let before = before.clone();
                    let range = range.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                        if op.is_none()
                            && owner
                                .read_with(cx, |d, cx| d.graph_search_expression(cx))
                                .ok()
                                .flatten()
                                != source
                        {
                            return;
                        }
                        let _ = desk.update(cx, |d, cx| {
                            let Some(graph) = d.graph.as_ref() else {
                                return;
                            };
                            let main = graph.query.entity_id() == field.entity_id();
                            if graph.query.entity_id() != graph_id
                                || !graph.panel_open
                                || !graph.sections[usize::from(!main)]
                                || graph.color_edit.is_some()
                                || (!main && !graph.inputs.iter().any(|r| r.input == field))
                                || field.read(cx).value() != before
                                || field.read(cx).is_composing()
                                || d.mcp_dialog_open()
                            {
                                return;
                            }
                            let result = if let Some(op) = op {
                                field.update(cx, |q, cx| q.set_selected_range(range.clone(), cx));
                                op.insert_graph(&field, w, cx)
                            } else {
                                apply_search(&field, source.as_deref(), w, cx)
                            };
                            if let Err(message) = result {
                                d.status = message.into();
                            } else {
                                d.poll_graph(cx);
                            }
                            cx.notify();
                        });
                    }));
                }
                menu.scrollable(true).max_h(px(360.))
            });
        let row = div()
            .flex()
            .items_center()
            .min_w_0()
            .child(div().flex_1().min_w_0().child(Input::new(input)))
            .child(button);
        g.reveal_field(row, input.entity_id())
    }

    pub(super) fn graph_source_menu(&self, graph: &Graph, cx: &Context<Self>) -> impl IntoElement {
        let desk = cx.weak_entity();
        let owner = self
            .graph_host
            .as_ref()
            .map(|host| host.parent.clone())
            .unwrap_or_else(|| desk.clone());
        let graph_id = graph.query.entity_id();
        let selected = graph.follow_editor;
        let lang = self.appearance.language;
        Button::new("graph-editor-source")
            .ghost()
            .label(format!("{}  ▾", label(selected, lang)))
            .tooltip(lang.text("Выбрать окно с заметками", "Choose a note window"))
            .dropdown_menu(move |mut menu, _, cx| {
                let Ok(items) = owner.read_with(cx, |d, _| {
                    let mut items = vec![(None, label(None, lang))];
                    for (id, h) in d.graph_sources() {
                        let mut name = label(Some(id), lang);
                        if let Some(t) = d.graph_editor_note(h) {
                            name.push_str(" · ");
                            name.push_str(&t.n.path);
                        }
                        items.push((Some(id), name));
                    }
                    items
                }) else {
                    return menu;
                };
                for (id, name) in items {
                    let target = desk.clone();
                    let source = owner.clone();
                    let text = if selected == id {
                        format!("✓ {name}")
                    } else {
                        name
                    };
                    menu = menu.item(PopupMenuItem::new(text).on_click(move |_, _, cx| {
                        if !source
                            .read_with(cx, |d, _| {
                                id.is_none_or(|n| d.graph_sources().any(|(k, _)| k == n))
                            })
                            .unwrap_or(false)
                        {
                            return;
                        }
                        let _ = target.update(cx, |d, cx| {
                            if let Some(g) = d.graph.as_mut()
                                && g.query.entity_id() == graph_id
                                && g.follow_note
                                && g.follow_editor == selected
                                && !g.busy(cx)
                            {
                                g.follow_editor = id;
                                cx.notify();
                            }
                        });
                    }));
                }
                menu
            })
    }
}

// Wait for all asynchronous layout opens before treating a missing source as closed.
impl Graph {
    pub(super) fn follow_source(
        &mut self,
        sources: &std::collections::BTreeMap<usize, Option<String>>,
        active: Option<&str>,
        opening: bool,
        cx: &mut Context<Desk>,
    ) -> bool {
        if !self.follow_note {
            return false;
        }
        let path = match self.follow_editor {
            None => active,
            Some(id) => match sources.get(&id) {
                Some(path) => path.as_deref(),
                None => {
                    if !opening {
                        self.follow_note = false;
                        self.follow_editor = None;
                        cx.notify();
                    }
                    return false;
                }
            },
        };
        self.follow_center(path, cx)
    }
}

pub(super) fn apply_search(
    field: &Entity<InputState>,
    source: Option<&str>,
    w: &mut Window,
    cx: &mut App,
) -> Result<(), &'static str> {
    use crate::field_history::{FieldEdit, Limit};
    let text = source.ok_or("Enter a vault search query first")?;
    vault::NoteQuery::parse(text, false)
        .map_err(|_| "Invalid or overly complex vault search expression")?;
    crate::search_panel::select_text(field, 0..field.read(cx).value().len(), w, cx)?;
    FieldEdit::Replace(text.to_owned()).apply(field, Limit::VaultSearchBytes, w, cx)
}
