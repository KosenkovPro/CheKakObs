use super::*;

pub(crate) fn linked_action(cmd: &Cmd) -> bool {
    match cmd {
        Cmd::Section(action) => !action.changes_text(),
        Cmd::VisitFootnote
        | Cmd::CopySection
        | Cmd::SelectCodeBlock
        | Cmd::CopyCodeBlock
        | Cmd::Occurrence(_)
        | Cmd::CursorVertical(_)
        | Cmd::CycleCursor(_) => true,
        _ => false,
    }
}

pub(crate) fn heading_jump(cmd: &Cmd) -> bool {
    matches!(cmd, Cmd::VisitFootnote) || matches!(cmd, Cmd::Section(action) if !action.changes_text()
        && !matches!(action, vault::SectionAction::Select | vault::SectionAction::SelectBody))
}

pub(crate) fn linked_groups(
    lang: vault::UiLanguage,
) -> impl Iterator<Item = (&'static str, &'static [&'static str])> {
    const SECTIONS: &[&str] = &[
        "heading-next",
        "heading-previous",
        "heading-parent",
        "section-next",
        "section-previous",
        "section-select",
        "section-select-body",
        "section-copy",
        "visit-footnote",
    ];
    const CURSORS: &[&str] = &[
        "select-next-occurrence",
        "select-prev-occurrence",
        "skip-occurrence",
        "select-all-occurrences",
        "keep-primary",
        "cursor-next",
        "cursor-previous",
        "cursor-above",
        "cursor-below",
    ];
    const CODE: &[&str] = &["select-code-block", "copy-code-block"];
    [
        (lang.text("Раздел", "Section"), SECTIONS),
        (lang.text("Код", "Code"), CODE),
        (
            lang.text("Выделения и курсоры", "Selections and cursors"),
            CURSORS,
        ),
    ]
    .into_iter()
}

pub(crate) fn readonly_action(
    editor: &Entity<EditorState>,
    cmd: &Cmd,
    lang: vault::UiLanguage,
    w: &mut Window,
    cx: &mut App,
) -> vault::Result<String> {
    let state = editor.read(cx);
    if state.is_composing() || cx.has_active_drag() || state.context_menu_capabilities().is_masked()
    {
        return Err(lang.text("Редактор занят", "Editor busy").into());
    }
    if let Cmd::CycleCursor(forward) = cmd {
        return status::cycle_position(editor, *forward, w, cx);
    }
    if matches!(cmd, Cmd::Occurrence(_) | Cmd::CursorVertical(_)) {
        let targets = match cmd {
            Cmd::Occurrence(action) => Some(vault::select_occurrences(
                &state.value(),
                &state.selections(),
                *action,
            )?),
            _ => None,
        };
        let count = editor.update(cx, |field, cx| {
            field.focus(w, cx);
            if let Some(targets) = targets {
                groups::reveal_selections(field, targets.iter().map(|(r, _)| r), cx);
                field.set_selections(targets, cx);
            } else {
                field.add_vertical_cursors(matches!(cmd, Cmd::CursorVertical(true)), cx);
            }
            field.selections().len()
        });
        w.refresh();
        return Ok(format!(
            "{} · {count}",
            lang.text("Позиций в редакторе", "Editor positions")
        ));
    }
    let section = match cmd {
        Cmd::Section(action) if !action.changes_text() => Some(*action),
        Cmd::CopySection => Some(vault::SectionAction::Select),
        Cmd::SelectCodeBlock | Cmd::CopyCodeBlock => None,
        _ => {
            return Err(lang
                .text("Команда недоступна", "Command unavailable")
                .into());
        }
    };
    if let Some(action) = section {
        let src = state.value();
        let mut targets = vault::edit_section(&src, &state.selections(), action)?.selections;
        let count = targets.len();
        if matches!(cmd, Cmd::CopySection) {
            targets.sort_unstable_by_key(|(r, _)| r.start);
            let mut output = String::new();
            for (range, _) in targets {
                output.push_str(&src[range]);
            }
            live_table::write_clipboard(ClipboardItem::new_string(output), cx);
            return Ok(format!(
                "{} · {count}",
                lang.text("Скопировано разделов", "Sections copied")
            ));
        }
        let selected = !targets[0].0.is_empty();
        editor.update(cx, |field, cx| {
            field.focus(w, cx);
            groups::reveal_selections(field, targets.iter().map(|(r, _)| r), cx);
            field.set_selections(targets, cx);
        });
        w.refresh();
        let label = if selected {
            lang.text("Выделено разделов", "Sections selected")
        } else {
            lang.text("Переход к заголовку", "Go to heading")
        };
        return Ok(format!("{label} · {count}"));
    }
    let blocks = vault::selected_code_sections(&state.value(), &state.selections())?;
    let count = blocks.len();
    if matches!(cmd, Cmd::CopyCodeBlock) {
        let mut output = String::new();
        for (block, _) in blocks {
            if !output.is_empty() && !output.ends_with('\n') && !block.contents.is_empty() {
                output.push('\n');
            }
            output.push_str(&block.contents);
        }
        if output.is_empty() {
            return Err(lang.text("Блок кода пуст", "Code block is empty").into());
        }
        live_table::write_clipboard(ClipboardItem::new_string(output), cx);
        return Ok(format!(
            "{} · {count}",
            lang.text("Код скопирован", "Code copied")
        ));
    } else {
        let targets = blocks
            .into_iter()
            .map(|(block, reversed)| (block.range, reversed))
            .collect::<Vec<_>>();
        editor.update(cx, |field, cx| {
            field.focus(w, cx);
            groups::reveal_selections(field, targets.iter().map(|(r, _)| r), cx);
            field.set_selections(targets, cx);
        });
        w.refresh();
        Ok(format!(
            "{} · {count}",
            lang.text("Выделено блоков кода", "Code blocks selected")
        ))
    }
}

pub(crate) fn linked_menu(
    desk: WeakEntity<Desk>,
    source: EntityId,
    editor: WeakEntity<EditorState>,
    lang: vault::UiLanguage,
) -> impl Fn(NativeMenu, &mut Window, &mut App) -> NativeMenu {
    move |menu, _, cx| {
        let Some(editor) = editor.upgrade() else {
            return menu;
        };
        let field = editor.read(cx);
        let caps = field.context_menu_capabilities();
        let mut menu = input::default_context_menu(menu, caps);
        if field.is_composing() || field.context_menu_capabilities().is_masked() {
            return menu;
        }
        menu = popout::linked::Correction::append(menu, &editor, lang, cx);
        if let Some(owner) = desk.upgrade() {
            let d = owner.read(cx);
            if let Some(t) = d.link_source(source)
                && d.split_edit_available(t, cx)
                && t.e.read(cx).committed_text() == field.committed_text()
            {
                menu = menu.submenu(lang.text("Изменить здесь", "Edit here"),
                    pane::commands(NativeMenu::new(), d, t, &editor, true, cx));
            }
        }
        let target = Arc::new(Target {
            id: editor.entity_id(),
            source: field.committed_text().clone(),
            history: [None, None],
            selections: field.selections(),
        });
        menu = menu.separator();
        for (title, ids) in linked_groups(lang) {
            let mut sub = NativeMenu::new();
            for id in ids {
                if let Some(&command) = hotkeys::COMMANDS.iter().find(|c| c.id == *id) {
                    sub = sub.menu(
                        command.title_in(lang),
                        Box::new(Run(Some((target.clone(), command)))),
                    );
                }
            }
            menu = menu.submenu(title, sub);
        }
        menu
    }
}

impl Run {
    pub(crate) fn heading_jump(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|(_, cmd)| heading_jump(&cmd.action()))
    }
}

impl Desk {
    pub(crate) fn run_link_menu(
        &self,
        link: &popout::linked::Linked,
        action: &Run,
        w: &mut Window,
        cx: &mut App,
    ) -> vault::Result<String> {
        let (target, command) = action.0.as_ref().ok_or("Нет команды")?;
        self.run_link_action(link, &command.action(), Some(target), w, cx)
    }

    pub(crate) fn linked_editor_action(
        &self,
        link: &popout::linked::Linked,
        cmd: &Cmd,
        w: &mut Window,
        cx: &mut App,
    ) -> vault::Result<String> {
        self.run_link_action(link, cmd, None, w, cx)
    }

    fn run_link_action(
        &self,
        link: &popout::linked::Linked,
        cmd: &Cmd,
        target: Option<&Target>,
        w: &mut Window,
        cx: &mut App,
    ) -> vault::Result<String> {
        let (_, editor) = self.linked_input(link, cx)?;
        let tab = self.link_source(link.source).ok_or("Источник недоступен")?;
        if tab.picture_paste.pending() || self.v.changed(&tab.n.path, &tab.n.rev) {
            return Err("Обновите связанную вкладку".into());
        }
        let field = editor.read(cx);
        if target.is_some_and(|target| {
            target.id != editor.entity_id()
                || field.committed_text() != &target.source
                || field.selections() != target.selections
        }) || !linked_action(cmd)
            || self.mcp_dialog_open()
        {
            return Err("Текст или выделение изменилось. Откройте меню заново".into());
        }
        if matches!(cmd, Cmd::VisitFootnote) {
            return link.visit_reference(tab,&editor,w,cx);
        }
        readonly_action(&editor, cmd, self.appearance.language, w, cx)
    }
}
