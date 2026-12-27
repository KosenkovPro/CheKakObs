use super::*;
use crate::live_cards::{Action, Target};
use gpui_component::native_menu::NativeMenu;

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Source(reading::source::Action),
    Cell(usize),
    Page(usize),
    Fold(bool, bool),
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
    fn menu(self, desk: &Desk, line: &vault::LiveRow, collapsed: Option<bool>) -> NativeMenu {
        let mut menu = NativeMenu::new();
        if let Some(state) = collapsed {
            menu = menu.menu(
                match (line.layout.fold_end.is_some(), state) {
                    (true, true) => "Развернуть блок",
                    (true, false) => "Свернуть блок",
                    (false, true) => "Развернуть выноску",
                    (false, false) => "Свернуть выноску",
                },
                self.command(Choice::Fold(!state, false)),
            );
            if line.layout.fold_end.is_some() {
                menu = menu.menu(
                    if state {
                        "Развернуть с дочерними блоками"
                    } else {
                        "Свернуть с дочерними блоками"
                    },
                    self.command(Choice::Fold(!state, true)),
                );
            }
        }
        if line.source.is_some() {
            if let Some(table) = &line.table {
                let mut cells = NativeMenu::new();
                for (column, range) in table.cells.iter().enumerate() {
                    let text = line.text.get(range.clone()).unwrap_or_default();
                    let name = if text.is_empty() {
                        "Пустая ячейка".into()
                    } else {
                        caption(text)
                    };
                    cells = cells.menu(
                        format!("{} · {}", column + 1, name),
                        self.command(Choice::Cell(column)),
                    );
                }
                menu = menu.submenu("Выделить ячейку в редакторе", cells);
            }
            for (_, title, action) in desk.card_commands(line) {
                menu = menu.menu(title, self.command(Choice::Source(action)));
            }
        }
        if let Some(task) = &line.task {
            menu = menu.menu(
                if task.done {
                    "Снять отметку задачи"
                } else {
                    "Отметить задачу выполненной"
                },
                self.command(Choice::Task),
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
            menu = menu.submenu("Открыть ссылку", links);
        }
        let mut markers = NativeMenu::new();
        for (i, marker) in line.markers.iter().enumerate() {
            let label = match &marker.kind {
                vault::LiveMarkerKind::Tag(tag) if desk.workspace.search_enabled => {
                    format!("Поиск · {}", caption(tag))
                }
                vault::LiveMarkerKind::Tag(_) => continue,
                vault::LiveMarkerKind::Footnote { number, back, .. } => format!(
                    "{} · {number}",
                    if *back {
                        "Назад к ссылке"
                    } else {
                        "Сноска"
                    }
                ),
            };
            markers = markers.menu(label, self.command(Choice::Marker(i)));
        }
        if !markers.is_empty() {
            menu = menu.submenu("Теги и сноски", markers);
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
            row.code.as_ref().map(|c| c.editable_language),
            row.callout.is_some(),
            self.workspace.bookmarks_enabled,
            self.workspace.files_enabled,
        )
    }
}

impl Surface<'_> {
    pub(crate) fn keyboard_card_menu(
        &self,
        desk: &Desk,
        ev: &KeyDownEvent,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        let field = self.e.read(cx);
        if self.reading
            || !desk.workspace.live
            || desk.mcp_dialog_open()
            || field.is_composing()
            || !field.focus_handle(cx).is_focused(w)
            || hotkeys::chord(&ev.keystroke)
                .is_some_and(|key| desk.resolve_shortcut(&key).is_some())
        {
            return false;
        }
        let data = self.live.0.borrow();
        let Some(s) = data
            .as_ref()
            .filter(|s| !s.media.rebuild && ropes_are_instances(field.text(), &s.source))
        else {
            return false;
        };
        let Some(page) = &s.media.notes else {
            return false;
        };
        let cards = self.live.1.cards.menu_cards(page);
        let mut menu = NativeMenu::new();
        let mut position = None;
        for (&index, &point) in &cards {
            let card = &page.cards[index];
            if !s.card_visible(card) {
                continue;
            }
            let sheet = s.media.card_page(card);
            let start = card.page_start(sheet);
            let address = Address {
                id: self.e.entity_id(),
                generation: s.media.notes_generation,
                index,
                row: start,
            };
            let mut rows = NativeMenu::new();
            if sheet > 0 {
                rows = rows.menu(
                    "Предыдущая страница",
                    address.command(Choice::Page(sheet - 1)),
                );
            }
            if sheet + 1 < card.page_count() {
                rows = rows.menu(
                    "Следующая страница",
                    address.command(Choice::Page(sheet + 1)),
                );
            }
            for (relative, line) in card.page_rows(sheet).iter().enumerate() {
                let row = start + relative;
                let actions = Address { row, ..address }.menu(desk, line, card.collapsed(row));
                if actions.is_empty() {
                    continue;
                }
                let snippet = if line.layout.rule {
                    "Разделитель".into()
                } else if line.text.trim().is_empty() {
                    "Пустая строка".into()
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
                    .unwrap_or("Вложение");
                menu = menu.submenu(
                    format!(
                        "Строка {} · {} · {}/{}",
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
            || self.reading
            || !desk.workspace.live
            || desk.mcp_dialog_open()
        {
            return false;
        }
        let Some((page, index, row)) = self.live.1.cards.menu_hit(ev.position) else {
            return false;
        };
        let generation = {
            let data = self.live.0.borrow();
            let Some(s) = data.as_ref() else {
                return false;
            };
            if !s
                .media
                .notes
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(&page, p))
            {
                return false;
            }
            s.media.notes_generation
        };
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
        );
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
        let data = self.live.0.borrow();
        let s = data.as_ref()?;
        if !desk.workspace.live
            || self.reading
            || desk.mcp_dialog_open()
            || self.e.entity_id() != id
            || e.is_composing()
            || !ropes_are_instances(e.text(), &s.source)
            || s.media.notes_generation != generation
            || s.media.rebuild
        {
            return None;
        }
        let page = s.media.notes.as_ref()?;
        let card = page.cards.get(index)?;
        if !s.card_visible(card) || card.row_page(row) != Some(s.media.card_page(card)) {
            return None;
        }
        let line = card.rows.get(row)?;
        // A filesystem notification may still be queued while the native menu
        // is open. An unchanged editor snapshot alone cannot rule that out.
        if !matches!(choice, Choice::Page(_)) {
            let origin = line.source.as_ref().map(|(o, _)| o.path.as_str());
            if desk.tabs.iter().any(|t| {
                (t.n.path == self.path || origin == Some(t.n.path.as_str()))
                    && (t.opening
                        || t.conflict.is_some()
                        || t.e.read(cx).is_composing()
                        || desk.v.changed(&t.n.path, &t.n.rev))
            }) {
                return None;
            }
        }
        let action = match choice {
            Choice::Cell(column) => {
                let action = reading::source::cell_action(line.table.as_ref()?, column)?;
                Action::Marker(Target::source(line, action)?, false)
            }
            Choice::Source(action) => {
                if !desk.card_commands(line).any(|(_, _, a)| a == action) {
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
                from: s.media.card_page(card),
                to,
            },
            Choice::Task => Action::Task(line.task.clone()?),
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
