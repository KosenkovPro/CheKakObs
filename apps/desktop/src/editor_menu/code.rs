use super::*;

pub(crate) fn linked_action(cmd: &Cmd) -> bool {
    match cmd {
        Cmd::Section(action) => !action.changes_text(),
        Cmd::Tasks(action) => !action.changes_text(),
        Cmd::VisitFootnote
        | Cmd::SelectionClipboard(false)
        | Cmd::CopySection
        | Cmd::CopySectionBody
        | Cmd::SelectLink
        | Cmd::InlineJump(_)
        | Cmd::SelectCodeBlock
        | Cmd::CopyCodeBlock
        | Cmd::Occurrence(_)
        | Cmd::CursorVertical(_)
        | Cmd::SelectionHistory(_)
        | Cmd::CycleCursor(_)
        | Cmd::FindSelection
        | Cmd::FindBody => true,
        _ => false,
    }
}

pub(crate) fn heading_jump(cmd: &Cmd) -> bool {
    matches!(cmd, Cmd::VisitFootnote | Cmd::InlineJump(_))
        || matches!(cmd, Cmd::Tasks(action) if action.is_jump())
        || matches!(cmd, Cmd::Section(action) if !action.changes_text()
        && !matches!(action, vault::SectionAction::Select | vault::SectionAction::SelectBody))
}

pub(crate) fn linked_groups(
    lang: vault::UiLanguage,
    copyable: bool,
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
        "section-copy-body",
        "visit-footnote",
    ];
    const CURSORS: &[&str] = &[
        "copy-selection",
        "find-in-selection",
        "find-in-body",
        "select-next-occurrence",
        "select-prev-occurrence",
        "skip-occurrence",
        "skip-prev-occurrence",
        "select-all-occurrences",
        "match-bracket",
        "expand-brackets",
        "split-selection-lines",
        "cursor-line-starts",
        "cursor-line-ends",
        "reverse-selections",
        "keep-primary",
        "undo-selection",
        "redo-selection",
        "cursor-next",
        "cursor-previous",
        "cursor-above",
        "cursor-below",
    ];
    const CODE: &[&str] = &["select-code-block", "copy-code-block"];
    [
        (lang.text("Раздел", "Section"), SECTIONS),
        (
            lang.text("Задачи", "Tasks"),
            &[
                "task-next-open",
                "task-previous-open",
                "task-select-open",
                "task-next-done",
                "task-previous-done",
                "task-select-done",
                "task-next-custom",
                "task-previous-custom",
                "task-select-custom",
                "task-select-statuses",
            ],
        ),
        (
            lang.text("Ссылки и теги", "Links and tags"),
            &[
                "select-link",
                "link-next",
                "link-previous",
                "tag-next",
                "tag-previous",
            ],
        ),
        (lang.text("Код", "Code"), CODE),
        (
            lang.text("Выделения и курсоры", "Selections and cursors"),
            if copyable { CURSORS } else { &CURSORS[2..] },
        ),
    ]
    .into_iter()
}

pub(crate) fn show_inline_target(
    editor: &Entity<EditorState>,
    action: vault::InlineJump,
    target: vault::InlineDestination,
    focus: bool,
    lang: vault::UiLanguage,
    w: &mut Window,
    cx: &mut App,
) -> String {
    editor.update(cx, |field, cx| {
        if focus {
            field.focus(w, cx);
        }
        groups::reveal_selection(field, &target.range, cx);
        field.set_selected_range(target.range, cx);
    });
    w.refresh();
    let label = match action {
        vault::InlineJump::NextTag | vault::InlineJump::PreviousTag => lang.text("Тег", "Tag"),
        _ => lang.text("Ссылка", "Link"),
    };
    let wrap = if target.wrapped {
        lang.text(" · по кругу", " · wrapped")
    } else {
        ""
    };
    format!("{label} {}/{}{wrap}", target.index + 1, target.total)
}

fn selection_step(
    editor: &Entity<EditorState>,
    redo: bool,
    focus: bool,
    lang: vault::UiLanguage,
    w: &mut Window,
    cx: &mut App,
) -> vault::Result<String> {
    let count = editor
        .update(cx, |field, cx| {
            let targets = field.take_selection_step(redo)?;
            if focus {
                field.focus(w, cx);
            }
            groups::reveal_selections(field, targets.iter().map(|(r, _)| r), cx);
            field.set_selections(targets, cx);
            Some(field.selection_summary().0)
        })
        .ok_or_else(|| {
            if redo {
                lang.text("Нет выделений для повтора", "No selection to redo")
            } else {
                lang.text("Нет предыдущего выделения", "No previous selection")
            }
        })?;
    w.refresh();
    Ok(format!(
        "{} · {count}",
        lang.text("Позиций в редакторе", "Editor positions")
    ))
}

pub(crate) fn readonly_action(
    editor: &Entity<EditorState>,
    cmd: &Cmd,
    lang: vault::UiLanguage,
    w: &mut Window,
    cx: &mut App,
) -> vault::Result<String> {
    run_readonly(editor, cmd, true, lang, w, cx)
}

// The split menu and the dispatch guard use the same set. Never let a
// background command open a dialog, take focus, or change the clipboard.
pub(crate) fn pane_selection(cmd: &Cmd) -> bool {
    match cmd {
        Cmd::Section(action) => !action.changes_text(),
        Cmd::Tasks(action) => !action.changes_text(),
        Cmd::VisitFootnote
        | Cmd::SelectLink
        | Cmd::InlineJump(_)
        | Cmd::SelectCodeBlock
        | Cmd::Occurrence(_)
        | Cmd::CursorVertical(_)
        | Cmd::SelectionHistory(_)
        | Cmd::CycleCursor(_) => true,
        _ => false,
    }
}

pub(crate) fn run_readonly(
    editor: &Entity<EditorState>,
    cmd: &Cmd,
    focus: bool,
    lang: vault::UiLanguage,
    w: &mut Window,
    cx: &mut App,
) -> vault::Result<String> {
    if !focus && !pane_selection(cmd) {
        return Err(lang
            .text("Команда недоступна", "Command unavailable")
            .into());
    }
    let state = editor.read(cx);
    if state.is_composing() || cx.has_active_drag() || state.context_menu_capabilities().is_masked()
    {
        return Err(lang.text("Редактор занят", "Editor busy").into());
    }
    if matches!(cmd, Cmd::FindBody) {
        if !editor.update(cx, |field, cx| {
            if !field.open_body_search(cx) {
                return false;
            }
            field.focus(w, cx);
            true
        }) {
            return Err(lang.text("Поиск недоступен", "Search unavailable").into());
        }
        return Ok(lang
            .text("Поиск в тексте без свойств", "Find in note body")
            .into());
    }
    if matches!(cmd, Cmd::FindSelection) {
        let start = state
            .selections()
            .into_iter()
            .filter(|(r, _)| !r.is_empty())
            .map(|(r, _)| r.start)
            .min()
            .ok_or_else(|| lang.text("Выделите текст для поиска", "Select text to search"))?;
        vault::check_body_position(&state.value(), start)?;
        if !editor.update(cx, |field, cx| {
            if !field.open_selection_search(cx) {
                return false;
            }
            field.focus(w, cx);
            true
        }) {
            return Err(lang
                .text("Проверьте выделение", "Check the selection")
                .into());
        }
        return Ok(lang.text("Поиск в выделении", "Find in selection").into());
    }
    if let Cmd::SelectionHistory(redo) = cmd {
        return selection_step(editor, *redo, focus, lang, w, cx);
    }
    if let Cmd::CycleCursor(forward) = cmd {
        return status::cycle_position(editor, *forward, focus, w, cx);
    }
    if matches!(
        cmd,
        Cmd::SelectLink | Cmd::Occurrence(_) | Cmd::CursorVertical(_)
    ) {
        let targets = match cmd {
            Cmd::SelectLink => Some(
                vault::edit_link(&state.value(), &state.selections(), vault::LinkEdit::Select)?
                    .selections,
            ),
            Cmd::Occurrence(action) => Some(
                vault::select_occurrences(&state.value(), &state.selections(), *action).map_err(
                    |message| {
                        let en = match message.as_str() {
                            "Поместите каждый курсор рядом с парной скобкой" => {
                                "Place each cursor next to a matched bracket"
                            }
                            "Нет охватывающей пары скобок для каждого выделения" => {
                                "Each selection needs a larger enclosing pair"
                            }
                            "Слишком глубокая вложенность скобок" => {
                                "Brackets are nested too deeply"
                            }
                            "Проверьте границы свойств заметки" => {
                                "Check the frontmatter delimiters"
                            }
                            "Выберите до 4096 позиций в тексте ниже свойств" => {
                                "Select up to 4096 positions below the frontmatter"
                            }
                            "Выделения пересекаются или соприкасаются" => {
                                "Selections would overlap or touch"
                            }
                            "Других отдельных совпадений нет" => {
                                "No other separate matches"
                            }
                            "Выделите фрагмент или установите курсор на слово" => {
                                "Select text or place the cursor on a word"
                            }
                            "Достигнут предел в 4096 выделений" => {
                                "The 4096 selection limit has been reached"
                            }
                            "Больше 4096 совпадений. Уточните выделение" => {
                                "More than 4096 matches. Refine the selection"
                            }
                            "Соседние совпадения сольются. Уточните выделение" => {
                                "Adjacent matches would merge. Refine the selection"
                            }
                            _ => return message,
                        };
                        lang.text(&message, en).to_owned()
                    },
                )?,
            ),
            _ => None,
        };
        let count = editor.update(cx, |field, cx| {
            if focus {
                field.focus(w, cx);
            }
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
    if let Cmd::Tasks(action) = cmd
        && !action.changes_text()
    {
        let targets = vault::edit_tasks(&state.value(), &state.selections(), *action)?.selections;
        let count = targets.len();
        editor.update(cx, |field, cx| {
            if focus {
                field.focus(w, cx);
            }
            groups::reveal_selections(field, targets.iter().map(|(r, _)| r), cx);
            field.set_selections(targets, cx);
        });
        w.refresh();
        let label = match action {
            vault::TaskAction::NextCustom
            | vault::TaskAction::PreviousCustom
            | vault::TaskAction::SelectCustom => {
                lang.text("Задачи с особым статусом", "Tasks with custom status")
            }
            vault::TaskAction::SelectStatuses => {
                lang.text("Выделены символы статуса", "Status characters selected")
            }
            vault::TaskAction::NextDone
            | vault::TaskAction::PreviousDone
            | vault::TaskAction::SelectDone => lang.text("Выполненные задачи", "Completed tasks"),
            _ => lang.text("Незавершённые задачи", "Unfinished tasks"),
        };
        return Ok(format!("{label} · {count}"));
    }
    let section = match cmd {
        Cmd::Section(action) if !action.changes_text() => Some(*action),
        Cmd::CopySection => Some(vault::SectionAction::Select),
        Cmd::CopySectionBody => Some(vault::SectionAction::SelectBody),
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
        if matches!(cmd, Cmd::CopySection | Cmd::CopySectionBody) {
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
            if focus {
                field.focus(w, cx);
            }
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
        Ok(format!(
            "{} · {count}",
            lang.text("Код скопирован", "Code copied")
        ))
    } else {
        let targets = blocks
            .into_iter()
            .map(|(block, reversed)| (block.range, reversed))
            .collect::<Vec<_>>();
        editor.update(cx, |field, cx| {
            if focus {
                field.focus(w, cx);
            }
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
                menu = menu.submenu(
                    lang.text("Изменить здесь", "Edit here"),
                    pane::commands(NativeMenu::new(), d, t, &editor, true, cx),
                );
            }
        }
        let target = Arc::new(Target {
            id: editor.entity_id(),
            source: field.committed_text().clone(),
            history: [None, None],
            selection_epoch: field.selection_epoch(),
            selections: field.selections(),
        });
        menu = menu.separator();
        for (title, ids) in linked_groups(lang, false) {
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
                || (matches!(cmd, Cmd::SelectionHistory(_))
                    && field.selection_epoch() != target.selection_epoch)
        }) || !linked_action(cmd)
            || self.mcp_dialog_open()
        {
            return Err("Текст или выделение изменилось. Откройте меню заново".into());
        }
        if matches!(cmd, Cmd::SelectionClipboard(false)) {
            let item =
                formatting::selected_clipboard(field, link.inline_preview(cx) == Some(true), cx)?;
            live_table::write_clipboard(item, cx);
            return Ok(self
                .appearance
                .language
                .text("Выделение скопировано", "Selection copied")
                .into());
        }
        if let Cmd::InlineJump(action) = cmd {
            let target = tab
                .live
                .inline_destination(tab.e.read(cx), field, *action)?;
            return Ok(show_inline_target(
                &editor,
                *action,
                target,
                true,
                self.appearance.language,
                w,
                cx,
            ));
        }
        if matches!(cmd, Cmd::VisitFootnote) {
            return link.visit_reference(tab, &editor, true, w, cx);
        }
        readonly_action(&editor, cmd, self.appearance.language, w, cx)
    }
}
