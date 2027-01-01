use super::*;
pub(crate) mod table;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Action {
    Page(selection::Command),
    Find,
    Jump,
    Literal(usize, char),
    OpenSelection,
    Selected(usize, usize),
    SelectedCells(usize, usize),
    Cell(usize, usize),
    CopyCell(usize, usize),
    TablePart(usize, usize, vault::TableCopy, table::Output),
    CalloutType,
    CodeLanguage,
    QueryError(usize, usize),
    CopyCode,
    CopyFormula(usize),
    Select,
    Copy,
    Reveal,
    Link,
    Uri,
    ObsidianUri,
    Embed,
    Bookmark,
    HeadingLink,
    HeadingEmbed,
    HeadingUri,
    HeadingObsidianUri,
    BookmarkHeading,
}

impl Action {
    pub(crate) fn heading_command(self) -> Option<Self> {
        match self {
            Self::HeadingLink => Some(Self::Link),
            Self::HeadingEmbed => Some(Self::Embed),
            Self::HeadingUri => Some(Self::Uri),
            Self::HeadingObsidianUri => Some(Self::ObsidianUri),
            Self::BookmarkHeading => Some(Self::Bookmark),
            _ => None,
        }
    }
}

pub(crate) fn formulas(line: &vault::ReadingLine) -> impl Iterator<Item = &vault::Figure> {
    line.spans.iter().filter_map(|(_, span)| match span {
        vault::Inline::Formula(f) if f.kind != vault::FigureKind::Mermaid => Some(f),
        _ => None,
    })
}

pub(crate) fn card_formulas(line: &vault::LiveRow) -> impl Iterator<Item = &vault::Figure> {
    line.assets.iter().filter_map(|(_, asset)| match asset {
        vault::LiveAsset::Formula(f) if f.kind != vault::FigureKind::Mermaid => Some(f),
        _ => None,
    })
}

pub(crate) fn cell_label(column: usize, text: &str) -> String {
    let mut chars = text.chars().map(|c| if c.is_control() { ' ' } else { c });
    let mut title: String = chars.by_ref().take(56).collect();
    if chars.next().is_some() {
        title.push('…');
    }
    if title.trim().is_empty() {
        title = "Пустая ячейка".into();
    }
    format!("{} · {}", column + 1, title)
}

pub(crate) fn cell_action(table: &vault::ReadingRow, column: usize, copy: bool) -> Option<Action> {
    let cell = table.original.cells.get(column)?;
    Some(if copy {
        Action::CopyCell(cell.start, cell.end)
    } else {
        Action::Cell(cell.start, cell.end)
    })
}

pub(crate) fn commands(
    lang: vault::UiLanguage,
    code: Option<bool>,
    callout: bool,
    heading: bool,
    bookmarks: bool,
    files: bool,
) -> impl Iterator<Item = (&'static str, &'static str, Action)> {
    [
        (
            "jump",
            lang.text("Перейти к строке в редакторе", "Go to line in editor"),
            Action::Jump,
        ),
        (
            "copyCode",
            lang.text("Копировать код без разметки", "Copy code without markup"),
            Action::CopyCode,
        ),
        (
            "codeLanguage",
            lang.text("Изменить язык блока кода", "Change code block language"),
            Action::CodeLanguage,
        ),
        (
            "calloutType",
            lang.text(
                "Изменить тип выноски в редакторе",
                "Change callout type in editor",
            ),
            Action::CalloutType,
        ),
        (
            "select",
            lang.text("Выделить исходный блок", "Select source block"),
            Action::Select,
        ),
        (
            "copy",
            lang.text("Копировать блок Markdown", "Copy Markdown block"),
            Action::Copy,
        ),
        (
            "link",
            lang.text(
                "Копировать ссылку на блок или раздел",
                "Copy block or section link",
            ),
            Action::Link,
        ),
        (
            "uri",
            lang.text(
                "Копировать URI блока или раздела CheKakObs",
                "Copy CheKakObs block or section URI",
            ),
            Action::Uri,
        ),
        (
            "obsidianUri",
            lang.text(
                "Копировать URI блока или раздела Obsidian",
                "Copy Obsidian block or section URI",
            ),
            Action::ObsidianUri,
        ),
        (
            "embed",
            lang.text(
                "Копировать вложение блока или раздела",
                "Copy block or section embed",
            ),
            Action::Embed,
        ),
        (
            "bookmark",
            lang.text("В закладки · блок или раздел", "Bookmark block or section"),
            Action::Bookmark,
        ),
        (
            "bookmarkHeading",
            lang.text("Добавить заголовок в закладки", "Bookmark this heading"),
            Action::BookmarkHeading,
        ),
        (
            "headingLink",
            lang.text("Копировать ссылку на заголовок", "Copy heading link"),
            Action::HeadingLink,
        ),
        (
            "headingEmbed",
            lang.text("Копировать вложение раздела", "Copy section embed"),
            Action::HeadingEmbed,
        ),
        (
            "headingUri",
            lang.text("Копировать URI заголовка", "Copy heading URI"),
            Action::HeadingUri,
        ),
        (
            "headingObsidianUri",
            lang.text(
                "Копировать URI заголовка Obsidian",
                "Copy Obsidian heading URI",
            ),
            Action::HeadingObsidianUri,
        ),
        (
            "reveal",
            lang.text(
                "Показать исходный файл в проводнике",
                "Reveal source in file explorer",
            ),
            Action::Reveal,
        ),
    ]
    .into_iter()
    .filter(move |(_, _, action)| match action {
        Action::CodeLanguage => code == Some(true),
        Action::CopyCode => code.is_some(),
        Action::CalloutType => callout,
        Action::Bookmark => bookmarks,
        Action::BookmarkHeading => heading && bookmarks,
        action if action.heading_command().is_some() => heading,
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
    formulas: Vec<Arc<str>>,
    pub(crate) table: Option<(std::ops::Range<usize>, Arc<str>)>,
}

impl Target {
    pub(super) fn property(
        page: &Arc<vault::ReadingSources>,
        origin: vault::ReadingOrigin,
        row: u32,
    ) -> Self {
        Self {
            page: Arc::downgrade(page),
            origin: Arc::new(origin),
            row,
            code: None,
            formulas: Vec::new(),
            table: None,
        }
    }

    pub(crate) fn new(
        line: &vault::ReadingLine,
        page: &Arc<vault::ReadingSources>,
    ) -> Option<Self> {
        Some(Self {
            page: Arc::downgrade(page),
            origin: line.origin.clone()?,
            row: line.source_row,
            code: line.code.as_ref().map(|c| c.info.contents.clone()),
            formulas: formulas(line).map(|f| f.source.clone()).collect(),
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
                } else if action == Action::OpenSelection {
                    if let Err(message) = s.open_reader_selection(pane, w, cx) {
                        s.status = message;
                    }
                } else if action == Action::Find {
                    if pane == PaneTarget::Active {
                        s.start_reader_find(w, cx);
                    } else {
                        s.start_split_find(pane, w, cx);
                    }
                } else if let Action::Page(command) = action {
                    if pane == PaneTarget::Active && !s.special_view() && s.graph.is_none() {
                        s.reading_selection_command(command, cx);
                        s.view_focus.focus(w, cx);
                    } else if pane != PaneTarget::Active {
                        s.split_selection_command(pane, command, cx);
                        s.selection_focus(pane).focus(w, cx);
                    }
                } else if let Err(message) =
                    s.resolve_reader_action(Location::Pane(pane), target, action, w, cx)
                {
                    s.status = message;
                }
                cx.notify()
            });
        };
        let row = if let Some(table) = &line.table {
            let (page, embeds) = if let Some(other) = pane.pane(self) {
                (&other.page, &other.embeds)
            } else {
                (&self.page, &self.embeds)
            };
            row.child(self.table_row(
                table,
                embeds.tables.columns(self, page, i, table, cx),
                i,
                |range| self.inline_flow(i, line, range, pane, cx),
                run.clone(),
                |j, cell| {
                    self.page_selection(pane).0.bind_cell(
                        cell,
                        &embeds.sources,
                        table,
                        i,
                        j,
                        self.selection_focus(pane),
                        self.accent().opacity(0.28),
                        move |s| s.selection_for(pane),
                        cx,
                    )
                },
            ))
        } else {
            row
        };
        if !enabled {
            return row.into_any_element();
        }
        let (selection, sources) = self.page_selection(pane);
        let selected = Some((selection.active(sources), selection.has_cells(sources)));
        let owner = cx.weak_entity();
        let page = Arc::downgrade(sources);
        self.source_menu(
            row,
            line,
            i,
            selected,
            move |cx| {
                owner
                    .read_with(cx, |desk, cx| {
                        desk.generation(pane)
                            .is_some_and(|p| page.ptr_eq(&Arc::downgrade(p)))
                            && desk.reader_selection_target(pane, cx).is_some()
                    })
                    .unwrap_or(false)
            },
            run,
        )
    }

    pub(crate) fn source_menu(
        &self,
        row: Stateful<Div>,
        line: &vault::ReadingLine,
        row_index: usize,
        selected: Option<(bool, bool)>,
        can_open: impl Fn(&App) -> bool + 'static,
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
        let heading = line.heading;
        let bookmarks = self.workspace.bookmarks_enabled;
        let files = self.workspace.files_enabled;
        let complete = line.table.as_ref().is_some_and(|t| t.original.complete());
        let cells = line.table.as_ref().map(|table| {
            table
                .cells
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let target = &table.original.cells[i];
                    (
                        cell_label(i, line.text.get(r.clone()).unwrap_or_default()),
                        target.start,
                        target.end,
                    )
                })
                .collect::<Vec<_>>()
        });
        let math: Vec<_> = formulas(line)
            .enumerate()
            .map(|(i, f)| cell_label(i, &f.source))
            .collect();
        let lang = self.appearance.language;
        row.context_menu(move |mut menu, w, cx| {
            if let Some((active, cells)) = selected {
                use selection::Command;
                if active && can_open(cx) {
                    let edit = run.clone();
                    menu = menu.item(
                        PopupMenuItem::new(
                            lang.text("Открыть выделение в редакторе", "Open selection in editor"),
                        )
                        .on_click(move |_, w, cx| edit(Action::OpenSelection, w, cx)),
                    );
                }
                let find = run.clone();
                menu = menu.item(
                    PopupMenuItem::new(lang.text("Найти в заметке", "Find in note"))
                        .on_click(move |_, w, cx| find(Action::Find, w, cx)),
                );
                for (command, label, enabled) in [
                    (
                        Command::Copy,
                        lang.text("Копировать выделение", "Copy selection"),
                        active,
                    ),
                    (
                        Command::CopyHtml,
                        lang.text(
                            "Копировать выделенные ячейки как HTML",
                            "Copy selected cells as HTML",
                        ),
                        cells,
                    ),
                    (Command::All, lang.text("Выделить всё", "Select all"), true),
                    (
                        Command::Reveal(false),
                        lang.text("Показать начало выделения", "Show selection start"),
                        active,
                    ),
                    (
                        Command::Reveal(true),
                        lang.text("Показать конец выделения", "Show selection end"),
                        active,
                    ),
                    (
                        Command::Clear,
                        lang.text("Снять выделение", "Clear selection"),
                        active,
                    ),
                ] {
                    if enabled {
                        let run = run.clone();
                        menu = menu.item(
                            PopupMenuItem::new(label)
                                .on_click(move |_, w, cx| run(Action::Page(command), w, cx)),
                        );
                    }
                }
                menu = menu.separator();
            }
            if !math.is_empty() {
                let math = math.clone();
                let run = run.clone();
                menu = menu.submenu("Копировать LaTeX", w, cx, move |mut sub, _, _| {
                    sub = sub.max_h(px(420.)).scrollable(true);
                    for (i, label) in math.iter().enumerate() {
                        let run = run.clone();
                        sub = sub.item(
                            PopupMenuItem::new(label.clone())
                                .on_click(move |_, w, cx| run(Action::CopyFormula(i), w, cx)),
                        );
                    }
                    sub
                });
            }
            if let Some(cells) = &cells {
                use selection::{Command, TablePart};
                if complete && let Some(&(_, start, end)) = cells.first() {
                    for copy in table::OUTPUTS {
                        let choices = cells.clone();
                        let run = run.clone();
                        menu =
                            menu.submenu(table::title(lang, copy), w, cx, move |mut sub, w, cx| {
                                for (_, scope, _) in
                                    table::PARTS.into_iter().filter(|p| p.2 == copy)
                                {
                                    let run = run.clone();
                                    let label = table::label(lang, scope);
                                    if scope == vault::TableCopy::Column {
                                        let choices = choices.clone();
                                        sub = sub.submenu(label, w, cx, move |mut cols, _, _| {
                                            cols = cols.max_h(px(420.)).scrollable(true);
                                            for (name, a, b) in &choices {
                                                let run = run.clone();
                                                let action = Action::TablePart(*a, *b, scope, copy);
                                                cols = cols.item(
                                                    PopupMenuItem::new(name.clone()).on_click(
                                                        move |_, w, cx| run(action, w, cx),
                                                    ),
                                                );
                                            }
                                            cols
                                        });
                                    } else {
                                        sub = sub.item(PopupMenuItem::new(label).on_click(
                                            move |_, w, cx| {
                                                run(
                                                    Action::TablePart(start, end, scope, copy),
                                                    w,
                                                    cx,
                                                )
                                            },
                                        ));
                                    }
                                }
                                sub
                            });
                    }
                }
                let choices = cells.clone();
                let select = run.clone();
                menu = menu.submenu(
                    lang.text("Выделить в таблице", "Select in table"),
                    w,
                    cx,
                    move |mut sub, w, cx| {
                        for (title, part) in [
                            (lang.text("Строку", "Row"), TablePart::Row),
                            (lang.text("Всю таблицу", "Entire table"), TablePart::Table),
                        ] {
                            let select = select.clone();
                            sub = sub.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                                select(Action::Page(Command::Table(row_index, part)), w, cx)
                            }));
                        }
                        for (title, column) in [
                            (lang.text("Ячейку", "Cell"), false),
                            (lang.text("Столбец", "Column"), true),
                        ] {
                            let choices = choices.clone();
                            let select = select.clone();
                            sub = sub.submenu(title, w, cx, move |mut items, _, _| {
                                items = items.max_h(px(420.)).scrollable(true);
                                for (x, (label, _, _)) in choices.iter().enumerate() {
                                    let select = select.clone();
                                    let part = if column {
                                        TablePart::Column(x)
                                    } else {
                                        TablePart::Cell(x)
                                    };
                                    items = items.item(PopupMenuItem::new(label.clone()).on_click(
                                        move |_, w, cx| {
                                            select(
                                                Action::Page(Command::Table(row_index, part)),
                                                w,
                                                cx,
                                            )
                                        },
                                    ));
                                }
                                items
                            });
                        }
                        sub
                    },
                );
                for (title, copy) in [
                    (
                        lang.text("Выделить ячейку в редакторе", "Select cell in editor"),
                        false,
                    ),
                    (
                        lang.text("Копировать Markdown ячейки", "Copy cell Markdown"),
                        true,
                    ),
                ] {
                    let cells = cells.clone();
                    let run = run.clone();
                    menu = menu.submenu(title, w, cx, move |mut sub, _, _| {
                        sub = sub.max_h(px(420.)).scrollable(true);
                        for (label, start, end) in &cells {
                            let action = if copy {
                                Action::CopyCell(*start, *end)
                            } else {
                                Action::Cell(*start, *end)
                            };
                            let run = run.clone();
                            sub = sub.item(
                                PopupMenuItem::new(label.clone())
                                    .on_click(move |_, w, cx| run(action, w, cx)),
                            );
                        }
                        sub
                    });
                }
            }
            let entries = || commands(lang, code, callout, heading, bookmarks, files);
            if heading {
                let run = run.clone();
                let items: Vec<_> = entries()
                    .filter(|(_, _, a)| a.heading_command().is_some())
                    .collect();
                menu = menu.submenu(
                    lang.text("Заголовок", "Heading"),
                    w,
                    cx,
                    move |mut sub, _, _| {
                        for &(_, title, action) in &items {
                            let run = run.clone();
                            sub = sub.item(
                                PopupMenuItem::new(title)
                                    .on_click(move |_, w, cx| run(action, w, cx)),
                            );
                        }
                        sub
                    },
                );
            }
            for (_, title, action) in entries().filter(|(_, _, a)| a.heading_command().is_none()) {
                let run = run.clone();
                menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                    run(action, w, cx);
                }));
            }
            menu
        })
        .into_any_element()
    }

    fn reader_selection_target(&self, pane: PaneTarget, cx: &App) -> Option<(Target, Action)> {
        let (rows, embeds, tab) = match pane {
            PaneTarget::Active
                if self.preview() && !self.special_view() && self.graph.is_none() =>
            {
                (&self.page, &self.embeds, self.tabs.get(self.active)?)
            }
            PaneTarget::Active => return None,
            _ => {
                let p = pane.pane(self).filter(|p| p.state.reading)?;
                let tab = self.tabs.iter().find(|t| t.n.path == p.state.selected)?;
                (&p.page, &p.embeds, tab)
            }
        };
        if tab.opening || tab.conflict.is_some() || !embeds.media_ready(tab, cx) {
            return None;
        }
        let (selection, page) = self.page_selection(pane);
        selection.editor_target(page, rows, &self.selection_hidden(rows))
    }

    pub(super) fn open_reader_selection(
        &mut self,
        pane: PaneTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let (target, action) =
            self.reader_selection_target(pane, cx)
                .ok_or(self.appearance.language.text(
                "Выделите непрерывный текст без скрытой разметки или ячейки одной полной таблицы",
                "Select continuous text without hidden markup or cells in one complete table",
            ))?;
        self.resolve_reader_action(Location::Pane(pane), &target, action, w, cx)
    }

    pub(crate) fn resolve_reader_action(
        &mut self,
        location: Location,
        target: &Target,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if let Action::Selected(anchor, head) | Action::SelectedCells(anchor, head) = action {
            let stale = self.appearance.language.text(
                "Выделение или источник изменились",
                "Selection or source changed",
            );
            if target.origin.revision.is_empty() || target.page.upgrade().is_none() {
                return Err(stale.into());
            }
            self.card_source_action(
                location,
                &target.origin,
                target.row,
                None,
                None,
                action,
                w,
                cx,
            )?;
            // Cross-window navigation shares the same editor entity. Preserve
            // the active end only after the requested selection was installed.
            let range = anchor.min(head)..anchor.max(head);
            let tab = self
                .tabs
                .iter()
                .find(|t| t.n.path == target.origin.path)
                .ok_or(stale)?;
            let field = tab.e.read(cx);
            if field.is_composing()
                || field.selected_range() != range
                || field.selection_summary().0 != 1
            {
                return Err(stale.into());
            }
            if field.is_selection_reversed() != (anchor > head) {
                tab.e.update(cx, |e, cx| {
                    e.set_selected_range_with_direction(range, anchor > head, cx)
                });
            }
            return Ok(());
        }
        if matches!(action, Action::TablePart(..)) {
            if target.origin.revision.is_empty() || target.page.upgrade().is_none() {
                return Err("Страница изменилась".into());
            }
            return self.card_source_action(
                location,
                &target.origin,
                target.row,
                target.table.as_ref(),
                None,
                action,
                w,
                cx,
            );
        }
        self.resolve_source_action(
            location,
            &target.origin,
            target.row,
            target.table.as_ref(),
            match action {
                Action::CopyFormula(i) => target.formulas.get(i).map(AsRef::as_ref),
                _ => target.code.as_deref(),
            },
            action,
            w,
            cx,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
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
                base_path: None,
                path: origin.path.clone(),
                revision: self.v.buffer_revision(&t.n, &t.e.read(cx).value())?,
            };
            &root
        } else {
            origin
        };
        self.resolve_source_action(location, origin, row, table, code, action, w, cx)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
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
        // A linked view can outlive the original tab. Its editor still owns
        // the text used to calculate source offsets, even for copy actions.
        let parked = self.linked_sources.values().find(|t| t.n.path == *path);
        let mut parked_dirty = false;
        let (text, rev, detached) =
            if let Some(t) = self.tabs.iter().find(|t| t.n.path == *path).or(parked) {
                if t.opening
                    || t.conflict.is_some()
                    || t.e.read(cx).is_composing()
                    || self.v.changed(path, &t.n.rev)
                {
                    return Err(stale.into());
                }
                let text = t.e.read(cx).value().to_string();
                parked_dirty = parked.is_some() && text != t.n.text;
                let rev = self.v.buffer_revision(&t.n, &text)?;
                (text, rev, t.popout.map(|h| (h, t.e.entity_id())))
            } else {
                let note = self.read_note_for_tab(path)?;
                let text = note.text.clone();
                let rev = note.rev.clone();
                prepared = Some(note);
                (text, rev, None)
            };
        if rev != origin.revision {
            return Err(stale.into());
        }
        if matches!(action, Action::CopyCode | Action::CopyFormula(_)) {
            let code = code.ok_or(stale)?.to_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(code));
            self.status = if matches!(action, Action::CopyFormula(_)) {
                "Формула LaTeX скопирована"
            } else {
                "Код скопирован"
            }
            .into();
            cx.notify();
            return Ok(());
        }
        let heading = action.heading_command();
        let action = heading.unwrap_or(action);
        if matches!(
            action,
            Action::Link | Action::Embed | Action::Uri | Action::ObsidianUri | Action::Bookmark
        ) {
            let mark = if heading.is_some() {
                vault::Bookmark::exact_heading(path, &text, source_row as usize)?
            } else {
                vault::Bookmark::reading_target(path, &text, source_row)?
            };
            if matches!(action, Action::Uri | Action::ObsidianUri) {
                let uri = self.v.saved_fragment_uri_for(
                    &mark,
                    &text,
                    matches!(action, Action::ObsidianUri),
                )?;
                cx.write_to_clipboard(ClipboardItem::new_string(uri));
                self.status = self
                    .appearance
                    .language
                    .text("URI фрагмента скопирован", "Fragment URI copied")
                    .into();
                cx.notify();
            } else if matches!(action, Action::Link | Action::Embed) {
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
            } else {
                self.place_reading_mark(mark, origin, w, cx)?;
            }
            return Ok(());
        }
        let mut row = source_row;
        let range = if let Action::QueryError(start, end) = action {
            let span = vault::query_source_range(
                &text,
                source_row as usize,
                code.ok_or(stale)?,
                start..end,
            )
            .ok_or(stale)?;
            row = text[..span.start].bytes().filter(|b| *b == b'\n').count() as u32;
            span
        } else if let Action::SelectedCells(anchor, head) = action {
            let span = anchor.min(head)..anchor.max(head);
            if vault::table_selection(&text, span.clone(), vault::TableCopy::Range)? != span {
                return Err(stale.into());
            }
            span
        } else if let Action::Selected(anchor, head) = action {
            let (start, end) = (anchor.min(head), anchor.max(head));
            if start >= end || text.get(start..end).is_none() {
                return Err(stale.into());
            }
            row = text[..start].bytes().filter(|b| *b == b'\n').count() as u32;
            start..end
        } else if let Action::Literal(at, expected) = action {
            if text.get(at..).and_then(|s| s.chars().next()) != Some(expected) {
                return Err(stale.into());
            }
            row = text[..at].bytes().filter(|b| *b == b'\n').count() as u32;
            at..at
        } else if let Action::Cell(start, end)
        | Action::CopyCell(start, end)
        | Action::TablePart(start, end, _, _) = action
        {
            let (source, raw) = table.ok_or(stale)?;
            if start < source.start
                || end > source.end
                || text.get(source.clone()) != Some(raw.as_ref())
            {
                return Err(stale.into());
            }
            let content = vault::cell_content(&text, start..end).ok_or(stale)?;
            if matches!(action, Action::CopyCell(..)) {
                if content.is_empty() {
                    return Err("Пустая ячейка. Буфер обмена не изменён".into());
                }
                cx.write_to_clipboard(ClipboardItem::new_string(text[content].to_owned()));
                self.status = "Markdown ячейки скопирован".into();
                cx.notify();
                return Ok(());
            }
            if let Action::TablePart(_, _, scope, copy) = action {
                if copy == table::Output::Html {
                    let data = vault::copy_table_html(&text, content, scope)?;
                    if data.html.len() > 4 * 1024 * 1024 || data.tsv.len() > 4 * 1024 * 1024 {
                        return Err("Размер таблицы превышает 4 МиБ".into());
                    }
                    crate::live_table::write_html_cells(data, cx)?;
                    self.status = self
                        .appearance
                        .language
                        .text("Таблица скопирована", "Table copied")
                        .into();
                    cx.notify();
                    return Ok(());
                }
                if copy == table::Output::Tsv {
                    let tsv = vault::copy_table_part(&text, content, scope)?;
                    if tsv.len() > 4 * 1024 * 1024 {
                        return Err("Размер TSV превышает 4 МиБ".into());
                    }
                    crate::live_table::write_cells(tsv, cx);
                    self.status = self
                        .appearance
                        .language
                        .text("Данные таблицы скопированы", "Table data copied")
                        .into();
                    cx.notify();
                    return Ok(());
                }
                let span = vault::table_selection(&text, content, scope)?;
                row = text[..span.start].bytes().filter(|b| *b == b'\n').count() as u32;
                span
            } else {
                content
            }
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
        // Resuming a parked tab installs a fresh disk snapshot.
        if parked_dirty {
            return Err(self
                .appearance
                .language
                .text(
                    "Сохраните связанную заметку перед переходом",
                    "Save the linked note before navigating",
                )
                .into());
        }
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
            if (!range.is_empty()
                || matches!(
                    action,
                    Action::QueryError(..)
                        | Action::CodeLanguage
                        | Action::Cell(..)
                        | Action::TablePart(..)
                        | Action::SelectedCells(..)
                        | Action::Literal(..)
                ))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_menu_respects_source_kind_and_bookmark_switch() {
        for lang in [vault::UiLanguage::Ru, vault::UiLanguage::En] {
            for heading in [false, true] {
                for bookmarks in [false, true] {
                    let keys = commands(lang, None, false, heading, bookmarks, true)
                        .map(|(key, _, _)| key)
                        .collect::<Vec<_>>();
                    assert_eq!(keys.contains(&"bookmarkHeading"), heading && bookmarks);
                    assert_eq!(keys.contains(&"bookmark"), bookmarks);
                    for key in [
                        "headingLink",
                        "headingEmbed",
                        "headingUri",
                        "headingObsidianUri",
                    ] {
                        assert_eq!(keys.contains(&key), heading);
                    }
                }
            }
        }
    }
}
