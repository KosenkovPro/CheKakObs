use super::*;
use serde::{Deserialize, de::DeserializeOwned};
mod snippet_watch;
mod themes;
pub use snippet_watch::SnippetWatch;
pub use themes::ThemeCatalog;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    #[serde(skip_serializing_if = "UiLanguage::is_default")]
    pub language: UiLanguage,
    pub light: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pdf_adapt_theme: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub system_theme: bool,
    #[serde(skip_serializing_if = "crate::theme_colors::Colors::is_empty")]
    pub theme_colors: crate::theme_colors::Colors,
    #[serde(skip_serializing_if = "ThemeCatalog::is_empty")]
    pub themes: ThemeCatalog,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub css_snippets: Option<crate::theme_colors::snippets::Snippets>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub accent: String,
    pub font: u8,
    /// Legacy profiles always saved 16. Distinguish an explicit 16 px from
    /// the default so a manual choice survives switching themes.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub font_fixed: bool,
    /// Optional note line height as a percentage of the current font size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_height_percent: Option<u16>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub font_wheel: bool,
    pub mono: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub interface_font: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text_font: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub code_font: String,
    /// Imported preference order for interface, note text and code respectively.
    #[serde(skip_serializing_if = "empty_font_orders")]
    pub font_orders: [Vec<String>; 3],
    pub ribbon: bool,
    pub status: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_main_window_title: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interface_zoom_percent: Option<u16>,
}
fn empty_font_orders(orders: &[Vec<String>; 3]) -> bool {
    orders.iter().all(Vec::is_empty)
}

impl Appearance {
    pub const INTERFACE_ZOOM: std::ops::RangeInclusive<u16> = 80..=150;

    pub fn interface_zoom(&self) -> u16 {
        self.interface_zoom_percent.unwrap_or(100)
    }

    pub fn zoom_step(&self, step: i8) -> u16 {
        let range = Self::INTERFACE_ZOOM;
        match step {
            0 => 100,
            1.. => (self.interface_zoom() + 5).min(*range.end()),
            _ => self.interface_zoom().saturating_sub(5).max(*range.start()),
        }
    }

    pub const LINE_HEIGHT: std::ops::RangeInclusive<u16> = 120..=220;

    pub fn manual_font(&self) -> Option<u8> {
        (self.font_fixed || self.font != 16).then_some(self.font)
    }

    pub fn note_font(&self) -> u8 {
        self.manual_font()
            .or_else(|| {
                if self.light {
                    self.theme_colors.light_tasks.text_size()
                } else {
                    self.theme_colors.dark_tasks.text_size()
                }
            })
            .unwrap_or(16)
    }

    pub fn set_note_font(&mut self, size: Option<u8>) {
        self.font = size.unwrap_or(16).clamp(10, 32);
        self.font_fixed = size == Some(16);
    }

    pub fn note_line_height(&self) -> Option<f32> {
        self.line_height_percent
            .map(|percent| f32::from(percent) / 100.)
            .or_else(|| {
                self.theme_colors
                    .tasks(self.light)
                    .line_height(self.note_font())
            })
    }

    pub fn valid_font_order(order: &[String]) -> bool {
        order.len() <= 32
            && order.iter().map(String::len).sum::<usize>() <= 4096
            && order.iter().all(|name| {
                !name.trim().is_empty()
                    && name.len() <= 256
                    && !name.chars().any(|c| {
                        c.is_control()
                            || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                    })
            })
    }

    fn validate_fonts(&self) -> Result<()> {
        self.validate_themes()?;
        if !Self::INTERFACE_ZOOM.contains(&self.interface_zoom()) {
            return Err("Масштаб интерфейса вне диапазона".into());
        }
        if self
            .line_height_percent
            .is_some_and(|n| !Self::LINE_HEIGHT.contains(&n))
        {
            return Err("Межстрочный интервал вне диапазона".into());
        }
        if !(10..=32).contains(&self.font) {
            return Err("Размер текста вне диапазона".into());
        }
        if !self
            .font_orders
            .iter()
            .all(|order| Self::valid_font_order(order))
        {
            return Err("Недопустимый список шрифтов".into());
        }
        Ok(())
    }

    /// The OS can change the displayed tone without changing any saved preference.
    pub fn persisted(&self) -> Self {
        let mut saved = self.clone();
        if saved.system_theme {
            saved.light = false;
        }
        saved
    }
}
/// Application chrome only. Journal formats and vault content have their own locale.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum UiLanguage {
    #[default]
    Ru,
    En,
}

impl UiLanguage {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn key(self) -> &'static str {
        self.text("ru", "en")
    }

    pub fn text<'a>(self, ru: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::Ru => ru,
            Self::En => en,
        }
    }

    pub fn other(self) -> Self {
        match self {
            Self::Ru => Self::En,
            Self::En => Self::Ru,
        }
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            language: UiLanguage::default(),
            light: false,
            pdf_adapt_theme: false,
            system_theme: false,
            theme_colors: Default::default(),
            themes: Default::default(),
            css_snippets: None,
            accent: String::new(),
            font: 16,
            font_fixed: false,
            line_height_percent: None,
            font_wheel: false,
            mono: false,
            interface_font: String::new(),
            text_font: String::new(),
            code_font: String::new(),
            font_orders: Default::default(),
            ribbon: true,
            status: true,
            hide_main_window_title: false,
            interface_zoom_percent: None,
        }
    }
}
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PropertyDisplay {
    #[default]
    Visible,
    Hidden,
    Source,
}
impl PropertyDisplay {
    fn is_visible(&self) -> bool {
        *self == Self::Visible
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::Hidden => "hidden",
            Self::Source => "source",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DefaultView {
    #[default]
    Inherit,
    Edit,
    Read,
}

impl DefaultView {
    pub fn key(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Edit => "edit",
            Self::Read => "read",
        }
    }

    pub fn reading(self, inherited: bool) -> bool {
        match self {
            Self::Inherit => inherited,
            Self::Edit => false,
            Self::Read => true,
        }
    }

    fn inherited(&self) -> bool {
        *self == Self::Inherit
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Workspace {
    pub canvas_options: CanvasOptions,
    /// Optional local binding for migrated vault= links. Never inferred from a URI.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub uri_vault_id: String,
    pub canvas_folder: String,
    pub attachment_folder: String,
    pub new_note_folder: String,
    pub retention: crate::Retention,
    /// Separate consent bound to the exact period. Old profiles stay manual.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_retention: Option<crate::Retention>,
    #[serde(skip_serializing_if = "crate::SnapshotInterval::every_save")]
    pub snapshot_interval: crate::SnapshotInterval,
    pub search: SearchPreferences,
    pub links: LinkFormat,
    pub journal: Journal,
    pub recovery_enabled: bool,
    pub files_enabled: bool,
    pub search_enabled: bool,
    pub outgoing: bool,
    pub backlinks: bool,
    pub document_backlinks: bool,
    pub quick_switcher: bool,
    pub quick_existing_only: bool,
    pub quick_attachments: bool,
    pub workspaces: bool,
    pub graph: bool,
    pub composer: bool,
    pub slides: bool,
    pub web: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub web_folder: String,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub clip_rules: std::collections::BTreeMap<String, web::ClipRule>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub web_domains: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<crate::extensions::Installed>,
    pub recorder: bool,
    #[serde(default, skip_serializing_if = "crate::RecordingFormat::is_wav")]
    pub recording_format: crate::RecordingFormat,
    pub publish: bool,
    pub pairing: bool,
    #[serde(skip_serializing_if = "crate::pair::Selection::is_empty")]
    pub pair_selection: crate::pair::Selection,
    pub extract_replacement: Replacement,
    pub slash: bool,
    pub palette: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ribbon_order: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left_tab_order: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub right_tab_order: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub swapped_sidebars: bool,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub navigation_inspectors: BTreeSet<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sync_scroll: bool,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub ribbon_hidden: BTreeSet<String>,
    pub pinned_commands: Vec<String>,
    pub recent_commands: Vec<String>,
    pub hotkeys: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "DefaultView::inherited")]
    pub default_view: DefaultView,
    pub live: bool,
    pub numbers: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_guides: Option<bool>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub show_whitespace: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_margin: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_past_end: Option<bool>,
    pub wrap: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub strict_line_breaks: bool,
    pub indent: u8,
    pub hard_tabs: bool,
    pub auto_close: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_pair_markdown: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_convert_html: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smart_lists: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vim_mode: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fold_heading: Option<bool>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub spellcheck: bool,
    #[serde(skip_serializing_if = "crate::SpellingLanguages::is_default")]
    pub spelling_languages: crate::SpellingLanguages,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fold_indent: Option<bool>,
    pub auto_surround: bool,
    pub readable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_width: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inline_title: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tree_order: Option<crate::TreeOrder>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub follow_active_file: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub show_other_files: bool,
    pub header: bool,
    pub bases: bool,
    pub canvas: bool,
    pub words: bool,
    pub tags: bool,
    pub outline: bool,
    pub bookmarks_enabled: bool,
    pub page_preview: bool,
    pub preview_ctrl: bool,
    pub footnotes: bool,
    pub properties: bool,
    #[serde(skip_serializing_if = "PropertyDisplay::is_visible")]
    pub property_display: PropertyDisplay,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub property_types: std::collections::BTreeMap<String, (String, crate::properties::Format)>,
    pub bookmarks: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub targets: BTreeSet<Bookmark>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mark_order: Vec<MarkRow>,
}
impl Default for Workspace {
    fn default() -> Self {
        Self {
            retention: Default::default(),
            auto_retention: None,
            snapshot_interval: Default::default(),
            journal: Journal::default(),
            search: SearchPreferences::default(),
            links: Default::default(),
            recovery_enabled: true,
            files_enabled: true,
            search_enabled: true,
            outgoing: true,
            backlinks: true,
            document_backlinks: false,
            quick_switcher: true,
            quick_existing_only: false,
            quick_attachments: true,
            workspaces: true,
            graph: true,
            composer: true,
            slides: true,
            web: true,
            web_folder: String::new(),
            clip_rules: Default::default(),
            web_domains: String::new(),
            extensions: Vec::new(),
            recorder: true,
            recording_format: Default::default(),
            publish: true,
            pairing: true,
            pair_selection: Default::default(),
            extract_replacement: Replacement::Link,
            slash: true,
            palette: true,
            ribbon_order: vec![],
            left_tab_order: vec![],
            swapped_sidebars: false,
            navigation_inspectors: Default::default(),
            right_tab_order: vec![],
            sync_scroll: false,
            ribbon_hidden: BTreeSet::new(),
            pinned_commands: vec![],
            recent_commands: vec![],
            hotkeys: Default::default(),
            default_view: DefaultView::Inherit,
            live: true,
            numbers: false,
            indent_guides: None,
            show_whitespace: false,
            cursor_margin: None,
            scroll_past_end: None,
            wrap: true,
            strict_line_breaks: false,
            indent: 4,
            hard_tabs: false,
            auto_close: true,
            auto_pair_markdown: None,
            auto_convert_html: None,
            smart_lists: None,
            vim_mode: false,
            fold_heading: None,
            spellcheck: false,
            spelling_languages: Default::default(),
            fold_indent: None,
            auto_surround: true,
            readable: true,
            line_width: None,
            inline_title: None,
            tree_order: None,
            follow_active_file: false,
            show_other_files: false,
            header: true,
            bases: true,
            canvas: true,
            canvas_options: Default::default(),
            uri_vault_id: String::new(),
            canvas_folder: String::new(),
            attachment_folder: "/".into(),
            new_note_folder: "/".into(),
            words: true,
            tags: true,
            outline: true,
            bookmarks_enabled: true,
            page_preview: true,
            preview_ctrl: false,
            footnotes: true,
            properties: true,
            property_display: PropertyDisplay::Visible,
            property_types: Default::default(),
            bookmarks: Default::default(),
            targets: Default::default(),
            mark_order: Vec::new(),
        }
    }
}
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct CanvasOptions {
    pub dots: bool,
    pub snap: bool,
    pub spacing: i32,
    pub objects: bool,
    pub vertical_wheel: bool,
    pub ctrl_drag: bool,
    pub titles: bool,
}
impl Default for CanvasOptions {
    fn default() -> Self {
        Self {
            dots: true,
            snap: false,
            spacing: 24,
            objects: false,
            vertical_wheel: true,
            ctrl_drag: true,
            titles: true,
        }
    }
}
impl CanvasOptions {
    fn validate(self) -> Result<()> {
        if matches!(self.spacing, 12 | 24 | 48) {
            Ok(())
        } else {
            Err("Недопустимый шаг сетки холста".into())
        }
    }
    pub fn align(self, value: i32) -> i32 {
        if self.snap && self.spacing > 0 {
            ((value as f64 / self.spacing as f64).round() * self.spacing as f64) as i32
        } else {
            value
        }
    }
    pub fn pitch(self, scale: f32) -> f32 {
        if self.snap {
            self.spacing as f32 * scale * 2f32.powf((-scale.log2()).ceil().max(0.))
        } else {
            self.spacing as f32 * 2f32.powf(scale.log2().rem_euclid(1.))
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Destination {
    Note,
    Attachment,
    Canvas,
    Web,
}

impl Destination {
    pub const ALL: [Self; 4] = [Self::Note, Self::Attachment, Self::Canvas, Self::Web];

    pub fn key(self) -> &'static str {
        match self {
            Self::Note => "newNoteFolder",
            Self::Attachment => "attachmentFolder",
            Self::Canvas => "canvasFolder",
            Self::Web => "webFolder",
        }
    }

    pub fn path(self, workspace: &Workspace) -> &str {
        match self {
            Self::Note => &workspace.new_note_folder,
            Self::Attachment => &workspace.attachment_folder,
            Self::Canvas => &workspace.canvas_folder,
            Self::Web => &workspace.web_folder,
        }
    }

    pub fn set(self, workspace: &mut Workspace, path: String) {
        match self {
            Self::Note => workspace.new_note_folder = path,
            Self::Attachment => workspace.attachment_folder = path,
            Self::Canvas => workspace.canvas_folder = path,
            Self::Web => workspace.web_folder = path,
        }
    }

    // Tree keys end in a slash. Match only folder roots and their descendants.
    fn relocated(
        self,
        workspace: &Workspace,
        map: impl FnOnce(&str) -> Option<String>,
    ) -> Option<String> {
        let path = self.path(workspace);
        if path.is_empty() || path == "/" || path.starts_with("./") {
            return None;
        }
        let target = map(&format!("{path}/"))?;
        let next = target.strip_suffix('/')?;
        (next != path).then(|| next.to_owned())
    }
}

impl Workspace {
    pub fn folding(&self) -> Folding {
        Folding {
            headings: self.fold_heading.unwrap_or(true),
            indents: self.fold_indent.unwrap_or(true),
            tab_size: self.indent,
        }
    }

    pub fn smart_lists_enabled(&self) -> bool {
        self.smart_lists.unwrap_or(true)
    }

    pub fn convert_html(&self) -> bool {
        self.auto_convert_html.unwrap_or(true)
    }

    pub fn pair_markdown(&self) -> bool {
        self.auto_pair_markdown.unwrap_or(true)
    }

    pub fn destination_changes(&self, plan: &RenamePlan) -> Vec<(Destination, &str, String)> {
        Destination::ALL
            .into_iter()
            .filter_map(|kind| {
                let next = kind.relocated(self, |path| plan.remap(path))?;
                Some((kind, kind.path(self), next))
            })
            .collect()
    }

    pub fn relocate_destinations(&mut self, moves: &[(String, String)]) -> bool {
        let mut changed = false;
        for kind in Destination::ALL {
            if let Some(next) = kind.relocated(self, |path| {
                moves
                    .iter()
                    .find_map(|(old, new)| relocated(path, old, new))
            }) {
                kind.set(self, next);
                changed = true;
            }
        }
        changed
    }

    pub fn live_property_display(&self) -> PropertyDisplay {
        if self.properties || self.property_display == PropertyDisplay::Hidden {
            self.property_display
        } else {
            PropertyDisplay::Source
        }
    }

    /// Defaults for newly created fields only. Existing YAML and the catalog
    /// retain their own types until the user explicitly changes them.
    pub fn new_property_type(&self, key: &str) -> Option<crate::properties::Format> {
        self.property_type(key).or_else(|| {
            (crate::tags::tag_key(key)
                || key.eq_ignore_ascii_case("aliases")
                || key.eq_ignore_ascii_case("cssclasses"))
            .then_some(crate::properties::Format::List)
        })
    }

    pub fn property_type(&self, key: &str) -> Option<crate::properties::Format> {
        self.property_types
            .get(&key.to_lowercase())
            .map(|(_, kind)| *kind)
    }
    fn check_property_types(&self) -> Result<()> {
        if self.property_types.iter().any(|(key, (name, _))| {
            name.to_lowercase() != *key
                || key.is_empty()
                || key.trim() != key
                || key.chars().any(char::is_control)
                || key.to_lowercase() != *key
        }) {
            return Err("Недопустимое имя для типа свойства".into());
        }
        Ok(())
    }
    pub fn allow_scroll_past_end(&self) -> bool {
        self.scroll_past_end.unwrap_or(true)
    }
    pub fn show_indent_guides(&self) -> bool {
        self.indent_guides.unwrap_or(true)
    }
    pub fn effective_line_width(&self, appearance: &Appearance) -> u16 {
        self.line_width
            .or_else(|| {
                appearance
                    .theme_colors
                    .tasks(appearance.light)
                    .file_width(appearance.note_font())
            })
            .unwrap_or(760)
            .clamp(440, 1440)
    }
    pub fn readable_width(&self) -> u16 {
        self.line_width.unwrap_or(760).clamp(440, 1440)
    }
    pub fn show_title(&self) -> bool {
        self.inline_title.unwrap_or(true)
    }
}

pub(super) fn read<T: Default + DeserializeOwned>(dir: &Path) -> Result<T> {
    let file = dir.join("settings.json");
    match file.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Ok(meta) if meta.is_file() => {
            serde_json::from_slice(&fs::read(file).map_err(err)?).map_err(err)
        }
        _ => Err("Файл настроек недоступен".into()),
    }
}
pub(super) fn store<T: Default + DeserializeOwned + Serialize + PartialEq>(
    dir: &Path,
    old: &T,
    next: &T,
) -> Result<()> {
    store_limited(dir, old, next, usize::MAX)
}

const APPEARANCE_LIMIT: usize = 8 * 1024 * 1024;

fn store_limited<T: Default + DeserializeOwned + Serialize + PartialEq>(
    dir: &Path,
    old: &T,
    next: &T,
    limit: usize,
) -> Result<()> {
    let _guard = Vault::writer(dir)?;
    let check = || {
        if read::<T>(dir)? == *old {
            Ok(())
        } else {
            Err("Настройки изменились в другом окне".to_string())
        }
    };
    check()?;
    let data = serde_json::to_vec_pretty(next).map_err(err)?;
    if data.len() > limit {
        return Err("Профиль оформления превышает 8 МиБ".into());
    }
    let profile_error = |e| storage_error("настройки или журнал в профиле", e);
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(profile_error)?;
    write_data(&mut tmp, &data).map_err(profile_error)?;
    sync_data(tmp.as_file()).map_err(profile_error)?;
    if fs::read(tmp.path()).map_err(err)? != data {
        return Err("Ошибка записи настроек".into());
    }
    check()?;
    tmp.persist(dir.join("settings.json"))
        .map_err(|e| profile_error(e.error))?;
    Ok(())
}
fn select_recent(entries: Vec<(PathBuf, String)>, target: &str) -> Result<PathBuf> {
    use unicode_normalization::UnicodeNormalization;
    if target.trim().is_empty() || target.chars().any(char::is_control) {
        return Err("Укажите имя хранилища или ID".into());
    }
    let mut found = None;
    for (path, id) in entries {
        let name = path.file_name().and_then(|s| s.to_str());
        if (id == target || name.is_some_and(|s| s.nfc().eq(target.nfc())))
            && found.replace(path).is_some()
        {
            return Err(
                "Несколько хранилищ совпадают. Используйте vaults verbose и --vault с полным путём"
                    .into(),
            );
        }
    }
    found
        .ok_or_else(|| "Хранилище не найдено в недавних. Используйте --vault с полным путём".into())
}

impl Vault {
    // Desktop-only state outside the vault. Listing does not probe any saved location.
    fn recent_dir(&self) -> Result<PathBuf> {
        self.state_dir("appearance", Path::new("recent-vaults"))
    }
    pub fn recent_vaults(&self) -> Result<Vec<PathBuf>> {
        let paths: Vec<PathBuf> = read(&self.recent_dir()?)?;
        if paths.len() > 10 || paths.iter().any(|p| !p.is_absolute()) {
            return Err("Проверьте список недавних хранилищ".into());
        }
        Ok(paths)
    }
    /// Read only the optional identifier in each local profile. No directory
    /// traversal or existence check of the remembered vaults is necessary.
    pub fn recent_vault_bindings(&self) -> Result<Vec<(PathBuf, String)>> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Binding {
            uri_vault_id: String,
        }
        self.recent_vaults()?
            .into_iter()
            .map(|path| {
                let metadata = Vault {
                    root: path.clone(),
                    ..Vault::default()
                };
                let binding: Binding = read(&metadata.state_dir("workspace", &path)?)?;
                crate::launch::check_vault_id(&binding.uri_vault_id)?;
                Ok((path, binding.uri_vault_id))
            })
            .collect()
    }

    /// Only for an explicit local selection. URI routing must never choose
    /// a root based on an identifier supplied by a link.
    pub fn recent_vault_path(&self, target: &str) -> Result<PathBuf> {
        let entries = if !target.is_empty() && crate::launch::check_vault_id(target).is_ok() {
            self.recent_vault_bindings()?
        } else {
            self.recent_vaults()?
                .into_iter()
                .map(|p| (p, String::new()))
                .collect()
        };
        select_recent(entries, target)
    }

    pub fn is_current_vault(&self, path: &Path) -> bool {
        self.root == path
    }
    pub fn remember_vault(&self) -> Result<()> {
        if self.root.as_os_str().is_empty() {
            return Err("Нет хранилища".into());
        }
        let old = self.recent_vaults()?;
        let mut next = old.clone();
        next.retain(|p| p != &self.root);
        next.insert(0, self.root.clone());
        next.truncate(10);
        if next != old {
            store(&self.recent_dir()?, &old, &next)?;
        }
        Ok(())
    }
    /// Only edit the profile snapshot. Never inspect a removed folder.
    pub fn forget_recent_vault(&self, shown: &[PathBuf], path: &Path) -> Result<()> {
        if !shown.iter().any(|entry| entry == path) {
            return Err("Хранилище не найдено в списке".into());
        }
        let next: Vec<_> = shown
            .iter()
            .filter(|p| p.as_path() != path)
            .cloned()
            .collect();
        store(&self.recent_dir()?, &shown.to_vec(), &next)
    }

    pub fn clear_recent_vaults(&self, shown: &[PathBuf]) -> Result<()> {
        store(&self.recent_dir()?, &shown.to_vec(), &Vec::new())
    }

    fn appearance_dir(&self) -> Result<PathBuf> {
        self.state_dir("appearance", Path::new("desktop"))
    }
    pub fn appearance(&self) -> Result<Appearance> {
        let a: Appearance = read(&self.appearance_dir()?)?;
        a.for_current_platform()
    }
    pub fn save_appearance(&self, old: &Appearance, next: &Appearance) -> Result<()> {
        next.validate_fonts()?;
        let dir = self.appearance_dir()?;
        let previous = old.persisted();
        let disk: Appearance = read(&dir)?;
        // Compare the in-memory interpretation first. The atomic writer
        // still checks the exact stored snapshot twice under the writer lock.
        if disk != previous && disk.clone().for_current_platform()? != previous {
            return Err("Настройки изменились в другом окне".into());
        }
        store_limited(&dir, &disk, &next.persisted(), APPEARANCE_LIMIT)
    }
    // Read the current policy even for a writer opened before a settings change
    // (MCP, a detached client or a second Vault). Ignore unrelated fields and
    // keep the default backup when no explicit opt-out can be read.
    pub(super) fn snapshots_enabled(&self) -> bool {
        self.snapshot_policy().is_some()
    }

    pub(super) fn snapshot_policy(&self) -> Option<crate::SnapshotInterval> {
        #[derive(Default, Deserialize)]
        struct Policy {
            recovery_enabled: Option<bool>,
            snapshot_interval: Option<crate::SnapshotInterval>,
        }
        let policy = self
            .state_dir("workspace", &self.root)
            .and_then(|dir| read::<Policy>(&dir))
            .unwrap_or_default();
        policy
            .recovery_enabled
            .unwrap_or(true)
            .then(|| policy.snapshot_interval.unwrap_or_default())
    }
    pub fn new_base_path(&self, input: &str) -> Result<String> {
        let path = Self::document_destination(input, None)?;
        self.available_document_path(path)
    }

    pub(super) fn available_document_path(&self, path: String) -> Result<String> {
        let destination = self.entry_destination(&path)?;
        if self.document_kind_at(&path).is_some() || self.folders.contains(&format!("{path}/")) {
            return Err("Файл с таким именем уже существует".into());
        }
        // Catch files added since indexing, directories, and dangling symlinks.
        // The atomic no-clobber write remains authoritative after this preview.
        match std::fs::symlink_metadata(destination) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(path),
            Err(e) => Err(e.to_string()),
            Ok(_) => Err("Это имя уже занято".into()),
        }
    }

    pub fn new_canvas_path(&self, name: &str, folder: &str) -> Result<String> {
        let path = Self::document_destination(name, Some(folder))?;
        if !folder.is_empty() && !name.contains(['/', '\\']) {
            self.check_canvas_folder(folder)?;
        }
        self.available_document_path(path)
    }

    /// Format the picker hint without probing the filesystem during rendering.
    pub fn document_destination(name: &str, canvas_folder: Option<&str>) -> Result<String> {
        let name = name.trim().replace('\\', "/");
        if name.is_empty() || name.ends_with('/') {
            return Err(if canvas_folder.is_some() {
                "Введите название холста"
            } else {
                "Введите название базы"
            }
            .into());
        }
        let Some(folder) = canvas_folder else {
            return Ok(if name.to_ascii_lowercase().ends_with(".base") {
                name
            } else {
                format!("{name}.base")
            });
        };
        let mut path = if name.contains('/') {
            name.strip_prefix("./").unwrap_or(&name).to_owned()
        } else if folder.is_empty() {
            name
        } else {
            format!("{folder}/{name}")
        };
        if !path.to_ascii_lowercase().ends_with(".canvas") {
            path.push_str(".canvas");
        }
        Ok(path)
    }

    pub fn check_canvas_folder(&self, folder: &str) -> Result<()> {
        if folder.is_empty() {
            return Ok(());
        }
        if folder.len() > 4096 || !self.folders.contains(&format!("{folder}/")) {
            return Err("Выберите существующую папку для холстов".into());
        }
        let dest = self.entry_destination(&format!("{folder}/canvas.canvas"))?;
        if !dest.parent().is_some_and(|p| p.is_dir()) {
            return Err("Папка для холстов недоступна".into());
        }
        Ok(())
    }
    pub fn workspace(&self) -> Result<Workspace> {
        if self.root.as_os_str().is_empty() {
            return Ok(Workspace::default());
        }
        let w: Workspace = read(&self.state_dir("workspace", &self.root)?)?;
        if !(1..=8).contains(&w.indent) {
            return Err("Неверная ширина табуляции".into());
        }
        crate::launch::check_vault_id(&w.uri_vault_id)?;
        crate::extensions::validate(&w.extensions)?;
        web::Filter::parse(&w.web_domains)?;
        web::validate_rules(&w)?;
        w.canvas_options.validate()?;
        w.check_property_types()?;
        w.check_marks()?;
        Ok(w)
    }
    pub fn save_workspace(&self, old: &Workspace, next: &Workspace) -> Result<()> {
        if !(1..=8).contains(&next.indent) {
            return Err("Неверная ширина табуляции".into());
        }
        crate::launch::check_vault_id(&next.uri_vault_id)?;
        if next.extensions != old.extensions {
            crate::extensions::validate(&next.extensions)?;
        }
        web::Filter::parse(&next.web_domains)?;
        if next.web_folder != old.web_folder {
            self.check_web_folder(&next.web_folder)?;
        }
        if next.pair_selection != old.pair_selection {
            next.pair_selection.folders()?;
            next.pair_selection.files()?;
        }
        if next.clip_rules != old.clip_rules {
            web::validate_rules(next)?;
            for (origin, rule) in &next.clip_rules {
                if old.clip_rules.get(origin) != Some(rule) {
                    self.check_clip_rule(&next.journal, rule)?;
                }
            }
        }
        if next.new_note_folder != old.new_note_folder {
            self.check_new_note_folder(&next.new_note_folder)?;
        }
        if next.attachment_folder != old.attachment_folder {
            self.check_attachment_folder(&next.attachment_folder)?;
        }
        if next.canvas_folder != old.canvas_folder {
            self.check_canvas_folder(&next.canvas_folder)?;
        }
        next.canvas_options.validate()?;
        next.check_property_types()?;
        next.check_marks()?;
        for target in &next.targets {
            if let Bookmark::Link(link) = target
                && web::address(link)? != *link
            {
                return Err("Проверьте адрес закладки".into());
            }
        }
        let _policy = (next.pair_selection != old.pair_selection || next.pairing != old.pairing)
            .then(|| self.pair_lock())
            .transpose()?;
        store(&self.state_dir("workspace", &self.root)?, old, next)
    }
    pub fn document_path(&self, path: &str) -> Result<PathBuf> {
        self.checked(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recent_selection_matches_only_unambiguous_names_or_bindings() {
        let id = "0011223344556677";
        let one = PathBuf::from("a/Café");
        let two = PathBuf::from("b/Cafe\u{301}");
        let mut entries = vec![(one.clone(), id.to_owned())];
        assert_eq!(select_recent(entries.clone(), "Cafe\u{301}").unwrap(), one);
        entries.push((two, String::new()));
        assert!(select_recent(entries.clone(), "Café").is_err());
        assert_eq!(select_recent(entries.clone(), id).unwrap(), one);
        entries.push((PathBuf::from(id), String::new()));
        for invalid in [id, "", "a/Café", "Café\n", "other"] {
            assert!(select_recent(entries.clone(), invalid).is_err());
        }
    }

    #[test]
    fn note_font_uses_theme_until_explicitly_set_and_reset() {
        let css = "body { --font-text-size: 112.5%; --line-height-normal: 27px; }
                   .theme-dark { --font-text-size: 1.25rem; }";
        let mut a: Appearance = serde_json::from_str(r#"{"font":16,"light":true}"#).unwrap();
        a.theme_colors = crate::theme_colors::parse(css).unwrap().colors;
        assert_eq!(a.note_font(), 18);
        assert_eq!(a.note_line_height(), Some(1.5));
        assert_eq!(
            crate::theme_colors::parse(&a.theme_colors.to_css())
                .unwrap()
                .colors,
            a.theme_colors
        );
        a.light = false;
        assert_eq!(a.note_font(), 20);
        a.set_note_font(Some(16));
        let mut saved: Appearance =
            serde_json::from_slice(&serde_json::to_vec(&a).unwrap()).unwrap();
        assert_eq!(saved.note_font(), 16);
        saved.set_note_font(None);
        assert_eq!(saved.note_font(), 20);
        let legacy: Appearance = serde_json::from_str(r#"{"font":21}"#).unwrap();
        assert_eq!(legacy.manual_font(), Some(21));
    }

    #[test]
    fn missing_module_settings_preserve_legacy_commands() {
        let w: Workspace = serde_json::from_str(r#"{"live":false,"palette":false}"#).unwrap();
        assert!(w.recovery_enabled);
        assert!(w.files_enabled && w.search_enabled);
        assert!(w.outgoing && w.backlinks);
        assert!(w.quick_switcher && w.workspaces && w.graph);
        assert!(!w.live && !w.palette);
    }
    #[test]
    fn separate_settings_and_stale_writer() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let v = Vault::open(a.path()).unwrap();
        let other = Vault::open(b.path()).unwrap();
        assert_eq!(v.appearance_dir(), other.appearance_dir());
        let old = v.workspace().unwrap();
        assert_eq!(a.path().read_dir().unwrap().count(), 0);
        let mut next = old.clone();
        assert_eq!(old.retention, crate::Retention::Unlimited);
        next.retention = crate::Retention::Month;
        next.live = false;
        next.numbers = true;
        next.hotkeys
            .insert("quick".into(), vec!["Ctrl+K".into(), "F6".into()]);
        next.hotkeys.insert("rename".into(), vec![]);
        next.bookmarks.insert("A.md".into());
        v.save_workspace(&old, &next).unwrap();
        assert_eq!(Vault::open(a.path()).unwrap().workspace().unwrap(), next);
        assert_eq!(other.workspace().unwrap(), old);
        assert!(v.save_workspace(&old, &old).is_err());
        FAIL_SYNC.set(Some(0));
        assert!(v.save_workspace(&next, &old).is_err());
        assert_eq!(v.workspace().unwrap(), next);
        assert_eq!(a.path().read_dir().unwrap().count(), 0);
    }
    #[test]
    fn unknown_preferences_retained() {
        let a = tempfile::tempdir().unwrap();
        let v = Vault::open(a.path()).unwrap();
        let dir = v.state_dir("workspace", &v.root).unwrap();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let raw = r#"{"future":true}"#;
        fs::write(&path, raw).unwrap();
        assert!(v.workspace().is_err());
        assert!(
            v.save_workspace(&Workspace::default(), &Workspace::default())
                .is_err()
        );
        assert_eq!(fs::read_to_string(path).unwrap(), raw);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Folding {
    pub headings: bool,
    pub indents: bool,
    pub tab_size: u8,
}

impl Default for Folding {
    fn default() -> Self {
        Self {
            headings: true,
            indents: true,
            tab_size: 4,
        }
    }
}
