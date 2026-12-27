use super::{
    Cmd, Desk,
    grid::Direction::{Down as GroupDown, Left as GroupLeft, Right as GroupRight, Up as GroupUp},
    live_table::Cells::{
        ClearContents, ConvertTable, CopyColumn, CopyRange, CopyRow, CopyTable, PasteBlock,
        PasteTable, SelectColumn, SelectRow, SelectTable,
    },
};
use gpui::{Context, Keystroke};
use vault::ImageSize::{Reset as ImageReset, Select as ImageSelect};
use vault::ListKey::{
    Backspace as ListBackspace, Continue as ListContinue, Enter as ListEnter, Indent as ListIndent,
    Outdent as ListOutdent, Renumber,
};
use vault::SectionAction::{
    Demote, Next as HeadingNext, NextSibling, Parent as HeadingParent, Previous as HeadingPrevious,
    PreviousSibling, Promote, Select as SelectSection,
};
const SMALL_IMAGE: vault::ImageSize = vault::ImageSize::Set(240, None);
const MEDIUM_IMAGE: vault::ImageSize = vault::ImageSize::Set(480, None);
const LARGE_IMAGE: vault::ImageSize = vault::ImageSize::Set(720, None);
use vault::{
    Format::{Code, Emphasis, Highlight, Strike, Strong},
    LineAction::{
        DeleteLines, Down, Duplicate, InsertAbove, InsertBelow, RawDown, RawDuplicate, RawUp,
        SelectLines, Up,
    },
    LineStyle::{Bullet, H1, H2, H3, H4, H5, H6, Numbered, Quote, Task},
    TableAction::{
        AlignCenter, AlignDefault, AlignLeft, AlignRight, CellBreak, ClearColumn, ClearRow,
        ColumnAfter, ColumnBefore, ColumnLeft, ColumnRight, DuplicateColumn, DuplicateRow,
        InsertTable, NextCellDown, RemoveColumn, RemoveRow, RowAbove, RowBelow, RowDown, RowUp,
        SortAscending, SortDescending,
    },
    Workspace,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Command {
    pub id: &'static str,
    pub title: &'static str,
    pub(super) defaults: &'static [&'static str],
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
    "tree-select-files", "Проводник · Выбрать все видимые файлы", SelectTreeFiles, [];
    "tree-copy-paths", "Проводник · Скопировать выбранные пути", CopyTreePaths, [];
    "tree-copy-links", "Проводник · Скопировать ссылки на выбранные заметки", CopyTreeLinks, [];
    "tree-move-files", "Проводник · Переместить или переименовать файлы и папки", MoveTreeFiles, [];
    "tree-clear-selection", "Проводник · Снять выделение", ClearSelection, [];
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
    "linked-tab", "Открыть связанный вид во вкладке", LinkedTab, [];
    "linked-popout", "Открыть связанный вид в новом окне", LinkedPopout, [];
    "popout", "Вынести редактор в отдельное окно", Popout, [];
    "split-right", "Разделить вправо", Split(false), [];
    "balance-groups", "Выровнять все группы вкладок", BalanceGroups, [];
    "rotate-groups", "Изменить направление разделения групп", RotateGroups, [];
    "sync-scroll", "Синхронная прокрутка одной заметки в группах и окнах", SyncScroll, [];
    "recent-tabs", "Вкладки по времени последнего использования", RecentTabs, [];
    "find-tabs", "Найти открытую вкладку во всех окнах", FindTabs, [];
    "previous-group", "Предыдущая группа вкладок", PreviousGroup, [];
    "focus-group-left", "Перейти в группу вкладок слева", FocusGroup(GroupLeft), [];
    "focus-group-right", "Перейти в группу вкладок справа", FocusGroup(GroupRight), [];
    "focus-group-up", "Перейти в группу вкладок сверху", FocusGroup(GroupUp), [];
    "focus-group-down", "Перейти в группу вкладок снизу", FocusGroup(GroupDown), [];
    "next-group", "Следующая группа вкладок", NextGroup, [];
    "split-down", "Разделить вниз", Split(true), [];
    "spread-files-right", "Разнести вложения по группам вправо", Spread(false), [];
    "spread-files-down", "Разнести вложения по группам вниз", Spread(true), [];
    "switch-group", "Перейти в соседнюю группу", SwitchGroup, [];
    "merge-groups", "Объединить группы вкладок", MergeGroups, [];
    "pin", "Закрепить или открепить вкладку", Pin, [];
    "copy-path", "Скопировать путь", CopyPath, [];
    "copy-uri", "Скопировать URI CheKakObs", CopyUri, [];
    "copy-vault-path", "Скопировать путь от корня хранилища", CopyVaultPath, [];
    "search-cursor-tag", "Искать по тегу под курсором", CursorTag(false), [];
    "toggle-cursor-tag", "Добавить или убрать тег под курсором в поиске", CursorTag(true), [];
    "follow-link", "Открыть ссылку под курсором", CursorLink(false), ["Alt+Enter"];
    "follow-link-beside", "Открыть ссылку под курсором в новой вкладке", CursorLink(true), ["Alt+Shift+Enter"];
    "paste-image", "Вставить изображение из буфера обмена", PastePicture, [];
    "paste-plain", "Вставить без преобразований", PasteText(false), ["Ctrl+Shift+V"];
    "paste-link", "Вставить веб-адрес как ссылку", PasteText(true), [];
    "image-size", "Изменить размер изображения", ResizeImage(ImageSelect), [];
    "image-width-240", "Ширина изображения 240 пикселей", ResizeImage(SMALL_IMAGE), [];
    "image-width-480", "Ширина изображения 480 пикселей", ResizeImage(MEDIUM_IMAGE), [];
    "image-width-720", "Ширина изображения 720 пикселей", ResizeImage(LARGE_IMAGE), [];
    "image-size-reset", "Сбросить размер изображения", ResizeImage(ImageReset), [];
    "toggle-embed", "Переключить между ссылкой и вложением", ToggleEmbed, [];
    "edit-link-caption", "Изменить подпись ссылки или вложения", EditCaption, [];
    "edit-link", "Вставить ссылку или изменить адрес", EditLink, ["Ctrl+K"];
    "remove-link", "Убрать ссылку и оставить подпись", RemoveLink, [];
    "copy-block-link", "Скопировать ссылку на блок · добавить ID при необходимости", CopyBlockLink(false), [];
    "copy-block-embed", "Скопировать вложение блока · добавить ID при необходимости", CopyBlockLink(true), [];
    "copy-note-link", "Скопировать ссылку на заметку", CopyNoteLink, [];
    "toggle-inline-title", "Показать или скрыть заголовок в заметке", ToggleTitle, [];
    "toggle-note-header", "Показать или скрыть путь к заметке", ToggleHeader, [];
    "toggle-readable-width", "Включить или отключить читаемую ширину", ToggleWidth, [];
    "open-note-external", "Открыть заметку во внешней программе", OpenExternal, [];
    "go-to-line", "Перейти к строке и столбцу", GoToLine, [];
    "find-in-note", "Найти в заметке", FindInNote(false), [];
    "replace-in-note", "Найти и заменить в заметке", FindInNote(true), [];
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
    "heading-next", "Перейти к следующему заголовку", Section(HeadingNext), [];
    "heading-previous", "Перейти к предыдущему заголовку", Section(HeadingPrevious), [];
    "heading-parent", "Перейти к родительскому заголовку", Section(HeadingParent), [];
    "section-next", "Перейти к следующему разделу того же уровня", Section(NextSibling), [];
    "section-previous", "Перейти к предыдущему разделу того же уровня", Section(PreviousSibling), [];
    "section-select", "Выделить раздел с подразделами", Section(SelectSection), [];
    "section-promote", "Повысить уровень раздела с подразделами", Section(Promote), [];
    "section-demote", "Понизить уровень раздела с подразделами", Section(Demote), [];
    "heading-1", "Заголовок 1", Lines(H1), [];
    "heading-2", "Заголовок 2", Lines(H2), [];
    "heading-3", "Заголовок 3", Lines(H3), [];
    "heading-4", "Заголовок 4", Lines(H4), [];
    "heading-5", "Заголовок 5", Lines(H5), [];
    "heading-6", "Заголовок 6", Lines(H6), [];
    "bullet-list", "Маркированный список", Lines(Bullet), [];
    "move-up", "Переместить строку или пункт списка вверх", ReorderLines(Up), ["Alt+↑"];
    "move-down", "Переместить строку или пункт списка вниз", ReorderLines(Down), ["Alt+↓"];
    "duplicate-line", "Дублировать строку или пункт списка", ReorderLines(Duplicate), ["Ctrl+Shift+D"];
    "select-line", "Выделить строки целиком", ReorderLines(SelectLines), [];
    "delete-line", "Удалить выбранные строки", ReorderLines(DeleteLines), [];
    "insert-line-above", "Вставить пустую строку выше", ReorderLines(InsertAbove), [];
    "insert-line-below", "Вставить пустую строку ниже", ReorderLines(InsertBelow), [];
    "raw-line-up", "Переместить только строки вверх", ReorderLines(RawUp), [];
    "raw-line-down", "Переместить только строки вниз", ReorderLines(RawDown), [];
    "raw-line-duplicate", "Дублировать только строки", ReorderLines(RawDuplicate), [];
    "surround-round", "Круглые скобки ( )", Surround('('), [];
    "surround-square", "Квадратные скобки [ ]", Surround('['), [];
    "surround-braces", "Фигурные скобки { }", Surround('{'), [];
    "surround-double", "Двойные кавычки", Surround('"'), [];
    "surround-single", "Одинарные кавычки", Surround('\''), [];
    "surround-angle", "Кавычки «ёлочки»", Surround('«'), [];
    "surround-backtick", "Обратные апострофы", Surround('`'), [];
    "list-continue", "Перенести строку внутри пункта или цитаты", ListEdit(ListContinue), [];
    "list-enter", "Продолжить список или цитату", ListEdit(ListEnter), [];
    "list-backspace", "Убрать маркер перед курсором", ListEdit(ListBackspace), [];
    "list-indent", "Увеличить отступ пункта с подпунктами", ListEdit(ListIndent), [];
    "list-outdent", "Уменьшить отступ пункта с подпунктами", ListEdit(ListOutdent), [];
    "renumber-list", "Перенумеровать пункты списка", ListEdit(Renumber), [];
    "numbered-list", "Нумерованный список", Lines(Numbered), [];
    "quote", "Цитата", Lines(Quote), [];
    "task", "Создать задачу или переключить отметку", Lines(Task), ["Ctrl+L"];
    "table-duplicate-row", "Таблица · Дублировать строку", Table(DuplicateRow), [];
    "table-duplicate-column", "Таблица · Дублировать столбец", Table(DuplicateColumn), [];
    "table-sort-ascending", "Таблица · Сортировать по возрастанию", Table(SortAscending), [];
    "table-sort-descending", "Таблица · Сортировать по убыванию", Table(SortDescending), [];
    "table-select-row", "Таблица · Выделить строки", Cells(SelectRow), [];
    "table-select-column", "Таблица · Выделить столбцы", Cells(SelectColumn), [];
    "table-select-all", "Таблица · Выделить всю таблицу", Cells(SelectTable), [];
    "table-copy-row", "Таблица · Копировать строки как TSV", Cells(CopyRow), [];
    "table-copy-column", "Таблица · Копировать столбцы как TSV", Cells(CopyColumn), [];
    "table-copy-all", "Таблица · Копировать всю таблицу как TSV", Cells(CopyTable), [];
    "table-clear-row", "Таблица · Очистить строку данных", Table(ClearRow), [];
    "table-clear-column", "Таблица · Очистить столбец под заголовком", Table(ClearColumn), [];
    "table-align-default", "Таблица · Сбросить выравнивание столбца", Table(AlignDefault), [];
    "table-copy-cells", "Таблица · Копировать диапазон ячеек", Cells(CopyRange), [];
    "table-clear-cells", "Таблица · Очистить диапазон ячеек", Cells(ClearContents), [];
    "table-paste-new", "Таблица · Вставить из буфера как таблицу TSV", Cells(PasteTable), [];
    "table-convert-tsv", "Таблица · Преобразовать выделенные строки TSV", Cells(ConvertTable), [];
    "table-paste-cells", "Таблица · Вставить диапазон ячеек", Cells(PasteBlock), [];
    "table-insert", "Вставить таблицу", Table(InsertTable), [];
    "table-next-down", "Таблица · Перейти ниже или добавить строку", Table(NextCellDown), [];
    "table-cell-break", "Таблица · Перенос внутри ячейки", Table(CellBreak), [];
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
    "toggle-comment", "Добавить или убрать комментарий %%", ToggleComment, ["Ctrl+/"];
    "code-language", "Изменить язык блока кода", CodeLanguage, [];
    "toggle-code-block", "Добавить или убрать блок кода", ToggleFence, [];
    "inline-code", "Строчный код", Format(Code), [];
    "highlight", "Выделить текст цветом", Format(Highlight), [];
    "insert-callout", "Вставить выноску (Callout)", InsertCallout, [];
    "callout-select", "Выноска · Выбрать маркер для ввода своего типа", Callout("select"), [];
    "callout-expanded", "Выноска · Развернуть по умолчанию", Callout("+"), [];
    "callout-collapsed", "Выноска · Свернуть по умолчанию", Callout("-"), [];
    "callout-fixed", "Выноска · Убрать сворачивание", Callout(""), [];
    "callout-note", "Выноска · Заметка (note)", Callout("note"), [];
    "callout-abstract", "Выноска · Краткое содержание (abstract)", Callout("abstract"), [];
    "callout-info", "Выноска · Информация (info)", Callout("info"), [];
    "callout-todo", "Выноска · Задача (todo)", Callout("todo"), [];
    "callout-tip", "Выноска · Совет (tip)", Callout("tip"), [];
    "callout-success", "Выноска · Успех (success)", Callout("success"), [];
    "callout-question", "Выноска · Вопрос (question)", Callout("question"), [];
    "callout-warning", "Выноска · Предупреждение (warning)", Callout("warning"), [];
    "callout-failure", "Выноска · Неудача (failure)", Callout("failure"), [];
    "callout-danger", "Выноска · Опасность (danger)", Callout("danger"), [];
    "callout-bug", "Выноска · Ошибка (bug)", Callout("bug"), [];
    "callout-example", "Выноска · Пример (example)", Callout("example"), [];
    "callout-quote", "Выноска · Цитата (quote)", Callout("quote"), [];
    "date", "Вставить текущую дату", Clock(false), [];
    "time", "Вставить текущее время", Clock(true), [];
    "clear-recent-documents", "Очистить недавние документы", ClearRecent, [];
    "quick", "Быстрый переход", Quick, ["Ctrl+O"];
    "search", "Поиск", Search, ["Ctrl+Shift+F"];
    "graph", "Открыть граф", Graph(false), ["Ctrl+G"];
    "local-graph", "Локальный граф", Graph(true), [];
    "collapse-reading", "Заметка · Свернуть всё", FoldAll(true), [];
    "expand-reading", "Заметка · Развернуть всё", FoldAll(false), [];
    "toggle-fold", "Свернуть или развернуть блок под курсором", ToggleFold, [];
    "fold-level-1", "Свернуть блоки на уровне вложенности 1", FoldLevel(1), [];
    "fold-level-2", "Свернуть блоки на уровне вложенности 2", FoldLevel(2), [];
    "fold-level-3", "Свернуть блоки на уровне вложенности 3", FoldLevel(3), [];
    "fold-level-4", "Свернуть блоки на уровне вложенности 4", FoldLevel(4), [];
    "fold-level-5", "Свернуть блоки на уровне вложенности 5", FoldLevel(5), [];
    "fold-level-6", "Свернуть блоки на уровне вложенности 6", FoldLevel(6), [];
    "read", "Чтение / правка", Read, ["Ctrl+E"];
    "save", "Сохранить", Save, ["Ctrl+S"];
    "move-current-note", "Переместить текущую заметку в папку…", MoveCurrent, [];
    "rename", "Переименовать или переместить", Rename, ["F2"];
    "move-log", "Журнал переименования", MoveLog, [];
    "undo-move", "Отменить последнее переименование", UndoMove, [];
    "ask-links", "Спрашивать об обновлении ссылок", AskLinks, [];
    "extract", "Извлечь выделение в заметку…", Compose(true), [];
    "merge-note", "Объединить текущую заметку с другой…", Compose(false), [];
    "pair","Синхронизация · Сравнить две папки…",Pair,[];
    "publish","Опубликовать изменения…",Publish,[];
    "export-note","Экспорт в PDF, HTML и печать…",ExportNote,[];
    "record-recover","Диктофон · Восстановить прерванную запись",RecoverRecording,[];
    "record-start","Диктофон · Начать запись",StartRecording,[];
    "record-stop","Диктофон · Остановить и вставить запись",StopRecording,[];
    "record-cancel","Диктофон · Отменить запись",CancelRecording,[];
    "audio-copy-time","Скопировать ссылку на текущий момент аудиозаписи",CopyAudioTime,[];
    "audio-pause","Пауза или продолжение воспроизведения",PausePlayback,[];
    "audio-stop","Остановить воспроизведение",StopPlayback,[];
    "review-mcp-edit", "MCP · Проверить правку из буфера обмена…", ReviewProposal, [];
    "import-web-clip", "Вставить веб-вырезку из буфера обмена…", ImportClip, [];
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
    "visit-footnote", "Перейти от ссылки к сноске или обратно", VisitFootnote, [];
    "insert-footnote", "Вставить сноску в конце заметки", InsertFootnote(false), [];
    "inline-footnote", "Вставить встроенную сноску", InsertFootnote(true), [];
    "footnotes", "Показать сноски", Footnotes, [];
    "outline", "Показать структуру заметки", Outline, [];
    "properties", "Показать свойства заметки", Properties, [];
    "all-properties", "Показать все свойства хранилища", AllProperties, [];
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
    "left-next", "Левая панель · Следующая вкладка", CycleLeft(true), [];
    "left-previous", "Левая панель · Предыдущая вкладка", CycleLeft(false), [];
    "right-next", "Правая панель · Следующая вкладка", CycleRight(true), [];
    "right-previous", "Правая панель · Предыдущая вкладка", CycleRight(false), [];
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
            format!("{}   {}", self.title, display_keys(&keys))
        }
    }
    pub fn bind(self, p: &mut Workspace, change: Change) -> vault::Result<()> {
        let mut keys: Vec<String> = self.keys(p).into_iter().map(str::to_owned).collect();
        change.apply(&mut keys, self.defaults)?;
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
    Remove(String),
    Reset,
}

impl Change {
    fn apply(self, keys: &mut Vec<String>, defaults: &[&str]) -> vault::Result<()> {
        match self {
            Change::Reset => *keys = defaults.iter().map(|s| s.to_string()).collect(),
            Change::Remove(key) => {
                let i = keys
                    .iter()
                    .position(|k| k == &key)
                    .ok_or("Список изменился")?;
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
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Binding {
    Command(Command),
    Layout(String),
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Transfer {
    pub source: Binding,
    pub target: Binding,
    pub chord: String,
    pub owner: String,
    source_keys: Vec<String>,
    target_keys: Vec<String>,
}

pub(super) fn shortcut_rows<'a>(
    layouts: &'a vault::Layouts,
    p: &'a Workspace,
) -> impl Iterator<Item = (Binding, String, Vec<&'a str>, bool)> + 'a {
    let commands = COMMANDS.iter().map(move |&cmd| {
        (
            Binding::Command(cmd),
            cmd.title.to_owned(),
            cmd.keys(p),
            p.hotkeys.contains_key(cmd.id),
        )
    });
    let named = layouts
        .named
        .keys()
        .filter(move |_| p.workspaces)
        .map(move |name| {
            let keys = layouts
                .shortcuts
                .get(name)
                .into_iter()
                .flatten()
                .map(String::as_str)
                .collect();
            (
                Binding::Layout(name.clone()),
                format!("Раскладка · Открыть «{name}»"),
                keys,
                layouts.shortcuts.contains_key(name),
            )
        });
    commands.chain(named)
}

fn layout_owner<'a>(layouts: &'a vault::Layouts, key: &str) -> Option<&'a String> {
    layouts
        .shortcuts
        .iter()
        .find_map(|(name, keys)| keys.iter().any(|k| k == key).then_some(name))
}

// A held shortcut must not fall through to the editor after the last task
// disappears. Track the physical letter independently of Ctrl and Shift.
#[derive(Default)]
pub(super) struct HistoryPress {
    z: bool,
    y: bool,
}

impl HistoryPress {
    fn slot(&mut self, k: &Keystroke) -> Option<&mut bool> {
        match k.key.as_str() {
            "z" | "Z" | "я" | "Я" => Some(&mut self.z),
            "y" | "Y" | "н" | "Н" => Some(&mut self.y),
            _ => None,
        }
    }

    pub(super) fn suppress_repeat(&mut self, event: &gpui::KeyDownEvent) -> bool {
        let Some(claimed) = self.slot(&event.keystroke) else {
            return false;
        };
        if !event.is_held {
            *claimed = false;
        }
        *claimed
    }

    pub(super) fn claim(&mut self, k: &Keystroke) {
        if let Some(claimed) = self.slot(k) {
            *claimed = true;
        }
    }
}

// Keep portable Ctrl aliases on disk and over MCP. Native Command shortcuts
// share their binding, except OS window management and app switching.
pub fn chord(k: &Keystroke) -> Option<String> {
    if cfg!(target_os = "macos") && k.modifiers.platform {
        if k.modifiers.control || k.key.eq_ignore_ascii_case("tab") {
            return None;
        }
        let mut m = k.modifiers;
        m.platform = false;
        m.control = true;
        let key = named_chord(&k.key, m)?;
        if matches!(key.as_str(), "Ctrl+Q" | "Ctrl+H" | "Ctrl+M") {
            return None;
        }
        return Some(key);
    }
    named_chord(&k.key, k.modifiers)
}

pub(crate) fn display_chord(key: &str) -> String {
    if !cfg!(target_os = "macos") {
        return key.to_owned();
    }
    let physical_ctrl = matches!(
        key,
        "Ctrl+Q" | "Ctrl+H" | "Ctrl+M" | "Ctrl+Tab" | "Ctrl+Shift+Tab"
    );
    key.replace("Ctrl+", if physical_ctrl { "⌃" } else { "⌘" })
        .replace("Alt+", "⌥")
        .replace("Shift+", "⇧")
}

pub(crate) fn display_keys(keys: &[impl AsRef<str>]) -> String {
    keys.iter()
        .map(|key| display_chord(key.as_ref()))
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(super) fn named_chord(name: &str, m: gpui::Modifiers) -> Option<String> {
    if m.platform || m.function {
        return None;
    }
    let raw = name.to_lowercase();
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
        "enter" if m.alt => "Enter".into(),
        "tab" if m.control => "Tab".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        "comma" | "," | "б" => ",".into(),
        "slash" | "/" => "/".into(),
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
pub(super) fn match_score(label: &str, query: &str) -> Option<(u8, usize, usize)> {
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

pub(super) fn pin_key(k: &Keystroke) -> bool {
    k.key == "enter"
        && (k.modifiers.control || k.modifiers.platform)
        && !k.modifiers.alt
        && !k.modifiers.shift
}

pub(super) fn row_index(rows: &[(String, Cmd)], selected: &Cmd) -> Option<usize> {
    rows.iter().position(|(_, cmd)| match (cmd, selected) {
        (Cmd::LoadLayout(a), Cmd::LoadLayout(b)) => a == b,
        _ => Command::lookup(selected).is_some_and(|id| Command::lookup(cmd) == Some(id)),
    })
}

pub(super) fn ranked(
    p: &Workspace,
    query: &str,
    enabled: impl Fn(&Cmd) -> bool,
) -> Vec<(String, Cmd)> {
    palette_rows(p, None, query, enabled)
}

pub(super) fn palette_rows(
    p: &Workspace,
    layouts: Option<&vault::Layouts>,
    query: &str,
    enabled: impl Fn(&Cmd) -> bool,
) -> Vec<(String, Cmd)> {
    let query = query.to_lowercase().replace('ё', "е");
    let rank = |key: &str, label: &mut String, fallback: u8| {
        if let Some(i) = p.pinned_commands.iter().position(|id| id == key) {
            label.insert_str(0, "★  ");
            (0, i)
        } else if let Some(i) = p.recent_commands.iter().position(|id| id == key) {
            (1, i)
        } else {
            (fallback, 0)
        }
    };
    let mut rows = COMMANDS
        .iter()
        .filter_map(|c| {
            let cmd = c.action();
            if !enabled(&cmd) {
                return None;
            }
            let mut label = c.label(p);
            let score = match_score(&label, &query).or_else(|| {
                if !cfg!(target_os = "macos") {
                    return None;
                }
                match_score(&format!("{}   {}", c.title, c.keys(p).join(" · ")), &query)
            })?;
            let rank = rank(c.id, &mut label, 2);
            Some(((score, rank), label, cmd))
        })
        .collect::<Vec<_>>();
    for pack in p.extensions.iter().filter(|e| e.enabled) {
        for command in &pack.package.commands {
            let label = format!("{} · {}", pack.package.name, command.name);
            if let Some(score) = match_score(&label, &query) {
                let cmd = Cmd::Extension(pack.package.id.clone(), Box::new(command.clone()));
                if enabled(&cmd) {
                    rows.push(((score, (3, 0)), label, cmd));
                }
            }
        }
    }
    if p.workspaces
        && let Some(layouts) = layouts
    {
        for name in layouts.named.keys() {
            let mut label = format!("Раскладка · Открыть «{name}»");
            if let Some(keys) = layouts.shortcuts.get(name) {
                label.push_str("   ");
                label.push_str(&display_keys(keys));
            }
            let score = [
                match_score(name, &query),
                match_score(&label, &query),
                if cfg!(target_os = "macos") {
                    layouts
                        .shortcuts
                        .get(name)
                        .and_then(|keys| match_score(&keys.join(" · "), &query))
                } else {
                    None
                },
                match_score(&format!("Рабочие пространства {name}"), &query),
                match_score(&format!("Раскладка {name}"), &query),
            ]
            .into_iter()
            .flatten()
            .min();
            if let Some(score) = score {
                let cmd = Cmd::LoadLayout(name.clone());
                if enabled(&cmd) {
                    let priority = layouts
                        .command_ids
                        .get(name)
                        .map_or((4, 0), |id| rank(id, &mut label, 4));
                    rows.push(((score, priority), label, cmd));
                }
            }
        }
    }
    rows.sort_by_key(|r| r.0);
    rows.into_iter().map(|(_, label, c)| (label, c)).collect()
}
impl Desk {
    pub(super) fn commands(&self, query: &str) -> Vec<(String, Cmd)> {
        palette_rows(&self.workspace, Some(&self.layouts), query, |c| {
            self.enabled(c)
        })
    }
    pub(super) fn toggle_palette_pin(
        &mut self,
        cmd: &Cmd,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self.v.name().is_none() {
            return Err("Для закрепления откройте хранилище".into());
        }
        let id = match cmd {
            Cmd::LoadLayout(name) if self.can_switch_layout(name) => {
                self.layout_command_id(name)?
            }
            _ => Command::lookup(cmd)
                .ok_or("Эту команду закрепить нельзя")?
                .id
                .to_owned(),
        };
        let mut next = self.workspace.clone();
        self.edit_pin(&mut next, &id, false);
        self.v.save_workspace(&self.workspace, &next)?;
        self.workspace = next;
        self.refresh_palette_pins(cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn remember_command(&mut self, c: &Cmd) {
        let Some(command) = Command::lookup(c) else {
            return;
        };
        self.remember_id(command.id);
    }

    pub(super) fn layout_command_id(&mut self, name: &str) -> vault::Result<String> {
        if !self.workspace.workspaces {
            return Err("Рабочие пространства отключены".into());
        }
        if let Some(id) = self.layouts.command_ids.get(name) {
            return Ok(id.clone());
        }
        let mut next = self.layouts.clone();
        let id = next.ensure_command_id(name)?;
        self.commit_layouts(next)?;
        Ok(id)
    }

    pub(super) fn remember_id(&mut self, key: &str) {
        if self.v.name().is_none()
            || self
                .workspace
                .recent_commands
                .first()
                .is_some_and(|id| id == key)
        {
            return;
        }
        let mut next = self.workspace.clone();
        next.recent_commands.retain(|id| id != key);
        next.recent_commands.insert(0, key.into());
        next.recent_commands.truncate(12);
        if self.v.save_workspace(&self.workspace, &next).is_ok() {
            self.workspace = next
        }
    }
    pub(super) fn resolve_shortcut(&self, key: &str) -> Option<Cmd> {
        if self.workspace.workspaces
            && !reserved(key)
            && let Some(name) = layout_owner(&self.layouts, key)
        {
            return (self.layouts.named.contains_key(name)
                && !COMMANDS.iter().any(|c| c.matches(&self.workspace, key)))
            .then(|| Cmd::LoadLayout(name.clone()));
        }
        resolve(&self.workspace, key)
    }

    // A transfer must fit into one revision-checked settings file.
    pub(super) fn shortcut_transfer(&self, target: &Binding, chord: &str) -> Option<Transfer> {
        if reserved(chord) {
            return None;
        }
        let mut source = None;
        let mut destination = None;
        for (binding, title, keys, _) in shortcut_rows(&self.layouts, &self.workspace) {
            if &binding == target {
                if keys.contains(&chord) {
                    return None;
                }
                destination = Some(keys);
            } else if keys.contains(&chord) {
                if source.is_some()
                    || std::mem::discriminant(&binding) != std::mem::discriminant(target)
                {
                    return None;
                }
                source = Some((binding, title, keys));
            }
        }
        let (source, owner, keys) = source?;
        Some(Transfer {
            source,
            target: target.clone(),
            chord: chord.into(),
            owner,
            source_keys: keys.into_iter().map(str::to_owned).collect(),
            target_keys: destination?.into_iter().map(str::to_owned).collect(),
        })
    }

    pub(super) fn transfer_shortcut(
        &mut self,
        plan: &Transfer,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self.shortcut_transfer(&plan.target, &plan.chord).as_ref() != Some(plan) {
            return Err("Назначения изменились. Нажмите сочетание заново".into());
        }
        match (&plan.source, &plan.target) {
            (Binding::Command(source), Binding::Command(target)) => {
                if layout_owner(&self.layouts, &plan.chord).is_some() {
                    return Err("Сочетание занято раскладкой".into());
                }
                let mut next = self.workspace.clone();
                source.bind(&mut next, Change::Remove(plan.chord.clone()))?;
                target.bind(&mut next, Change::Add(plan.chord.clone()))?;
                self.v.save_workspace(&self.workspace, &next)?;
                self.workspace = next;
            }
            (Binding::Layout(source), Binding::Layout(target)) => {
                let mut next = self.layouts.clone();
                let keys = next
                    .shortcuts
                    .get_mut(source)
                    .ok_or("Раскладка недоступна")?;
                Change::Remove(plan.chord.clone()).apply(keys, &[])?;
                if keys.is_empty() {
                    next.shortcuts.remove(source);
                }
                Change::Add(plan.chord.clone())
                    .apply(next.shortcuts.entry(target.clone()).or_default(), &[])?;
                self.commit_layouts(next)?;
            }
            _ => return Err("Снимите сочетание с предыдущей команды или раскладки вручную".into()),
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn bind_shortcut(
        &mut self,
        binding: Binding,
        change: Change,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let name = match binding {
            Binding::Command(cmd) => return self.bind_key(cmd, change, cx),
            Binding::Layout(name) => name,
        };
        if !self.workspace.workspaces || !self.layouts.named.contains_key(&name) {
            return Err("Раскладка недоступна".into());
        }
        if let Change::Add(key) = &change {
            if let Some(c) = COMMANDS.iter().find(|c| c.matches(&self.workspace, key)) {
                return Err(format!("{key} уже назначено команде «{}»", c.title));
            }
            if let Some(other) = layout_owner(&self.layouts, key) {
                return Err(format!("{key} уже назначено раскладке «{other}»"));
            }
        }
        let mut next = self.layouts.clone();
        let keys = next.shortcuts.entry(name.clone()).or_default();
        change.apply(keys, &[])?;
        if keys.is_empty() {
            next.shortcuts.remove(&name);
        }
        self.commit_layouts(next)?;
        cx.notify();
        Ok(())
    }

    pub(super) fn bind_key(
        &mut self,
        command: Command,
        change: Change,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let mut next = self.workspace.clone();
        command.bind(&mut next, change)?;
        for key in command.keys(&next) {
            if let Some(name) = layout_owner(&self.layouts, key) {
                return Err(format!("{key} уже назначено раскладке «{name}»"));
            }
        }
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
