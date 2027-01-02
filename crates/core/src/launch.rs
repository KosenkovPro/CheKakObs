//! Parse requests without touching the filesystem. Only the caller chooses a vault.
use crate::Vault;
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use std::collections::BTreeMap;

mod bookmark;
pub use bookmark::BookmarkRequest;
mod callback;
pub use callback::{Callback, Hook};
mod create;
mod folders;
mod routing;
mod tab;
pub use create::{Capture, CapturePlan};
pub use tab::TabRequest;

fn pane_type(value: Option<&str>) -> Result<Pane, String> {
    let pane = match value {
        None => Pane::Default,
        Some("tab") => Pane::Tab,
        Some("split") => Pane::Split,
        Some("down") => Pane::Down,
        Some("window") => Pane::Window,
        _ => return Err("Неизвестный тип панели".into()),
    };
    Ok(pane)
}

pub struct Request {
    pub vault: Option<String>,
    pub action: Action,
}
pub const DOCUMENT_LIMIT: usize = 256;

/// Only opens the manager for review. A launch request cannot commit a change.
pub enum WorkspaceEdit {
    Save(Option<String>),
    Delete(String),
}

/// Only stages a local review. No credentials, address or upload instructions.
#[derive(Debug, PartialEq, Eq)]
pub enum PublicationEdit {
    Add(String),
    Changes,
    Remove(String),
}

pub enum Action {
    /// Local file-manager selection. Not accepted as an application URI.
    Documents(Vec<String>),
    Open {
        file: String,
        exact: bool,
        absolute: bool,
        pane: Pane,
    },
    New(Capture),
    Search(String),
    /// Only accepted from command-line arguments, never from a URI.
    Command(String),
    Workspace(WorkspaceEdit),
    History(Option<String>),
    TemplatePreview {
        source: String,
        target: String,
    },
    SyncHistory {
        root: String,
        path: String,
    },
    Publication(PublicationEdit),
    Bookmark(BookmarkRequest),
    Tab(TabRequest),
    /// A local CLI request. Network access needs confirmation in the target vault.
    Web {
        url: String,
        pane: Pane,
    },
    Daily,
    Unique,
    ChooseVault,
    Hook(Hook),
    Vault,
}
#[derive(Clone, Copy)]
pub enum Pane {
    Default,
    Tab,
    Split,
    Down,
    Window,
}

impl Pane {
    pub fn name(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Tab => "tab",
            Self::Split => "split",
            Self::Down => "down",
            Self::Window => "window",
        }
    }

    pub fn split_direction(self) -> Option<bool> {
        match self {
            Self::Split => Some(false),
            Self::Down => Some(true),
            _ => None,
        }
    }
}

fn scheme(s: &str) -> Option<&str> {
    let (name, tail) = s.split_once("://")?;
    (name.eq_ignore_ascii_case("obsidian") || name.eq_ignore_ascii_case("chekakobs"))
        .then_some(tail)
}
pub fn check_vault_id(id: &str) -> Result<(), String> {
    if id.is_empty() || (id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())) {
        Ok(())
    } else {
        Err("Для ID хранилища нужны 16 шестнадцатеричных символов".into())
    }
}

pub fn is_uri(s: &str) -> bool {
    scheme(s).is_some()
}
fn encode(s: &str) -> String {
    utf8_percent_encode(s, NON_ALPHANUMERIC).to_string()
}
fn decode(s: &str) -> Result<String, String> {
    for (i, _) in s.match_indices('%') {
        if !s
            .as_bytes()
            .get(i + 1..i + 3)
            .is_some_and(|p| p.iter().all(u8::is_ascii_hexdigit))
        {
            return Err("Повреждённая escape-последовательность URI".into());
        }
    }
    percent_decode_str(s)
        .decode_utf8()
        .map(|x| x.into_owned())
        .map_err(|_| "URI должен быть в UTF-8".into())
}
pub fn is_document_path(path: &str) -> bool {
    std::path::Path::new(path).extension().is_some_and(|ext| {
        ["md", "canvas", "base"]
            .iter()
            .any(|kind| ext.eq_ignore_ascii_case(kind))
            || Vault::media_extension(path).is_some()
    })
}

impl Request {
    /// Shell documents only address an existing entry of the selected vault.
    /// No filesystem lookup, anchor interpretation or basename fallback here.
    pub fn documents(items: &[String]) -> Result<Self, String> {
        if items.is_empty() || items.len() > DOCUMENT_LIMIT {
            return Err(format!("Выберите от 1 до {DOCUMENT_LIMIT} документов"));
        }
        let mut files = Vec::new();
        for raw in items {
            let req = if raw
                .split_once("://")
                .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("file"))
            {
                Self::document_uri(raw)?
            } else {
                Self::document(raw)?
            };
            let Action::Open { file, .. } = req.action else {
                unreachable!()
            };
            if !files.contains(&file) {
                files.push(file);
            }
        }
        if files.len() == 1 {
            return Self::document(&files[0]);
        }
        Ok(Self {
            vault: None,
            action: Action::Documents(files),
        })
    }

    pub fn explorer_documents(&self) -> &[String] {
        match &self.action {
            Action::Documents(files) => files,
            Action::Open {
                file,
                absolute: true,
                exact: true,
                ..
            } => std::slice::from_ref(file),
            _ => &[],
        }
    }

    pub fn document(path: &str) -> Result<Self, String> {
        let local = std::path::Path::new(path);
        if path.len() > 32768
            || path.chars().any(char::is_control)
            || !local.is_absolute()
            || path.starts_with("//")
            || path.starts_with(r"\\")
            || !is_document_path(path)
        {
            return Err("Ожидается абсолютный локальный путь к файлу .md, .canvas, .base, .pdf или поддерживаемому медиафайлу".into());
        }
        Ok(Self {
            vault: None,
            action: Action::Open {
                file: path.to_owned(),
                exact: true,
                absolute: true,
                pane: Pane::Tab,
            },
        })
    }

    /// Keep file URLs separate from in-note links and custom URI handlers.
    pub fn document_uri(raw: &str) -> Result<Self, String> {
        let invalid = "Ожидается локальная ссылка file:/// на документ";
        let (scheme, tail) = raw.split_once("://").ok_or(invalid)?;
        let (host, encoded) = tail.split_once('/').ok_or(invalid)?;
        if !scheme.eq_ignore_ascii_case("file")
            || raw.len() > 32768
            || raw.contains(['?', '#', '\\'])
            || !(host.is_empty() || host.eq_ignore_ascii_case("localhost"))
        {
            return Err(invalid.into());
        }
        for part in encoded.split('/') {
            let component = decode(part)?;
            if matches!(component.as_str(), "" | "." | "..") || component.contains(['/', '\\']) {
                return Err(invalid.into());
            }
        }
        let path = decode(encoded)?;
        #[cfg(not(windows))]
        let path = format!("/{path}");
        Self::document(&path)
    }

    pub fn uri(raw: &str) -> Result<Self, String> {
        let tail = scheme(raw).ok_or("Неизвестная схема URI")?;
        if raw.len() > 32768 || raw.contains('#') {
            return Err("Проверьте длину URI и кодирование # как %23".into());
        }
        let (cmd, args) = tail.split_once('?').unwrap_or((tail, ""));
        // Short forms already identify the destination. Never let a query
        // override the vault or path, even through open's path precedence.
        if cmd.starts_with("vault/") || cmd.starts_with('/') {
            let pane = if args.is_empty() {
                Pane::Default
            } else {
                let value = args
                    .strip_prefix("paneType=")
                    .ok_or("Короткий URI принимает только paneType")?;
                pane_type(Some(&decode(value)?))?
            };
            let (vault, file, absolute) = if let Some(target) = cmd.strip_prefix("vault/") {
                let (vault, file) = target.split_once('/').unwrap_or((target, ""));
                let vault = decode(vault)?;
                let file = decode(file)?;
                if vault.is_empty()
                    || vault.contains(['/', '\\'])
                    || file.starts_with(['/', '\\'])
                    || vault.chars().any(char::is_control)
                {
                    return Err("Некорректный короткий URI хранилища".into());
                }
                (Some(vault), file, false)
            } else {
                (None, decode(cmd)?, true)
            };
            if file.chars().any(char::is_control) {
                return Err("Некорректный путь в URI".into());
            }
            let action = if file.is_empty() {
                if !matches!(pane, Pane::Default) {
                    return Err("Для paneType нужен документ".into());
                }
                Action::Vault
            } else {
                Action::Open {
                    file,
                    exact: false,
                    absolute,
                    pane,
                }
            };
            return Ok(Self { vault, action });
        }
        Self::parse(cmd, args.split('&').filter(|_| !args.is_empty()), true)
    }
    pub fn cli(args: &[String]) -> Result<Self, String> {
        let mut parts = args.iter().map(String::as_str);
        let cmd = parts
            .find(|s| !s.starts_with("vault="))
            .ok_or("Нет команды")?;
        let mut skipped = false;
        Self::parse(
            cmd,
            args.iter().map(String::as_str).filter(|s| {
                if !skipped && *s == cmd {
                    skipped = true;
                    false
                } else {
                    true
                }
            }),
            false,
        )
    }
    fn parse<'a>(
        cmd: &str,
        args: impl Iterator<Item = &'a str>,
        uri: bool,
    ) -> Result<Self, String> {
        let mut p = BTreeMap::new();
        let capture = uri && matches!(cmd, "new" | "daily" | "unique");
        for arg in args {
            let (k, v) = match arg.split_once('=') {
                Some(pair) => pair,
                None if capture
                    && matches!(
                        arg,
                        "append" | "prepend" | "silent" | "clipboard" | "overwrite"
                    ) =>
                {
                    (arg, "true")
                }
                _ => return Err("Нужен параметр вида имя=значение".into()),
            };
            let mut value = if uri { decode(v)? } else { v.to_owned() };
            let content = capture && k == "content";
            if content {
                value = value.replace("\r\n", "\n");
            }
            if k.is_empty()
                || value
                    .chars()
                    .any(|c| c.is_control() && !(content && matches!(c, '\n' | '\t')))
                || p.insert(k, value).is_some()
            {
                return Err("Некорректный или повторный параметр запуска".into());
            }
        }
        let mut vault = p.remove("vault");
        let action = match cmd {
            "open" => {
                let pane = pane_type(p.remove("paneType").as_deref())?;
                let absolute = uri && p.contains_key("path");
                if absolute {
                    // URI path takes precedence. It cannot change the user-selected vault.
                    vault = None;
                    p.remove("file");
                }
                let exact = !uri && p.contains_key("path");
                match p.remove(if exact || absolute { "path" } else { "file" }) {
                    Some(file) if !file.is_empty() => Action::Open {
                        file,
                        exact,
                        absolute,
                        pane,
                    },
                    None if p.is_empty() && matches!(pane, Pane::Default) => Action::Vault,
                    _ => return Err("Укажите заметку через file".into()),
                }
            }
            "new" | "daily" | "unique" if uri => {
                Action::New(Capture::parse(cmd, &mut p, &mut vault)?)
            }
            "hook-get-address" if uri => Action::Hook(Hook::parse(&mut p)?),
            "choose-vault" if vault.is_none() => Action::ChooseVault,
            "bookmark" if !uri => Action::Bookmark(BookmarkRequest::parse(&mut p)?),
            "publish:add" | "publish:remove" if !uri => {
                let edit = match (cmd, p.remove("path"), p.remove("changed").as_deref()) {
                    ("publish:add", None, Some("true")) => PublicationEdit::Changes,
                    (_, Some(path), None)
                        if crate::reader::safe_name(&path)
                            && path.to_ascii_lowercase().ends_with(".md") =>
                    {
                        if cmd == "publish:add" {
                            PublicationEdit::Add(path)
                        } else {
                            PublicationEdit::Remove(path)
                        }
                    }
                    _ => {
                        return Err(
                            "Для публикации укажите путь к заметке или publish:add changed".into(),
                        );
                    }
                };
                Action::Publication(edit)
            }
            "sync:open" if !uri && p.get("deleted").map(String::as_str) == Some("true") => {
                p.remove("deleted");
                let url = p
                    .remove("syncUrl")
                    .ok_or("Укажите syncUrl для удалённых заметок")?;
                let root = crate::pair::webdav::Endpoint::sync_root(&url)?;
                Action::SyncHistory {
                    root,
                    path: String::new(),
                }
            }
            "sync:open" if !uri => {
                let path = p.remove("path").ok_or("Укажите путь заметки")?;
                let root = match (p.remove("syncRoot"), p.remove("syncUrl")) {
                    (Some(root), None) if std::path::Path::new(&root).is_absolute() => root,
                    (None, Some(url)) => {
                        let root = crate::pair::webdav::Endpoint::sync_root(&url)?;
                        crate::pair::webdav::Endpoint::parse(&root)?.history_url(&path)?;
                        root
                    }
                    _ => {
                        return Err(
                            "Укажите один источник истории через syncRoot или syncUrl".into()
                        );
                    }
                };
                if !crate::reader::safe_name(&path) || !path.to_ascii_lowercase().ends_with(".md") {
                    return Err(
                        "Для истории CheKak Sync нужен относительный путь к Markdown".into(),
                    );
                }
                Action::SyncHistory { root, path }
            }
            "template:insert" if !uri => {
                let mut note = |key: &str| {
                    p.remove(key)
                        .filter(|s| {
                            crate::reader::safe_name(s) && s.to_ascii_lowercase().ends_with(".md")
                        })
                        .ok_or("Передайте относительные пути Markdown")
                };
                let source = note("template")?;
                let target = note("path")?;
                if source == target {
                    return Err("Шаблон и заметка совпадают".into());
                }
                Action::TemplatePreview { source, target }
            }
            "history:open" if !uri => {
                let path = p.remove("path");
                if let Some(name) = &path
                    && (!crate::reader::safe_name(name)
                        || !(name.to_ascii_lowercase().ends_with(".md")
                            || crate::NoteHistory::is_structured_path(name)))
                {
                    return Err(
                        "Для архива нужен относительный путь к заметке, холсту или базе".into(),
                    );
                }
                Action::History(path)
            }
            "tab:open" if !uri => Action::Tab(TabRequest::parse(&mut p)?),
            "workspace:save" | "workspace:delete" if !uri => {
                let name = p.remove("name");
                if name
                    .as_deref()
                    .is_some_and(|s| s.trim().is_empty() || s.trim() != s || s.chars().count() > 80)
                {
                    return Err("Укажите название от 1 до 80 символов без пробелов по краям".into());
                }
                Action::Workspace(if cmd == "workspace:save" {
                    WorkspaceEdit::Save(name)
                } else {
                    WorkspaceEdit::Delete(name.ok_or("Укажите name рабочего пространства")?)
                })
            }
            "web" if !uri => {
                let url = crate::web::address(p.remove("url").as_deref().ok_or("Укажите url")?)?;
                let pane = pane_type(p.remove("paneType").as_deref())?;
                Action::Web { url, pane }
            }
            "command" if !uri => {
                let id = p
                    .remove("id")
                    .filter(|id| {
                        !id.is_empty()
                            && id.len() <= 128
                            && id.bytes().all(|b| {
                                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':')
                            })
                            && !id.starts_with("package:")
                    })
                    .ok_or("Укажите ID встроенной команды или раскладки")?;
                Action::Command(id)
            }
            "search" => Action::Search(p.remove("query").unwrap_or_default()),
            "daily" => Action::Daily,
            "unique" => Action::Unique,
            _ => return Err("Команда запуска не поддерживается".into()),
        };
        if !p.is_empty() {
            return Err("Неподдерживаемые параметры запуска".into());
        }
        Ok(Self { vault, action })
    }
    /// Validate the selected root before loading its layout. The argument from
    /// Explorer or a URI is text only, never a path for filesystem operations.
    pub fn check_selected_folder(&self, folder: &crate::VaultFolder) -> Result<(), String> {
        let root = folder.path();
        let name = root.file_name().and_then(|n| n.to_str());
        if self.check_name(name).is_err() {
            // Only consult CheKakObs preferences for an explicitly selected root.
            // Never open or enumerate a vault based on an incoming identifier.
            let id = self.vault.as_deref().unwrap_or_default();
            if id.is_empty() || check_vault_id(id).is_err() {
                return Err("Указано другое хранилище".into());
            }
            folder.check()?;
            let metadata = Vault {
                root: root.to_owned(),
                ..Vault::default()
            };
            self.check_vault(name, &metadata.workspace()?.uri_vault_id)?;
        }
        let absolute = match &self.action {
            Action::Documents(files) => {
                for file in files {
                    Self::document(file)?.check_selected_folder(folder)?;
                }
                return Ok(());
            }
            Action::Open {
                file,
                absolute: true,
                ..
            } => file,
            Action::New(c) if c.absolute => &c.target,
            _ => return Ok(()),
        };
        let relative = Vault::relative_to_selected_root(root, absolute)?;
        if relative
            .split('/')
            .any(|s| s.eq_ignore_ascii_case(".obsidian"))
        {
            return Err("Недоступный путь документа".into());
        }
        Ok(())
    }

    pub fn explorer_document(&self) -> Option<&str> {
        match &self.action {
            Action::Open {
                file,
                absolute: true,
                exact: true,
                ..
            } => Some(file),
            _ => None,
        }
    }

    pub fn check_name(&self, name: Option<&str>) -> Result<(), String> {
        self.check_vault(name, "")
    }

    pub fn check_vault(&self, name: Option<&str>, id: &str) -> Result<(), String> {
        if self.vault.as_deref().is_some_and(|v| {
            Some(v) != name
                && (name.is_none() || id.is_empty() || v != id || check_vault_id(id).is_err())
        }) {
            Err("Указано другое хранилище".into())
        } else {
            Ok(())
        }
    }
}
impl Vault {
    // Never stat, canonicalize or open the path from an external URI. Only the
    // suffix is used, and it must resolve to an exact entry in this vault.
    fn uri_relative_path(&self, input: &str) -> Result<String, String> {
        Self::relative_to_selected_root(&self.root, input)
    }

    fn relative_to_selected_root(folder: &std::path::Path, input: &str) -> Result<String, String> {
        let outside = "Абсолютный путь вне выбранного хранилища";
        let root = folder.to_str().ok_or(outside)?;
        #[cfg(windows)]
        let (root, input) = {
            let normalize = |s: &str| {
                let path = s.replace('\\', "/");
                if let Some(rest) = path.strip_prefix("//?/UNC/") {
                    return format!("//{rest}");
                }
                let s = path.strip_prefix("//?/").unwrap_or(&path);
                if s.starts_with('/') && s.as_bytes().get(2..4) == Some(b":/") {
                    s[1..].to_owned()
                } else {
                    s.to_owned()
                }
            };
            (normalize(root), normalize(input))
        };
        let root = root.trim_end_matches('/');
        if !folder.is_absolute()
            || !input.get(..root.len()).is_some_and(|prefix| {
                if cfg!(windows) {
                    prefix.eq_ignore_ascii_case(root)
                } else {
                    prefix == root
                }
            })
        {
            return Err(outside.into());
        }
        let relative = input[root.len()..].strip_prefix('/').ok_or(outside)?;
        if relative
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
        {
            return Err(outside.into());
        }
        Ok(relative.to_owned())
    }

    /// Check exact shell paths against both the index and the current files.
    /// No decoding or writes. Each actual opener still checks its own input.
    pub fn check_shell_documents(
        &self,
        files: &[String],
        cancelled: impl Fn() -> bool,
    ) -> Result<(), String> {
        for (index, file) in files.iter().enumerate() {
            if cancelled() {
                return Err("Открытие отменено".into());
            }
            let check = || -> Result<(), String> {
                let (relative, _, _) = self.resolve_desktop_launch(file, true, true)?;
                let path = self.canonical_file(&relative)?;
                crate::access::pin_reference(&path)?;
                Ok(())
            };
            check().map_err(|reason| {
                format!(
                    "Документ {} из {} · {file} · {reason}",
                    index + 1,
                    files.len()
                )
            })?;
        }
        Ok(())
    }

    /// Decide whether Explorer should wait for a fresh index. Never probe an
    /// incoming filename, even if it is missing from the current snapshot.
    pub fn explorer_needs_scan(&self, file: &str) -> Result<bool, String> {
        let path = self.uri_relative_path(file)?;
        if path
            .split('/')
            .any(|s| s.starts_with('.') || !crate::new_vault::windows_name(s))
        {
            return Err("Недоступный путь документа".into());
        }
        Ok(self.document_kind_at(&path).is_none())
    }

    pub fn search_uri(&self, term: &str, case: bool, obsidian: bool) -> Result<String, String> {
        let term = crate::delimiters::portable_query(term, case)?;
        let name = self.name().ok_or("Нет открытого хранилища")?;
        if term.is_empty() || term.chars().chain(name.chars()).any(char::is_control) {
            return Err("Для URI нужен непустой запрос без управляющих символов".into());
        }
        let scheme = if obsidian { "obsidian" } else { "chekakobs" };
        let uri = format!(
            "{scheme}://search?vault={}&query={}",
            encode(&name),
            encode(&term)
        );
        if uri.len() > 32768 {
            return Err("Слишком длинный URI поиска".into());
        }
        Ok(uri)
    }

    pub fn note_uri(&self, path: &str) -> Option<String> {
        self.open_note_uri(path, "chekakobs")
    }
    pub fn obsidian_note_uri(&self, path: &str) -> Option<String> {
        self.open_note_uri(path, "obsidian")
    }
    fn open_note_uri(&self, path: &str, scheme: &str) -> Option<String> {
        if !self.contains_note(path) {
            return None;
        }
        self.document_uri(path, scheme == "obsidian")
    }

    pub fn document_kind_at(&self, path: &str) -> Option<&'static str> {
        if self.contains_note(path) {
            Some("markdown")
        } else if self.is_board(path) {
            Some("canvas")
        } else if self.is_base(path) {
            Some("base")
        } else {
            match self.local_media(path) {
                Some(crate::LocalMedia::Pdf) => Some("pdf"),
                Some(crate::LocalMedia::Picture) => Some("image"),
                Some(crate::LocalMedia::Audio) => Some("audio"),
                Some(crate::LocalMedia::Video) => Some("video"),
                None => None,
            }
        }
    }

    pub fn document_uri(&self, path: &str, obsidian: bool) -> Option<String> {
        self.document_kind_at(path)?;
        let name = self.name()?;
        if name.chars().chain(path.chars()).any(char::is_control) {
            return None;
        }
        let scheme = if obsidian { "obsidian" } else { "chekakobs" };
        let uri = format!(
            "{scheme}://open?vault={}&file={}",
            encode(&name),
            encode(path)
        );
        (uri.len() <= 32768).then_some(uri)
    }
    /// An external reader sees the saved file, not a local editor draft.
    pub fn saved_fragment_uri(&self, mark: &crate::Bookmark, body: &str) -> Result<String, String> {
        self.saved_fragment_uri_for(mark, body, false)
    }

    pub fn saved_fragment_uri_for(
        &self,
        mark: &crate::Bookmark,
        body: &str,
        obsidian: bool,
    ) -> Result<String, String> {
        let path = match mark {
            crate::Bookmark::Heading { path, .. } | crate::Bookmark::Block { path, .. } => path,
            _ => return Err("Нужен раздел или блок".into()),
        };
        if self.read(path)?.text != body {
            return Err("Сохраните изменения или обновите заметку перед копированием URI".into());
        }
        self.note_fragment_uri(mark, body, obsidian)
    }

    /// Only offer a deep link if the normal launch path reaches this exact row.
    pub(crate) fn note_fragment_uri(
        &self,
        mark: &crate::Bookmark,
        body: &str,
        obsidian: bool,
    ) -> Result<String, String> {
        let (path, address) = match mark {
            crate::Bookmark::Block { path, id } => (path, id.clone()),
            crate::Bookmark::Heading { path, trail, .. } => {
                if trail
                    .iter()
                    .any(|part| part.contains('#') || part.trim().is_empty())
                {
                    return Err("Неоднозначный адрес заголовка".into());
                }
                (path, trail.join("#"))
            }
            _ => return Err("Нужен раздел или блок".into()),
        };
        let mut uri = self
            .document_uri(path, obsidian)
            .ok_or("Документ недоступен")?;
        uri.push_str(&encode(&format!("#{address}")));
        if uri.len() > 32768 || address.chars().any(char::is_control) {
            return Err("Недопустимый адрес фрагмента".into());
        }
        let Action::Open {
            file,
            exact,
            absolute,
            ..
        } = Request::uri(&uri)?.action
        else {
            return Err("Недопустимый адрес заметки".into());
        };
        let (resolved, fragment, kind) = self.resolve_desktop_launch(&file, exact, absolute)?;
        if kind != "markdown"
            || resolved != *path
            || fragment.is_empty()
            || crate::fragment_row(body, &fragment) != Some(mark.row(body)?)
        {
            return Err("Неоднозначный адрес фрагмента".into());
        }
        Ok(uri)
    }

    /// Reuse desktop resolution to reject collisions with literal filenames.
    pub(crate) fn checked_fragment_uri(
        &self,
        path: &str,
        fragment: &str,
        obsidian: bool,
    ) -> Result<String, String> {
        if fragment.trim().is_empty()
            || fragment.chars().any(char::is_control)
            || fragment.len() > 4096
        {
            return Err("Проверьте адрес фрагмента".into());
        }
        let kind = self.document_kind_at(path).ok_or("Документ недоступен")?;
        let suffix = match kind {
            "base" => encode(fragment),
            "markdown" | "audio" | "video" | "pdf" => fragment.to_owned(),
            _ => return Err("Для этого типа документа переход к фрагменту недоступен".into()),
        };
        let address = format!("{path}#{suffix}");
        let (resolved, part, actual_kind) = self.resolve_desktop_launch(&address, false, false)?;
        if resolved != path || part.is_empty() || kind != actual_kind {
            return Err("Адрес совпадает с другим документом".into());
        }
        if kind == "markdown" && crate::fragment_row(&self.read(path)?.text, &part).is_none() {
            return Err("Заголовок или блок не найден в сохранённой заметке".into());
        }
        let mut uri = self
            .document_uri(path, obsidian)
            .ok_or("Документ недоступен")?;
        uri.push_str(&encode(&format!("#{suffix}")));
        if uri.len() > 32768 {
            return Err("Слишком длинная ссылка на документ".into());
        }
        Ok(uri)
    }

    fn location_uri(&self, path: &str, fragment: &str) -> Result<String, String> {
        let uri = self
            .document_uri(path, false)
            .ok_or("Документ недоступен")?;
        let location = format!("{path}{fragment}");
        let (resolved, part, _) = self.resolve_desktop_launch(&location, false, false)?;
        if resolved != path || part != fragment {
            return Err("Адрес совпадает с другим документом".into());
        }
        let uri = uri + &encode(fragment);
        if uri.len() > 32768 {
            return Err("Слишком длинная ссылка на документ".into());
        }
        Ok(uri)
    }

    pub fn media_segment_uri(&self, path: &str, time: crate::MediaTime) -> Result<String, String> {
        if !matches!(
            self.local_media(path),
            Some(crate::LocalMedia::Video | crate::LocalMedia::Audio)
        ) {
            return Err("Медиафайл недоступен".into());
        }
        self.location_uri(path, &time.with_explicit_start().fragment())
    }

    pub fn media_time_uri(&self, path: &str, ms: u64) -> Result<String, String> {
        if !matches!(
            self.local_media(path),
            Some(crate::LocalMedia::Video | crate::LocalMedia::Audio)
        ) {
            return Err("Медиафайл недоступен".into());
        }
        self.location_uri(path, &format!("#t={}.{:03}", ms / 1000, ms % 1000))
    }

    pub fn pdf_page_uri(&self, path: &str, page: u32) -> Result<String, String> {
        if self.document_kind_at(path) != Some("pdf") || page == 0 {
            return Err("Страница PDF недоступна".into());
        }
        self.pdf_fragment_uri(path, &format!("#page={page}"))
    }

    /// Use the same fragment parser as the viewer and reject literal-path collisions.
    pub fn pdf_fragment_uri(&self, path: &str, fragment: &str) -> Result<String, String> {
        if self.document_kind_at(path) != Some("pdf")
            || !fragment.starts_with("#page=")
            || fragment.chars().any(char::is_control)
            || fragment.len() > 4096
        {
            return Err("Проверьте адрес фрагмента PDF".into());
        }
        // location_uri validates the fragment via resolve_desktop_launch.
        self.location_uri(path, fragment)
    }

    pub fn base_view_uri(
        &self,
        path: &str,
        doc: &crate::bases::Document,
    ) -> Result<String, String> {
        let name = doc
            .link_name()
            .ok_or("Нужно уникальное имя представления")?;
        let revision = doc.file_revision().ok_or("Нужен файл базы")?;
        if self.base_changed(path, revision)
            || self.revision(path, doc.source.as_bytes()) != revision
        {
            return Err("Обновите базу перед копированием".into());
        }
        self.location_uri(path, &format!("#{}", encode(name)))
    }

    pub fn launch_target(&self, file: &str, exact: bool) -> Result<(String, String), String> {
        self.resolve_launch(file, exact, false)
    }

    /// Only a literal indexed path can select a non-Markdown document.
    /// Keep fuzzy filename and heading resolution confined to notes.
    pub fn resolve_desktop_launch(
        &self,
        file: &str,
        exact: bool,
        absolute: bool,
    ) -> Result<(String, String, &'static str), String> {
        let relative;
        let path = if absolute {
            relative = self.uri_relative_path(file)?;
            relative.as_str()
        } else {
            file
        };
        if let Some(kind) = self.document_kind_at(path) {
            return Ok((path.to_owned(), String::new(), kind));
        }
        if exact && absolute {
            return Err("Документ не найден в выбранном хранилище".into());
        }
        if !exact {
            for (at, _) in path.rmatch_indices('#').take(16) {
                let (candidate, fragment) = path.split_at(at);
                let Some(kind) = self.document_kind_at(candidate) else {
                    continue;
                };
                match kind {
                    "audio" | "video" => {
                        if !fragment.starts_with("#t=") || fragment[1..].contains(['&', '|', '#']) {
                            return Err("Укажите один временной диапазон #t=".into());
                        }
                        crate::MediaTime::parse(fragment)?;
                    }
                    "pdf" => {
                        if !fragment.starts_with("#page=") {
                            return Err("Укажите страницу PDF".into());
                        }
                        crate::PdfTarget::new(candidate.to_owned()).fragment(fragment)?;
                    }
                    "base" => {
                        let name = crate::bases::view_fragment(fragment)?
                            .filter(|s| crate::link_format::valid_view_name(s))
                            .ok_or("Укажите имя представления")?;
                        self.check_base_view_name(candidate, &name)?;
                    }
                    _ => break,
                }
                return Ok((candidate.to_owned(), fragment.to_owned(), kind));
            }
        }
        let (path, fragment) = self.resolve_launch(file, exact, absolute)?;
        Ok((path, fragment, "markdown"))
    }

    pub fn check_base_view_name(&self, path: &str, name: &str) -> Result<(), String> {
        let source = self.read_definition(path)?;
        if Self::named_views(&source, name)?.len() != 1 {
            return Err("Представление отсутствует или имя неоднозначно".into());
        }
        Ok(())
    }

    pub fn resolve_launch(
        &self,
        file: &str,
        exact: bool,
        absolute: bool,
    ) -> Result<(String, String), String> {
        let relative;
        let file = if absolute {
            relative = self.uri_relative_path(file)?;
            relative.as_str()
        } else {
            file
        };
        // Match literal filenames (including # and %) before interpreting anchors.
        if self.contains_note(file) {
            return Ok((file.to_owned(), String::new()));
        }
        if exact {
            return Err("Путь к заметке не найден".into());
        }
        let find = |s: &str| -> Result<Option<String>, String> {
            let md = format!("{s}.md");
            if self.contains_note(s) {
                return Ok(Some(s.to_owned()));
            }
            if self.contains_note(&md) {
                return Ok(Some(md));
            }
            if absolute || s.is_empty() {
                return Ok(None);
            }
            // Relative note names use the same portable keys as wiki links.
            // Neither absolute OS paths nor explicit exact requests reach this
            // lookup. A CLI/URI has no picker, so never guess between matches.
            let mut path = None;
            for spelling in [s, md.as_str()] {
                if !spelling.to_ascii_lowercase().ends_with(".md") {
                    continue;
                }
                let leaf = spelling.rsplit('/').next().unwrap_or(spelling);
                let qualified = spelling
                    .contains('/')
                    .then(|| crate::file_paths::key(spelling));
                for candidate in self.paths.candidates(leaf) {
                    if qualified
                        .as_ref()
                        .is_some_and(|key| crate::file_paths::key(candidate) != *key)
                    {
                        continue;
                    }
                    if path.is_some() {
                        return Err("Несколько совпадений, укажите путь от корня".into());
                    }
                    path = Some(candidate.to_string());
                }
            }
            Ok(path)
        };
        if let Some(path) = find(file)? {
            return Ok((path, String::new()));
        }
        if file.matches('#').count() > 16 {
            return Err("Слишком много разделителей в адресе".into());
        }
        for (i, _) in file.rmatch_indices('#') {
            if let Some(path) = find(&file[..i])? {
                let parts = file[i + 1..].split('#').map(encode).collect::<Vec<_>>();
                return Ok((path, format!("#{}", parts.join("#"))));
            }
        }
        Err("Заметка не найдена в выбранном хранилище".into())
    }
}

#[cfg(test)]
mod image_launch_tests {
    use super::*;

    #[test]
    fn sync_open_checks_the_server_before_opening_a_login_window() {
        let args = |url: &str| {
            vec![
                "sync:open".into(),
                format!("syncUrl={url}"),
                "path=Folder/A.md".into(),
            ]
        };
        let mut deleted = vec![
            "sync:open".into(),
            "syncUrl=https://example.org/vault/".into(),
            "deleted=true".into(),
        ];
        assert!(
            matches!(Request::cli(&deleted).unwrap().action,Action::SyncHistory{path,..} if path.is_empty())
        );
        deleted.push("path=A.md".into());
        assert!(Request::cli(&deleted).is_err());
        let mut valid = args("https://example.org/vault/");
        assert!(
            matches!(Request::cli(&valid).unwrap().action,Action::SyncHistory{root,..} if root=="https://example.org/vault/")
        );
        valid.push("syncRoot=/tmp".into());
        assert!(Request::cli(&valid).is_err());
        for url in [
            "http://example.org/vault/",
            "https://example.org/other/",
            "https://user@example.org/vault/",
            "https://example.org/vault/#key",
            "https://example.org/x/../vault/",
        ] {
            assert!(Request::cli(&args(url)).is_err());
        }
    }

    #[test]
    fn sync_open_requires_explicit_local_archive_and_markdown() {
        let archive = std::env::temp_dir().join("Sync = история");
        let root = format!("syncRoot={}", archive.display());
        let command = |file: &str| ["sync:open".into(), root.clone(), format!("path={file}")];
        let req = Request::cli(&command("Folder/A.md")).unwrap();
        assert!(matches!(req.action, Action::SyncHistory { path, .. } if path == "Folder/A.md"));
        for bad in ["../A.md", "Folder/.obsidian/A.md", "canvas.canvas", "/A.md"] {
            assert!(Request::cli(&command(bad)).is_err());
        }
        let mut args = command("A.md").to_vec();
        args.push("key=secret".into());
        assert!(Request::cli(&args).is_err());
        assert!(Request::cli(&["sync:open".into(), "path=A.md".into()]).is_err());
        for scheme in ["chekakobs", "obsidian"] {
            assert!(
                Request::uri(&format!("{scheme}://sync:open?path=A.md&syncRoot=/tmp")).is_err()
            );
        }
    }

    #[test]
    fn workspace_edits_are_cli_only_and_cannot_bypass_review() {
        let save = Request::cli(&["workspace:save".into()]).unwrap();
        assert!(matches!(
            save.action,
            Action::Workspace(WorkspaceEdit::Save(None))
        ));
        let delete = Request::cli(&["workspace:delete".into(), "name=Работа = 2".into()]).unwrap();
        assert!(
            matches!(delete.action, Action::Workspace(WorkspaceEdit::Delete(name)) if name == "Работа = 2")
        );
        assert!(Request::cli(&["workspace:delete".into()]).is_err());
        for command in ["workspace:save", "workspace:delete"] {
            for bad in [
                "name=",
                "name= A",
                "name=abc\nxyz",
                &format!("name={}", "я".repeat(81)),
            ] {
                assert!(Request::cli(&[command.into(), bad.into()]).is_err());
            }
            assert!(
                Request::cli(&[command.into(), "name=A".into(), "confirm=true".into()]).is_err()
            );
            assert!(Request::uri(&format!("chekakobs://{command}?name=A")).is_err());
        }
    }

    #[test]
    fn template_preview_is_cli_only_and_never_accepts_confirmation() {
        let args = ["template:insert", "template=Шаблоны/A.md", "path=B.md"].map(str::to_owned);
        assert!(matches!(Request::cli(&args).unwrap().action,
            Action::TemplatePreview { source, target } if source == "Шаблоны/A.md" && target == "B.md"));
        let mut bad = args.to_vec();
        bad.push("confirm=true".into());
        assert!(Request::cli(&bad).is_err());
        for path in ["../B.md", ".obsidian/B.md", "B.canvas", "Шаблоны/A.md"] {
            let mut bad = args.clone();
            bad[2] = format!("path={path}");
            assert!(Request::cli(&bad).is_err());
        }
        assert!(Request::uri("chekakobs://template:insert?template=A.md&path=B.md").is_err());
    }

    #[test]
    fn publish_requests_only_stage_review_from_cli() {
        let parse =
            |args: &[&str]| Request::cli(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert!(matches!(
            parse(&["publish:add", "changed=true"]).unwrap().action,
            Action::Publication(PublicationEdit::Changes)
        ));
        assert!(
            matches!(parse(&["publish:remove","path=Папка/A=1.md"]).unwrap().action,
            Action::Publication(PublicationEdit::Remove(path)) if path == "Папка/A=1.md")
        );
        for args in [
            vec!["publish:remove", "changed=true"],
            vec!["publish:add", "path=../A.md"],
            vec!["publish:add", "path=A.md", "changed=true"],
            vec!["publish:add", "path=A.md", "url=https://example.org"],
            vec!["publish:remove", "path=A.md", "confirm=true"],
        ] {
            assert!(parse(&args).is_err());
        }
        for scheme in ["obsidian", "chekakobs"] {
            assert!(Request::uri(&format!("{scheme}://publish:add?path=A.md")).is_err());
            assert!(Request::uri(&format!("{scheme}://publish:remove?path=A.md")).is_err());
        }
    }

    #[test]
    fn cli_web_is_local_only_and_preserves_url_parameters() {
        let address = "https://example.org/a%20b?q=x=y&z=%23#part";
        let req = Request::cli(&[
            "web".into(),
            format!("url={address}"),
            "paneType=down".into(),
        ])
        .unwrap();
        assert!(matches!(req.action, Action::Web { url, pane: Pane::Down } if url == address));
        for scheme in ["obsidian", "chekakobs"] {
            assert!(
                Request::uri(&format!("{scheme}://web?url=https%3A%2F%2Fexample.org")).is_err()
            );
        }
        for arg in [
            "url=file:///tmp",
            "url=https://user@example.org",
            "url=javascript:void(0)",
        ] {
            assert!(Request::cli(&["web".into(), arg.into()]).is_err());
        }
        for extra in ["reviewed=true", "url=https://example.net", "paneType=other"] {
            assert!(Request::cli(&["web".into(), format!("url={address}"), extra.into()]).is_err());
        }
    }

    #[test]
    fn split_document_uris_preserve_literal_names_and_locations() {
        let root = tempfile::tempdir().unwrap();
        let cases = [
            ("Plan #1%.canvas", "", "canvas", "{}"),
            ("Plan #1%.pdf", "#page=7", "pdf", "%PDF-1.7"),
            (
                "Plan #1%.base",
                "#Roadmap",
                "base",
                "views:
  - type: table
    name: Roadmap
",
            ),
        ];
        for (path, _, _, body) in cases {
            std::fs::write(root.path().join(path), body).unwrap();
        }
        let vault = Vault::open(root.path()).unwrap();
        for (path, part, kind, _) in cases {
            for obsidian in [false, true] {
                let uri = vault.document_uri(path, obsidian).unwrap();
                let req = Request::uri(&format!("{uri}{}&paneType=split", encode(part))).unwrap();
                let Action::Open {
                    file,
                    exact,
                    absolute,
                    pane: Pane::Split,
                } = req.action
                else {
                    panic!()
                };
                let result = vault
                    .resolve_desktop_launch(&file, exact, absolute)
                    .unwrap();
                assert_eq!(result, (path.to_owned(), part.to_owned(), kind));
            }
        }
        assert!(
            vault
                .resolve_desktop_launch("Plan #1%.base#Missing", false, false)
                .is_err()
        );
    }

    #[test]
    fn saved_fragment_uris_cover_sibling_headings_and_never_create_markers() {
        let temp = tempfile::tempdir().unwrap();
        let path = "Notes.md";
        let body = "# Root\n## A\nFirst ^one\n## B\nLast\n";
        let file = temp.path().join(path);
        std::fs::write(&file, body).unwrap();
        let v = Vault::open(temp.path()).unwrap();
        let parent = crate::Bookmark::covering_rows(path, body, 2, 4, false).unwrap();
        assert_eq!(parent.row(body).unwrap(), 0);
        let uri = v.saved_fragment_uri(&parent, body).unwrap();
        assert!(uri.ends_with("%23Root"));
        let external = v.saved_fragment_uri_for(&parent, body, true).unwrap();
        assert_eq!(external, uri.replacen("chekakobs://", "obsidian://", 1));
        assert!(
            v.saved_fragment_uri_for(&parent, &format!("{body}draft"), true)
                .is_err()
        );
        let block = crate::Bookmark::covering_rows(path, body, 2, 2, true).unwrap();
        assert!(
            v.saved_fragment_uri(&block, body)
                .unwrap()
                .ends_with("%23%5Eone")
        );
        let external = v.saved_fragment_uri_for(&block, body, true).unwrap();
        assert!(external.starts_with("obsidian://open?"));
        assert!(external.ends_with("%23%5Eone"));
        assert!(crate::Bookmark::covering_rows(path, body, 2, 4, true).is_err());
        assert!(crate::Bookmark::covering_rows(path, body, 4, 4, true).is_err());
        assert!(
            v.saved_fragment_uri(&parent, &format!("{body}draft"))
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(file).unwrap(), body);
    }

    #[test]
    fn search_deep_links_reopen_exact_rows_and_reject_stale_hits() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Lab 100%");
        std::fs::create_dir(&root).unwrap();
        let path = "Заметка #3.md";
        let text = "# План\n## Стоимость 50% & сроки\nориентир ^plan-1\n";
        std::fs::write(root.join(path), text).unwrap();
        let v = Vault::open(&root).unwrap();
        let result = v.find("ориентир", 0, false, || false);
        let hit = &result.groups[0].lines[0];
        for (block, row) in [(false, 1), (true, 2)] {
            let uri = v.checked_match_uri(path, hit, block).unwrap().unwrap();
            let external = v
                .checked_match_uri_for(path, hit, block, true)
                .unwrap()
                .unwrap();
            assert_eq!(external, uri.replacen("chekakobs://", "obsidian://", 1));
            let req = Request::uri(&uri).unwrap();
            req.check_name(Some("Lab 100%")).unwrap();
            let Action::Open {
                file,
                exact,
                absolute,
                ..
            } = req.action
            else {
                panic!()
            };
            let (resolved, fragment, kind) =
                v.resolve_desktop_launch(&file, exact, absolute).unwrap();
            assert_eq!(resolved, path);
            assert_eq!(kind, "markdown");
            assert_eq!(crate::fragment_row(text, &fragment), Some(row));
        }
        std::fs::write(root.join(path), format!("{text}changed")).unwrap();
        assert!(v.checked_match_uri(path, hit, false).is_none());
        assert!(v.checked_match_uri(path, hit, true).is_none());
        assert!(v.checked_match_uri_for(path, hit, true, true).is_none());
        assert!(v.checked_match_uri_for(path, hit, false, true).is_none());
    }

    #[test]
    fn shell_selection_checks_current_files_without_reading_or_rewriting_contents() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Lab");
        std::fs::create_dir(&root).unwrap();
        let first = root.join("First.md");
        let second = root.join("Second #1.pdf");
        let raw = "\u{feff}---\r\nid: 007\r\n---\r\nText\r\n";
        std::fs::write(&first, raw).unwrap();
        std::fs::write(&second, b"synthetic file").unwrap();
        let vault = Vault::open(&root).unwrap();
        let files = [&first, &second].map(|p| p.to_str().unwrap().to_owned());
        vault.check_shell_documents(&files, || false).unwrap();
        assert!(vault.check_shell_documents(&files, || true).is_err());
        std::fs::remove_file(&second).unwrap();
        assert!(!vault.explorer_needs_scan(&files[1]).unwrap());
        assert!(
            vault
                .check_shell_documents(&files, || false)
                .unwrap_err()
                .contains("2 из 2")
        );
        std::fs::create_dir(&second).unwrap();
        assert!(vault.check_shell_documents(&files, || false).is_err());
        assert_eq!(std::fs::read_to_string(first).unwrap(), raw);
    }

    #[test]
    fn image_launch_requires_exact_indexed_document() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Lab");
        std::fs::create_dir_all(root.join("Pictures")).unwrap();
        let relative = "Pictures/Plan #1%20.png";
        std::fs::write(root.join(relative), b"synthetic index fixture").unwrap();
        let vault = Vault::open(&root).unwrap();
        let uri = vault.document_uri(relative, false).unwrap();
        let Action::Open {
            file,
            exact,
            absolute,
            ..
        } = Request::uri(&uri).unwrap().action
        else {
            panic!("expected an open request");
        };
        let (resolved, fragment, kind) = vault
            .resolve_desktop_launch(&file, exact, absolute)
            .unwrap();
        assert_eq!(resolved, relative);
        assert!(fragment.is_empty());
        assert_eq!(kind, "image");
        assert!(
            vault
                .resolve_desktop_launch("Plan #1%20.png", true, false)
                .is_err()
        );
        assert!(
            vault
                .resolve_desktop_launch(
                    root.parent().unwrap().join(relative).to_str().unwrap(),
                    true,
                    true
                )
                .is_err()
        );
        assert!(vault.document_uri("Pictures/Missing.png", false).is_none());
    }

    #[test]
    fn media_launch_classifies_indexed_files_and_preserves_literal_names() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Lab");
        std::fs::create_dir_all(root.join("Clips")).unwrap();
        let formats = [
            (
                "audio",
                &["WAV", "mp3", "flac", "ogg", "opus", "m4a", "webm", "3gp"][..],
            ),
            ("video", &["MP4", "mov", "mkv", "ogv"][..]),
        ];
        for (_, extensions) in formats {
            for ext in extensions {
                let name = format!("Clips/Clip #1%20.{ext}");
                assert!(is_document_path(&name));
                std::fs::write(root.join(name), b"index only").unwrap();
            }
        }
        let vault = Vault::open(&root).unwrap();
        for (kind, extensions) in formats {
            for ext in extensions {
                let name = format!("Clips/Clip #1%20.{ext}");
                assert_eq!(vault.document_kind_at(&name), Some(kind));
                for obsidian in [false, true] {
                    let uri = vault.document_uri(&name, obsidian).unwrap();
                    let Action::Open {
                        file,
                        exact,
                        absolute,
                        ..
                    } = Request::uri(&uri).unwrap().action
                    else {
                        panic!("expected an open request");
                    };
                    let target = vault
                        .resolve_desktop_launch(&file, exact, absolute)
                        .unwrap();
                    assert_eq!(target, (name.clone(), String::new(), kind));
                }
                assert!(
                    vault
                        .resolve_desktop_launch(&format!("Clip #1%20.{ext}"), true, false)
                        .is_err()
                );
            }
        }
    }

    #[test]
    fn media_uri_round_trips_segments_with_literal_hash_and_percent() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Lab");
        std::fs::create_dir(&root).unwrap();
        let paths = ["A #1%20.mp4", "A #1%20.wav"];
        for path in paths {
            std::fs::write(root.join(path), b"index only").unwrap();
        }
        let vault = Vault::open(&root).unwrap();
        for path in paths {
            for at in [0, 1, 12345, 3600001] {
                let uri = vault.media_time_uri(path, at).unwrap();
                let Action::Open {
                    file,
                    exact,
                    absolute,
                    ..
                } = Request::uri(&uri).unwrap().action
                else {
                    panic!("expected open");
                };
                let (resolved, fragment, _) = vault
                    .resolve_desktop_launch(&file, exact, absolute)
                    .unwrap();
                assert_eq!(resolved, path);
                let time = crate::MediaTime::parse(&fragment).unwrap();
                assert_eq!(time.milliseconds(), (at, None));
                assert!(time.is_explicit());
                assert_eq!(time.fragment(), fragment);
                assert_eq!(vault.media_segment_uri(path, time).unwrap(), uri);
            }
            let resolve =
                |part: &str| vault.resolve_desktop_launch(&format!("{path}{part}"), false, false);
            let (_, fragment, _) = resolve("#t=1:00.25,1:03").unwrap();
            assert_eq!(
                crate::MediaTime::parse(&fragment).unwrap().milliseconds(),
                (60250, Some(63000))
            );
            for bad in ["#t=", "#t=4,3", "#t=2&t=3", "#t=2#t=4", "#t=2|x", "#page=2"] {
                assert!(resolve(bad).is_err());
            }
        }
    }

    #[test]
    fn image_file_uris_decode_once_and_reject_nonlocal_paths() {
        let root = if cfg!(windows) {
            "file:///C:/Lab"
        } else {
            "file:///Lab"
        };
        for ext in ["png", "jpg", "JPEG", "bmp", "gif", "webp", "svg"] {
            let request = Request::document_uri(&format!("{root}/Plan%20%231%2520.{ext}")).unwrap();
            let Action::Open {
                file,
                exact: true,
                absolute: true,
                ..
            } = request.action
            else {
                panic!("expected a literal local path");
            };
            assert!(file.ends_with(&format!("Plan #1%20.{ext}")));
        }
        for item in [
            "%2e%2e/a.png",
            "a%2fb.png",
            "a%5cb.png",
            "a.png.exe",
            "a.svg#b.png",
        ] {
            assert!(Request::document_uri(&format!("{root}/{item}")).is_err());
        }
        assert!(Request::document_uri("file://remote/Lab/a.png").is_err());
    }
}
