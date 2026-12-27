use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Action {
    Jump,
    Cell(usize, usize),
    CalloutType,
    CodeLanguage,
    CopyCode,
    Select,
    Copy,
    Reveal,
    Link,
    Embed,
    Bookmark,
}

pub(crate) fn cell_action(table: &vault::ReadingRow, column: usize) -> Option<Action> {
    let cell = table.original.cells.get(column)?;
    Some(Action::Cell(cell.start, cell.end))
}

pub(crate) fn commands(
    code: Option<bool>,
    callout: bool,
    bookmarks: bool,
    files: bool,
) -> impl Iterator<Item = (&'static str, &'static str, Action)> {
    [
        ("jump", "Перейти к строке в редакторе", Action::Jump),
        ("copyCode", "Копировать код без разметки", Action::CopyCode),
        (
            "codeLanguage",
            "Изменить язык блока кода",
            Action::CodeLanguage,
        ),
        (
            "calloutType",
            "Изменить тип выноски в редакторе",
            Action::CalloutType,
        ),
        ("select", "Выделить исходный блок", Action::Select),
        ("copy", "Копировать блок Markdown", Action::Copy),
        ("link", "Копировать ссылку на блок или раздел", Action::Link),
        (
            "embed",
            "Копировать вложение блока или раздела",
            Action::Embed,
        ),
        ("bookmark", "В закладки · блок или раздел", Action::Bookmark),
        (
            "reveal",
            "Показать исходный файл в проводнике",
            Action::Reveal,
        ),
    ]
    .into_iter()
    .filter(move |(_, _, action)| match action {
        Action::CodeLanguage => code == Some(true),
        Action::CopyCode => code.is_some(),
        Action::CalloutType => callout,
        Action::Bookmark => bookmarks,
        Action::Reveal => files,
        _ => true,
    })
}

pub(crate) enum Location {
    Pane(PaneTarget),
    Window(AnyWindowHandle),
}

#[derive(Clone)]
pub(crate) struct Target {
    pub(crate) page: std::sync::Weak<vault::ReadingSources>,
    pub(crate) origin: Arc<vault::ReadingOrigin>,
    pub(crate) row: u32,
    code: Option<Arc<str>>,
    pub(crate) table: Option<(std::ops::Range<usize>, Arc<str>)>,
}

impl Target {
    pub(crate) fn new(
        line: &vault::ReadingLine,
        page: &Arc<vault::ReadingSources>,
    ) -> Option<Self> {
        Some(Self {
            page: Arc::downgrade(page),
            origin: line.origin.clone()?,
            row: line.source_row,
            code: line.code.as_ref().map(|c| c.info.contents.clone()),
            table: line
                .table
                .as_ref()
                .map(|t| (t.original.source.clone(), t.raw.clone())),
        })
    }
}

impl Desk {
    pub(super) fn reader_actions(
        &self,
        row: Stateful<Div>,
        line: &vault::ReadingLine,
        i: usize,
        pane: PaneTarget,
        cx: &Context<Self>,
    ) -> AnyElement {
        let target = self
            .generation(pane)
            .and_then(|page| Target::new(line, page));
        let owner = cx.weak_entity();
        let enabled = target.is_some();
        let run = move |action, w: &mut Window, cx: &mut App| {
            let Some(target) = &target else { return };
            let _ = owner.update(cx, |s, cx| {
                if (pane == PaneTarget::Active && !s.preview())
                    || !s
                        .generation(pane)
                        .is_some_and(|g| target.page.ptr_eq(&Arc::downgrade(g)))
                {
                    s.status = "Страница изменилась. Повторите действие в режиме чтения".into();
                } else if let Err(message) =
                    s.resolve_reader_action(Location::Pane(pane), target, action, w, cx)
                {
                    s.status = message;
                }
                cx.notify()
            });
        };
        let row = if let Some(table) = &line.table {
            row.child(self.table_row(
                table,
                i,
                |range| self.inline_flow(line, range, pane, cx),
                run.clone(),
            ))
        } else {
            row
        };
        if !enabled {
            return row.into_any_element();
        }
        self.source_menu(row, line, run)
    }

    pub(crate) fn source_menu(
        &self,
        row: Stateful<Div>,
        line: &vault::ReadingLine,
        run: impl Fn(Action, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let run = std::rc::Rc::new(run);
        // Tables have their own cell selection. Interactive child controls
        // consume their clicks before the surrounding text row.
        let row = if line.callout.as_ref().is_some_and(|c| c.fold.is_some())
            || line.table.is_some()
            || line.base.is_some()
            || line.pdf.is_some()
            || line.picture.is_some()
        {
            row
        } else {
            let run = run.clone();
            row.on_click(move|event:&ClickEvent,w,cx|{
                if matches!(event,ClickEvent::Mouse(m) if m.down.click_count==2 && m.down.button==MouseButton::Left){
                    cx.stop_propagation();
                    run(Action::Jump,w,cx)
                }
            })
        };
        let code = line.code.as_ref().map(|c| c.info.editable_language);
        let callout = line.callout.is_some() || line.parent_callout.is_some();
        let bookmarks = self.workspace.bookmarks_enabled;
        let files = self.workspace.files_enabled;
        row.context_menu(move |mut menu, _, _| {
            for (_, title, action) in commands(code, callout, bookmarks, files) {
                let run = run.clone();
                menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                    run(action, w, cx);
                }));
            }
            menu
        })
        .into_any_element()
    }

    pub(crate) fn resolve_reader_action(
        &mut self,
        location: Location,
        target: &Target,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.resolve_source_action(
            location,
            &target.origin,
            target.row,
            target.table.as_ref(),
            target.code.as_deref(),
            action,
            w,
            cx,
        )
    }

    pub(crate) fn card_source_action(
        &mut self,
        location: Location,
        origin: &vault::ReadingOrigin,
        row: u32,
        table: Option<&(std::ops::Range<usize>, Arc<str>)>,
        code: Option<&str>,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        // The editor may still contain the old revision while a filesystem
        // notification is queued. Do not navigate using stale line numbers.
        if self.tabs.iter().any(|t| {
            t.n.path == origin.path
                && (t.opening
                    || t.conflict.is_some()
                    || t.e.read(cx).is_composing()
                    || self.v.changed(&t.n.path, &t.n.rev))
        }) {
            return Err("Источник вставки изменился".into());
        }
        // The root of Live Preview is an immutable editor snapshot, including
        // unsaved self-embeds. Its page identity was checked by the caller.
        let root;
        let origin = if origin.revision.is_empty() {
            let t = match &location {
                Location::Pane(PaneTarget::Active) => self.tabs.get(self.active),
                Location::Window(h) => self.window_tab(*h),
                _ => None,
            }
            .filter(|t| t.n.path == origin.path)
            .ok_or("Источник вставки изменился")?;
            root = vault::ReadingOrigin {
                path: origin.path.clone(),
                revision: self.v.buffer_revision(&t.n, &t.e.read(cx).value())?,
            };
            &root
        } else {
            origin
        };
        self.resolve_source_action(location, origin, row, table, code, action, w, cx)
    }

    fn resolve_source_action(
        &mut self,
        location: Location,
        origin: &vault::ReadingOrigin,
        source_row: u32,
        table: Option<&(std::ops::Range<usize>, Arc<str>)>,
        code: Option<&str>,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let stale = "Страница изменилась. Повторите действие в режиме чтения";
        if self.jump_busy(cx) {
            return Err("Завершите ввод или текущую операцию перед переходом".into());
        }
        let path = &origin.path;
        if matches!(action, Action::Reveal) {
            if !self.workspace.files_enabled {
                return Err("Проводник выключен".into());
            }
            self.reveal_tree_path(path.clone(), w, cx);
            return Ok(());
        }
        let mut prepared = None;
        let (text, rev, detached) = if let Some(t) = self.tabs.iter().find(|t| t.n.path == *path) {
            if t.opening {
                return Err(stale.into());
            }
            let text = t.e.read(cx).value().to_string();
            let rev = self.v.buffer_revision(&t.n, &text)?;
            (text, rev, t.popout.map(|h| (h, t.e.entity_id())))
        } else {
            let note = self.v.read(path)?;
            let text = note.text.clone();
            let rev = note.rev.clone();
            prepared = Some(note);
            (text, rev, None)
        };
        if rev != origin.revision {
            return Err(stale.into());
        }
        if matches!(action, Action::CopyCode) {
            let code = code.ok_or(stale)?.to_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(code));
            self.status = "Код скопирован".into();
            cx.notify();
            return Ok(());
        }
        if matches!(action, Action::Link | Action::Embed | Action::Bookmark) {
            let mark = vault::Bookmark::reading_target(path, &text, source_row)?;
            if matches!(action, Action::Link | Action::Embed) {
                let mut link =
                    self.v
                        .clipboard_fragment(&mark, &text, self.workspace.links.markdown)?;
                if matches!(action, Action::Embed) {
                    link.insert(0, '!');
                }
                cx.write_to_clipboard(ClipboardItem::new_string(link));
                self.status = if matches!(action, Action::Embed) {
                    "Разметка вложения скопирована"
                } else if matches!(mark, vault::Bookmark::Block { .. }) {
                    "Ссылка на блок скопирована"
                } else {
                    "Ссылка на раздел скопирована"
                }
                .into();
            } else if self.workspace.bookmarks_enabled {
                self.place_marks(vec![vault::MarkItem::Target(mark)], w, cx)
            }
            return Ok(());
        }
        let mut row = source_row;
        let range = if let Action::Cell(start, end) = action {
            let (source, raw) = table.ok_or(stale)?;
            if start < source.start
                || end > source.end
                || text.get(source.clone()) != Some(raw.as_ref())
            {
                return Err(stale.into());
            }
            vault::cell_content(&text, start..end).ok_or(stale)?
        } else if matches!(
            action,
            Action::Jump | Action::CalloutType | Action::CodeLanguage
        ) {
            let start = if row == 0 {
                0
            } else {
                text.match_indices('\n')
                    .nth(row as usize - 1)
                    .ok_or(stale)?
                    .0
                    + 1
            };
            if matches!(action, Action::CalloutType | Action::CodeLanguage) {
                let edit = if matches!(action, Action::CodeLanguage) {
                    vault::code_language(&text, &[(start..start, false)])?
                } else {
                    vault::edit_callouts(&text, &[(start..start, false)], "select")?
                };
                let (id, _) = edit.selections.into_iter().next().ok_or(stale)?;
                row = text[..id.start].bytes().filter(|&b| b == b'\n').count() as u32;
                id
            } else {
                start..start
            }
        } else {
            let range = vault::block_links::source_block(&text, row).ok_or(stale)?;
            if matches!(action, Action::Copy) {
                if range.is_empty() {
                    return Err("Пустая строка".into());
                }
                cx.write_to_clipboard(ClipboardItem::new_string(text[range].to_owned()));
                self.status = format!("Блок Markdown скопирован · {path}");
                return Ok(());
            }
            row = text[..range.start].bytes().filter(|b| *b == b'\n').count() as u32;
            range
        };
        if let Some((window, id)) = detached {
            self.select_window_source(window, id, (row, range), cx);
            return Ok(());
        }
        match location {
            Location::Pane(pane) => {
                if !self.focus_reader(pane, w, cx) {
                    return Err(stale.into());
                }
            }
            Location::Window(h) => {
                if let Some(note) = prepared.take() {
                    return self.open_window_source(h, note, (row, range), w, cx);
                }
                // An existing editor in the main window keeps its undo stack and placement.
                w.activate_window();
            }
        }
        if self.at_note(path) {
            self.remember_jump(row, true, cx);
            self.action(Cmd::Jump(row), w, cx);
            if (!range.is_empty() || matches!(action, Action::CodeLanguage | Action::Cell(..)))
                && self.at_note(path)
            {
                self.tabs[self.active].e.update(cx, |e, cx| {
                    groups::reveal_selection(e, &range, cx);
                    e.set_selected_range(range, cx)
                });
            }
        } else {
            let selection = search_navigation::Selection {
                range,
                preserve_reading: false,
            };
            self.finish_jump(path.clone(), row, Some(selection), prepared, w, cx)
        }
        Ok(())
    }
}
