use super::*;

#[derive(Clone, Copy)]
enum Action {
    Copy,
    Search,
    Rename,
    Type(Option<Format>),
}

impl Desk {
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn catalog_menu(
        &self,
        row: Stateful<Div>,
        owner: Option<WindowId>,
        index: Option<usize>,
        name: String,
        token: Weak<()>,
        can_rename: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let lang = self.appearance.language;
        let desk = cx.weak_entity();
        let preferred = self.workspace.property_type(&name);
        let valid = !name.chars().any(char::is_control);
        let searchable = self.workspace.search_enabled && valid;
        let typed = valid && name.trim() == name;
        row.context_menu(move |mut menu, w, cx| {
            let item = {
                let desk = desk.clone();
                let name = name.clone();
                let token = token.clone();
                move |title: String, action: Action| {
                    let desk = desk.clone();
                    let name = name.clone();
                    let token = token.clone();
                    PopupMenuItem::new(title).on_click(move |_, w, cx| {
                        let _ = desk.update(cx, |d, cx| {
                            if !d.workspace.properties
                                || !d.sidebar.catalog.current(&token)
                                || d.catalog_owner(w) != owner
                                || d.sidebar.catalog.writing()
                                || d.mcp_dialog_open()
                                || d.jump_busy(cx)
                            {
                                return;
                            }
                            let panel = match owner {
                                Some(id) => {
                                    let Some(r) = d
                                        .window_mentions
                                        .get(&id)
                                        .filter(|r| r.shows(RightTab::Properties))
                                    else {
                                        return;
                                    };
                                    &r.catalog
                                }
                                None if d.sidebar_visible()
                                    && d.inspector_shows(RightTab::Properties) =>
                                {
                                    &d.sidebar.catalog
                                }
                                None => return,
                            };
                            if !panel.active
                                || !panel.current(&token)
                                || panel
                                    .input
                                    .as_ref()
                                    .is_some_and(|q| q.read(cx).is_composing())
                                || (d.sidebar.catalog.batch.is_some()
                                    && d.sidebar.catalog.batch_owner == owner)
                            {
                                return;
                            }
                            if let Some(i) = index {
                                if !panel
                                    .indices
                                    .iter()
                                    .skip(panel.page)
                                    .take(PAGE)
                                    .any(|&k| k == i)
                                {
                                    return;
                                }
                            } else if panel.page != 0
                                || !panel.unused.iter().take(panel.unused_limit).any(|k| {
                                    d.workspace
                                        .property_types
                                        .get(k)
                                        .is_some_and(|(n, _)| n == &name)
                                })
                            {
                                return;
                            }
                            match action {
                                Action::Copy => {
                                    cx.write_to_clipboard(ClipboardItem::new_string(name.clone()))
                                }
                                Action::Search => d.find_catalog_key(&name, w, cx),
                                Action::Rename if can_rename && index.is_some() => {
                                    d.begin_batch(index, None, w, cx)
                                }
                                Action::Type(kind)
                                    if preferred == d.workspace.property_type(&name) =>
                                {
                                    d.set_property_type(&name, kind, cx)
                                }
                                _ => return,
                            }
                            cx.notify();
                        });
                    })
                }
            };
            menu = menu.item(item(
                lang.text("Копировать имя свойства", "Copy property name")
                    .into(),
                Action::Copy,
            ));
            if searchable {
                menu = menu.item(item(
                    lang.text("Искать по свойству", "Search for property")
                        .into(),
                    Action::Search,
                ));
            }
            if can_rename {
                menu = menu.item(item(
                    lang.text("Переименовать в заметках…", "Rename in notes…")
                        .into(),
                    Action::Rename,
                ));
            }
            if typed {
                menu = menu.submenu(
                    lang.text("Тип при добавлении", "Default type"),
                    w,
                    cx,
                    move |mut sub, _, _| {
                        for kind in std::iter::once(None).chain(TYPES.iter().map(|(f, _)| Some(*f)))
                        {
                            let title =
                                kind.map_or(lang.text("Авто", "Auto"), |k| type_label(k, lang));
                            let title = if kind == preferred {
                                format!("✓  {title}")
                            } else {
                                title.to_owned()
                            };
                            sub = sub.item(item(title, Action::Type(kind)));
                        }
                        sub
                    },
                );
            }
            menu
        })
    }
}
