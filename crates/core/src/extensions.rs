//! Declarative command packs and metadata-only inspection of foreign manifests.
use crate::Result;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, io::Read, path::Path};

const SIZE: u64 = 64 * 1024;
fn read(path: &Path) -> Result<Vec<u8>> {
    if path
        .extension()
        .is_none_or(|x| !x.eq_ignore_ascii_case("json"))
    {
        return Err("Выберите .json".into());
    }
    let meta = path.symlink_metadata().map_err(crate::err)?;
    if !meta.is_file() || meta.len() > SIZE {
        return Err("Нужен обычный файл JSON до 64 КиБ".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(crate::err)?
        .take(SIZE + 1)
        .read_to_end(&mut bytes)
        .map_err(crate::err)?;
    if bytes.len() as u64 > SIZE {
        return Err("JSON больше 64 КиБ".into());
    }
    Ok(bytes)
}
fn label(s: &str, n: usize) -> bool {
    !s.is_empty()
        && s.trim() == s
        && s.len() <= n
        && !s.chars().any(|c| {
            c.is_control()
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{2028}'|'\u{2029}')
        })
}
fn id(s: &str) -> bool {
    label(s, 64)
        && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
        && !s.starts_with('-')
        && !s.ends_with('-')
}
fn version(s: &str) -> bool {
    s.split('.').count() == 3
        && s.split('.').all(|p| {
            !p.is_empty()
                && (p == "0" || !p.starts_with('0'))
                && p.bytes().all(|b| b.is_ascii_digit())
                && p.parse::<u32>().is_ok()
        })
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub author: String,
    pub description: String,
    pub version: String,
    pub min_app_version: String,
    pub is_desktop_only: bool,
}
impl Manifest {
    pub fn inspect(path: &Path) -> Result<Self> {
        Self::inspect_bytes(&read(path)?)
    }
    pub fn inspect_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() as u64 > SIZE {
            return Err("JSON больше 64 КиБ".into());
        }
        let m: Self = serde_json::from_slice(bytes)
            .map_err(|e| format!("Проверьте поля manifest.json · {e}"))?;
        if !label(&m.name, 240)
            || !label(&m.author, 240)
            || !label(&m.description, 2048)
            || !label(&m.id, 128)
            || !label(&m.version, 64)
            || !label(&m.min_app_version, 64)
        {
            return Err("Пустые, слишком длинные или многострочные поля манифеста".into());
        }
        Ok(m)
    }
    pub fn warnings(&self) -> Vec<&'static str> {
        self.warnings_for(crate::UiLanguage::Ru)
    }
    pub fn warnings_for(&self, lang: crate::UiLanguage) -> Vec<&'static str> {
        let mut v = vec![];
        if !id(&self.id) || self.id.contains("obsidian") || self.id.ends_with("plugin") {
            v.push(lang.text("Проверьте идентификатор плагина", "Check the plugin ID"))
        }
        if !version(&self.version) || !version(&self.min_app_version) {
            v.push(lang.text(
                "Ожидается номер версии x.y.z",
                "Expected an x.y.z version number",
            ))
        }
        if self.is_desktop_only {
            v.push(lang.text(
                "Заявлена поддержка только настольной версии",
                "Declared desktop-only support",
            ))
        }
        v
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub api: u8,
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub commands: Vec<Command>,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub id: String,
    pub name: String,
    pub action: Action,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Action {
    View { widgets: Vec<Widget> },
    Search { query: String },
    Open { path: String },
    Outline {},
    Backlinks {},
    Outgoing {},
    Properties {},
    LocalGraph {},
    QuickSwitcher {},
    Bookmarks {},
    Calendar {},
    Footnotes {},
    GlobalGraph {},
    AllProperties {},
    Tags {},
}
mod view;
pub mod watch;
pub use view::{Event, Widget};

impl Action {
    pub fn describe(&self) -> String {
        self.describe_for(crate::UiLanguage::Ru)
    }
    pub fn describe_for(&self, lang: crate::UiLanguage) -> String {
        match self {
            Self::View { widgets } => format!(
                "{} · {}",
                lang.text("Панель пакета", "Package view"),
                widgets.len()
            ),
            Self::Search { query } => format!("{} «{query}»", lang.text("Поиск", "Search")),
            Self::Open { path } => format!("{} {path}", lang.text("Открыть", "Open")),
            Self::Outline {} => lang.text("Структура", "Outline").into(),
            Self::Backlinks {} => lang.text("Обратные ссылки", "Backlinks").into(),
            Self::Outgoing {} => lang.text("Исходящие ссылки", "Outgoing links").into(),
            Self::Properties {} => lang.text("Свойства", "Properties").into(),
            Self::LocalGraph {} => lang.text("Локальный граф", "Local graph").into(),
            Self::QuickSwitcher {} => lang.text("Быстрое переключение", "Quick switcher").into(),
            Self::Bookmarks {} => lang.text("Закладки", "Bookmarks").into(),
            Self::Calendar {} => lang.text("Календарь", "Calendar").into(),
            Self::Footnotes {} => lang.text("Сноски", "Footnotes").into(),
            Self::GlobalGraph {} => lang.text("Общий граф", "Global graph").into(),
            Self::AllProperties {} => lang.text("Все свойства", "All properties").into(),
            Self::Tags {} => lang.text("Теги", "Tags").into(),
        }
    }
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageUpdate {
    pub previous_version: String,
    pub previous_name: String,
    pub previous_author: String,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed_actions: Vec<String>,
    pub renamed: Vec<String>,
}
impl PackageUpdate {
    pub fn clears_binding(&self, id: &str) -> bool {
        self.removed
            .iter()
            .chain(&self.changed_actions)
            .any(|s| s == id)
    }
}
impl Package {
    pub fn preview_update(&self, next: &Self) -> Result<PackageUpdate> {
        self.validate()?;
        next.validate()?;
        if self.id != next.id {
            return Err("Идентификаторы пакетов не совпадают".into());
        }
        // validate() guarantees three numeric components in the u32 range.
        let parts = |v: &str| {
            v.split('.')
                .filter_map(|s| s.parse::<u32>().ok())
                .collect::<Vec<_>>()
        };
        if parts(&next.version) <= parts(&self.version) {
            return Err("Выберите более новую версию пакета".into());
        }
        let mut diff = PackageUpdate {
            previous_version: self.version.clone(),
            previous_name: self.name.clone(),
            previous_author: self.author.clone(),
            added: Vec::new(),
            removed: Vec::new(),
            changed_actions: Vec::new(),
            renamed: Vec::new(),
        };
        for old in &self.commands {
            if let Some(new) = next.commands.iter().find(|c| c.id == old.id) {
                if old.action != new.action {
                    diff.changed_actions.push(old.id.clone());
                }
                if old.name != new.name {
                    diff.renamed.push(old.id.clone());
                }
            } else {
                diff.removed.push(old.id.clone());
            }
        }
        for new in &next.commands {
            if !self.commands.iter().any(|c| c.id == new.id) {
                diff.added.push(new.id.clone());
            }
        }
        Ok(diff)
    }

    pub fn load(path: &Path) -> Result<Self> {
        Self::from_bytes(&read(path)?)
    }
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() as u64 > SIZE {
            return Err("JSON больше 64 КиБ".into());
        }
        let p: Self =
            serde_json::from_slice(bytes).map_err(|e| format!("Неверный пакет CheKakObs · {e}"))?;
        p.validate()?;
        Ok(p)
    }
    fn validate(&self) -> Result<()> {
        if self.api != 1
            || !id(&self.id)
            || !version(&self.version)
            || !label(&self.name, 120)
            || !label(&self.author, 120)
        {
            return Err("Проверьте API, идентификатор, версию, автора и название пакета".into());
        }
        if !(1..=32).contains(&self.commands.len()) {
            return Err("В пакете должно быть от 1 до 32 команд".into());
        }
        let mut ids = BTreeSet::new();
        for c in &self.commands {
            if !id(&c.id) || !ids.insert(&c.id) || !label(&c.name, 160) {
                return Err("Неверное имя или повтор идентификатора команды".into());
            }
            match &c.action {
                Action::View { widgets } => view::validate(widgets, &self.commands)?,
                Action::Open { path }
                    if !label(path, 1024)
                        || !path.ends_with(".md")
                        || path.contains([':', '\\'])
                        || path.split('/').any(|s| s.is_empty() || s.starts_with('.')) =>
                {
                    return Err("Нужен относительный путь к Markdown".into());
                }
                Action::Search { query } => {
                    if !label(query, 512) {
                        return Err("Проверьте запрос поиска".into());
                    }
                    crate::NoteQuery::parse(query, false)?;
                }
                _ => (),
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Installed {
    pub package: Package,
    pub enabled: bool,
}
impl Installed {
    pub fn key(&self) -> [u8; 32] {
        *blake3::hash(&serde_json::to_vec(self).expect("serializable pack")).as_bytes()
    }
}
pub fn validate(packs: &[Installed]) -> Result<()> {
    if packs.len() > 24 {
        return Err("Допускается до 24 пакетов на хранилище".into());
    }
    let mut ids = BTreeSet::new();
    for entry in packs {
        if !ids.insert(&entry.package.id) {
            return Err("Пакет с таким ID уже установлен".into());
        }
        entry.package.validate()?;
    }
    Ok(())
}
