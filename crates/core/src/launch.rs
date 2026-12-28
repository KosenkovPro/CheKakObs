//! Parse requests without touching the filesystem. Only the caller chooses a vault.
use crate::Vault;
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use std::collections::BTreeMap;

mod create;
pub use create::{Capture, CapturePlan};

fn pane_type(value: Option<&str>) -> Result<Pane, String> {
    let pane = match value {
        None => Pane::Default,
        Some("tab") => Pane::Tab,
        Some("split") => Pane::Split,
        Some("window") => Pane::Window,
        _ => return Err("Неизвестный тип панели".into()),
    };
    Ok(pane)
}

pub struct Request {
    pub vault: Option<String>,
    pub action: Action,
}
pub enum Action {
    Open {
        file: String,
        exact: bool,
        absolute: bool,
        pane: Pane,
    },
    New(Capture),
    Search(String),
    Daily,
    Unique,
    Vault,
}
#[derive(Clone, Copy)]
pub enum Pane {
    Default,
    Tab,
    Split,
    Window,
}

fn scheme(s: &str) -> Option<&str> {
    let (name, tail) = s.split_once("://")?;
    (name.eq_ignore_ascii_case("obsidian") || name.eq_ignore_ascii_case("chekakobs"))
        .then_some(tail)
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
impl Request {
    pub fn uri(raw: &str) -> Result<Self, String> {
        let tail = scheme(raw).ok_or("Неизвестная схема URI")?;
        if raw.len() > 32768 || raw.contains('#') {
            return Err("Проверьте длину URI и кодирование # как %23".into());
        }
        if !tail.contains('?') {
            if let Some(target) = tail.strip_prefix("vault/") {
                let (vault, file) = target.split_once('/').unwrap_or((target, ""));
                let vault = decode(vault)?;
                let file = decode(file)?;
                if vault.is_empty()
                    || vault.contains(['/', '\\'])
                    || file.starts_with(['/', '\\'])
                    || vault.chars().chain(file.chars()).any(char::is_control)
                {
                    return Err("Некорректный короткий URI хранилища".into());
                }
                let action = if file.is_empty() {
                    Action::Vault
                } else {
                    Action::Open {
                        file,
                        exact: false,
                        absolute: false,
                        pane: Pane::Default,
                    }
                };
                return Ok(Self {
                    vault: Some(vault),
                    action,
                });
            }
            if tail.starts_with('/') {
                let arg = format!("path={tail}");
                return Self::parse("open", std::iter::once(arg.as_str()), true);
            }
        }
        let (cmd, args) = tail.split_once('?').unwrap_or((tail, ""));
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
                None if capture && matches!(arg, "append" | "prepend" | "silent") => (arg, "true"),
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
    pub fn check_name(&self, name: Option<&str>) -> Result<(), String> {
        if self.vault.as_deref().is_some_and(|v| Some(v) != name) {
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
        let outside = "Абсолютный путь вне выбранного хранилища";
        let root = self.root.to_str().ok_or(outside)?;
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
        if !self.root.is_absolute()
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
        Some(format!(
            "{scheme}://open?vault={}&file={}",
            encode(&self.name()?),
            encode(path)
        ))
    }
    pub fn launch_target(&self, file: &str, exact: bool) -> Result<(String, String), String> {
        self.resolve_launch(file, exact, false)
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
            if absolute || s.contains('/') || s.is_empty() {
                return Ok(None);
            }
            let mut found = self.paths.iter().filter(|p| {
                let name = p.rsplit('/').next().unwrap_or_default();
                name == s || name == md
            });
            let path = found.next().cloned();
            if found.next().is_some() {
                return Err("Несколько совпадений, укажите путь от корня".into());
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
