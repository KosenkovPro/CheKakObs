use super::*;
use gpui_component::menu::PopupMenu;

#[derive(Clone, Copy)]
enum Command {
    Open(open::OpenMode),
    Edit,
    Copy,
    Diagram(diagram::Diagram),
    Cut,
    Paste,
    New(NewCard),
    Object(Tool),
    Fit,
    Related(&'static str, usize),
    All,
}

impl Command {
    fn allowed(self, v: &View) -> bool {
        !v.read_only
            || matches!(
                self,
                Self::Open(_)
                    | Self::Copy
                    | Self::Diagram(_)
                    | Self::Fit
                    | Self::Related(..)
                    | Self::All
            )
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
                let Ok(Some((actions, selection, edge, layers, lang, image_token))) =
                    desk.update(cx, |s, cx| {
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
                        let node = v.action_layer(p);
                        let edge = if node.is_some() && node == v.chosen_layer() {
                            None
                        } else {
                            v.edge_at(p, node.is_none(), false)
                        };
                        let lang = s.appearance.language;
                        let mut actions = vec![];
                        use Command::*;
                        if let Some(i) = edge {
                            v.set_nodes(Default::default());
                            v.selected_edge = Some(i);
                            actions.extend([
                                (lang.text("Показать выделение", "Zoom to selection"), Fit),
                                (lang.text("Изменить подпись", "Edit label"), Edit),
                                (
                                    lang.text("Цвет и стрелки", "Color and arrows"),
                                    Object(Tool::Style),
                                ),
                                (
                                    lang.text("Развернуть связь", "Reverse connection"),
                                    Object(Tool::Reverse),
                                ),
                            ]);
                            let link = &v.data.edges[i];
                            let from = link.from_side.is_some();
                            let to = link.to_side.is_some();
                            if from {
                                actions.push((
                                    lang.text(
                                        "Начало · выбрать сторону автоматически",
                                        "Auto-position start",
                                    ),
                                    Object(Tool::AutoSides {
                                        from: true,
                                        to: false,
                                    }),
                                ));
                            }
                            if to {
                                actions.push((
                                    lang.text(
                                        "Конец · выбрать сторону автоматически",
                                        "Auto-position end",
                                    ),
                                    Object(Tool::AutoSides {
                                        from: false,
                                        to: true,
                                    }),
                                ));
                            }
                            if from && to {
                                actions.push((
                                    lang.text(
                                        "Оба конца · выбрать стороны автоматически",
                                        "Auto-position both ends",
                                    ),
                                    Object(Tool::AutoSides { from, to }),
                                ));
                            }
                            actions.push((
                                lang.text("Удалить связь", "Delete connection"),
                                Object(Tool::Remove),
                            ));
                        } else if let Some(i) = node {
                            if !v.selection().contains(&i) {
                                v.set_nodes([i].into_iter().collect());
                            }
                            let single = v.multi.is_empty();
                            if single {
                                if let Some(target) = v.card_destination(&v.data.nodes[i], &s.v) {
                                    let label =
                                        if matches!(target, open::Destination::PrepareNote(_)) {
                                            lang.text("Создать заметку…", "Create note…")
                                        } else {
                                            lang.text("Открыть", "Open")
                                        };
                                    actions.push((label, Open(open::OpenMode::Default)));
                                    if target.modes().contains(&"beside") {
                                        actions.push((
                                            lang.text("Открыть во вкладке", "Open in tab"),
                                            Open(open::OpenMode::Beside),
                                        ));
                                    }
                                    if matches!(target, open::Destination::Note(..) | open::Destination::Pdf(_)
                                        | open::Destination::Base(..) | open::Destination::Canvas(_)
                                        | open::Destination::Video(..) | open::Destination::Picture(_)
                                        | open::Destination::Audio(..) | open::Destination::Link(..))
                                    {
                                        actions.push((
                                            lang.text("Открыть справа", "Open to the right"),
                                            Open(open::OpenMode::Split),
                                        ));
                                        actions.push((
                                            lang.text("Открыть снизу", "Open below"),
                                            Open(open::OpenMode::Below),
                                        ));
                                    }
                                    if target.modes().contains(&"window") {
                                        actions.push((
                                            lang.text(
                                                "Открыть в отдельном окне",
                                                "Open in new window",
                                            ),
                                            Open(open::OpenMode::Window),
                                        ));
                                    }
                                }
                                match &v.data.nodes[i].kind {
                                    Kind::Text { .. } => actions.extend([
                                        (lang.text("Изменить текст", "Edit text"), Edit),
                                        (
                                            lang.text(
                                                "Преобразовать в заметку…",
                                                "Convert to note…",
                                            ),
                                            Object(Tool::ExtractNote {
                                                update_links: false,
                                            }),
                                        ),
                                        (
                                            lang.text(
                                                "Преобразовать и обновить ссылки…",
                                                "Convert and update links…",
                                            ),
                                            Object(Tool::ExtractNote { update_links: true }),
                                        ),
                                    ]),
                                    Kind::Group { .. } => actions.extend([
                                        (lang.text("Переименовать группу", "Rename group"), Edit),
                                        (
                                            lang.text("Фон группы", "Group background"),
                                            Object(Tool::Background),
                                        ),
                                    ]),
                                    Kind::File { file, .. } => {
                                        actions.push((lang.text("Изменить файл и фрагмент", "Change file and subpath"), Edit));
                                        if file.to_ascii_lowercase().ends_with(".md") {
                                            actions.extend([
                                                (lang.text("Преобразовать в текстовую копию…", "Convert to text copy…"),
                                                 Object(Tool::InlineNote { update_links: false })),
                                                (lang.text("Создать текстовую копию и обновить ссылки…", "Convert to text and update links…"),
                                                 Object(Tool::InlineNote { update_links: true })),
                                            ]);
                                        }
                                    }
                                    Kind::Link { .. } => actions.push((
                                        lang.text("Изменить веб-ссылку", "Edit web link"),
                                        Edit,
                                    )),
                                }
                            }
                            actions.extend([
                                (lang.text("Цвет", "Color"), Object(Tool::Style)),
                                (lang.text("Показать выделение", "Zoom to selection"), Fit),
                                (lang.text("Копировать", "Copy"), Copy),
                                (lang.text("Вырезать", "Cut"), Cut),
                                (
                                    lang.text("Дублировать", "Duplicate"),
                                    Object(Tool::Duplicate),
                                ),
                                (lang.text("В группу", "Create group"), Object(Tool::Group)),
                                (
                                    if single {
                                        lang.text("Слои и связи", "Layers and links")
                                    } else {
                                        lang.text("Выровнять и упорядочить", "Align and arrange")
                                    },
                                    Object(Tool::Arrange),
                                ),
                                (lang.text("Удалить", "Delete"), Object(Tool::Remove)),
                            ]);
                        } else {
                            v.set_nodes(Default::default());
                            actions.extend([
                                (
                                    lang.text("Добавить карточку", "Add card"),
                                    New(NewCard::Text),
                                ),
                                (lang.text("Добавить файл", "Add file"), New(NewCard::File)),
                                (lang.text("Добавить ссылку", "Add link"), New(NewCard::Link)),
                                (
                                    lang.text("Добавить группу", "Add group"),
                                    New(NewCard::Group),
                                ),
                                (lang.text("Вставить", "Paste"), Paste),
                            ]);
                            if !v.data.nodes.is_empty() {
                                actions.push((lang.text("Выделить всё", "Select all"), All));
                            }
                        }
                        cx.notify();
                        if let Some(pos) =
                            actions.iter().position(|(_, action)| matches!(action, Fit))
                        {
                            actions.splice(
                                pos + 1..pos + 1,
                                v.group_choices()
                                    .into_iter()
                                    .chain(v.connection_choices())
                                    .map(|c| {
                                        (lang.text(c.ru, c.en), Related(c.key, c.nodes.len()))
                                    }),
                            );
                        }
                        let image_scope = diagram::ImageScope::new(v,&s.pictures);
                        for (action, _, title) in diagram::Diagram::choices(lang) {
                            if action.available(v) && image_scope.allows(action) && node.is_some() == action.selection && edge.is_none() {
                                actions.push((title, Diagram(action)));
                            }
                        }
                        actions.retain(|(_, action)| action.allowed(v));
                        let layers = if node.is_some() && v.layers_at(p).nth(1).is_some() {
                            let rows = v
                                .layers_at(p)
                                .map(|i| {
                                    (
                                        i,
                                        v.layer_label(i, lang),
                                        v.selected_node == Some(i) || v.multi.contains(&i),
                                    )
                                })
                                .collect::<Vec<_>>();
                            Some((
                                rows,
                                std::rc::Rc::new(super::super::mcp::traversal_token(v)),
                                p,
                            ))
                        } else {
                            None
                        };
                        Some((actions, v.selection(), edge, layers, lang, image_scope.token))
                    })
                else {
                    return menu;
                };
                if let Some((rows, token, p)) = layers {
                    let host = desk.clone();
                    let scope = generation.clone();
                    if edge.is_none()
                        && selection.len() == 1
                        && let Some((_, label, _)) = rows.iter().find(|(_, _, selected)| *selected)
                    {
                        menu = menu.label(label.clone());
                    }
                    let title = format!(
                        "{} · {}",
                        lang.text("Выбрать слой", "Select layer"),
                        rows.len()
                    );
                    menu = menu
                        .submenu(title, w, cx, move |mut sub, _, _| {
                            sub = sub.scrollable(true);
                            for (i, label, checked) in rows.iter().cloned() {
                                let host = host.clone();
                                let scope = scope.clone();
                                let token = token.clone();
                                sub =
                                    sub.item(PopupMenuItem::new(label).checked(checked).on_click(
                                        move |_, w, cx| {
                                            let _ = host.update(cx, |s, cx| {
                                                if !s.workspace.canvas
                                                    || s.review.is_some()
                                                    || s.move_progress.is_some()
                                                    || cx.has_active_drag()
                                                    || s.mcp_dialog_open()
                                                {
                                                    return;
                                                }
                                                let Some(v) = s.board.as_mut() else {
                                                    return;
                                                };
                                                if !scope.ptr_eq(&Arc::downgrade(&v.generation))
                                                    || *token
                                                        != super::super::mcp::traversal_token(v)
                                                    || !v.pick_layer(p, i)
                                                {
                                                    return;
                                                }
                                                s.view_focus.focus(w, cx);
                                                cx.notify();
                                            });
                                        },
                                    ));
                            }
                            sub
                        })
                        .separator();
                }
                let host = desk.clone();
                let scope = generation.clone();
                let make_item = move |label: &'static str, command: Command| {
                    let desk = host.clone();
                    let generation = scope.clone();
                    let selection = selection.clone();
                    let image_token = image_token.clone();
                    let label = match command {
                        Command::Related(_, count) => format!("{label} · {count}"),
                        _ => label.to_owned(),
                    };
                    PopupMenuItem::new(label).on_click(move |_, w, cx| {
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
                                    if let Some(draft) = v.selected_input_draft() {
                                        s.open_card_input(draft, w, cx);
                                    }
                                }
                                Command::Diagram(action) => {
                                    if action.images && diagram::ImageScope::new(v,&s.pictures).token != image_token {
                                        s.status = lang.text("Схема изменилась. Откройте меню заново", "Diagram changed. Reopen the menu").into();
                                        cx.notify();
                                        return;
                                    }
                                    if let Err(message) = s.render_diagram(action, w, cx) {
                                        s.status = diagram::Diagram::error(lang, message).into();
                                        cx.notify();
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
                                Command::Related(key, _) => {
                                    v.select_related(key);
                                }
                                Command::All => v.select_all_nodes(),
                                Command::Object(Tool::Arrange) => {
                                    v.arrange = Some(Default::default())
                                }
                                Command::Object(tool) => s.edit_selection(tool, w, cx),
                            }
                            cx.notify();
                        });
                    })
                };
                let mut exports = Vec::new();
                for (label, command) in actions {
                    if matches!(
                        command,
                        Command::Copy | Command::Paste | Command::Object(Tool::Remove)
                    ) {
                        menu = menu.separator();
                    }
                    if matches!(command, Command::Diagram(action) if action.save) {
                        exports.push((label, command));
                    } else {
                        menu = menu.item(make_item(label, command));
                    }
                }
                if let Some((_, Command::Diagram(action))) = exports.first() {
                    let title = if action.selection {
                        lang.text("Экспорт выделения", "Export selection")
                    } else {
                        lang.text("Экспорт холста", "Export canvas")
                    };
                    menu = menu.submenu(title, w, cx, move |mut sub, _, _| {
                        for &(label, command) in &exports {
                            sub = sub.item(make_item(label, command));
                        }
                        sub
                    });
                }
                menu
            })
    }
}
