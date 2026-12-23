use super::{
    Cmd, Desk,
    live_table::Cells::{ClearContents, CopyRange, PasteBlock},
};
use gpui::{Context, Keystroke};
use vault::{
    Format::{Code, Emphasis, Highlight, Strike, Strong},
    LineStyle::{Bullet, H1, H2, H3, H4, H5, H6, Numbered, Quote, Task},
    TableAction::{
        AlignCenter, AlignLeft, AlignRight, ColumnAfter, ColumnBefore, ColumnLeft, ColumnRight,
        DuplicateColumn, DuplicateRow, InsertTable, RemoveColumn, RemoveRow, RowAbove, RowBelow,
        RowDown, RowUp, SortAscending, SortDescending,
    },
    Workspace,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Command {
    pub id: &'static str,
    pub title: &'static str,
    defaults: &'static [&'static str],
}

// Keep the stable on-disk ID independent of the localized title.
macro_rules! catalog {
    ($($id:literal, $title:literal, $cmd:ident $(($arg:tt))?, [$($key:literal),*];)*) => {
        pub const COMMANDS: &[Command] = &[$(Command{id:$id,title:$title,defaults:&[$($key),*]}),*];
        impl Command {
            pub fn action(self) -> Cmd {
                match self.id { $($id => Cmd::$cmd $(($arg))?,)* _ => unreachable!() }
            }
            pub fn lookup(cmd:&Cmd) -> Option<Self> {
                let id = match cmd { $(Cmd::$cmd $(($arg))? => $id,)* _ => return None };
                COMMANDS.iter().find(|c|c.id==id).copied()
            }
        }
    };
}
catalog! {
    "folder", "Открыть папку", Folder, [];
    "settings", "Настройки", Settings, ["Ctrl+,"];
    "palette", "Палитра команд", Palette, ["Ctrl+P"];
    "layouts", "Рабочие пространства", Layouts, [];
    "bookmarks", "Закладки", Bookmarks, [];
    "bookmark", "Добавить или изменить закладку", Bookmark, [];
    "bookmark-group", "Закладки · Новая группа", NewMarkGroup, [];
    "bookmark-selection", "Закладки · Выбранные файлы", MarkSelection, [];
    "bookmark-tabs", "Закладки · Добавить открытые вкладки", MarkTabs, [];
    "bookmark-heading", "Закладки · Текущий раздел", MarkCursor(false), [];
    "bookmark-block", "Закладки · Блок с идентификатором", MarkCursor(true), [];
    "bookmark-search", "Закладки · Поисковый запрос", MarkSearch, [];
    "menu", "Меню вкладки", Menu, [];
    "stack-tabs", "Сложить или развернуть вкладки", Stack, [];
    "next-tab", "Следующая вкладка", Cycle(true), ["Ctrl+Tab"];
    "prev-tab", "Предыдущая вкладка", Cycle(false), ["Ctrl+Shift+Tab"];
    "tab-1", "Вкладка 1", TabNumber(1), ["Ctrl+1"];
    "tab-2", "Вкладка 2", TabNumber(2), ["Ctrl+2"];
    "tab-3", "Вкладка 3", TabNumber(3), ["Ctrl+3"];
    "tab-4", "Вкладка 4", TabNumber(4), ["Ctrl+4"];
    "tab-5", "Вкладка 5", TabNumber(5), ["Ctrl+5"];
    "tab-6", "Вкладка 6", TabNumber(6), ["Ctrl+6"];
    "tab-7", "Вкладка 7", TabNumber(7), ["Ctrl+7"];
    "tab-8", "Вкладка 8", TabNumber(8), ["Ctrl+8"];
    "tab-last", "Последняя вкладка", TabNumber(9), ["Ctrl+9"];
    "popout", "Вынести редактор в отдельное окно", Popout, [];
    "split-right", "Разделить вправо", Split(false), [];
    "rotate-groups", "Изменить направление разделения групп", RotateGroups, [];
    "next-group", "Следующая группа вкладок", NextGroup, [];
    "split-down", "Разделить вниз", Split(true), [];
    "spread-files-right", "Разнести вложения по группам вправо", Spread(false), [];
    "spread-files-down", "Разнести вложения по группам вниз", Spread(true), [];
    "switch-group", "Перейти в соседнюю группу", SwitchGroup, [];
    "merge-groups", "Объединить группы вкладок", MergeGroups, [];
    "pin", "Закрепить или открепить вкладку", Pin, [];
    "copy-path", "Скопировать путь", CopyPath, [];
    "reveal", "Показать в проводнике", Reveal, [];
    "reveal-tree", "Показать текущий файл в дереве", RevealTree, [];
    "new-tab", "Новая вкладка", NewTab, ["Ctrl+T"];
    "new", "Новая заметка", New, ["Ctrl+N"];
    "new-base", "Bases · Создать базу", NewBase, [];
    "insert-base", "Bases · Вставить новую базу", InsertBase, [];
    "new-canvas", "Canvas · Создать холст", NewCanvas, [];
    "new-folder", "Создать папку", NewFolder, [];
    "random-note", "Открыть случайную заметку", RandomNote, [];
    "unique-note", "Создать уникальную заметку", UniqueNote, [];
    "today", "Открыть сегодняшнюю заметку", Today, [];
    "previous-day", "Предыдущая ежедневная заметка", Nearby(false), [];
    "next-day", "Следующая ежедневная заметка", Nearby(true), [];
    "templates", "Вставить шаблон", Templates, [];
    "heading-1", "Заголовок 1", Lines(H1), [];
    "heading-2", "Заголовок 2", Lines(H2), [];
    "heading-3", "Заголовок 3", Lines(H3), [];
    "heading-4", "Заголовок 4", Lines(H4), [];
    "heading-5", "Заголовок 5", Lines(H5), [];
    "heading-6", "Заголовок 6", Lines(H6), [];
    "bullet-list", "Маркированный список", Lines(Bullet), [];
    "numbered-list", "Нумерованный список", Lines(Numbered), [];
    "quote", "Цитата", Lines(Quote), [];
    "task", "Создать задачу или переключить отметку", Lines(Task), ["Ctrl+L"];
    "table-duplicate-row", "Таблица · Дублировать строку", Table(DuplicateRow), [];
    "table-duplicate-column", "Таблица · Дублировать столбец", Table(DuplicateColumn), [];
    "table-sort-ascending", "Таблица · Сортировать по возрастанию", Table(SortAscending), [];
    "table-sort-descending", "Таблица · Сортировать по убыванию", Table(SortDescending), [];
    "table-copy-cells", "Таблица · Копировать диапазон ячеек", Cells(CopyRange), [];
    "table-clear-cells", "Таблица · Очистить диапазон ячеек", Cells(ClearContents), [];
    "table-paste-cells", "Таблица · Вставить диапазон ячеек", Cells(PasteBlock), [];
    "table-insert", "Вставить таблицу", Table(InsertTable), [];
    "table-row-above", "Таблица · Вставить строку выше", Table(RowAbove), [];
    "table-row-below", "Таблица · Вставить строку ниже", Table(RowBelow), [];
    "table-row-up", "Таблица · Переместить строку вверх", Table(RowUp), [];
    "table-row-down", "Таблица · Переместить строку вниз", Table(RowDown), [];
    "table-remove-row", "Таблица · Удалить строку", Table(RemoveRow), [];
    "table-column-before", "Таблица · Вставить столбец слева", Table(ColumnBefore), [];
    "table-column-after", "Таблица · Вставить столбец справа", Table(ColumnAfter), [];
    "table-column-left", "Таблица · Переместить столбец влево", Table(ColumnLeft), [];
    "table-column-right", "Таблица · Переместить столбец вправо", Table(ColumnRight), [];
    "table-remove-column", "Таблица · Удалить столбец", Table(RemoveColumn), [];
    "table-align-left", "Таблица · Выровнять столбец по левому краю", Table(AlignLeft), [];
    "table-align-center", "Таблица · Выровнять столбец по центру", Table(AlignCenter), [];
    "table-align-right", "Таблица · Выровнять столбец по правому краю", Table(AlignRight), [];
    "bold", "Полужирный текст", Format(Strong), ["Ctrl+B"];
    "italic", "Курсив", Format(Emphasis), ["Ctrl+I"];
    "strike", "Зачёркнутый текст", Format(Strike), [];
    "inline-code", "Строчный код", Format(Code), [];
    "highlight", "Выделить текст цветом", Format(Highlight), [];
    "insert-callout", "Вставить выноску (Callout)", InsertCallout, [];
    "date", "Вставить текущую дату", Clock(false), [];
    "time", "Вставить текущее время", Clock(true), [];
    "clear-recent-documents", "Очистить недавние документы", ClearRecent, [];
    "quick", "Быстрый переход", Quick, ["Ctrl+O"];
    "search", "Поиск", Search, ["Ctrl+Shift+F"];
    "graph", "Открыть граф", Graph(false), ["Ctrl+G"];
    "local-graph", "Локальный граф", Graph(true), [];
    "read", "Чтение / правка", Read, ["Ctrl+E"];
    "save", "Сохранить", Save, ["Ctrl+S"];
    "rename", "Переименовать или переместить", Rename, ["F2"];
    "move-log", "Журнал переименования", MoveLog, [];
    "undo-move", "Отменить последнее переименование", UndoMove, [];
    "ask-links", "Спрашивать об обновлении ссылок", AskLinks, [];
    "extract", "Извлечь выделение в заметку…", Compose(true), [];
    "merge-note", "Объединить текущую заметку с другой…", Compose(false), [];
    "pair","Синхронизация · Сравнить две папки…",Pair,[];
    "publish","Опубликовать изменения…",Publish,[];
    "record-recover","Диктофон · Восстановить прерванную запись",RecoverRecording,[];
    "record-start","Диктофон · Начать запись",StartRecording,[];
    "record-stop","Диктофон · Остановить и вставить запись",StopRecording,[];
    "record-cancel","Диктофон · Отменить запись",CancelRecording,[];
    "audio-pause","Пауза или продолжение воспроизведения",PausePlayback,[];
    "audio-stop","Остановить воспроизведение",StopPlayback,[];
    "web-viewer", "Открыть веб-страницу…", Web, [];
    "slides", "Начать презентацию", Slides, [];
    "undo-composition", "Отменить последнюю компоновку заметок", UndoComposition, [];
    "duplicate", "Создать дубликат", Duplicate, [];
    "history", "История версий", History, [];
    "backlinks", "Обратные ссылки", Backlinks, [];
    "linked-backlinks", "Открыть обратные ссылки для текущей заметки", LinkedBacklinks, [];
    "document-backlinks", "Показать или скрыть обратные ссылки в документе", DocumentBacklinks, [];
    "outgoing", "Исходящие ссылки", Outgoing, [];
    "unlinked", "Упоминания без ссылки", Unlinked, [];
    "tags", "Показать теги", Tags, [];
    "footnotes", "Показать сноски", Footnotes, [];
    "outline", "Показать структуру заметки", Outline, [];
    "properties", "Показать свойства заметки", Properties, [];
    "add-property", "Добавить свойство", AddProperty, [];
    "trash", "Корзина · восстановить", Trash, [];
    "drafts", "Черновики хранилища", Drafts, [];
    "delete", "Удалить текущую заметку…", Delete, [];
    "close", "Закрыть вкладку", Close, ["Ctrl+W"];
    "reopen", "Открыть закрытую вкладку", Reopen, ["Ctrl+Shift+T"];
    "close-others", "Закрыть другие вкладки", CloseOthers, [];
    "close-window", "Закрыть окно", CloseWindow, ["Ctrl+Shift+W"];
    "back", "Назад", GoBack, ["Alt+←","Ctrl+Alt+←"];
    "forward", "Вперёд", GoForward, ["Alt+→","Ctrl+Alt+→"];
    "left", "Левая панель", ToggleLeft, [];
    "right", "Правая панель", ToggleRight, [];
    "store", "CheKakStore ↗", Store, [];
}
impl Command {
    pub fn keys(self, p: &Workspace) -> Vec<&str> {
        match p.hotkeys.get(self.id) {
            Some(keys) => keys.iter().map(String::as_str).collect(),
            None => self.defaults.to_vec(),
        }
    }
    pub fn label(self, p: &Workspace) -> String {
        let keys = self.keys(p);
        if keys.is_empty() {
            self.title.into()
        } else {
            format!("{}   {}", self.title, keys.join(" · "))
        }
    }
    pub fn bind(self, p: &mut Workspace, change: Change) -> vault::Result<()> {
        let mut keys: Vec<String> = self.keys(p).into_iter().map(str::to_owned).collect();
        match change {
            Change::Reset => keys = self.defaults.iter().map(|s| s.to_string()).collect(),
            Change::Remove(i) => {
                if i >= keys.len() {
                    return Err("Список изменился".into());
                }
                keys.remove(i);
            }
            Change::Add(k) => {
                if reserved(&k) {
                    return Err("Сочетание занято редактором или системой".into());
                }
                if keys.contains(&k) {
                    return Err("Уже назначено этой команде".into());
                }
                keys.push(k)
            }
        }
        for k in &keys {
            if let Some(other) = COMMANDS.iter().find(|c| c.id != self.id && c.matches(p, k)) {
                return Err(format!("{k} уже назначено команде «{}»", other.title));
            }
        }
        if keys == self.defaults {
            p.hotkeys.remove(self.id);
        } else {
            p.hotkeys.insert(self.id.into(), keys);
        }
        Ok(())
    }
    fn matches(self, p: &Workspace, key: &str) -> bool {
        p.hotkeys.get(self.id).map_or_else(
            || self.defaults.contains(&key),
            |keys| keys.iter().any(|k| k == key),
        )
    }
}
pub enum Change {
    Add(String),
    Remove(usize),
    Reset,
}

pub fn chord(k: &Keystroke) -> Option<String> {
    let m = k.modifiers;
    if m.platform || m.function {
        return None;
    }
    let raw = k.key.to_lowercase();
    let function = raw
        .strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=12).contains(&n));
    let arrow = matches!(raw.as_str(), "left" | "right" | "up" | "down");
    if !(function || m.control || m.alt)
        || (m.control && m.alt && !arrow && !function)
        || (arrow && !m.alt)
    {
        return None;
    }
    let key = match raw.as_str() {
        "tab" if m.control => "Tab".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        "comma" | "," | "б" => ",".into(),
        _ if function => raw.to_ascii_uppercase(),
        _ => {
            let ch = raw.chars().next()?;
            if raw.chars().count() != 1 {
                return None;
            }
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_uppercase().to_string()
            } else {
                let i = "йцукенгшщзфывапролдячсмить".chars().position(|v| v == ch)?;
                ("QWERTYUIOPASDFGHJKLZXCVBNM".as_bytes()[i] as char).to_string()
            }
        }
    };
    let mut name = String::new();
    if m.control {
        name.push_str("Ctrl+")
    }
    if m.alt {
        name.push_str("Alt+")
    }
    if m.shift {
        name.push_str("Shift+")
    }
    name.push_str(&key);
    Some(name)
}
pub fn reserved(name: &str) -> bool {
    matches!(
        name,
        "Ctrl+C"
            | "Ctrl+V"
            | "Ctrl+A"
            | "Ctrl+X"
            | "Ctrl+Y"
            | "Ctrl+Z"
            | "Ctrl+Shift+Z"
            | "Ctrl+Shift+V"
            | "Alt+F4"
            | "Ctrl+F4"
            | "Alt+Shift+F4"
    )
}
pub fn resolve(p: &Workspace, key: &str) -> Option<Cmd> {
    if reserved(key) {
        return None;
    }
    let mut found = COMMANDS.iter().filter(|c| c.matches(p, key));
    let first = found.next()?;
    found.next().is_none().then(|| first.action())
}
// Distinguish exact labels and shortcuts, initial letters and ordered subsequences.
// Keep the original command order on ties.
fn match_score(label: &str, query: &str) -> Option<(u8, usize, usize)> {
    if query.is_empty() {
        return Some((0, 0, 0));
    }
    let lower = label.to_lowercase().replace('ё', "е");
    let title = lower.split("   ").next()?;
    let len = title.chars().count();
    if title == query
        || lower
            .split_once("   ")
            .is_some_and(|(_, keys)| keys.split(" · ").any(|k| k == query))
    {
        return Some((0, 0, 0));
    }
    if title.starts_with(query) {
        return Some((1, len, 0));
    }
    if let Some(i) = lower.find(query) {
        return Some((2, len, i));
    }
    let mut wanted = query.chars().filter(|c| !c.is_whitespace()).peekable();
    wanted.peek()?;
    let mut gaps = 0;
    let mut prev = None;
    let mut start = true;
    let mut initials = true;
    for (i, c) in title.chars().enumerate() {
        if wanted.peek() == Some(&c) {
            initials &= start;
            if let Some(last) = prev {
                gaps += i - last - 1
            }
            prev = Some(i);
            wanted.next();
            if wanted.peek().is_none() {
                return Some((if initials { 3 } else { 4 }, len, gaps));
            }
        }
        start = !c.is_alphanumeric();
    }
    None
}

fn ranked(p: &Workspace, query: &str, enabled: impl Fn(&Cmd) -> bool) -> Vec<(String, Cmd)> {
    let query = query.to_lowercase().replace('ё', "е");
    let mut rows = COMMANDS
        .iter()
        .filter_map(|c| {
            let cmd = c.action();
            if !enabled(&cmd) {
                return None;
            }
            let mut label = c.label(p);
            let score = match_score(&label, &query)?;
            let pinned = p.pinned_commands.iter().position(|id| id == c.id);
            let recent = p.recent_commands.iter().position(|id| id == c.id);
            let rank = if let Some(i) = pinned {
                label.insert_str(0, "★  ");
                (0, i)
            } else if let Some(i) = recent {
                (1, i)
            } else {
                (2, 0)
            };
            Some(((score, rank), label, cmd))
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|r| r.0);
    rows.into_iter().map(|(_, label, c)| (label, c)).collect()
}
impl Desk {
    pub(super) fn commands(&self, query: &str) -> Vec<(String, Cmd)> {
        ranked(&self.workspace, query, |c| self.enabled(c))
    }
    pub(super) fn remember_command(&mut self, c: &Cmd) {
        let Some(command) = Command::lookup(c) else {
            return;
        };
        if self.v.name().is_none()
            || self
                .workspace
                .recent_commands
                .first()
                .is_some_and(|id| id == command.id)
        {
            return;
        }
        let mut next = self.workspace.clone();
        next.recent_commands.retain(|id| id != command.id);
        next.recent_commands.insert(0, command.id.into());
        next.recent_commands.truncate(12);
        if self.v.save_workspace(&self.workspace, &next).is_ok() {
            self.workspace = next
        }
    }
    pub(super) fn bind_key(
        &mut self,
        command: Command,
        change: Change,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let mut next = self.workspace.clone();
        command.bind(&mut next, change)?;
        self.v.save_workspace(&self.workspace, &next)?;
        self.workspace = next;
        cx.notify();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_ranks_pins_recents_and_shorter_matches() {
        let mut p = Workspace {
            pinned_commands: vec!["templates".into(), "outline".into()],
            recent_commands: vec!["graph".into(), "templates".into()],
            ..Default::default()
        };
        let ids = |p: &Workspace, q: &str| {
            ranked(p, q, |_| true)
                .into_iter()
                .map(|(_, c)| Command::lookup(&c).unwrap().id)
                .collect::<Vec<_>>()
        };
        assert_eq!(&ids(&p, "")[..3], &["templates", "outline", "graph"]);
        assert_eq!(ids(&p, "ВтД")[0], "date");
        assert_eq!(ids(&p, "згл3")[0], "heading-3");
        assert_eq!(ids(&p, "зачеркнутый")[0], "strike");
        assert_eq!(ids(&p, "ctrl+s")[0], "save");
        assert_eq!(ids(&p, "граф")[0], "graph");
        assert!(ranked(&p, "шаблон", |c| !matches!(c, Cmd::Templates)).is_empty());
        p.pinned_commands.clear();
        assert_eq!(ids(&p, "")[0], "graph");
    }
    #[test]
    fn catalog_and_keyboard_layouts() {
        let p = Workspace::default();
        for cmd in COMMANDS {
            assert_eq!(Command::lookup(&cmd.action()).as_ref(), Some(cmd));
            for key in cmd.defaults {
                assert_eq!(
                    Command::lookup(&resolve(&p, key).unwrap()).as_ref(),
                    Some(cmd)
                );
            }
        }
        let mut k = Keystroke::parse("ctrl-p").unwrap();
        k.key = "З".into();
        assert_eq!(chord(&k).as_deref(), Some("Ctrl+P"));
        k.key = "б".into();
        assert_eq!(chord(&k).as_deref(), Some("Ctrl+,"));
        k.modifiers.alt = true;
        assert!(chord(&k).is_none());
        assert!(chord(&Keystroke::parse("p").unwrap()).is_none());
        assert!(resolve(&p, "Ctrl+Shift+S").is_none());
    }
    #[test]
    fn rebind_conflict_reset_and_unassigned() {
        use Change::*;
        let mut p = Workspace::default();
        let quick = Command::lookup(&Cmd::Quick).unwrap();
        let bookmarks = Command::lookup(&Cmd::Bookmarks).unwrap();
        assert!(bookmarks.bind(&mut p, Add("Ctrl+O".into())).is_err());
        assert!(quick.bind(&mut p, Add("Ctrl+C".into())).is_err());
        assert_eq!(p, Workspace::default());
        quick.bind(&mut p, Remove(0)).unwrap();
        assert!(resolve(&p, "Ctrl+O").is_none());
        bookmarks.bind(&mut p, Add("Ctrl+O".into())).unwrap();
        bookmarks.bind(&mut p, Add("F6".into())).unwrap();
        assert!(quick.bind(&mut p, Reset).is_err());
        assert!(matches!(resolve(&p, "F6"), Some(Cmd::Bookmarks)));
        assert!(matches!(resolve(&p, "Ctrl+O"), Some(Cmd::Bookmarks)));
        bookmarks.bind(&mut p, Reset).unwrap();
        quick.bind(&mut p, Reset).unwrap();
        assert_eq!(p, Workspace::default());
    }
}
