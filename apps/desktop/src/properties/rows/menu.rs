use super::*;

#[derive(Clone, Copy)]
pub(crate) enum Inspect {
    Copy(usize, Option<usize>),
    Search(usize, Option<usize>),
}

pub(crate) enum Intent {
    Copy(String),
    Search(String),
}

impl Inspect {
    pub(crate) fn resolve(self, fields: &[Field]) -> Option<Intent> {
        match self {
            Self::Copy(i, item) => {
                let field = fields.get(i)?;
                let text = match item {
                    None => &field.key,
                    Some(j) => &field.values.get(j)?.text,
                };
                (!text.is_empty() && !text.contains('\0')).then(|| Intent::Copy(text.clone()))
            }
            Self::Search(i, item) => fields.get(i)?.search_query(item).map(Intent::Search),
        }
    }
}

impl Desk {
    pub(crate) fn inspect_panel_property(
        &mut self,
        intent: Option<Intent>,
        window: Option<(AnyWindowHandle, Arc<()>)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        match intent.ok_or("Unavailable property text or query")? {
            Intent::Copy(text) => {
                self.search_panel.match_copy = None;
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                Ok(serde_json::json!({"state":"copied"}))
            }
            Intent::Search(query) => {
                if !self.workspace.search_enabled {
                    return Err("Search is disabled");
                }
                if let Some((h, token)) = window {
                    self.defer_rail_property_navigation(h, token, Navigation::Query(query), cx);
                } else {
                    if self.q.read(cx).is_composing() {
                        return Err("Finish search input first");
                    }
                    self.search_property_query(query, w, cx);
                }
                Ok(crate::mcp_session::references::dispatched())
            }
        }
    }
}

// Even when a search filter hides neighbours the drop positions refer to
// the complete YAML sequence. Avoid showing two commands for the same move.
fn destinations(from: usize, len: usize) -> [Option<usize>; 4] {
    [
        (from > 1).then_some(0),
        from.checked_sub(1),
        (from + 1 < len).then_some(from + 1),
        (from + 2 < len).then(|| len - 1),
    ]
}

#[expect(
    clippy::too_many_arguments,
    reason = "GPUI window and entity contexts are passed separately from view state"
)]
pub(super) fn bind(
    button: Stateful<Div>,
    fields: &[Field],
    index: usize,
    item: Option<usize>,
    link: Option<yaml::PropertyLink>,
    writable: bool,
    search: Option<Inspect>,
    d: &Desk,
    invoke: impl Fn(&mut Desk, Event, &mut Window, &mut Context<Desk>) + Clone + 'static,
    cx: &Context<Desk>,
) -> AnyElement {
    let lang = d.appearance.language;
    let can_delete = yaml::can_delete_field(fields, &fields[index].key);
    let field = &fields[index];
    let key = field.key.clone();
    let row = field.row;
    let format = field.conversion_target(&d.workspace);
    let list = field.list;
    let len = if item.is_some() {
        field.values.len()
    } else {
        fields.len()
    };
    let from = item.unwrap_or(index);
    let moves = destinations(from, len).map(|dest| {
        let to = dest?;
        reorder::movement(fields, index, item, to).map(|op| (to, op))
    });
    let append = field.list || field.values.is_empty();
    let tag = item
        .filter(|_| d.workspace.search_enabled)
        .and_then(|j| vault::tags::property_tag(&field.key, &field.values[j].text))
        .map(str::to_owned);
    let web = item
        .filter(|_| d.workspace.web)
        .and_then(|j| field.values[j].web_link());
    let check = item.and_then(|j| checked(&field.values[j]).map(|on| (on, value_action(field, j))));
    let copy_value = item.filter(|&j| !field.values[j].text.is_empty());
    let desk = cx.weak_entity();
    button
        .context_menu(move |mut menu, w, cx| {
            let entry = |label: &'static str, event: Event| {
                let invoke = invoke.clone();
                let desk = desk.clone();
                PopupMenuItem::new(label).on_click(move |_, w, cx| {
                    let _ = desk.update(cx, |d, cx| invoke(d, event.clone(), w, cx));
                })
            };
            if let Some(url) = &web {
                menu = menu.item(entry(
                    lang.text("Открыть веб-страницу", "Open web page"),
                    Event::Navigate(Navigation::Web(url.clone())),
                ));
            }
            if let Some(link) = &link {
                let follow = |control, window| {
                    Event::Navigate(Navigation::Link(
                        link.clone(),
                        Modifiers {
                            control,
                            alt: window,
                            shift: window,
                            ..Default::default()
                        },
                    ))
                };
                let label = if link.kind == vault::FileKind::MissingNote {
                    lang.text("Подготовить заметку…", "Prepare note…")
                } else {
                    lang.text("Открыть ссылку", "Open link")
                };
                menu = menu.item(entry(label, follow(false, false)));
                if crate::navigation::LinkOpen::supports_tab(link.kind) {
                    menu = menu.item(entry(
                        lang.text("Открыть ссылку во вкладке", "Open link in tab"),
                        follow(true, false),
                    ));
                }
                if crate::navigation::LinkOpen::supports_split(link.kind) {
                    menu = menu.item(entry(
                        lang.text("Открыть ссылку справа", "Open link to the right"),
                        Event::Navigate(Navigation::Link(
                            link.clone(),
                            Modifiers {
                                control: true,
                                alt: true,
                                ..Default::default()
                            },
                        )),
                    ));
                    menu = menu.item(entry(
                        lang.text("Открыть ссылку снизу", "Open link below"),
                        Event::Navigate(Navigation::Below(link.clone())),
                    ));
                }
                if crate::navigation::LinkOpen::supports_window(link.kind) {
                    menu = menu.item(entry(
                        lang.text("Открыть ссылку в новом окне", "Open link in new window"),
                        follow(true, true),
                    ));
                }
                menu = menu.separator();
            }
            if let Some(name) = &tag {
                for (title, toggle, exact) in [
                    (lang.text("Найти тег", "Search for tag"), false, false),
                    (
                        lang.text("Найти тег без вложенных", "Search for exact tag"),
                        false,
                        true,
                    ),
                    (
                        lang.text("Переключить фильтр тега", "Toggle tag filter"),
                        true,
                        false,
                    ),
                ] {
                    menu = menu.item(entry(
                        title,
                        Event::Navigate(Navigation::Tag {
                            name: name.clone(),
                            toggle,
                            exact,
                        }),
                    ));
                }
                menu = menu.separator();
            }
            if let Some(request) = search {
                let label = if item.is_some() {
                    lang.text(
                        "Найти заметки с этим значением",
                        "Find notes with this value",
                    )
                } else {
                    lang.text(
                        "Найти заметки с этим свойством",
                        "Find notes with this property",
                    )
                };
                menu = menu.item(entry(label, Event::Inspect(request)));
            }
            if let Some(j) = copy_value {
                menu = menu.item(entry(
                    lang.text("Скопировать значение", "Copy value"),
                    Event::Inspect(Inspect::Copy(index, Some(j))),
                ));
            }
            menu = menu.item(entry(
                lang.text("Скопировать имя свойства", "Copy property name"),
                Event::Inspect(Inspect::Copy(index, None)),
            ));
            if writable {
                menu = menu.separator();
                if let Some((on, event)) = &check {
                    menu = menu.item(entry(
                        if *on {
                            lang.text("Снять флажок", "Uncheck")
                        } else {
                            lang.text("Установить флажок", "Check")
                        },
                        event.clone(),
                    ));
                }
                let edit = |op| Event::edit(key.clone(), op);
                if let Some(j) = item {
                    menu = menu.item(entry(
                        lang.text("Изменить значение", "Edit value"),
                        edit(Op::Value(j)),
                    ));
                } else {
                    menu = menu.item(entry(
                        lang.text("Переименовать свойство", "Rename property"),
                        edit(Op::Rename),
                    ));
                    if let Some(kind) = format {
                        menu = menu.item(entry(
                            lang.text("Изменить тип", "Change type"),
                            edit(Op::Convert(kind)),
                        ));
                    }
                }
                if append {
                    menu = menu.item(entry(
                        lang.text("Добавить значение", "Add value"),
                        edit(Op::Append),
                    ));
                }
                if moves.iter().any(Option::is_some) {
                    let title = format!(
                        "{} · {} / {}",
                        lang.text("Переместить", "Move"),
                        from + 1,
                        len
                    );
                    let desk = desk.clone();
                    let invoke = invoke.clone();
                    let key = key.clone();
                    menu = menu.submenu(title, w, cx, move |mut sub, _, _| {
                        let labels = [
                            lang.text("В начало", "Move to top"),
                            lang.text("Выше", "Move up"),
                            lang.text("Ниже", "Move down"),
                            lang.text("В конец", "Move to bottom"),
                        ];
                        for (label, dest) in labels.into_iter().zip(moves) {
                            let Some((to, op)) = dest else { continue };
                            let desk = desk.clone();
                            let invoke = invoke.clone();
                            let key = key.clone();
                            let title = format!("{label} · {}", to + 1);
                            sub = sub.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                                let _ = desk.update(cx, |d, cx| {
                                    invoke(d, Event::edit(key.clone(), op), w, cx)
                                });
                            }));
                        }
                        sub
                    });
                }
                match item {
                    None if can_delete => {
                        menu = menu.item(entry(
                            lang.text("Удалить свойство…", "Delete property…"),
                            edit(Op::Delete),
                        ))
                    }
                    Some(j) if list => {
                        menu = menu.item(entry(
                            lang.text("Удалить элемент списка…", "Remove list item…"),
                            edit(Op::RemoveItem(j)),
                        ))
                    }
                    _ => {}
                }
            }
            menu.separator()
                .item(entry(
                    lang.text("Показать в YAML", "Show in YAML"),
                    Event::Source(row, SearchOpen::Current),
                ))
                .item(entry(
                    lang.text("Показать в новой вкладке", "Show in new tab"),
                    Event::Source(row, SearchOpen::Duplicate),
                ))
                .item(entry(
                    lang.text("Показать YAML справа", "Show YAML to the right"),
                    Event::Source(row, SearchOpen::split(false)),
                ))
                .item(entry(
                    lang.text("Показать YAML снизу", "Show YAML below"),
                    Event::Source(row, SearchOpen::split(true)),
                ))
                .item(entry(
                    lang.text("Показать YAML в новом окне", "Show YAML in new window"),
                    Event::Source(row, SearchOpen::WINDOW),
                ))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movement_menu_deduplicates_edges_and_keeps_absolute_positions() {
        assert_eq!(destinations(0, 1), [None; 4]);
        assert_eq!(destinations(0, 2), [None, None, Some(1), None]);
        assert_eq!(destinations(1, 2), [None, Some(0), None, None]);
        assert_eq!(destinations(2, 5), [Some(0), Some(1), Some(3), Some(4)]);
        assert_eq!(destinations(4, 5), [Some(0), Some(3), None, None]);
    }

    #[test]
    fn filtered_property_actions_resolve_original_item_and_literal_query() {
        let fields = yaml::fields("---\nместа:\n  - Лес\n  - Озеро\n---\n").unwrap();
        let item = items(&fields[0], "озер").next().unwrap();
        assert_eq!(item, 1);
        assert_eq!(
            reorder::movement(&fields, 0, Some(item), 0),
            Some(Op::MoveItem { from: 1, to: 0 })
        );
        assert!(reorder::movement(&fields, 0, Some(item), 1).is_none());
        assert!(reorder::movement(&fields, 0, Some(item), 2).is_none());
        let Some(Intent::Copy(value)) = Inspect::Copy(0, Some(item)).resolve(&fields) else {
            panic!("expected value");
        };
        assert_eq!(value, "Озеро");
        let Some(Intent::Search(query)) = Inspect::Search(0, Some(item)).resolve(&fields) else {
            panic!("expected query");
        };
        assert_eq!(query, r#"["места":"Озеро"]"#);
        assert!(Inspect::Copy(0, Some(2)).resolve(&fields).is_none());
        assert!(Inspect::Search(1, None).resolve(&fields).is_none());
    }
}
