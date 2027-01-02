use super::FragmentUri::{LocalBlock, LocalSection, ObsidianBlock, ObsidianSection};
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

// Keep the stable on-disk ID independent of the localized title.
use crate::navigation::LinkOpen::{
    Below as NewBelow, Beside as NewTab, Current as Here, Split as NewSplit, Window as NewWindow,
};

const ZOOM_OUT: i8 = -1;

macro_rules! bind_actions {
    ($($id:literal, $cmd:ident $(($arg:tt))?;)*) => {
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
include!("command_catalog.rs");

pub(crate) fn reveal_title(language: vault::UiLanguage) -> &'static str {
    language.text(REVEAL_TITLE.0, REVEAL_TITLE.1)
}

impl Command {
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
    pub(crate) fn modules(&self, p: &Workspace) -> [Option<crate::command_modules::Owner>; 2] {
        match self {
            Self::Command(cmd) => cmd.action().modules(p),
            _ => [self.module(p), None],
        }
    }
    pub(crate) fn module(&self, p: &Workspace) -> Option<crate::command_modules::Owner> {
        match self {
            Self::Command(cmd) => cmd.action().owner_module(p),
            Self::Layout(_) => Some(crate::command_modules::Owner::Builtin(
                vault::editor_import::Module::Workspaces,
            )),
            Self::Package(key) => crate::extensions::command(p, key)?.owner_module(p),
        }
    }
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
            .modules(workspace)
            .into_iter()
            .flatten()
            .any(|m| m.matches_key(id))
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
        || matches_localized_chord(keys, query)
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
        if mac_control_only(&key) {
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

pub(crate) const SAVE_MENTIONS: &str = "Ctrl+Shift+S";

pub(crate) fn save_mentions(k: &Keystroke) -> bool {
    k.modifiers.shift && primary(k.modifiers) && chord(k).as_deref() == Some(SAVE_MENTIONS)
}

pub(crate) fn history_redo(k: &Keystroke) -> Option<bool> {
    match chord(k).as_deref() {
        Some("Ctrl+Z") => Some(false),
        Some("Ctrl+Y" | "Ctrl+Shift+Z") => Some(true),
        _ => None,
    }
}

pub(crate) fn close_view(k: &Keystroke) -> bool {
    chord(k).as_deref() == Some("Ctrl+W")
}

pub(crate) fn link_inserted(lang: vault::UiLanguage, file: &str) -> String {
    let hint = display_chord(lang.text(
        "Ctrl+Z отменяет вставку ссылки",
        "Ctrl+Z undoes link insertion",
    ));
    format!("{file} · {hint}")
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
        "comma" | "," => ",".into(),
        "slash" | "/" => "/".into(),
        "period" | "." => ".".into(),
        "semicolon" | ";" => ";".into(),
        "quote" | "apostrophe" | "'" => "'".into(),
        "backquote" | "grave" | "\x60" => "\x60".into(),
        "bracketleft" | "[" => "[".into(),
        "bracketright" | "]" => "]".into(),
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
                russian_key(ch)?.to_ascii_uppercase().to_string()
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
// Secondary windows never load layouts. Their bindings still reserve keys,
// including when the workspaces module is temporarily disabled.
pub(crate) fn resolve_window(p: &Workspace, layouts: &vault::Layouts, key: &str) -> Option<Cmd> {
    if layout_owner(layouts, key).is_some() {
        return None;
    }
    resolve(p, key)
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
    // Match word initials independently: a greedy subsequence can consume
    // the next initial inside the preceding word (e.g. ВтД in Вставить текущую дату).
    let mut initials = wanted.clone();
    for word in title.split(|c: char| !c.is_alphanumeric()) {
        if let Some(first) = word.chars().next()
            && initials.peek() == Some(&first)
        {
            initials.next();
            if initials.peek().is_none() {
                return Some((3, len, 0));
            }
        }
    }
    for (i, c) in title.chars().enumerate() {
        if wanted.peek() == Some(&c) {
            if let Some(last) = prev {
                gaps += i - last - 1
            }
            prev = Some(i);
            wanted.next();
            if wanted.peek().is_none() {
                return Some((4, len, gaps));
            }
        }
    }
    None
}

pub(super) fn pin_key(k: &Keystroke) -> bool {
    k.key == "enter" && primary(k.modifiers) && !k.modifiers.alt && !k.modifiers.shift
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
            if !cmd
                .modules(p)
                .into_iter()
                .any(|owner| filter.accepts_module(|| owner))
                || !enabled(&cmd)
            {
                return None;
            }
            let mut label = c.view_label(p, language, view);
            let score = filter.score(*c, p, language, view, &query, &label)?;
            let rank = rank(c.id, &mut label, 2);
            Some(((score, rank), label, cmd))
        })
        .collect::<Vec<_>>();
    for pack in p.extensions.iter().filter(|e| e.enabled) {
        for command in &pack.package.commands {
            if !filter.accepts_module(|| crate::command_modules::package_module(&command.action)) {
                continue;
            }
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
    pub(crate) fn shortcut_free(&self, key: &str) -> bool {
        usage(&self.workspace, &self.layouts, key) == "free"
    }

    pub(super) fn resolve_shortcut(&self, key: &str) -> Option<Cmd> {
        if let Some(name) = layout_owner(&self.layouts, key) {
            return (self.workspace.workspaces
                && !reserved(key)
                && self.layouts.named.contains_key(name)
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
    fn read_only_shortcut_lookup_includes_free_keys_and_scopes_conflicts() {
        assert_eq!(lookup_chord("Ctrl+З"), "Ctrl+P");
        assert!(matches_localized_chord(&["Ctrl+P"], "ctrl+з"));
        assert!(!matches_localized_chord(&["Ctrl+P"], "з"));
        assert_eq!(lookup_chord("alt+Б"), "Alt+,");
        assert_eq!(lookup_chord("CTRL+shift+pageDown"), "Ctrl+Shift+PageDown");
        assert_eq!(lookup_chord(&display_chord("Ctrl+Q")), "Ctrl+Q");
        assert_eq!(lookup_chord("⌃З"), "⌃З");
        if cfg!(target_os = "macos") {
            assert_eq!(lookup_chord("⌘З"), "Ctrl+P");
        }
        let conflicts = std::collections::BTreeSet::from(["Ctrl+P"]);
        assert!(!shortcut_in_scope(
            false,
            "conflicts",
            Some("Alt+,"),
            &["Ctrl+P", "Alt+,"],
            true,
            &conflicts
        ));
        assert!(parse_chord("Ctrl+З").is_none());
    }

    #[test]
    fn command_filter_matches_physical_keys_after_layout_switch() {
        let p = Workspace::default();
        for (query, chord) in [
            ("Ctrl+З", "Ctrl+P"),
            ("Ctrl+Б", "Ctrl+,"),
            ("Alt+Ё", "Alt+\x60"),
        ] {
            let filter = CommandQuery::parse(&format!("key:{query}"));
            assert!(filter.accepts(&p, None, &[chord], false));
            assert!(!filter.accepts(&p, None, &["Ctrl+O"], false));
        }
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
