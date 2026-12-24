//! Parse requests without touching the filesystem. Only the caller chooses a vault.
use crate::Vault;
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use std::collections::BTreeMap;

pub struct Request {
    pub vault: Option<String>,
    pub action: Action,
}
pub enum Action {
    Open {
        file: String,
        exact: bool,
        pane: Pane,
    },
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
        for arg in args {
            let (k, v) = arg
                .split_once('=')
                .ok_or("Нужен параметр вида имя=значение")?;
            let value = if uri { decode(v)? } else { v.to_owned() };
            if k.is_empty() || value.chars().any(char::is_control) || p.insert(k, value).is_some() {
                return Err("Некорректный или повторный параметр запуска".into());
            }
        }
        let vault = p.remove("vault");
        let action = match cmd {
            "open" => {
                let pane = match p.remove("paneType").as_deref() {
                    None => Pane::Default,
                    Some("tab") => Pane::Tab,
                    Some("split") => Pane::Split,
                    Some("window") => Pane::Window,
                    _ => return Err("Неизвестный тип панели".into()),
                };
                let exact = !uri && p.contains_key("path");
                match p.remove(if exact { "path" } else { "file" }) {
                    Some(file) if !file.is_empty() => Action::Open { file, exact, pane },
                    None if p.is_empty() && matches!(pane, Pane::Default) => Action::Vault,
                    _ => return Err("Укажите заметку через file".into()),
                }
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
    pub fn note_uri(&self, path: &str) -> Option<String> {
        if !self.contains_note(path) {
            return None;
        }
        Some(format!(
            "chekakobs://open?vault={}&file={}",
            encode(&self.name()?),
            encode(path)
        ))
    }
    pub fn launch_target(&self, file: &str, exact: bool) -> Result<(String, String), String> {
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
            if s.contains('/') || s.is_empty() {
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
                return Ok((path, format!("#{}", encode(&file[i + 1..]))));
            }
        }
        Err("Заметка не найдена в выбранном хранилище".into())
    }
}
