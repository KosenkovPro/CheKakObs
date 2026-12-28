use super::*;
use gpui_component::menu::PopupMenu;

#[derive(Clone, Copy)]
enum Command {
    Open(open::OpenMode),
    Edit,
    Copy,
    Cut,
    Paste,
    New(NewCard),
    Object(Tool),
    Fit,
    All,
}

impl Command {
    fn allowed(self, v: &View) -> bool {
        !v.read_only || matches!(self, Self::Open(_) | Self::Copy | Self::Fit | Self::All)
    }
}

impl Desk {
    pub(crate) fn canvas_menu(
        &self,
        stage: Div,
        view: &View,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let desk = cx.weak_entity();
        let generation = Arc::downgrade(&view.generation);
        stage
            .id("canvas-stage")
            .context_menu(move |mut menu: PopupMenu, w, cx| {
                let pointer = w.mouse_position();
                let Ok(Some((actions, selection, edge))) = desk.update(cx, |s, cx| {
                    let v = s.board.as_mut()?;
                    if !generation.ptr_eq(&Arc::downgrade(&v.generation))
                        || !v.viewport_ready()
                        || v.external.is_some()
                        || v.options_open
                        || !s.workspace.canvas
                        || s.review.is_some()
                        || s.move_progress.is_some()
                    {
                        return None;
                    }
                    let p = pointer - v.bounds.get().origin;
                    if !v.bounds.get().contains(&pointer) || p.y < px(48.) {
                        return None;
                    }
                    let node = v.data.nodes.iter().rposition(|n| v.screen(n).contains(&p));
                    let edge = v.edge_at(p, node.is_none(), false);
                    let mut actions = vec![];
                    use Command::*;
                    if let Some(i) = edge {
                        v.set_nodes(Default::default());
                        v.selected_edge = Some(i);
                        actions.extend([
                            ("Показать выделение", Fit),
                            ("Изменить подпись", Edit),
                            ("Цвет и стрелки", Object(Tool::Style)),
                            ("Развернуть связь", Object(Tool::Reverse)),
                            ("Удалить связь", Object(Tool::Remove)),
                        ]);
                    } else if let Some(i) = node {
                        if !v.selection().contains(&i) {
                            v.set_nodes([i].into_iter().collect());
                        }
                        let single = v.multi.is_empty();
                        if single {
                            if let Some(target) = v.card_destination(&v.data.nodes[i], &s.v) {
                                let label = if matches!(target, open::Destination::PrepareNote(_)) {
                                    "Создать заметку…"
                                } else {
                                    "Открыть"
                                };
                                actions.push((label, Open(open::OpenMode::Default)));
                                if matches!(target, open::Destination::Note(..)) {
                                    actions.push((
                                        "Открыть в новой вкладке",
                                        Open(open::OpenMode::Beside),
                                    ));
                                }
                                if target.modes().contains(&"window") {
                                    actions.push((
                                        "Открыть в отдельном окне",
                                        Open(open::OpenMode::Window),
                                    ));
                                }
                            }
                            match &v.data.nodes[i].kind {
                                Kind::Text { .. } => actions.push(("Изменить текст", Edit)),
                                Kind::Group { .. } => actions.extend([
                                    ("Переименовать группу", Edit),
                                    ("Фон группы", Object(Tool::Background)),
                                ]),
                                Kind::File { .. } => {
                                    actions.push(("Изменить файл и фрагмент", Edit))
                                }
                                Kind::Link { .. } => actions.push(("Изменить веб-ссылку", Edit)),
                            }
                        }
                        actions.extend([
                            ("Цвет", Object(Tool::Style)),
                            ("Показать выделение", Fit),
                            ("Копировать", Copy),
                            ("Вырезать", Cut),
                            ("Дублировать", Object(Tool::Duplicate)),
                            ("В группу", Object(Tool::Group)),
                            (
                                if single {
                                    "Слои"
                                } else {
                                    "Выровнять и упорядочить"
                                },
                                Object(Tool::Arrange),
                            ),
                            ("Удалить", Object(Tool::Remove)),
                        ]);
                    } else {
                        v.set_nodes(Default::default());
                        actions.extend([
                            ("Добавить карточку", New(NewCard::Text)),
                            ("Добавить файл", New(NewCard::File)),
                            ("Добавить ссылку", New(NewCard::Link)),
                            ("Добавить группу", New(NewCard::Group)),
                            ("Вставить", Paste),
                        ]);
                        if !v.data.nodes.is_empty() {
                            actions.push(("Выделить всё", All));
                        }
                    }
                    cx.notify();
                    actions.retain(|(_, action)| action.allowed(v));
                    Some((actions, v.selection(), edge))
                }) else {
                    return menu;
                };
                for (label, command) in actions {
                    if matches!(
                        command,
                        Command::Copy | Command::Paste | Command::Object(Tool::Remove)
                    ) {
                        menu = menu.separator();
                    }
                    let desk = desk.clone();
                    let generation = generation.clone();
                    let selection = selection.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                        let _ = desk.update(cx, |s, cx| {
                            let Some(v) = s.board.as_mut() else { return };
                            if !generation.ptr_eq(&Arc::downgrade(&v.generation))
                                || !v.viewport_ready()
                                || v.external.is_some()
                                || v.options_open
                                || !command.allowed(v)
                                || v.selection() != selection
                                || v.selected_edge != edge
                                || !s.workspace.canvas
                                || s.review.is_some()
                                || s.move_progress.is_some()
                            {
                                return;
                            }
                            s.view_focus.focus(w, cx);
                            match command {
                                Command::Open(mode) => {
                                    if let Some(target) = v
                                        .selected_node
                                        .and_then(|i| v.card_destination(&v.data.nodes[i], &s.v))
                                    {
                                        target.activate(s, mode, w, cx);
                                    }
                                }
                                Command::Edit => {
                                    let draft = if let Some(i) = edge {
                                        v.data
                                            .edge_draft(&v.path, &v.data.edges[i].id)
                                            .map(Draft::Edge)
                                    } else {
                                        v.selected_node.and_then(|i| {
                                            let id = &v.data.nodes[i].id;
                                            v.data.card_draft(&v.path, id).map(Draft::Card).or_else(
                                                || {
                                                    v.data
                                                        .target_draft(&v.path, id)
                                                        .map(Draft::Target)
                                                },
                                            )
                                        })
                                    };
                                    if let Some(draft) = draft {
                                        s.open_card_input(draft, w, cx);
                                    }
                                }
                                Command::Copy | Command::Cut => {
                                    s.copy_cards(matches!(command, Command::Cut), w, cx)
                                }
                                Command::Paste => s.paste_cards(Some(pointer), w, cx),
                                Command::New(kind) => {
                                    let p = pointer - v.bounds.get().origin;
                                    if s.new_canvas_card(Some(p), w, cx)
                                        && !matches!(kind, NewCard::Text)
                                    {
                                        s.card_action(Action::Kind(kind), w, cx);
                                    }
                                }
                                Command::Fit => {
                                    v.frame_selection();
                                }
                                Command::All => v.select_all_nodes(),
                                Command::Object(Tool::Arrange) => {
                                    v.arrange = Some(Default::default())
                                }
                                Command::Object(tool) => s.edit_selection(tool, w, cx),
                            }
                            cx.notify();
                        });
                    }));
                }
                menu
            })
    }
}
