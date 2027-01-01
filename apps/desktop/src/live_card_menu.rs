use super::*;
use crate::live_cards::{Action, Target};
use gpui_component::native_menu::NativeMenu;

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Source(reading::source::Action),
    Cell(usize, bool),
    Part(&'static str, Option<usize>),
    Page(usize),
    Fold(bool, bool),
    Picture(usize),
    Link(usize),
    Marker(usize),
    Task,
}

#[derive(Clone, Copy, PartialEq)]
struct Address {
    id: EntityId,
    generation: u64,
    index: usize,
    row: usize,
}

#[derive(gpui::Action, Clone, PartialEq, Default)]
#[action(no_json, no_register)]
pub(crate) struct CardCommand(Option<(Address, Choice)>);

impl CardCommand {
    pub(crate) fn shortcut(ev: &KeyDownEvent) -> bool {
        let key = &ev.keystroke;
        let m = key.modifiers;
        !m.alt
            && !m.control
            && !m.platform
            && match key.key.as_str() {
                "f10" => m.shift,
                "contextmenu" | "menu" | "apps" => !m.shift,
                _ => false,
            }
    }
}

fn caption(text: &str) -> String {
    let mut chars = text.chars().map(|c| if c.is_control() { ' ' } else { c });
    let mut title: String = chars.by_ref().take(56).collect();
    if chars.next().is_some() {
        title.push('…');
    }
    title
}

impl Address {
    fn command(self, choice: Choice) -> Box<CardCommand> {
        Box::new(CardCommand(Some((self, choice))))
    }
    fn menu(
        self,
        desk: &Desk,
        line: &vault::LiveRow,
        collapsed: Option<bool>,
        linked: bool,
    ) -> NativeMenu {
        let mut menu = NativeMenu::new();
        let lang = desk.appearance.language;
        if let Some(state) = collapsed {
            menu = menu.menu(
                match (line.layout.fold_end.is_some(), state) {
                    (true, true) => lang.text("Развернуть блок", "Expand block"),
                    (true, false) => lang.text("Свернуть блок", "Collapse block"),
                    (false, true) => lang.text("Развернуть выноску", "Expand callout"),
                    (false, false) => lang.text("Свернуть выноску", "Collapse callout"),
                },
                self.command(Choice::Fold(!state, false)),
            );
            if line.layout.fold_end.is_some() || line.callout.as_ref().is_some_and(|c| c.header) {
                menu = menu.menu(
                    if state {
                        lang.text(
                            "Развернуть с дочерними блоками",
                            "Expand including child blocks",
                        )
                    } else {
                        lang.text(
                            "Свернуть с дочерними блоками",
                            "Collapse including child blocks",
                        )
                    },
                    self.command(Choice::Fold(!state, true)),
                );
            }
        }
        if line.source.is_some() {
            let mut math = NativeMenu::new();
            for (i, f) in reading::source::card_formulas(line).enumerate() {
                math = math.menu(
                    reading::source::cell_label(i, &f.source),
                    self.command(Choice::Source(reading::source::Action::CopyFormula(i))),
                );
            }
            if !math.is_empty() {
                menu = menu.submenu(lang.text("Копировать LaTeX", "Copy LaTeX"), math);
            }
            if let Some(table) = &line.table {
                use reading::source::table as parts;
                if table.original.complete() && !table.cells.is_empty() {
                    for copy in parts::OUTPUTS {
                        let mut group = NativeMenu::new();
                        for (key, scope, _) in parts::PARTS.into_iter().filter(|p| p.2 == copy) {
                            let label = parts::label(lang, scope);
                            if scope == vault::TableCopy::Column {
                                let mut columns = NativeMenu::new();
                                for (x, cell) in table.cells.iter().enumerate() {
                                    let text = line.text.get(cell.clone()).unwrap_or_default();
                                    columns = columns.menu(
                                        reading::source::cell_label(x, text),
                                        self.command(Choice::Part(key, Some(x))),
                                    );
                                }
                                group = group.submenu(label, columns);
                            } else {
                                group = group.menu(label, self.command(Choice::Part(key, None)));
                            }
                        }
                        menu = menu.submenu(parts::title(lang, copy), group);
                    }
                }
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
                    let mut cells = NativeMenu::new();
                    for (column, range) in table.cells.iter().enumerate() {
                        let text = line.text.get(range.clone()).unwrap_or_default();
                        cells = cells.menu(
                            reading::source::cell_label(column, text),
                            self.command(Choice::Cell(column, copy)),
                        );
                    }
                    menu = menu.submenu(title, cells);
                }
            }
            let mut headings = NativeMenu::new();
            for (_, title, action) in desk.card_commands(line) {
                if action.heading_command().is_some() {
                    headings = headings.menu(title, self.command(Choice::Source(action)));
                } else {
                    menu = menu.menu(title, self.command(Choice::Source(action)));
                }
            }
            if !headings.is_empty() {
                menu = menu.submenu(lang.text("Заголовок", "Heading"), headings);
            }
        }
        if !linked && let Some(task) = &line.task {
            menu = menu.menu(
                if task.done {
                    lang.text("Снять отметку задачи", "Mark task incomplete")
                } else {
                    lang.text("Отметить задачу выполненной", "Mark task complete")
                },
                self.command(Choice::Task),
            );
        }
        let mut pictures = NativeMenu::new();
        for (i, (_, asset)) in line.assets.iter().enumerate() {
            if let vault::LiveAsset::Picture(image) = asset
                && desk.v.local_media(&image.path) == Some(vault::LocalMedia::Picture)
            {
                pictures = pictures.menu(caption(&image.path), self.command(Choice::Picture(i)));
            }
        }
        if !pictures.is_empty() {
            menu = menu.submenu(
                desk.appearance
                    .language
                    .text("Увеличить изображение", "Enlarge image"),
                pictures,
            );
        }
        let mut links = NativeMenu::new();
        for (i, link) in line.links.iter().enumerate() {
            links = links.menu(
                format!("{} · {}", i + 1, caption(&link.target)),
                self.command(Choice::Link(i)),
            );
        }
        if !links.is_empty() {
            menu = menu.submenu(lang.text("Открыть ссылку", "Open link"), links);
        }
        let mut markers = NativeMenu::new();
        for (i, marker) in line.markers.iter().enumerate() {
            let label = match &marker.kind {
                vault::LiveMarkerKind::Tag(tag) if desk.workspace.search_enabled => {
                    format!("{} · {}", lang.text("Поиск", "Search"), caption(tag))
                }
                vault::LiveMarkerKind::Tag(_) => continue,
                vault::LiveMarkerKind::Footnote { number, back, .. } => format!(
                    "{} · {number}",
                    if *back {
                        lang.text("Назад к ссылке", "Back to reference")
                    } else {
                        lang.text("Сноска", "Footnote")
                    }
                ),
            };
            markers = markers.menu(label, self.command(Choice::Marker(i)));
        }
        if !markers.is_empty() {
            menu = menu.submenu(lang.text("Теги и сноски", "Tags and footnotes"), markers);
        }
        menu
    }
}

impl Desk {
    pub(crate) fn card_commands(
        &self,
        row: &vault::LiveRow,
    ) -> impl Iterator<Item = (&'static str, &'static str, reading::source::Action)> + use<> {
        reading::source::commands(
            self.appearance.language,
            row.code.as_ref().map(|c| c.editable_language),
            row.callout.is_some(),
            row.heading,
            self.workspace.bookmarks_enabled,
            self.workspace.files_enabled,
        )
    }
}

pub(crate) struct MenuView<'a> {
    e: &'a Entity<EditorState>,
    path: &'a str,
    cards: &'a live_cards::Cards,
    page: Arc<vault::LiveNotes>,
    generation: u64,
    visible: Vec<(usize, usize)>,
    linked: bool,
}

impl Surface<'_> {
    fn menu_view(&self, cx: &App) -> Option<MenuView<'_>> {
        let data = self.live.0.borrow();
        let s = data.as_ref()?;
        if self.reading
            || s.media.rebuild
            || !ropes_are_instances(self.e.read(cx).text(), &s.source)
        {
            return None;
        }
        let page = s.media.notes.clone()?;
        let visible = page
            .cards
            .iter()
            .enumerate()
            .filter(|&(_, c)| s.card_visible(c))
            .map(|(i, c)| (i, s.media.card_page(c)))
            .collect();
        Some(MenuView {
            e: self.e,
            path: self.path,
            cards: &self.live.1.cards,
            page,
            generation: s.media.notes_generation,
            visible,
            linked: false,
        })
    }

    pub(crate) fn keyboard_card_menu(
        &self,
        desk: &Desk,
        ev: &KeyDownEvent,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        self.menu_view(cx)
            .is_some_and(|view| view.keyboard_card_menu(desk, ev, w, cx))
    }

    pub(crate) fn card_menu(
        &self,
        desk: &Desk,
        ev: &MouseDownEvent,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        ev.button == MouseButton::Right
            && self
                .menu_view(cx)
                .is_some_and(|view| view.card_menu(desk, ev, w, cx))
    }

    pub(crate) fn card_command(
        &self,
        desk: &Desk,
        command: &CardCommand,
        cx: &App,
    ) -> Option<(Arc<vault::LiveNotes>, Action)> {
        self.menu_view(cx)?.card_command(desk, command, cx)
    }
}

impl MirrorCards {
    pub(crate) fn menu_view<'a>(
        &'a self,
        desk: &'a Desk,
        link: &crate::popout::linked::Linked,
        cx: &App,
    ) -> Option<MenuView<'a>> {
        let tab = desk.link_source(link.source)?;
        let (_, editor) = desk.linked_input(link, cx).ok()?;
        if editor != self.editor {
            return None;
        }
        let (page, visible, generation) = self.snapshot(tab, cx).ok()??;
        Some(MenuView {
            e: &self.editor,
            path: &tab.n.path,
            cards: &self.media.cards,
            page,
            generation,
            visible,
            linked: true,
        })
    }
}

impl MenuView<'_> {
    fn sheet(&self, index: usize) -> Option<usize> {
        self.visible
            .binary_search_by_key(&index, |v| v.0)
            .ok()
            .map(|i| self.visible[i].1)
    }
    pub(crate) fn keyboard_card_menu(
        &self,
        desk: &Desk,
        ev: &KeyDownEvent,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        let field = self.e.read(cx);
        if !desk.live_for(self.e.entity_id())
            || desk.mcp_dialog_open()
            || field.is_composing()
            || !field.focus_handle(cx).is_focused(w)
            || hotkeys::chord(&ev.keystroke)
                .is_some_and(|key| desk.resolve_shortcut(&key).is_some())
        {
            return false;
        }
        let page = &self.page;
        let lang = desk.appearance.language;
        let cards = self.cards.menu_cards(page);
        let mut menu = NativeMenu::new();
        let mut position = None;
        for (&index, &point) in &cards {
            let card = &page.cards[index];
            let Some(sheet) = self.sheet(index) else {
                continue;
            };
            let start = card.page_start(sheet);
            let address = Address {
                id: self.e.entity_id(),
                generation: self.generation,
                index,
                row: start,
            };
            let mut rows = NativeMenu::new();
            if sheet > 0 {
                rows = rows.menu(
                    lang.text("Предыдущая страница", "Previous page"),
                    address.command(Choice::Page(sheet - 1)),
                );
            }
            if sheet + 1 < card.page_count() {
                rows = rows.menu(
                    lang.text("Следующая страница", "Next page"),
                    address.command(Choice::Page(sheet + 1)),
                );
            }
            for (relative, line) in card.page_rows(sheet).iter().enumerate() {
                let row = start + relative;
                let actions =
                    Address { row, ..address }.menu(desk, line, card.collapsed(row), self.linked);
                if actions.is_empty() {
                    continue;
                }
                let snippet = if line.layout.rule {
                    lang.text("Разделитель", "Divider").into()
                } else if line.text.trim().is_empty() {
                    lang.text("Пустая строка", "Empty line").into()
                } else {
                    caption(&line.text)
                };
                let label = format!("{} · {}", row + 1, snippet);
                rows = rows.submenu(label, actions);
            }
            if rows.is_empty() {
                continue;
            }
            position.get_or_insert(point);
            if cards.len() == 1 {
                menu = rows;
            } else {
                let name = card
                    .rows
                    .iter()
                    .find_map(|r| r.source.as_ref())
                    .map(|(o, _)| o.path.as_str())
                    .unwrap_or(lang.text("Вложение", "Attachment"));
                menu = menu.submenu(
                    format!(
                        "{} {} · {} · {}/{}",
                        lang.text("Строка", "Line"),
                        card.line + 1,
                        caption(name),
                        sheet + 1,
                        card.page_count()
                    ),
                    rows,
                );
            }
        }
        let Some(position) = position else {
            return false;
        };
        if !ev.is_held {
            w.defer(cx, move |w, cx| menu.show(position, w, cx));
        }
        true
    }

    pub(crate) fn card_menu(
        &self,
        desk: &Desk,
        ev: &MouseDownEvent,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        if ev.button != MouseButton::Right
            || !desk.live_for(self.e.entity_id())
            || desk.mcp_dialog_open()
            || self.e.read(cx).is_composing()
        {
            return false;
        }
        let Some((page, index, row)) = self.cards.menu_hit(ev.position) else {
            return false;
        };
        if !Arc::ptr_eq(&page, &self.page)
            || self
                .sheet(index)
                .is_none_or(|sheet| page.cards[index].row_page(row) != Some(sheet))
        {
            return false;
        }
        let generation = self.generation;
        let menu = Address {
            id: self.e.entity_id(),
            generation,
            index,
            row,
        }
        .menu(
            desk,
            &page.cards[index].rows[row],
            page.cards[index].collapsed(row),
            self.linked,
        );
        if menu.is_empty() {
            return false;
        }
        let position = ev.position;
        let editor = self.e.clone();
        w.defer(cx, move |w, cx| {
            editor.update(cx, |field, cx| field.focus(w, cx));
            menu.show(position, w, cx);
        });
        true
    }

    pub(crate) fn card_command(
        &self,
        desk: &Desk,
        command: &CardCommand,
        cx: &App,
    ) -> Option<(Arc<vault::LiveNotes>, Action)> {
        let (
            Address {
                id,
                generation,
                index,
                row,
            },
            choice,
        ) = command.0?;
        let e = self.e.read(cx);
        if !desk.live_for(self.e.entity_id())
            || desk.mcp_dialog_open()
            || self.e.entity_id() != id
            || e.is_composing()
            || self.generation != generation
            || (self.linked && choice == Choice::Task)
        {
            return None;
        }
        let page = &self.page;
        let card = page.cards.get(index)?;
        let sheet = self.sheet(index)?;
        if card.row_page(row) != Some(sheet) {
            return None;
        }
        let line = card.rows.get(row)?;
        // A filesystem notification may still be queued while the native menu
        // is open. An unchanged editor snapshot alone cannot rule that out.
        if !matches!(choice, Choice::Page(_)) {
            let origin = line.source.as_ref().map(|(o, _)| o.path.as_str());
            if desk
                .tabs
                .iter()
                .chain(desk.linked_sources.values())
                .any(|t| {
                    (t.n.path == self.path || origin == Some(t.n.path.as_str()))
                        && (t.opening
                            || t.conflict.is_some()
                            || t.e.read(cx).is_composing()
                            || desk.v.changed(&t.n.path, &t.n.rev))
                })
            {
                return None;
            }
        }
        let action = match choice {
            Choice::Part(key, column) => {
                let action =
                    reading::source::table::part_action(line.table.as_ref()?, key, column)?;
                Action::Marker(Target::source(line, action)?, false)
            }
            Choice::Cell(column, copy) => {
                let action = reading::source::cell_action(line.table.as_ref()?, column, copy)?;
                Action::Marker(Target::source(line, action)?, false)
            }
            Choice::Source(action) => {
                if !matches!(action, reading::source::Action::CopyFormula(_))
                    && !desk.card_commands(line).any(|(_, _, a)| a == action)
                {
                    return None;
                }
                Action::Marker(Target::source(line, action)?, false)
            }
            Choice::Fold(collapsed, nested) => Action::Fold {
                nested,
                card: index,
                row,
                collapsed,
            },
            Choice::Page(to) => Action::Page {
                card: index,
                from: sheet,
                to,
            },
            Choice::Task => Action::Task(line.task.clone()?),
            Choice::Picture(i) => {
                let vault::LiveAsset::Picture(picture) = &line.assets.get(i)?.1 else {
                    return None;
                };
                if desk.v.local_media(&picture.path) != Some(vault::LocalMedia::Picture) {
                    return None;
                }
                Action::Picture(picture.path.clone())
            }
            Choice::Link(i) => {
                let link = line.links.get(i)?;
                Action::Link(link.from.clone(), link.target.clone(), Modifiers::default())
            }
            Choice::Marker(i) => {
                let marker = line.markers.get(i)?;
                if matches!(marker.kind, vault::LiveMarkerKind::Tag(_))
                    && !desk.workspace.search_enabled
                {
                    return None;
                }
                Action::Marker(marker.into(), false)
            }
        };
        Some((page.clone(), action))
    }
}
