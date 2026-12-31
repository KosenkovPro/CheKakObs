//! Module switches independent of transient tab, focus and editor state.
use super::*;
use vault::editor_import::Module;
use vault::{UiLanguage, Workspace};

pub(crate) fn module_title(module: Module, lang: UiLanguage) -> &'static str {
    match module {
        Module::Files => lang.text("Файловый менеджер", "File explorer"),
        Module::Search => lang.text("Поиск", "Search"),
        Module::Quick => lang.text("Быстрый переход", "Quick switcher"),
        Module::Graph => lang.text("Граф", "Graph view"),
        Module::Backlinks => lang.text("Обратные ссылки", "Backlinks"),
        Module::Canvas => "Canvas",
        Module::Outgoing => lang.text("Исходящие ссылки", "Outgoing links"),
        Module::Tags => lang.text("Теги", "Tags"),
        Module::Properties => lang.text("Свойства", "Properties view"),
        Module::Preview => lang.text("Предпросмотр", "Page preview"),
        Module::Daily => lang.text("Ежедневные заметки", "Daily notes"),
        Module::Templates => lang.text("Шаблоны", "Templates"),
        Module::Composer => lang.text("Компоновщик заметок", "Note composer"),
        Module::Palette => lang.text("Палитра команд", "Command palette"),
        Module::Slash => lang.text("Команды через косую черту", "Slash commands"),
        Module::Bookmarks => lang.text("Закладки", "Bookmarks"),
        Module::Unique => lang.text("Уникальная заметка", "Unique note creator"),
        Module::Random => lang.text("Случайная заметка", "Random note"),
        Module::Outline => lang.text("Структура", "Outline"),
        Module::Words => lang.text("Статистика текста", "Word count"),
        Module::Slides => lang.text("Презентации", "Slides"),
        Module::Recorder => lang.text("Диктофон", "Audio recorder"),
        Module::Workspaces => lang.text("Рабочие пространства", "Workspaces"),
        Module::Recovery => lang.text("Восстановление файлов", "File recovery"),
        Module::Web => lang.text("Веб-просмотр", "Web viewer"),
        Module::Footnotes => lang.text("Сноски", "Footnotes"),
        Module::Bases => "Bases",
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Owner {
    Builtin(Module),
    Pair,
    Publish,
}

impl Owner {
    pub fn setting(self) -> &'static str {
        match self {
            Self::Builtin(module) => module.setting(),
            Self::Pair => "pairing",
            Self::Publish => "publish",
        }
    }

    pub fn title(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Builtin(module) => module_title(module, lang),
            Self::Pair => lang.text("Синхронизация", "Sync"),
            Self::Publish => lang.text("Публикация", "Publish"),
        }
    }

    pub fn active(self, p: &Workspace) -> bool {
        match self {
            Self::Builtin(module) => module.current(p),
            Self::Pair => p.pairing,
            Self::Publish => p.publish,
        }
    }
}

impl Cmd {
    // When multiple modules are required, show the first missing switch.
    pub(crate) fn owner_module(&self, p: &Workspace) -> Option<Owner> {
        use Module::*;
        let module = match self {
            Cmd::MarkSearch | Cmd::VisitMark(vault::Bookmark::Search { .. })
                if p.bookmarks_enabled =>
            {
                Search
            }
            Cmd::VisitMark(vault::Bookmark::Folder(_)) if p.bookmarks_enabled => Files,
            Cmd::Bookmarks
            | Cmd::Bookmark
            | Cmd::MarkTabs
            | Cmd::MarkSelection
            | Cmd::NewMarkGroup
            | Cmd::ManageMark(_)
            | Cmd::MarkFile(_)
            | Cmd::MarkCursor(_)
            | Cmd::MarkSearch
            | Cmd::ToggleMark(_)
            | Cmd::VisitMark(_) => Bookmarks,
            Cmd::RandomNote => Random,
            Cmd::UniqueNote => Unique,
            Cmd::Today | Cmd::DailyDate | Cmd::PrepareDaily(..) | Cmd::Nearby(_) => Daily,
            Cmd::Clock(_) | Cmd::Templates | Cmd::InsertTemplate(..) => Templates,
            Cmd::Pair => return Some(Owner::Pair),
            Cmd::Publish => return Some(Owner::Publish),
            Cmd::Slides => Slides,
            Cmd::Palette => Palette,
            Cmd::RenameHeadingAcrossNotes
            | Cmd::Compose(_)
            | Cmd::CompositionLog
            | Cmd::UndoComposition => Composer,
            Cmd::Tags => Tags,
            Cmd::Footnotes => Footnotes,
            Cmd::Outline => Outline,
            Cmd::Properties
            | Cmd::AllProperties
            | Cmd::Property(..)
            | Cmd::CheckProperty(..)
            | Cmd::AddProperty
            | Cmd::AddPanelProperty(_)
            | Cmd::NoteProperties
            | Cmd::AddInlineProperty => Properties,
            Cmd::NewBase | Cmd::InsertBase | Cmd::InsertBaseBlock => Bases,
            Cmd::NewCanvas => Canvas,
            Cmd::Backlinks
            | Cmd::LinkedBacklinks
            | Cmd::WindowLinked(..)
            | Cmd::DockLinked(..)
            | Cmd::SelectLinked(_)
            | Cmd::CloseLinked(_)
            | Cmd::DocumentBacklinks
            | Cmd::DocumentMention(_, _)
            | Cmd::Unlinked
            | Cmd::Mention(_) => Backlinks,
            Cmd::Outgoing
            | Cmd::Suggest(_)
            | Cmd::LinkPage(_)
            | Cmd::LinkDetails(..)
            | Cmd::LinkSource(..) => Outgoing,
            Cmd::PinLinks if p.outgoing => Outgoing,
            Cmd::PinLinks => Backlinks,
            Cmd::PinPanel(kind) => match kind {
                RightTab::Properties => Properties,
                RightTab::Outline => Outline,
                RightTab::Backlinks | RightTab::Mentions => Backlinks,
                RightTab::Outgoing => Outgoing,
                RightTab::Tags => Tags,
                RightTab::Footnotes => Footnotes,
                RightTab::History => Recovery,
            },
            Cmd::History
            | Cmd::HistoryEdge(_)
            | Cmd::ReloadHistory
            | Cmd::HistoryArchive(_)
            | Cmd::HistoryPeriod
            | Cmd::PreviewExpiry
            | Cmd::RecoverExpiry(_)
            | Cmd::ApplyExpiry(_) => Recovery,
            Cmd::FilesPane
            | Cmd::RevealTree
            | Cmd::SelectTreeFiles
            | Cmd::CopyTreePaths
            | Cmd::CopyTreeLinks
            | Cmd::MoveTreeFiles => Files,
            Cmd::CursorTag(_)
            | Cmd::SearchProperty(_)
            | Cmd::SearchTag(..)
            | Cmd::Search
            | Cmd::SearchPane
            | Cmd::SearchPanel(_)
            | Cmd::Case
            | Cmd::Clear => Search,
            Cmd::Quick => Quick,
            Cmd::Layouts | Cmd::SaveLayout | Cmd::LoadLayout(_) | Cmd::RemoveLayout(_) => {
                Workspaces
            }
            Cmd::Graph(_) | Cmd::LocalGraphWindow | Cmd::ResumeGraph | Cmd::GraphControl(_) => {
                Graph
            }
            Cmd::StartRecording | Cmd::PauseRecording(_) | Cmd::RecoverRecording => Recorder,
            Cmd::Web | Cmd::WebTab(_) | Cmd::WebOp(_) => Web,
            // Finishing a recording, recovering drafts, and editing Markdown
            // footnotes must stay possible independently of optional panels.
            _ => return None,
        };
        Some(Owner::Builtin(module))
    }
    pub(crate) fn disabled_module(&self, p: &Workspace) -> Option<Owner> {
        self.owner_module(p).filter(|m| !m.active(p))
    }
}

impl settings::Setting {
    pub(super) fn module_setting(&self) -> Option<&'static str> {
        self.owner().map(Owner::setting)
    }
    pub(super) fn owner(&self) -> Option<Owner> {
        use settings::Setting::*;
        let module = match self {
            FilesView => Module::Files,
            VaultSearch => Module::Search,
            QuickSwitcher => Module::Quick,
            GraphView => Module::Graph,
            BackLinks => Module::Backlinks,
            Canvas => Module::Canvas,
            OutgoingLinks => Module::Outgoing,
            Tags => Module::Tags,
            Properties => Module::Properties,
            PagePreview => Module::Preview,
            Daily => Module::Daily,
            Templates => Module::Templates,
            Composer => Module::Composer,
            Palette => Module::Palette,
            Slash => Module::Slash,
            Bookmarks => Module::Bookmarks,
            UniqueNote => Module::Unique,
            RandomNote => Module::Random,
            Outline => Module::Outline,
            Words => Module::Words,
            Slides => Module::Slides,
            Recorder => Module::Recorder,
            Workspaces => Module::Workspaces,
            Recovery => Module::Recovery,
            Web => Module::Web,
            Footnotes => Module::Footnotes,
            Bases => Module::Bases,

            Pair => return Some(Owner::Pair),
            Publish => return Some(Owner::Publish),
            _ => return None,
        };
        Some(Owner::Builtin(module))
    }
}

pub(super) fn counts(desk: &Desk) -> std::collections::BTreeMap<&'static str, usize> {
    let mut counts = std::collections::BTreeMap::new();
    if desk.v.name().is_none() {
        return counts;
    }
    for command in hotkeys::COMMANDS {
        if let Some(owner) = command.action().owner_module(&desk.workspace) {
            *counts.entry(owner.setting()).or_default() += 1;
        }
    }
    if desk.workspace.workspaces && !desk.layouts.named.is_empty() {
        *counts.entry("workspaces").or_default() += desk.layouts.named.len();
    }
    counts
}
