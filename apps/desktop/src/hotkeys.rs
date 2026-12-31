mod filter;
mod viewport;
pub(crate) use viewport::{PickerViewport, palette_hint, palette_position};
mod keys;
mod reset;
pub(super) use reset::ResetReview;
pub(crate) mod import;
pub(crate) use filter::{CommandQuery, PalettePage, command_parts, command_priority, filter_bar};
#[cfg(windows)]
pub(crate) use keys::printable_vk;
mod view;
use super::{
    Cmd, Desk,
    grid::Direction::{Down as GroupDown, Left as GroupLeft, Right as GroupRight, Up as GroupUp},
    live_table::Cells::{
        AppendCellText, ChooseSize, ClearContents, ConvertTable, CopyColumn, CopyColumnHtml,
        CopyColumnText, CopyHtml, CopyRange, CopyRow, CopyRowHtml, CopyRowText, CopyTable,
        CopyTableHtml, CopyTableText, CopyText, CutRange, PasteBlock, PasteTable, PasteTransposed,
        PrependCellText, RepeatBlock, ReplaceCellText, SelectColumn, SelectRow, SelectTable,
    },
    settings::Scheme::{Dark as DarkTheme, Light as LightTheme, System as SystemTheme},
};
use gpui::{Context, Keystroke};
use vault::ImageSize::{Reset as ImageReset, Select as ImageSelect};
use vault::InlineJump::{NextLink, NextTag, PreviousLink, PreviousTag};
use vault::InlineToken::{Embed as EmbedToken, Tag as TagToken, Wiki as WikiToken};
use vault::ListKey::{
    Backspace as ListBackspace, Continue as ListContinue, Enter as ListEnter, Indent as ListIndent,
    Outdent as ListOutdent, Renumber,
};
use vault::Occurrence::{
    All as OccurrenceAll, Next as OccurrenceNext, Previous as OccurrencePrevious,
    Primary as OccurrencePrimary, Skip as OccurrenceSkip, SkipPrevious as OccurrenceSkipPrevious,
};
use vault::Occurrence::{ExpandBrackets, MatchBracket};
use vault::Occurrence::{
    LineEnds as OccurrenceLineEnds, LineStarts as OccurrenceLineStarts,
    ReverseDirection as OccurrenceReverseDirection, SplitLines as OccurrenceSplitLines,
};
use vault::SectionAction::{
    Demote, MoveDown as SectionDown, MoveUp as SectionUp, Next as HeadingNext, NextSibling,
    Parent as HeadingParent, Previous as HeadingPrevious, PreviousSibling, Promote,
    Select as SelectSection, SelectBody as SelectSectionBody,
};
pub(crate) use view::CommandView;
const APPEND_ROW: vault::TableAction = vault::TableAction::ExtendRows(1);
const APPEND_COLUMN: vault::TableAction = vault::TableAction::ExtendColumns(1);
const SMALL_IMAGE: vault::ImageSize = vault::ImageSize::Set(240, None);
const MEDIUM_IMAGE: vault::ImageSize = vault::ImageSize::Set(480, None);
const LARGE_IMAGE: vault::ImageSize = vault::ImageSize::Set(720, None);
use vault::{
    Format::{Code, Emphasis, Highlight, Strike, Strong},
    IndentAction::{Decrease as IndentLess, Increase as IndentMore, ToSpaces, ToTabs},
    LineAction::{
        DeleteLines, Down, Duplicate, InsertAbove, InsertBelow, InsertRule, JoinLines, RawDown,
        RawDuplicate, RawUp, ReverseLines, SelectLines, SortLinesAsc, SortLinesDesc, UniqueLines,
        Up,
    },
    LineStyle::{Bullet, ClearHeading, H1, H2, H3, H4, H5, H6, Numbered, Quote, Task},
    TableAction::{
        AlignCenter, AlignDefault, AlignLeft, AlignRight, CellBreak, ClearColumn, ClearRow,
        ColumnAfter, ColumnBefore, ColumnLeft, ColumnRight, DeleteTable, DuplicateColumn,
        DuplicateRow, FillDown, FillLeft, FillRight, FillUp, InsertTable, NextCellDown,
        RemoveColumn, RemoveRow, RowAbove, RowBelow, RowDown, RowUp, SortAscending, SortDescending,
        SortVisibleAscending, SortVisibleDescending, Transpose,
    },
    TaskAction::{
        Complete as CompleteTask, NextCustom, NextDone, NextOpen, PreviousCustom, PreviousDone,
        PreviousOpen, Reopen as ReopenTask, SelectCustom, SelectDone, SelectOpen, SelectStatuses,
        Toggle as ToggleTask,
    },
    TextCase::{CapitalizeWords, Invert as CaseInvert, Lower as CaseLower, Upper as CaseUpper},
    Workspace,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Command {
    pub id: &'static str,
    pub title: &'static str,
    english: &'static str,
    pub(super) defaults: &'static [&'static str],
}

// Keep the stable on-disk ID independent of the localized title.
use crate::navigation::LinkOpen::{
    Beside as NewTab, Current as Here, Split as NewSplit, Window as NewWindow,
};

const ZOOM_OUT: i8 = -1;

macro_rules! catalog {
    ($($id:literal, $title:literal, $english:literal, $cmd:ident $(($arg:tt))?, [$($key:literal),*];)*) => {
        pub const COMMANDS: &[Command] = &[$(Command{id:$id,title:$title,english:$english,defaults:&[$($key),*]}),*];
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
    "folder", "Открыть папку", "Open folder", Folder, [];
    "settings", "Настройки", "Settings", Settings, ["Ctrl+,"];
    "palette", "Палитра команд", "Command palette", Palette, ["Ctrl+P"];
    "layouts", "Рабочие пространства", "Workspaces", Layouts, [];
    "bookmarks", "Закладки", "Bookmarks", Bookmarks, [];
    "bookmark", "Добавить или изменить закладку", "Add or edit bookmark", Bookmark, [];
    "bookmark-group", "Закладки · Новая группа", "Bookmarks · New group", NewMarkGroup, [];
    "tree-select-files", "Проводник · Выбрать все видимые файлы", "File explorer · Select all visible files", SelectTreeFiles, [];
    "tree-copy-paths", "Проводник · Скопировать выбранные пути", "File explorer · Copy selected paths", CopyTreePaths, [];
    "tree-copy-links", "Проводник · Скопировать ссылки на выбранные файлы", "File explorer · Copy links to selected files", CopyTreeLinks, [];
    "tree-move-files", "Проводник · Переместить или переименовать файлы и папки", "File explorer · Move or rename files and folders", MoveTreeFiles, [];
    "tree-clear-selection", "Проводник · Снять выделение", "File explorer · Clear selection", ClearSelection, [];
    "bookmark-selection", "Закладки · Выбранные файлы", "Bookmarks · Bookmark selected files", MarkSelection, [];
    "bookmark-tabs", "Закладки · Добавить открытые вкладки", "Bookmarks · Bookmark open tabs", MarkTabs, [];
    "bookmark-heading", "Закладки · Текущий раздел", "Bookmark heading", MarkCursor(false), [];
    "bookmark-block", "Закладки · Блок с идентификатором", "Bookmark block", MarkCursor(true), [];
    "bookmark-search", "Закладки · Поисковый запрос", "Bookmark search", MarkSearch, [];
    "menu", "Меню вкладки", "Tab menu", Menu, [];
    "pan-stack-left", "Показать вкладку слева в стопке", "Reveal tab to the left in stack", PanStack(false), [];
    "pan-stack-right", "Показать вкладку справа в стопке", "Reveal tab to the right in stack", PanStack(true), [];
    "center-stack", "Вернуть активную вкладку в центр стопки", "Center active tab in stack", CenterStack, [];
    "stack-tabs", "Сложить или развернуть вкладки", "Stack tabs", Stack, [];
    "next-tab", "Следующая вкладка", "Next tab", Cycle(true), ["Ctrl+Tab"];
    "prev-tab", "Предыдущая вкладка", "Previous tab", Cycle(false), ["Ctrl+Shift+Tab"];
    "tab-1", "Вкладка 1", "Go to tab 1", TabNumber(1), ["Ctrl+1"];
    "tab-2", "Вкладка 2", "Go to tab 2", TabNumber(2), ["Ctrl+2"];
    "tab-3", "Вкладка 3", "Go to tab 3", TabNumber(3), ["Ctrl+3"];
    "tab-4", "Вкладка 4", "Go to tab 4", TabNumber(4), ["Ctrl+4"];
    "tab-5", "Вкладка 5", "Go to tab 5", TabNumber(5), ["Ctrl+5"];
    "tab-6", "Вкладка 6", "Go to tab 6", TabNumber(6), ["Ctrl+6"];
    "tab-7", "Вкладка 7", "Go to tab 7", TabNumber(7), ["Ctrl+7"];
    "tab-8", "Вкладка 8", "Go to tab 8", TabNumber(8), ["Ctrl+8"];
    "tab-last", "Последняя вкладка", "Go to last tab", TabNumber(9), ["Ctrl+9"];
    "linked-tab", "Открыть связанный вид во вкладке", "Open linked view in a tab", LinkedTab, [];
    "linked-popout", "Открыть связанный вид в новом окне", "Open linked view in a new window", LinkedPopout, [];
    "popout", "Вынести редактор в отдельное окно", "Move editor to a new window", Popout, [];
    "split-right", "Разделить вправо", "Split right", Split(false), [];
    "toggle-group-zoom", "Развернуть или восстановить активную группу", "Toggle active group maximization", ToggleGroupZoom, [];
    "balance-groups", "Выровнять все группы вкладок", "Balance tab groups", BalanceGroups, [];
    "rotate-groups", "Изменить направление разделения групп", "Change split orientation", RotateGroups, [];
    "sync-scroll", "Синхронная прокрутка одной заметки в группах и окнах", "Toggle synced scrolling", SyncScroll, [];
    "recent-tabs", "Вкладки по времени последнего использования", "Recent tabs", RecentTabs, [];
    "find-tabs", "Найти открытую вкладку во всех окнах", "Find tabs", FindTabs, [];
    "previous-group", "Предыдущая группа вкладок", "Previous tab group", PreviousGroup, [];
    "focus-group-left", "Перейти в группу вкладок слева", "Focus group to the left", FocusGroup(GroupLeft), [];
    "focus-group-right", "Перейти в группу вкладок справа", "Focus group to the right", FocusGroup(GroupRight), [];
    "focus-group-up", "Перейти в группу вкладок сверху", "Focus group above", FocusGroup(GroupUp), [];
    "focus-group-down", "Перейти в группу вкладок снизу", "Focus group below", FocusGroup(GroupDown), [];
    "next-group", "Следующая группа вкладок", "Next tab group", NextGroup, [];
    "split-down", "Разделить вниз", "Split down", Split(true), [];
    "spread-files-right", "Разнести вложения по группам вправо", "Split attachments into groups to the right", Spread(false), [];
    "spread-files-down", "Разнести вложения по группам вниз", "Split attachments into groups below", Spread(true), [];
    "switch-group", "Перейти в соседнюю группу", "Switch to adjacent group", SwitchGroup, [];
    "merge-groups", "Объединить группы вкладок", "Merge tab groups", MergeGroups, [];
    "pin", "Закрепить или открепить вкладку", "Toggle pinned tab", Pin, [];
    "copy-path", "Скопировать путь", "Copy path", CopyPath, [];
    "copy-uri", "Скопировать URI CheKakObs", "Copy CheKakObs URI", CopyUri, [];
    "copy-obsidian-uri", "Скопировать URI Obsidian", "Copy Obsidian URI", CopyObsidianUri, [];
    "copy-vault-path", "Скопировать путь от корня хранилища", "Copy vault-relative path", CopyVaultPath, [];
    "search-cursor-tag", "Искать по тегу под курсором", "Search for tag under cursor", CursorTag(false), [];
    "toggle-cursor-tag", "Добавить или убрать тег под курсором в поиске", "Toggle tag under cursor in search", CursorTag(true), [];
    "follow-link", "Открыть ссылку под курсором", "Follow link under cursor", CursorLink(Here), ["Alt+Enter"];
    "follow-link-beside", "Открыть ссылку под курсором в новой вкладке", "Open link beside current tab", CursorLink(NewTab), ["Alt+Shift+Enter"];
    "follow-link-split", "Открыть ссылку под курсором в соседней группе", "Open link under cursor in new split", CursorLink(NewSplit), [];
    "follow-link-window", "Открыть ссылку под курсором в новом окне", "Open link under cursor in new window", CursorLink(NewWindow), [];
    "paste-clipboard", "Вставить из буфера обмена", "Paste from clipboard", PasteClipboard, [];
    "attach-file", "Прикрепить файлы…", "Attach files…", AttachFile, [];
    "paste-image", "Вставить изображение из буфера обмена", "Paste image", PastePicture, [];
    "paste-html", "Вставить HTML как Markdown", "Paste HTML as Markdown", PasteHtml, [];
    "paste-plain", "Вставить без преобразований", "Paste as plain text", PasteText(false), ["Ctrl+Shift+V"];
    "paste-link", "Вставить веб-адрес как ссылку", "Paste link", PasteText(true), [];
    "image-size", "Изменить размер изображения", "Set image size", ResizeImage(ImageSelect), [];
    "image-width-240", "Ширина изображения 240 пикселей", "Set image width to 240 px", ResizeImage(SMALL_IMAGE), [];
    "image-width-480", "Ширина изображения 480 пикселей", "Set image width to 480 px", ResizeImage(MEDIUM_IMAGE), [];
    "image-width-720", "Ширина изображения 720 пикселей", "Set image width to 720 px", ResizeImage(LARGE_IMAGE), [];
    "image-size-reset", "Сбросить размер изображения", "Reset image size", ResizeImage(ImageReset), [];
    "toggle-embed", "Переключить между ссылкой и вложением", "Toggle embed", ToggleEmbed, [];
    "link-next", "Выделить следующую ссылку", "Select next link", InlineJump(NextLink), [];
    "link-previous", "Выделить предыдущую ссылку", "Select previous link", InlineJump(PreviousLink), [];
    "tag-next", "Выделить следующий тег", "Select next tag", InlineJump(NextTag), [];
    "tag-previous", "Выделить предыдущий тег", "Select previous tag", InlineJump(PreviousTag), [];
    "select-link", "Выделить ссылку или вложение", "Select link or embed", SelectLink, [];
    "remove-wiki-alias", "Убрать псевдоним вики-ссылки", "Remove wiki link alias", RemoveAlias, [];
    "edit-link-caption", "Изменить подпись ссылки или вложения", "Edit link caption", EditCaption, [];
    "insert-wikilink", "Вставить вики-ссылку", "Insert wiki link", InsertToken(WikiToken), [];
    "insert-embed", "Встроить заметку или файл", "Insert embed", InsertToken(EmbedToken), [];
    "insert-tag", "Вставить тег", "Insert tag", InsertToken(TagToken), [];
    "edit-link", "Вставить ссылку или изменить адрес", "Edit link", EditLink, ["Ctrl+K"];
    "remove-link", "Убрать ссылку и оставить подпись", "Remove link", RemoveLink, [];
    "copy-section-uri", "Скопировать URI раздела CheKakObs", "Copy CheKakObs section URI", CopyFragmentUri(false), [];
    "copy-block-uri", "Скопировать URI блока с ID", "Copy CheKakObs URI of marked block", CopyFragmentUri(true), [];
    "copy-block-link", "Скопировать ссылку на блок · добавить ID при необходимости", "Copy block link", CopyBlockLink(false), [];
    "copy-block-embed", "Скопировать вложение блока · добавить ID при необходимости", "Copy block embed", CopyBlockLink(true), [];
    "copy-note-link", "Скопировать ссылку на документ", "Copy document link", CopyNoteLink, [];
    "toggle-inline-title", "Показать или скрыть заголовок в заметке", "Toggle inline title", ToggleTitle, [];
    "toggle-note-header", "Показать или скрыть путь к заметке", "Toggle tab title bar", ToggleHeader, [];
    "interface-zoom-in", "Увеличить масштаб интерфейса", "Zoom in interface", InterfaceZoom(1), [];
    "interface-zoom-out", "Уменьшить масштаб интерфейса", "Zoom out interface", InterfaceZoom(ZOOM_OUT), [];
    "interface-zoom-reset", "Сбросить масштаб интерфейса", "Reset interface zoom", InterfaceZoom(0), [];
    "increase-font-size", "Увеличить размер текста заметок", "Increase note font size", FontLarger, [];
    "decrease-font-size", "Уменьшить размер текста заметок", "Decrease note font size", FontSmaller, [];
    "reset-font-size", "Сбросить размер текста заметок", "Reset note font size", FontReset, [];
    "theme-switch", "Сменить светлую или тёмную тему", "Toggle light and dark themes", SwitchTheme, [];
    "theme-light", "Включить светлую тему", "Use light theme", ThemeMode(LightTheme), [];
    "theme-dark", "Включить тёмную тему", "Use dark theme", ThemeMode(DarkTheme), [];
    "theme-system", "Использовать системную тему", "Use system theme", ThemeMode(SystemTheme), [];
    "default-editor-mode", "Использовать режим правки хранилища", "Use vault default editing mode", DefaultEditorMode, [];
    "toggle-source-mode", "Переключить Live Preview и исходный режим", "Toggle Live Preview and source mode", ToggleSourceMode, [];
    "toggle-spellcheck", "Включить или отключить проверку орфографии", "Toggle spellcheck", ToggleSpellcheck, [];
    "toggle-default-view", "Сменить режим открытия заметок по умолчанию", "Toggle default view for new notes", ToggleDefaultView, [];
    "toggle-readable-width", "Включить или отключить читаемую ширину", "Toggle readable line length", ToggleWidth, [];
    "open-note-external", "Открыть заметку во внешней программе", "Open note in external app", OpenExternal, [];
    "go-to-block", "Перейти к блоку", "Go to block", GoToBlock, [];
    "go-to-heading", "Перейти к заголовку", "Go to heading", GoToHeading, [];
    "go-to-line", "Перейти к строке и столбцу", "Go to line", GoToLine, [];
    "find-in-body", "Найти в тексте без свойств", "Find in note body", FindBody, [];
    "find-in-selection", "Найти в выделенном тексте", "Find in selection", FindSelection, [];
    "pdf-first-page", "PDF · Первая страница", "PDF · First page", Pdf("home"), [];
    "pdf-previous-page", "PDF · Предыдущая страница", "PDF · Previous page", Pdf("left"), [];
    "pdf-next-page", "PDF · Следующая страница", "PDF · Next page", Pdf("right"), [];
    "pdf-last-page", "PDF · Последняя страница", "PDF · Last page", Pdf("end"), [];
    "pdf-go-to-page", "PDF · Перейти к странице…", "PDF · Go to page…", Pdf("enter"), [];
    "pdf-screen-up", "PDF · На экран вверх", "PDF · Scroll up one screen", Pdf("pageup"), [];
    "pdf-screen-down", "PDF · На экран вниз", "PDF · Scroll down one screen", Pdf("pagedown"), [];
    "pdf-zoom-in", "PDF · Увеличить масштаб", "PDF · Zoom in", Pdf("+"), [];
    "pdf-zoom-out", "PDF · Уменьшить масштаб", "PDF · Zoom out", Pdf("-"), [];
    "pdf-zoom-percent", "PDF · Задать масштаб…", "PDF · Set zoom…", Pdf("zoom-percent"), [];
    "pdf-actual-size", "PDF · Масштаб 100%", "PDF · Actual size (100%)", Pdf("actual-size"), [];
    "pdf-fit-page", "PDF · Страница целиком", "PDF · Fit page", Pdf("0"), [];
    "pdf-fit-width", "PDF · По ширине страницы", "PDF · Fit width", Pdf("fit-width"), [];
    "pdf-sidebar", "PDF · Показать или скрыть боковую панель", "PDF · Toggle sidebar", Pdf("sidebar"), [];
    "pdf-annotations", "PDF · Показать или скрыть аннотации", "PDF · Toggle annotations", Pdf("annotations"), [];
    "pdf-previous-annotation", "PDF · Предыдущая аннотация на странице", "PDF · Previous annotation on page", Pdf("previous-mark"), [];
    "pdf-next-annotation", "PDF · Следующая аннотация на странице", "PDF · Next annotation on page", Pdf("next-mark"), [];
    "pdf-copy-annotation", "PDF · Скопировать ссылку на аннотацию", "PDF · Copy annotation link", Pdf("copy-mark"), [];
    "pdf-region", "PDF · Включить или выключить выделение области", "PDF · Toggle region selection", Pdf("region"), [];
    "pdf-copy-region-link", "PDF · Скопировать ссылку на область", "PDF · Copy region link", Pdf("region-link"), [];
    "pdf-copy-region-embed", "PDF · Скопировать встраивание области", "PDF · Copy region embed", Pdf("region-embed"), [];
    "pdf-copy-page-link", "PDF · Скопировать ссылку на страницу", "PDF · Copy page link", Pdf("copy"), [];
    "pdf-copy-page-uri", "PDF · Скопировать URI страницы", "PDF · Copy page URI", Pdf("page-uri"), [];
    "pdf-copy-page-text", "PDF · Скопировать текст страницы", "PDF · Copy page text", Pdf("page-text"), [];
    "pdf-copy-text", "PDF · Скопировать текст", "PDF · Copy text", Pdf("copy-text"), [];
    "pdf-copy-quote", "PDF · Скопировать цитату со ссылкой", "PDF · Copy quote with link", Pdf("quote"), [];
    "pdf-copy-selection-link", "PDF · Скопировать ссылку на текст", "PDF · Copy text selection link", Pdf("selection-link"), [];
    "pdf-copy-selection-embed", "PDF · Скопировать встраивание текста", "PDF · Copy text selection embed", Pdf("selection-embed"), [];
    "pdf-copy-selection-area", "PDF · Скопировать ссылку на область текста", "PDF · Copy text area link", Pdf("area"), [];
    "pdf-reveal-selection", "PDF · Перейти к выделенному тексту", "PDF · Reveal selected text", Pdf("reveal-selection"), [];
    "pdf-clear-selection", "PDF · Снять выделение текста", "PDF · Clear text selection", Pdf("clear-selection"), [];
    "pdf-previous-match", "PDF · Предыдущий результат поиска", "PDF · Previous search result", Pdf("prev-hit"), [];
    "pdf-next-match", "PDF · Следующий результат поиска", "PDF · Next search result", Pdf("next-hit"), [];
    "pdf-search-options", "PDF · Настройки поиска", "PDF · Search options", Pdf("search-options"), [];
    "pdf-match-case", "PDF · Учитывать регистр", "PDF · Match case", Pdf("match-case"), [];
    "pdf-whole-words", "PDF · Слово целиком", "PDF · Whole words", Pdf("whole-words"), [];
    "pdf-diacritics", "PDF · Учитывать диакритику", "PDF · Match diacritics", Pdf("diacritics"), [];
    "pdf-highlight-all", "PDF · Подсветка совпадений", "PDF · Highlight matches", Pdf("highlight-all"), [];
    "pdf-show-results", "PDF · Показать список совпадений", "PDF · Show search results", Pdf("show-results"), [];
    "pdf-hide-results", "PDF · Скрыть список совпадений", "PDF · Hide search results", Pdf("hide-results"), [];
    "pdf-results-previous", "PDF · Предыдущая страница списка совпадений", "PDF · Previous results page", Pdf("results-previous"), [];
    "pdf-results-next", "PDF · Следующая страница списка совпадений", "PDF · Next results page", Pdf("results-next"), [];
    "pdf-results-current", "PDF · Показать текущее совпадение в списке", "PDF · Show current match in results", Pdf("results-current"), [];
    "pdf-close-search", "PDF · Закрыть текстовый слой", "PDF · Close text layer", Pdf("close-find"), [];
    "find-in-note", "Найти в заметке", "Find in note", FindInNote(false), [];
    "replace-in-note", "Найти и заменить в заметке", "Replace in note", FindInNote(true), [];
    "reveal", "Показать в проводнике", "Show in system file manager", Reveal, [];
    "reveal-tree", "Показать текущий файл в дереве", "Reveal current file in explorer", RevealTree, [];
    "new-tab", "Новая вкладка", "New tab", NewTab, ["Ctrl+T"];
    "new", "Новая заметка", "New note", New, ["Ctrl+N"];
    "new-base", "Bases · Создать базу", "Create new base", NewBase, [];
    "insert-base", "Bases · Вставить новую базу", "Bases · Insert new base", InsertBase, [];
    "new-canvas", "Canvas · Создать холст", "New canvas", NewCanvas, [];
    "new-folder", "Создать папку", "New folder", NewFolder, [];
    "random-note", "Открыть случайную заметку", "Open random note", RandomNote, [];
    "unique-note", "Создать уникальную заметку", "Create unique note", UniqueNote, [];
    "daily-date", "Открыть ежедневную заметку по дате", "Open daily note by date", DailyDate, [];
    "today", "Открыть сегодняшнюю заметку", "Open today's daily note", Today, [];
    "previous-day", "Предыдущая ежедневная заметка", "Previous daily note", Nearby(false), [];
    "next-day", "Следующая ежедневная заметка", "Next daily note", Nearby(true), [];
    "templates", "Вставить шаблон", "Insert template", Templates, [];
    "heading-next", "Перейти к следующему заголовку", "Next heading", Section(HeadingNext), [];
    "heading-previous", "Перейти к предыдущему заголовку", "Previous heading", Section(HeadingPrevious), [];
    "heading-parent", "Перейти к родительскому заголовку", "Parent heading", Section(HeadingParent), [];
    "section-next", "Перейти к следующему разделу того же уровня", "Next sibling section", Section(NextSibling), [];
    "section-previous", "Перейти к предыдущему разделу того же уровня", "Previous sibling section", Section(PreviousSibling), [];
    "section-select", "Выделить раздел с подразделами", "Select section", Section(SelectSection), [];
    "section-select-body", "Выделить содержимое раздела без заголовка", "Select section without heading", Section(SelectSectionBody), [];
    "section-copy", "Копировать раздел с подразделами", "Copy section with subsections", CopySection, [];
    "rename-heading", "Переименовать заголовок и обновить ссылки в хранилище…", "Rename heading and update links in vault…", RenameHeadingAcrossNotes, [];
    "rename-heading-local", "Переименовать заголовок из буфера и обновить ссылки в заметке", "Rename heading from clipboard and update links in this note", RenameHeading(None), [];
    "section-copy-body", "Копировать содержимое раздела без заголовка", "Copy section without heading", CopySectionBody, [];
    "section-move-up", "Переместить раздел выше с подразделами", "Move section up", Section(SectionUp), [];
    "section-move-down", "Переместить раздел ниже с подразделами", "Move section down", Section(SectionDown), [];
    "section-promote", "Повысить уровень раздела с подразделами", "Promote section", Section(Promote), [];
    "section-demote", "Понизить уровень раздела с подразделами", "Demote section", Section(Demote), [];
    "heading-0", "Снять оформление заголовков", "Remove heading formatting", Lines(ClearHeading), [];
    "heading-1", "Заголовок 1", "Heading 1", Lines(H1), [];
    "heading-2", "Заголовок 2", "Heading 2", Lines(H2), [];
    "heading-3", "Заголовок 3", "Heading 3", Lines(H3), [];
    "heading-4", "Заголовок 4", "Heading 4", Lines(H4), [];
    "heading-5", "Заголовок 5", "Heading 5", Lines(H5), [];
    "heading-6", "Заголовок 6", "Heading 6", Lines(H6), [];
    "bullet-list", "Маркированный список", "Toggle bullet list", Lines(Bullet), [];
    "move-up", "Переместить строку или пункт списка вверх", "Move line or list item up", ReorderLines(Up), ["Alt+↑"];
    "move-down", "Переместить строку или пункт списка вниз", "Move line or list item down", ReorderLines(Down), ["Alt+↓"];
    "duplicate-line", "Дублировать строку или пункт списка", "Duplicate line or list item", ReorderLines(Duplicate), ["Ctrl+Shift+D"];
    "select-next-occurrence", "Выделить следующее вхождение", "Select next occurrence", Occurrence(OccurrenceNext), ["Ctrl+D"];
    "select-prev-occurrence", "Выделить предыдущее вхождение", "Select previous occurrence", Occurrence(OccurrencePrevious), [];
    "skip-occurrence", "Пропустить текущее вхождение", "Skip occurrence", Occurrence(OccurrenceSkip), [];
    "skip-prev-occurrence", "Пропустить текущее вхождение назад", "Skip occurrence backward", Occurrence(OccurrenceSkipPrevious), [];
    "select-all-occurrences", "Выделить все вхождения", "Select all occurrences", Occurrence(OccurrenceAll), ["Ctrl+Shift+L"];
    "match-bracket", "Перейти к парной скобке", "Go to matching bracket", Occurrence(MatchBracket), [];
    "expand-brackets", "Расширить выделение до скобок", "Expand selection to brackets", Occurrence(ExpandBrackets), [];
    "split-selection-lines", "Разбить выделение по строкам", "Split selection into lines", Occurrence(OccurrenceSplitLines), [];
    "cursor-line-starts", "Курсоры в начале выделенных фрагментов строк", "Add cursors at start of each selected line fragment", Occurrence(OccurrenceLineStarts), [];
    "cursor-line-ends", "Курсоры в конце выделенных фрагментов строк", "Add cursors at end of each selected line fragment", Occurrence(OccurrenceLineEnds), [];
    "reverse-selections", "Поменять направление выделений", "Reverse selection direction", Occurrence(OccurrenceReverseDirection), [];
    "keep-primary", "Оставить только основное выделение", "Keep only primary selection", Occurrence(OccurrencePrimary), [];
    "undo-selection", "Отменить изменение выделения", "Undo selection change", SelectionHistory(false), [];
    "redo-selection", "Повторить изменение выделения", "Redo selection change", SelectionHistory(true), [];
    "cursor-next", "Сделать следующий курсор основным", "Make next cursor primary", CycleCursor(true), [];
    "cursor-previous", "Сделать предыдущий курсор основным", "Make previous cursor primary", CycleCursor(false), [];
    "cursor-above", "Добавить курсор выше", "Add cursor above", CursorVertical(true), [];
    "cursor-below", "Добавить курсор ниже", "Add cursor below", CursorVertical(false), [];
    "select-line", "Выделить строки целиком", "Select entire lines", ReorderLines(SelectLines), [];
    "copy-selection", "Копировать выделение", "Copy selection", SelectionClipboard(false), [];
    "cut-selection", "Вырезать выделение", "Cut selection", SelectionClipboard(true), [];
    "copy-line", "Копировать строки целиком", "Copy entire lines", LineClipboard(false), [];
    "cut-line", "Вырезать строки целиком", "Cut entire lines", LineClipboard(true), [];
    "undo-link-only", "Отменить вставку ссылки только в этой заметке", "Undo link insertion in this note only", LocalLinkHistory(true), [];
    "redo-link-only", "Вернуть ссылку без создания ID в другой заметке", "Redo link without creating a block ID in the other note", LocalLinkHistory(false), [];
    "paste-lines", "Вставить строки выше", "Paste lines above", PasteLines, [];
    "indent-lines", "Увеличить отступ выбранных строк", "Indent selected lines", IndentLines(IndentMore), [];
    "outdent-lines", "Уменьшить отступ выбранных строк", "Outdent selected lines", IndentLines(IndentLess), [];
    "indent-to-spaces", "Преобразовать отступы в пробелы", "Convert indentation to spaces", IndentLines(ToSpaces), [];
    "indent-to-tabs", "Преобразовать отступы в табуляцию", "Convert indentation to tabs", IndentLines(ToTabs), [];
    "case-upper", "В верхний регистр", "Convert to uppercase", ChangeCase(CaseUpper), [];
    "case-lower", "В нижний регистр", "Convert to lowercase", ChangeCase(CaseLower), [];
    "case-capitalize", "Каждое слово с прописной буквы", "Capitalize each word", ChangeCase(CapitalizeWords), [];
    "case-invert", "Инвертировать регистр", "Invert case", ChangeCase(CaseInvert), [];
    "reverse-lines", "Обратить порядок выделенных строк", "Reverse selected lines", ReorderLines(ReverseLines), [];
    "join-lines", "Объединить строки", "Join lines", ReorderLines(JoinLines), [];
    "sort-lines-ascending", "Сортировать выделенные строки по возрастанию", "Sort selected lines ascending", ReorderLines(SortLinesAsc), [];
    "sort-lines-descending", "Сортировать выделенные строки по убыванию", "Sort selected lines descending", ReorderLines(SortLinesDesc), [];
    "unique-lines", "Удалить повторяющиеся строки в выделении", "Remove duplicate lines in selection", ReorderLines(UniqueLines), [];
    "delete-line", "Удалить выбранные строки", "Delete selected lines", ReorderLines(DeleteLines), [];
    "insert-line-above", "Вставить пустую строку выше", "Insert blank line above", ReorderLines(InsertAbove), [];
    "insert-line-below", "Вставить пустую строку ниже", "Insert blank line below", ReorderLines(InsertBelow), [];
    "raw-line-up", "Переместить только строки вверх", "Move lines up", ReorderLines(RawUp), [];
    "raw-line-down", "Переместить только строки вниз", "Move lines down", ReorderLines(RawDown), [];
    "raw-line-duplicate", "Дублировать только строки", "Duplicate lines", ReorderLines(RawDuplicate), [];
    "surround-round", "Круглые скобки ( )", "Surround with parentheses", Surround('('), [];
    "surround-square", "Квадратные скобки [ ]", "Surround with square brackets", Surround('['), [];
    "surround-braces", "Фигурные скобки { }", "Surround with braces", Surround('{'), [];
    "surround-double", "Двойные кавычки", "Surround with double quotes", Surround('"'), [];
    "surround-single", "Одинарные кавычки", "Surround with single quotes", Surround('\''), [];
    "surround-angle", "Кавычки «ёлочки»", "Surround with angle brackets", Surround('«'), [];
    "surround-backtick", "Обратные апострофы", "Surround with backticks", Surround('`'), [];
    "list-continue", "Перенести строку внутри пункта или цитаты", "Continue list item or quote on a new line", ListEdit(ListContinue), [];
    "list-enter", "Продолжить список или цитату", "Insert next list item", ListEdit(ListEnter), [];
    "list-backspace", "Убрать маркер перед курсором", "Remove marker before cursor", ListEdit(ListBackspace), [];
    "list-indent", "Увеличить отступ пункта с подпунктами", "Indent list item", ListEdit(ListIndent), [];
    "list-outdent", "Уменьшить отступ пункта с подпунктами", "Outdent list item", ListEdit(ListOutdent), [];
    "renumber-list", "Перенумеровать пункты списка", "Renumber list", ListEdit(Renumber), [];
    "numbered-list", "Нумерованный список", "Toggle numbered list", Lines(Numbered), [];
    "quote", "Цитата", "Toggle blockquote", Lines(Quote), [];
    "task-complete", "Отметить выбранные задачи выполненными", "Complete selected tasks", Tasks(CompleteTask), [];
    "task-reopen", "Вернуть выбранные задачи в работу", "Reopen selected tasks", Tasks(ReopenTask), [];
    "task-toggle-existing", "Переключить только существующие флажки", "Toggle existing checkboxes only", Tasks(ToggleTask), [];
    "task-next-open", "Перейти к следующей незавершённой задаче", "Go to next unfinished task", Tasks(NextOpen), [];
    "task-previous-open", "Перейти к предыдущей незавершённой задаче", "Go to previous unfinished task", Tasks(PreviousOpen), [];
    "task-next-done", "Перейти к следующей выполненной задаче", "Go to next completed task", Tasks(NextDone), [];
    "task-previous-done", "Перейти к предыдущей выполненной задаче", "Go to previous completed task", Tasks(PreviousDone), [];
    "task-select-done", "Выделить все отмеченные флажки заметки", "Select all checked boxes in note", Tasks(SelectDone), [];
    "task-next-custom", "Перейти к следующей задаче с особым статусом", "Go to next task with custom status", Tasks(NextCustom), [];
    "task-previous-custom", "Перейти к предыдущей задаче с особым статусом", "Go to previous task with custom status", Tasks(PreviousCustom), [];
    "task-select-custom", "Выделить все флажки с особым статусом", "Select all custom task markers", Tasks(SelectCustom), [];
    "task-select-statuses", "Выделить символы статуса задач в выбранных строках", "Select task status characters in selected lines", Tasks(SelectStatuses), [];
    "task-select-open", "Выделить все незавершённые флажки заметки", "Select all unchecked boxes in note", Tasks(SelectOpen), [];
    "task", "Создать задачу или переключить отметку", "Create or toggle task", Lines(Task), ["Ctrl+L"];
    "table-duplicate-row", "Таблица · Дублировать строки", "Table · Duplicate row", Table(DuplicateRow), [];
    "table-duplicate-column", "Таблица · Дублировать столбцы", "Table · Duplicate column", Table(DuplicateColumn), [];
    "table-sort-ascending", "Таблица · Сортировать по возрастанию", "Table · Sort ascending", Table(SortAscending), [];
    "table-sort-visible-ascending", "Таблица · По видимому тексту по возрастанию", "Table · Sort displayed values ascending", Table(SortVisibleAscending), [];
    "table-sort-visible-descending", "Таблица · По видимому тексту по убыванию", "Table · Sort displayed values descending", Table(SortVisibleDescending), [];
    "table-sort-descending", "Таблица · Сортировать по убыванию", "Table · Sort descending", Table(SortDescending), [];
    "table-select-row", "Таблица · Выделить строки", "Table · Select row", Cells(SelectRow), [];
    "table-select-column", "Таблица · Выделить столбцы", "Table · Select column", Cells(SelectColumn), [];
    "table-select-all", "Таблица · Выделить всю таблицу", "Table · Select all cells", Cells(SelectTable), [];
    "table-copy-row", "Таблица · Копировать строки как TSV", "Table · Copy rows as TSV", Cells(CopyRow), [];
    "table-copy-column", "Таблица · Копировать столбцы как TSV", "Table · Copy columns as TSV", Cells(CopyColumn), [];
    "table-copy-all", "Таблица · Копировать всю таблицу как TSV", "Table · Copy as TSV", Cells(CopyTable), [];
    "table-clear-row", "Таблица · Очистить строки данных", "Table · Clear row", Table(ClearRow), [];
    "table-clear-column", "Таблица · Очистить столбцы под заголовками", "Table · Clear column", Table(ClearColumn), [];
    "table-align-default", "Таблица · Сбросить выравнивание столбцов", "Table · Reset alignment", Table(AlignDefault), [];
    "table-copy-html", "Таблица · Копировать ячейки как HTML", "Table · Copy cells as HTML", Cells(CopyHtml), [];
    "table-copy-row-html", "Таблица · Копировать строки как HTML", "Table · Copy rows as HTML", Cells(CopyRowHtml), [];
    "table-copy-column-html", "Таблица · Копировать столбцы как HTML", "Table · Copy columns as HTML", Cells(CopyColumnHtml), [];
    "table-copy-all-html", "Таблица · Копировать всю таблицу как HTML", "Table · Copy table as HTML", Cells(CopyTableHtml), [];
    "table-copy-text", "Таблица · Копировать текст ячеек как TSV", "Table · Copy cell text as TSV", Cells(CopyText), [];
    "table-copy-row-text", "Таблица · Копировать текст строк как TSV", "Table · Copy row text as TSV", Cells(CopyRowText), [];
    "table-copy-column-text", "Таблица · Копировать текст столбцов как TSV", "Table · Copy column text as TSV", Cells(CopyColumnText), [];
    "table-copy-all-text", "Таблица · Копировать текст всей таблицы как TSV", "Table · Copy all table text as TSV", Cells(CopyTableText), [];
    "table-copy-cells", "Таблица · Копировать диапазон ячеек", "Table · Copy cell range", Cells(CopyRange), [];
    "table-fill-down", "Таблица · Заполнить вниз", "Table · Fill down", Table(FillDown), [];
    "table-fill-up", "Таблица · Заполнить вверх", "Table · Fill up", Table(FillUp), [];
    "table-fill-right", "Таблица · Заполнить вправо", "Table · Fill right", Table(FillRight), [];
    "table-fill-left", "Таблица · Заполнить влево", "Table · Fill left", Table(FillLeft), [];
    "table-cut-cells", "Таблица · Вырезать ячейки как TSV", "Table · Cut cells as TSV", Cells(CutRange), [];
    "table-replace-text", "Таблица · Заменить текст каждой ячейки", "Table · Replace text in each cell", Cells(ReplaceCellText), [];
    "table-prepend-text", "Таблица · Вставить текст в начало каждой ячейки", "Table · Prepend text to each cell", Cells(PrependCellText), [];
    "table-append-text", "Таблица · Вставить текст в конец каждой ячейки", "Table · Append text to each cell", Cells(AppendCellText), [];
    "table-clear-cells", "Таблица · Очистить диапазон ячеек", "Table · Clear cells", Cells(ClearContents), [];
    "table-paste-new", "Таблица · Вставить из буфера как таблицу TSV", "Table · Paste as new table", Cells(PasteTable), [];
    "table-convert-tsv", "Таблица · Преобразовать выделенные строки TSV", "Table · Convert TSV to table", Cells(ConvertTable), [];
    "table-repeat-cells", "Таблица · Заполнить из буфера", "Table · Fill from clipboard", Cells(RepeatBlock), [];
    "table-paste-transposed", "Таблица · Вставить с транспонированием", "Table · Paste transposed", Cells(PasteTransposed), [];
    "table-paste-cells", "Таблица · Вставить диапазон ячеек", "Table · Paste cells", Cells(PasteBlock), [];
    "table-insert", "Вставить таблицу", "Insert table", Table(InsertTable), [];
    "table-transpose", "Таблица · Поменять строки и столбцы местами", "Table · Transpose table", Table(Transpose), [];
    "table-delete", "Таблица · Удалить таблицу", "Table · Delete table", Table(DeleteTable), [];
    "table-size", "Вставить таблицу заданного размера…", "Choose table size", Cells(ChooseSize), [];
    "table-next-down", "Таблица · Перейти ниже или добавить строку", "Table · Move down or add row", Table(NextCellDown), [];
    "table-cell-break", "Таблица · Перенос внутри ячейки", "Table · Insert line break in cell", Table(CellBreak), [];
    "table-append-row", "Таблица · Добавить строку в конец", "Table · Append row", Table(APPEND_ROW), [];
    "table-append-column", "Таблица · Добавить столбец в конец", "Table · Append column", Table(APPEND_COLUMN), [];
    "table-row-above", "Таблица · Вставить строку выше", "Table · Insert row above", Table(RowAbove), [];
    "table-row-below", "Таблица · Вставить строку ниже", "Table · Insert row below", Table(RowBelow), [];
    "table-row-up", "Таблица · Переместить строки вверх", "Table · Move row up", Table(RowUp), [];
    "table-row-down", "Таблица · Переместить строки вниз", "Table · Move row down", Table(RowDown), [];
    "table-remove-row", "Таблица · Удалить строки", "Table · Delete row", Table(RemoveRow), [];
    "table-column-before", "Таблица · Вставить столбец слева", "Table · Insert column before", Table(ColumnBefore), [];
    "table-column-after", "Таблица · Вставить столбец справа", "Table · Insert column after", Table(ColumnAfter), [];
    "table-column-left", "Таблица · Переместить столбцы влево", "Table · Move column left", Table(ColumnLeft), [];
    "table-column-right", "Таблица · Переместить столбцы вправо", "Table · Move column right", Table(ColumnRight), [];
    "table-remove-column", "Таблица · Удалить столбцы", "Table · Delete column", Table(RemoveColumn), [];
    "table-align-left", "Таблица · Выровнять столбцы по левому краю", "Table · Align left", Table(AlignLeft), [];
    "table-align-center", "Таблица · Выровнять столбцы по центру", "Table · Align center", Table(AlignCenter), [];
    "table-align-right", "Таблица · Выровнять столбцы по правому краю", "Table · Align right", Table(AlignRight), [];
    "bold", "Полужирный текст", "Toggle bold", Format(Strong), ["Ctrl+B"];
    "italic", "Курсив", "Toggle italics", Format(Emphasis), ["Ctrl+I"];
    "strike", "Зачёркнутый текст", "Toggle strikethrough", Format(Strike), [];
    "toggle-comment", "Добавить или убрать комментарий %%", "Toggle comment", ToggleComment, ["Ctrl+/"];
    "copy-code-block", "Копировать код без разметки", "Copy code without Markdown", CopyCodeBlock, [];
    "select-code-block", "Выделить блок кода целиком", "Select entire code block", SelectCodeBlock, [];
    "code-language", "Изменить язык блока кода", "Set code block language", CodeLanguage, [];
    "insert-inline-math", "Вставить строчную формулу", "Insert inline math", InsertMath(false), [];
    "insert-display-math", "Вставить блок формулы", "Insert math block", InsertMath(true), [];
    "insert-base-block", "Bases · Вставить блок базы в заметку", "Bases · Insert inline base block", InsertBaseBlock, [];
    "insert-query", "Вставить блок поиска", "Insert search query block", InsertQuery, [];
    "insert-toc", "Вставить или обновить оглавление", "Insert or update table of contents", InsertToc, [];
    "insert-mermaid", "Вставить диаграмму Mermaid", "Insert Mermaid diagram", InsertMermaid, [];
    "toggle-code-block", "Добавить или убрать блок кода", "Toggle code block", ToggleFence, [];
    "inline-code", "Строчный код", "Toggle inline code", Format(Code), [];
    "highlight", "Выделить текст цветом", "Toggle highlight", Format(Highlight), [];
    "insert-horizontal-rule", "Вставить горизонтальную черту", "Insert horizontal rule", ReorderLines(InsertRule), [];
    "insert-callout", "Вставить выноску (Callout)", "Insert callout", InsertCallout, [];
    "callout-select", "Выноска · Выбрать маркер для ввода своего типа", "Callout · Select type marker", Callout("select"), [];
    "callout-expanded", "Выноска · Развернуть по умолчанию", "Callout · Expand by default", Callout("+"), [];
    "callout-collapsed", "Выноска · Свернуть по умолчанию", "Callout · Collapse by default", Callout("-"), [];
    "callout-fixed", "Выноска · Убрать сворачивание", "Callout · Disable folding", Callout(""), [];
    "callout-note", "Выноска · Заметка (note)", "Callout · Note", Callout("note"), [];
    "callout-abstract", "Выноска · Краткое содержание (abstract)", "Callout · Abstract", Callout("abstract"), [];
    "callout-info", "Выноска · Информация (info)", "Callout · Info", Callout("info"), [];
    "callout-todo", "Выноска · Задача (todo)", "Callout · To-do", Callout("todo"), [];
    "callout-tip", "Выноска · Совет (tip)", "Callout · Tip", Callout("tip"), [];
    "callout-success", "Выноска · Успех (success)", "Callout · Success", Callout("success"), [];
    "callout-question", "Выноска · Вопрос (question)", "Callout · Question", Callout("question"), [];
    "callout-warning", "Выноска · Предупреждение (warning)", "Callout · Warning", Callout("warning"), [];
    "callout-failure", "Выноска · Неудача (failure)", "Callout · Failure", Callout("failure"), [];
    "callout-danger", "Выноска · Опасность (danger)", "Callout · Danger", Callout("danger"), [];
    "callout-bug", "Выноска · Ошибка (bug)", "Callout · Bug", Callout("bug"), [];
    "callout-example", "Выноска · Пример (example)", "Callout · Example", Callout("example"), [];
    "callout-quote", "Выноска · Цитата (quote)", "Callout · Quote", Callout("quote"), [];
    "date", "Вставить текущую дату", "Insert current date", Clock(false), [];
    "time", "Вставить текущее время", "Insert current time", Clock(true), [];
    "clear-recent-documents", "Очистить недавние документы", "Clear recent files", ClearRecent, [];
    "quick", "Быстрый переход", "Quick switcher", Quick, ["Ctrl+O"];
    "search", "Поиск", "Search vault", Search, ["Ctrl+Shift+F"];
    "graph", "Открыть граф", "Open graph view", Graph(false), ["Ctrl+G"];
    "local-graph", "Локальный граф", "Open local graph", Graph(true), [];
    "local-graph-window", "Локальный граф в новом окне", "Open local graph in new window", LocalGraphWindow, [];
    "collapse-reading", "Заметка · Свернуть всё", "Fold all", FoldAll(true), [];
    "expand-reading", "Заметка · Развернуть всё", "Unfold all", FoldAll(false), [];
    "fold-branch", "Свернуть ветки под курсорами", "Fold branches at cursors", FoldBranch(true), [];
    "unfold-branch", "Развернуть ветки под курсорами", "Unfold branches at cursors", FoldBranch(false), [];
    "fold-more", "Свернуть блок под курсором", "Fold more", FoldCursor(true), [];
    "fold-less", "Развернуть блок под курсором", "Fold less", FoldCursor(false), [];
    "toggle-fold", "Свернуть или развернуть блок под курсором", "Toggle fold", ToggleFold, [];
    "fold-level-1", "Свернуть блоки на уровне вложенности 1", "Fold level 1", FoldLevel(1), [];
    "fold-level-2", "Свернуть блоки на уровне вложенности 2", "Fold level 2", FoldLevel(2), [];
    "fold-level-3", "Свернуть блоки на уровне вложенности 3", "Fold level 3", FoldLevel(3), [];
    "fold-level-4", "Свернуть блоки на уровне вложенности 4", "Fold level 4", FoldLevel(4), [];
    "fold-level-5", "Свернуть блоки на уровне вложенности 5", "Fold level 5", FoldLevel(5), [];
    "fold-level-6", "Свернуть блоки на уровне вложенности 6", "Fold level 6", FoldLevel(6), [];
    "refresh-reading", "Обновить режим чтения", "Refresh reading view", RefreshReading, [];
    "read", "Чтение / правка", "Toggle reading view", Read, ["Ctrl+E"];
    "save", "Сохранить", "Save", Save, ["Ctrl+S"];
    "move-current-note", "Переместить текущую заметку в папку…", "Move current note to folder…", MoveCurrent, [];
    "rename", "Переименовать или переместить", "Rename", Rename, ["F2"];
    "composition-log", "Журнал компоновки заметок", "Note composer history", CompositionLog, [];
    "move-log", "Журнал переименования", "Move history", MoveLog, [];
    "undo-move", "Отменить последнее переименование", "Undo move", UndoMove, [];
    "ask-links", "Спрашивать об обновлении ссылок", "Ask before updating links", AskLinks, [];
    "extract", "Извлечь выделение в заметку…", "Extract selection into note…", Compose(true), [];
    "merge-note", "Объединить текущую заметку с другой…", "Merge note…", Compose(false), [];
    "pair","Синхронизация · Сравнить две папки…", "Sync · Compare two folders…",Pair,[];
    "publish","Опубликовать изменения…", "Publish",Publish,[];
    "export-note","Экспорт в PDF, HTML и печать…", "Export to PDF or HTML and print…",ExportNote,[];
    "record-recover","Диктофон · Восстановить прерванную запись", "Audio recorder · Recover interrupted recording",RecoverRecording,[];
    "record-start","Диктофон · Начать запись", "Start recording",StartRecording,[];
    "record-pause","Диктофон · Приостановить запись", "Audio recorder · Pause recording",PauseRecording(true),[];
    "record-resume","Диктофон · Продолжить запись", "Audio recorder · Resume recording",PauseRecording(false),[];
    "record-stop","Диктофон · Остановить и вставить запись", "Stop recording",StopRecording,[];
    "record-cancel","Диктофон · Отменить запись", "Cancel recording",CancelRecording,[];
    "audio-copy-time","Скопировать ссылку на текущий момент аудиозаписи", "Copy link to current audio position",CopyAudioTime,[];
    "audio-pause","Пауза или продолжение воспроизведения", "Pause or resume audio",PausePlayback,[];
    "audio-stop","Остановить воспроизведение", "Stop audio",StopPlayback,[];
    "review-mcp-edit", "MCP · Проверить правку из буфера обмена…", "MCP · Review edit from clipboard…", ReviewProposal, [];
    "import-web-clip", "Вставить веб-вырезку из буфера обмена…", "Import web clip", ImportClip, [];
    "web-viewer", "Открыть веб-страницу…", "Web viewer", Web, [];
    "slides", "Начать презентацию", "Start presentation", Slides, [];
    "undo-composition", "Отменить последнюю компоновку заметок", "Undo last note composition", UndoComposition, [];
    "duplicate", "Создать дубликат", "Duplicate note", Duplicate, [];
    "history", "История версий", "Version history", History, [];
    "backlinks", "Обратные ссылки", "Backlinks", Backlinks, [];
    "linked-backlinks", "Открыть обратные ссылки для текущей заметки", "Open backlinks for current note", LinkedBacklinks, [];
    "document-backlinks", "Показать или скрыть обратные ссылки в документе", "Toggle backlinks in document", DocumentBacklinks, [];
    "outgoing", "Исходящие ссылки", "Outgoing links", Outgoing, [];
    "unlinked", "Упоминания без ссылки", "Unlinked mentions", Unlinked, [];
    "tags", "Показать теги", "Tags", Tags, [];
    "visit-footnote", "Перейти от ссылки к сноске или обратно", "Go to footnote", VisitFootnote, [];
    "insert-footnote", "Вставить сноску в конце заметки", "Insert footnote", InsertFootnote(false), [];
    "define-footnote", "Добавить недостающее определение сноски", "Add missing footnote definition", DefineFootnote, [];
    "select-footnote-labels", "Выделить метку сноски во всех ссылках и определении", "Select footnote label in all references and definition", FootnoteLabels, [];
    "rename-footnote", "Переименовать сноску по метке из буфера обмена", "Rename footnote using clipboard label", RenameFootnote(None), [];
    "footnote-to-inline", "Преобразовать сноску во встроенную", "Convert footnote to inline", ConvertFootnote(true), [];
    "footnote-to-end", "Перенести встроенную сноску в конец заметки", "Move inline footnote to end of note", ConvertFootnote(false), [];
    "inline-footnote", "Вставить встроенную сноску", "Insert inline footnote", InsertFootnote(true), [];
    "footnotes", "Показать сноски", "Footnotes", Footnotes, [];
    "outline", "Показать структуру заметки", "Outline", Outline, [];
    "properties", "Показать свойства заметки", "Properties", Properties, [];
    "all-properties", "Показать все свойства хранилища", "All properties", AllProperties, [];
    "note-properties", "Список свойств заметки", "Show note properties", NoteProperties, [];
    "add-property", "Добавить свойство", "Add property", AddProperty, [];
    "trash", "Корзина · восстановить", "Trash · Restore", Trash, [];
    "drafts", "Черновики хранилища", "Drafts", Drafts, [];
    "delete", "Удалить текущую заметку…", "Delete", Delete, [];
    "close", "Закрыть вкладку", "Close tab", Close, ["Ctrl+W"];
    "reopen", "Открыть закрытую вкладку", "Reopen closed tab", Reopen, ["Ctrl+Shift+T"];
    "close-others", "Закрыть другие вкладки", "Close other tabs", CloseOthers, [];
    "close-window", "Закрыть окно", "Close window", CloseWindow, ["Ctrl+Shift+W"];
    "back", "Назад", "Go back", GoBack, ["Alt+←","Ctrl+Alt+←"];
    "forward", "Вперёд", "Go forward", GoForward, ["Alt+→","Ctrl+Alt+→"];
    "files-pane", "Проводник · Показать файлы", "File explorer · Show files", FilesPane, [];
    "toggle-ribbon", "Показать или скрыть ленту", "Toggle ribbon", ToggleRibbon, [];
    "focus-ribbon", "Перейти к кнопкам ленты", "Focus ribbon", FocusRibbon, [];
    "left", "Панель навигации", "Toggle left sidebar", ToggleLeft, [];
    "left-next", "Панель навигации · Следующая вкладка", "Next left sidebar tab", CycleLeft(true), [];
    "left-previous", "Панель навигации · Предыдущая вкладка", "Previous left sidebar tab", CycleLeft(false), [];
    "right-next", "Панель заметки · Следующая вкладка", "Next right sidebar tab", CycleRight(true), [];
    "right-previous", "Панель заметки · Предыдущая вкладка", "Previous right sidebar tab", CycleRight(false), [];
    "right", "Панель заметки", "Toggle right sidebar", ToggleRight, [];
    "store", "CheKakStore ↗", "CheKakStore ↗", Store, [];
}
impl Command {
    pub fn keys(self, p: &Workspace) -> Vec<&str> {
        match p.hotkeys.get(self.id) {
            Some(keys) => keys.iter().map(String::as_str).collect(),
            None => self.defaults.to_vec(),
        }
    }
    pub fn title_in(self, language: vault::UiLanguage) -> &'static str {
        language.text(self.title, self.english)
    }
    pub fn label(self, p: &Workspace, language: vault::UiLanguage) -> String {
        self.view_label(p, language, CommandView::default())
    }
    pub(crate) fn view_title(self, language: vault::UiLanguage, view: CommandView) -> &'static str {
        view.title(self.id, language)
            .unwrap_or_else(|| self.title_in(language))
    }
    pub(crate) fn view_label(
        self,
        p: &Workspace,
        language: vault::UiLanguage,
        view: CommandView,
    ) -> String {
        let title = self.view_title(language, view);
        let keys = self.keys(p);
        if keys.is_empty() {
            title.into()
        } else {
            format!("{}   {}", title, display_keys(&keys))
        }
    }
    pub fn bind(self, p: &mut Workspace, change: Change) -> vault::Result<()> {
        let mut keys: Vec<String> = self.keys(p).into_iter().map(str::to_owned).collect();
        // Removing one assignment must remain possible while another still conflicts.
        let removing = matches!(change, Change::Remove(_));
        change.apply(&mut keys, self.defaults)?;
        for k in keys.iter().filter(|_| !removing) {
            if package_owners(p, k).next().is_some() {
                return Err(format!("Сочетание занято пакетом команд · {k}"));
            }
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
    Package(String),
    Layout(String),
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Transfer {
    pub source: Binding,
    pub target: Binding,
    pub chord: String,
    pub owner: String,
    pub source_token: String,
    pub target_token: String,
}

impl Binding {
    pub(super) fn identity(&self) -> (&'static str, &str) {
        match self {
            Self::Command(c) => ("command", c.id),
            Self::Package(id) => ("extension", id),
            Self::Layout(name) => ("layout", name),
        }
    }

    pub(crate) fn editable(&self, p: &Workspace) -> bool {
        !matches!(self, Self::Layout(_)) || p.workspaces
    }

    pub(super) fn token(&self, p: &Workspace, keys: &[&str], custom: bool) -> Option<String> {
        use serde_json::json;
        let (kind, id) = self.identity();
        let defaults = match self {
            Self::Command(c) => c.defaults,
            _ => &[][..],
        };
        let row = if let Self::Package(key) = self {
            let Cmd::Extension(_, command) = crate::extensions::command(p, key)? else {
                return None;
            };
            json!([kind, id, keys, custom, defaults, command])
        } else if !self.editable(p) {
            json!([kind, id, keys, custom, defaults, "disabledLayout"])
        } else {
            json!([kind, id, keys, custom, defaults])
        };
        Some(crate::mcp_session::digest_hex(&row.to_string()))
    }

    fn edit_workspace(
        &self,
        p: &mut Workspace,
        layouts: &vault::Layouts,
        change: Change,
    ) -> vault::Result<()> {
        match self {
            Self::Command(cmd) => {
                let removing = matches!(change, Change::Remove(_));
                cmd.bind(p, change)?;
                if removing {
                    return Ok(());
                }
                for key in cmd.keys(p) {
                    if let Some(name) = layout_owner(layouts, key) {
                        return Err(format!("{key} уже назначено раскладке «{name}»"));
                    }
                }
                Ok(())
            }
            Self::Package(id) => bind_package(p, id, change, layouts),
            Self::Layout(_) => Err("Раскладки сохраняются отдельно".into()),
        }
    }
}

// Match both portable bindings and the symbols shown by the current OS.
// Query is lowercased by the caller once for all rows.
pub(super) const SHORTCUT_CATEGORIES: [&str; 6] = [
    "all",
    "assigned",
    "custom",
    "unassigned",
    "conflicts",
    "disabled",
];

impl Binding {
    pub(crate) fn module(&self, p: &Workspace) -> Option<crate::command_modules::Owner> {
        match self {
            Self::Command(cmd) => cmd.action().owner_module(p),
            Self::Layout(_) => Some(crate::command_modules::Owner::Builtin(
                vault::editor_import::Module::Workspaces,
            )),
            Self::Package(_) => None,
        }
    }
}

pub(super) fn shortcut_in_scope(
    disabled: bool,
    category: &str,
    chord: Option<&str>,
    keys: &[&str],
    custom: bool,
    conflicts: &std::collections::BTreeSet<&str>,
) -> bool {
    if chord.is_some_and(|key| !key.is_empty() && !keys.contains(&key)) {
        return false;
    }
    match category {
        "disabled" => disabled,
        "assigned" => !keys.is_empty(),
        "unassigned" => keys.is_empty(),
        "custom" => custom,
        "conflicts" => keys.iter().any(|key| conflicts.contains(key)),
        "all" => true,
        _ => false,
    }
}

fn layout_title(name: &str, language: vault::UiLanguage) -> String {
    format!(
        "{} «{name}»",
        language.text("Раскладка · Открыть", "Open workspace")
    )
}

pub(super) fn shortcut_matches(
    workspace: &Workspace,
    binding: &Binding,
    title: &str,
    keys: &[&str],
    language: vault::UiLanguage,
    query: &str,
) -> bool {
    let query = if let Some(scoped) = query.strip_prefix("module:") {
        let (id, rest) = scoped
            .split_once(char::is_whitespace)
            .unwrap_or((scoped, ""));
        if !binding
            .module(workspace)
            .is_some_and(|m| m.setting().eq_ignore_ascii_case(id))
        {
            return false;
        }
        rest.trim()
    } else {
        query
    };
    query.is_empty()
        || title.to_lowercase().contains(query)
        || match binding {
            Binding::Command(cmd) => {
                cmd.id.to_lowercase().contains(query)
                    || import::matches_source(cmd.id, query, false)
                    || cmd
                        .title_in(language.other())
                        .to_lowercase()
                        .contains(query)
            }
            Binding::Layout(name) => {
                layout_title(name, language.other())
                    .to_lowercase()
                    .contains(query)
                    || format!("Workspaces {name}").to_lowercase().contains(query)
                    || format!("Рабочие пространства {name}")
                        .to_lowercase()
                        .contains(query)
            }
            Binding::Package(name) => name.to_lowercase().contains(query),
        }
        || keys.iter().any(|key| key.to_lowercase().contains(query))
        || display_keys(keys).to_lowercase().contains(query)
        || keys.join(" ").to_lowercase().contains(query)
}

pub(super) fn shortcut_rows<'a>(
    layouts: &'a vault::Layouts,
    p: &'a Workspace,
    language: vault::UiLanguage,
) -> impl Iterator<Item = (Binding, String, Vec<&'a str>, bool)> + 'a {
    let commands = COMMANDS.iter().map(move |&cmd| {
        (
            Binding::Command(cmd),
            cmd.title_in(language).to_owned(),
            cmd.keys(p),
            p.hotkeys.contains_key(cmd.id),
        )
    });
    let named = layouts
        .named
        .keys()
        // Disabled workspaces still own their saved shortcuts. Keep those
        // rows discoverable by chord, including conflicts with enabled modules.
        .filter(move |name| {
            p.workspaces
                || layouts
                    .shortcuts
                    .get(*name)
                    .is_some_and(|keys| !keys.is_empty())
        })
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
                layout_title(name, language),
                keys,
                layouts.shortcuts.contains_key(name),
            )
        });
    let packages = p.extensions.iter().flat_map(move |pack| {
        pack.package.commands.iter().map(move |cmd| {
            let id = crate::extensions::command_id(&pack.package.id, cmd);
            let keys = p.hotkeys.get(&id);
            let title = format!("{} · {}", pack.package.name, cmd.name);
            (
                Binding::Package(id),
                title,
                keys.into_iter().flatten().map(String::as_str).collect(),
                keys.is_some(),
            )
        })
    });
    commands.chain(named).chain(packages)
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
        let key = keys::event(&k.key, m)?;
        if matches!(key.as_str(), "Ctrl+Q" | "Ctrl+H" | "Ctrl+M") {
            return None;
        }
        return Some(key);
    }
    keys::event(&k.key, k.modifiers)
}

// Non-printable gestures such as Command+Enter and Command+click
// do not go through the configurable keyboard chord parser.
pub(crate) fn primary(m: gpui::Modifiers) -> bool {
    m.control || (cfg!(target_os = "macos") && m.platform)
}

pub(crate) fn close_view(k: &Keystroke) -> bool {
    chord(k).as_deref() == Some("Ctrl+W")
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

pub(crate) fn link_inserted(lang: vault::UiLanguage, file: &str) -> String {
    let hint = display_chord(lang.text(
        "Ctrl+Z отменяет вставку ссылки",
        "Ctrl+Z undoes link insertion",
    ));
    format!("{file} · {hint}")
}

pub(crate) fn display_keys(keys: &[impl AsRef<str>]) -> String {
    keys.iter()
        .map(|key| display_chord(key.as_ref()))
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(super) fn russian_letter(ch: char) -> Option<char> {
    let lower = ch.to_lowercase().next()?;
    let i = "йцукенгшщзфывапролдячсмить"
        .chars()
        .position(|v| v == lower)?;
    let letter = b"qwertyuiopasdfghjklzxcvbnm"[i] as char;
    Some(if ch.is_uppercase() {
        letter.to_ascii_uppercase()
    } else {
        letter
    })
}

pub(super) fn named_chord(name: &str, m: gpui::Modifiers) -> Option<String> {
    if m.platform || m.function {
        return None;
    }
    let raw = name.to_lowercase();
    let function = raw
        .strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n));
    let arrow = matches!(raw.as_str(), "left" | "right" | "up" | "down");
    if !(function || m.control || m.alt)
        || (m.control
            && m.alt
            && !arrow
            && !function
            && !matches!(raw.as_str(), "pageup" | "pagedown"))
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
        "period" | "." | "ю" => ".".into(),
        "semicolon" | ";" | "ж" => ";".into(),
        "quote" | "apostrophe" | "'" | "э" => "'".into(),
        "backquote" | "grave" | "\x60" | "ё" => "\x60".into(),
        "bracketleft" | "[" | "х" => "[".into(),
        "bracketright" | "]" | "ъ" => "]".into(),
        "backslash" | "\\" => "\\".into(),
        "minus" | "-" => "-".into(),
        "equal" | "equals" | "=" => "=".into(),
        "pageup" => "PageUp".into(),
        "pagedown" => "PageDown".into(),
        _ if function => raw.to_ascii_uppercase(),
        _ => {
            let ch = raw.chars().next()?;
            if raw.chars().count() != 1 {
                return None;
            }
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_uppercase().to_string()
            } else {
                russian_letter(ch)?.to_ascii_uppercase().to_string()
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
pub(super) fn parse_chord(text: &str) -> Option<String> {
    let mut m = gpui::Modifiers::default();
    let mut parts = text.split('+');
    let key = parts.next_back()?;
    for part in parts {
        match part {
            "Ctrl" => m.control = true,
            "Alt" => m.alt = true,
            "Shift" => m.shift = true,
            _ => return None,
        }
    }
    let raw = match key {
        "←" => "left",
        "→" => "right",
        "↑" => "up",
        "↓" => "down",
        _ => key,
    };
    if raw.starts_with("F0") {
        return None;
    }
    named_chord(raw, m).filter(|s| s == text)
}

// Count each owner once, including assignments hidden by module or search filters.
pub(super) fn conflicts<'a>(
    p: &'a Workspace,
    layouts: &'a vault::Layouts,
) -> std::collections::BTreeSet<&'a str> {
    let mut last = std::collections::BTreeMap::new();
    let mut conflicts = std::collections::BTreeSet::new();
    let commands = COMMANDS.iter().map(|c| c.keys(p));
    let packages = p
        .hotkeys
        .iter()
        .filter(|(id, _)| id.starts_with("package:"))
        .map(|(_, keys)| keys.iter().map(String::as_str).collect::<Vec<_>>());
    let named = layouts
        .shortcuts
        .values()
        .map(|keys| keys.iter().map(String::as_str).collect::<Vec<_>>());
    for (owner, keys) in commands.chain(packages).chain(named).enumerate() {
        for key in keys {
            if last.insert(key, owner).is_some_and(|prev| prev != owner) {
                conflicts.insert(key);
            }
        }
    }
    conflicts
}

// Count all owners even when the settings list is filtered or the
// workspaces module is disabled. Assignments survive module toggles.
pub(super) fn usage(p: &Workspace, layouts: &vault::Layouts, key: &str) -> &'static str {
    if parse_chord(key).is_none() {
        return "unsupported";
    }
    if reserved(key) {
        return "reserved";
    }
    let commands = COMMANDS.iter().filter(|cmd| cmd.matches(p, key)).count();
    let named = layouts
        .shortcuts
        .values()
        .filter(|keys| keys.iter().any(|k| k == key))
        .count();
    match commands + named + package_owners(p, key).count() {
        0 => "free",
        1 if named == 1 && !p.workspaces => "disabledLayout",
        1 if commands == 1
            && COMMANDS
                .iter()
                .any(|c| c.matches(p, key) && c.action().disabled_module(p).is_some()) =>
        {
            "disabledModule"
        }
        1 => "assigned",
        _ => "conflict",
    }
}

fn package_owners<'a>(p: &'a Workspace, key: &'a str) -> impl Iterator<Item = &'a str> {
    p.hotkeys.iter().filter_map(move |(id, keys)| {
        (id.starts_with("package:") && keys.iter().any(|s| s == key)).then_some(id.as_str())
    })
}

fn bind_package(
    p: &mut Workspace,
    id: &str,
    change: Change,
    layouts: &vault::Layouts,
) -> vault::Result<()> {
    crate::extensions::command(p, id).ok_or("Пакет недоступен")?;
    let mut keys = p.hotkeys.get(id).cloned().unwrap_or_default();
    let removing = matches!(change, Change::Remove(_));
    change.apply(&mut keys, &[])?;
    for key in keys.iter().filter(|_| !removing) {
        if layout_owner(layouts, key).is_some()
            || COMMANDS.iter().any(|c| c.matches(p, key))
            || package_owners(p, key).any(|owner| owner != id)
        {
            return Err(format!("Сочетание уже назначено · {key}"));
        }
    }
    if keys.is_empty() {
        p.hotkeys.remove(id);
    } else {
        p.hotkeys.insert(id.to_owned(), keys);
    }
    Ok(())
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
    let mut packs = package_owners(p, key);
    if let Some(first) = found.next() {
        return (found.next().is_none() && packs.next().is_none()).then(|| first.action());
    }
    let id = packs.next()?;
    if packs.next().is_some() {
        return None;
    }
    let command = crate::extensions::command(p, id)?;
    match &command {
        Cmd::Extension(pack, _)
            if p.extensions
                .iter()
                .any(|e| e.enabled && e.package.id == *pack) =>
        {
            Some(command)
        }
        _ => None,
    }
}
// Distinguish exact labels and shortcuts, initial letters and ordered subsequences.
// Keep the original command order on ties.
pub(super) fn match_score(label: &str, query: &str) -> Option<(u8, usize, usize)> {
    if query.is_empty() {
        return Some((0, 0, 0));
    }
    let lower = label.to_lowercase().replace('ё', "е");
    let title = lower.split("   ").next()?;
    if title == query
        || lower
            .split_once("   ")
            .is_some_and(|(_, keys)| keys.split(" · ").any(|k| k == query))
    {
        return Some((0, 0, 0));
    }
    score_normalized(title, &lower, query)
}

/// Both strings and the query must already be lowercased with ё folded to е.
/// Unlike a command label, a heading may contain literal runs of spaces.
pub(super) fn score_normalized(
    title: &str,
    lower: &str,
    query: &str,
) -> Option<(u8, usize, usize)> {
    if title == query || query.is_empty() {
        return Some((0, 0, 0));
    }
    let len = title.chars().count();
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
    rows.iter().position(|(_, cmd)| same_row(cmd, selected))
}

pub(crate) fn same_row(cmd: &Cmd, selected: &Cmd) -> bool {
    match (cmd, selected) {
        (Cmd::LoadLayout(a), Cmd::LoadLayout(b)) => a == b,
        (Cmd::Extension(a, x), Cmd::Extension(b, y)) => a == b && x == y,
        _ => Command::lookup(selected).is_some_and(|id| Command::lookup(cmd) == Some(id)),
    }
}

pub(super) fn ranked(
    p: &Workspace,
    layouts: &vault::Layouts,
    language: vault::UiLanguage,
    query: &str,
    enabled: impl Fn(&Cmd) -> bool,
) -> Vec<(String, Cmd)> {
    palette_rows(
        p,
        language,
        layouts,
        false,
        CommandView::default(),
        query,
        enabled,
    )
}

/// Legacy layouts can be listed without writing a command ID to disk.
pub(crate) fn layout_command_id(layouts: &vault::Layouts, name: &str) -> String {
    use sha2::{Digest, Sha256};
    layouts.command_ids.get(name).cloned().unwrap_or_else(|| {
        let suffix: String = Sha256::digest(name.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        format!("workspace:{suffix}")
    })
}

pub(super) fn palette_rows(
    p: &Workspace,
    language: vault::UiLanguage,
    layouts: &vault::Layouts,
    include_layouts: bool,
    view: CommandView,
    query: &str,
    enabled: impl Fn(&Cmd) -> bool,
) -> Vec<(String, Cmd)> {
    let mut filter = CommandQuery::parse(query);
    filter.resolve_conflicts(p, layouts);
    let query = filter.normalized();
    let rank = |key: &str, label: &mut String, fallback: u8| {
        let priority = command_priority(p, key, fallback);
        if priority.0 == 0 {
            label.insert_str(0, "★  ");
        }
        priority
    };
    let mut rows = COMMANDS
        .iter()
        .filter_map(|c| {
            let cmd = c.action();
            if !filter.accepts_module(|| cmd.owner_module(p)) || !enabled(&cmd) {
                return None;
            }
            let mut label = c.view_label(p, language, view);
            let score = filter.score(*c, p, language, view, &query, &label)?;
            let rank = rank(c.id, &mut label, 2);
            Some(((score, rank), label, cmd))
        })
        .collect::<Vec<_>>();
    for pack in p
        .extensions
        .iter()
        .filter(|e| e.enabled && filter.accepts_module(|| None))
    {
        for command in &pack.package.commands {
            let id = crate::extensions::command_id(&pack.package.id, command);
            let keys = p.hotkeys.get(&id);
            if !filter.accepts(
                p,
                Some(&id),
                keys.map(Vec::as_slice).unwrap_or_default(),
                keys.is_some(),
            ) {
                continue;
            }
            let mut label = format!("{} · {}", pack.package.name, command.name);
            if let Some(keys) = keys {
                label.push_str("   ");
                label.push_str(&display_keys(keys));
            }
            if let Some(score) = match_score(&label, &query)
                .into_iter()
                .chain(keys.and_then(|k| match_score(&k.join(" · "), &query)))
                .min()
            {
                let cmd = Cmd::Extension(pack.package.id.clone(), Box::new(command.clone()));
                if enabled(&cmd) {
                    let priority = rank(&id, &mut label, 3);
                    rows.push(((score, priority), label, cmd));
                }
            }
        }
    }
    if p.workspaces
        && include_layouts
        && filter.accepts_module(|| {
            Some(crate::command_modules::Owner::Builtin(
                vault::editor_import::Module::Workspaces,
            ))
        })
    {
        for name in layouts.named.keys() {
            let keys = layouts.shortcuts.get(name);
            let fallback = (filter.has_id() && !layouts.command_ids.contains_key(name))
                .then(|| layout_command_id(layouts, name));
            let id = layouts.command_ids.get(name).or(fallback.as_ref());
            if !filter.accepts(
                p,
                id.map(String::as_str),
                keys.map(Vec::as_slice).unwrap_or_default(),
                keys.is_some(),
            ) {
                continue;
            }
            let mut label = layout_title(name, language);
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
                match_score(&layout_title(name, language.other()), &query),
                match_score(&format!("Workspaces {name}"), &query),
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
        palette_rows(
            &self.workspace,
            self.appearance.language,
            &self.layouts,
            true,
            self.command_view(),
            query,
            |c| self.enabled(c),
        )
    }
    pub(crate) fn command_pin_state(&self, cmd: &Cmd) -> Option<bool> {
        self.v.name()?;
        let package;
        let key = match cmd {
            Cmd::Extension(id, command) if self.package_builtin(id, command).is_some() => {
                package = crate::extensions::command_id(id, command);
                Some(package.as_str())
            }
            Cmd::LoadLayout(name) if self.can_switch_layout(name) => {
                self.layouts.command_ids.get(name).map(String::as_str)
            }
            _ => Some(Command::lookup(cmd)?.id),
        };
        Some(key.is_some_and(|id| self.workspace.pinned_commands.iter().any(|k| k == id)))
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
            Cmd::Extension(id, command) if self.package_builtin(id, command).is_some() => {
                crate::extensions::command_id(id, command)
            }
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
        if let Cmd::Extension(id, command) = c {
            if self.package_builtin(id, command).is_some() {
                self.remember_id(&crate::extensions::command_id(id, command));
            }
            return;
        }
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
                && package_owners(&self.workspace, key).next().is_none()
                && !COMMANDS.iter().any(|c| c.matches(&self.workspace, key)))
            .then(|| Cmd::LoadLayout(name.clone()));
        }
        resolve(&self.workspace, key).filter(|c| self.module_available(c))
    }

    // A transfer must fit into one revision-checked settings file.
    pub(super) fn shortcut_transfer(&self, target: &Binding, chord: &str) -> Option<Transfer> {
        if !target.editable(&self.workspace)
            || usage(&self.workspace, &self.layouts, chord) != "assigned"
        {
            return None;
        }
        let mut source = None;
        let mut destination = None;
        for (binding, title, keys, custom) in
            shortcut_rows(&self.layouts, &self.workspace, self.appearance.language)
        {
            if &binding == target {
                if keys.contains(&chord) {
                    return None;
                }
                destination = binding.token(&self.workspace, &keys, custom);
            } else if keys.contains(&chord) {
                if source.is_some()
                    || matches!(binding, Binding::Layout(_)) != matches!(target, Binding::Layout(_))
                {
                    return None;
                }
                let token = binding.token(&self.workspace, &keys, custom)?;
                source = Some((binding, title, token));
            }
        }
        let (source, owner, source_token) = source?;
        Some(Transfer {
            source,
            target: target.clone(),
            chord: chord.into(),
            owner,
            source_token,
            target_token: destination?,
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
            (
                source @ (Binding::Command(_) | Binding::Package(_)),
                target @ (Binding::Command(_) | Binding::Package(_)),
            ) => {
                let mut next = self.workspace.clone();
                source.edit_workspace(
                    &mut next,
                    &self.layouts,
                    Change::Remove(plan.chord.clone()),
                )?;
                target.edit_workspace(&mut next, &self.layouts, Change::Add(plan.chord.clone()))?;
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
        self.refresh_palette_pins(cx);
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
            Binding::Package(id) => {
                let mut next = self.workspace.clone();
                bind_package(&mut next, &id, change, &self.layouts)?;
                self.v.save_workspace(&self.workspace, &next)?;
                self.workspace = next;
                self.refresh_palette_pins(cx);
                cx.notify();
                return Ok(());
            }
            Binding::Layout(name) => name,
        };
        if !self.workspace.workspaces || !self.layouts.named.contains_key(&name) {
            return Err("Раскладка недоступна".into());
        }
        if let Change::Add(key) = &change {
            if package_owners(&self.workspace, key).next().is_some() {
                return Err(format!("Сочетание занято пакетом команд · {key}"));
            }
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
        self.refresh_palette_pins(cx);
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
        Binding::Command(command).edit_workspace(&mut next, &self.layouts, change)?;
        self.v.save_workspace(&self.workspace, &next)?;
        self.workspace = next;
        self.refresh_palette_pins(cx);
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
            ranked(
                p,
                &vault::Layouts::default(),
                vault::UiLanguage::Ru,
                q,
                |_| true,
            )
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
        assert!(
            ranked(
                &p,
                &vault::Layouts::default(),
                vault::UiLanguage::Ru,
                "шаблон",
                |c| !matches!(c, Cmd::Templates)
            )
            .is_empty()
        );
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
        quick.bind(&mut p, Remove("Ctrl+O".into())).unwrap();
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
