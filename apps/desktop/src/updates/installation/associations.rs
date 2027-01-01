//! Advisory check of optional per-user registrations. Never follow
//! a path from the registry or return its contents to the desktop bridge.
mod shortcut;
use super::{UiLanguage, Value, json};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS},
    System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, REG_SZ, RegCloseKey, RegOpenKeyExW, RegQueryInfoKeyW,
        RegQueryValueExW,
    },
};

const DOCUMENTS: &[&str] = &[
    ".md", ".canvas", ".base", ".pdf", ".png", ".jpg", ".jpeg", ".bmp", ".gif", ".webp", ".svg",
    ".wav", ".mp3", ".flac", ".ogg", ".opus", ".m4a", ".webm", ".3gp", ".mp4", ".mov", ".mkv",
    ".ogv",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Absent,
    Current,
    Other,
    Different,
    Unavailable,
}
use State::*;
type Check<T> = Result<T, State>;

impl State {
    fn code(self) -> &'static str {
        match self {
            Absent => "absent",
            Current => "current",
            Other => "otherPath",
            Different => "different",
            Unavailable => "unavailable",
        }
    }

    fn label(self, lang: UiLanguage) -> &'static str {
        match self {
            Absent => lang.text("нет регистрации", "not registered"),
            Current => lang.text("эта папка", "this folder"),
            Other => lang.text("другая папка", "another folder"),
            Different => lang.text("другая конфигурация", "different configuration"),
            Unavailable => lang.text("проверка недоступна", "could not check"),
        }
    }
}

pub(super) struct Report {
    uri: State,
    files: State,
    shortcut: State,
    scope: Option<&'static str>,
}

impl Report {
    pub(super) fn state(&self) -> Value {
        json!({"uri":self.uri.code(),"openWith":self.files.code(),"startMenu":self.shortcut.code(),"scope":self.scope})
    }

    pub(super) fn summary(&self, lang: UiLanguage) -> Vec<String> {
        let title = lang.text("Открыть с помощью", "Open with");
        let files = match self.scope {
            Some("markdown") => format!("{title} (Markdown)"),
            Some("documents") => format!("{title} ({})", lang.text("документы", "documents")),
            _ => title.to_owned(),
        };
        let mut lines = vec![
            format!("chekakobs:// · {}", self.uri.label(lang)),
            format!("{files} · {}", self.files.label(lang)),
            format!(
                "{} · {}",
                lang.text("Ярлык «Пуск»", "Start menu shortcut"),
                self.shortcut.label(lang)
            ),
        ];
        if self.uri == Other || self.files == Other || self.shortcut == Other {
            lines.push(
                lang.text(
                    "Для переноса привязок откройте START.md в новой папке и найдите Upgrade.",
                    "To switch registrations, see Upgrade in START.md in the new folder.",
                )
                .to_owned(),
            );
        }
        lines
    }
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: only successful opens construct Key. Predefined handles are never wrapped.
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

impl Key {
    fn open(parent: HKEY, path: &str, missing: State) -> Check<Self> {
        let mut key = null_mut();
        // SAFETY: the name is NUL terminated, the parent is live, and key is writable.
        match unsafe { RegOpenKeyExW(parent, wide(path).as_ptr(), 0, KEY_READ, &mut key) } {
            ERROR_SUCCESS => Ok(Self(key)),
            ERROR_FILE_NOT_FOUND => Err(missing),
            _ => Err(Unavailable),
        }
    }

    fn child(&self, name: &str) -> Check<Self> {
        Self::open(self.0, name, Different)
    }

    fn counts(&self) -> Check<(u32, u32)> {
        let (mut children, mut values) = (0, 0);
        // SAFETY: all optional outputs other than the two writable counts are omitted.
        let code = unsafe {
            RegQueryInfoKeyW(
                self.0,
                null_mut(),
                null_mut(),
                null(),
                &mut children,
                null_mut(),
                null_mut(),
                &mut values,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if code != ERROR_SUCCESS {
            return Err(Unavailable);
        }
        Ok((children, values))
    }

    fn string(&self, name: &str) -> Check<String> {
        let mut kind = 0;
        let mut data = vec![0u16; 32768];
        let mut bytes = (data.len() * 2) as u32;
        // SAFETY: the input size in bytes covers exactly data. Only a complete
        // REG_SZ with one trailing terminator is interpreted as text.
        match unsafe {
            RegQueryValueExW(
                self.0,
                wide(name).as_ptr(),
                null(),
                &mut kind,
                data.as_mut_ptr().cast(),
                &mut bytes,
            )
        } {
            ERROR_SUCCESS => (),
            ERROR_FILE_NOT_FOUND | ERROR_MORE_DATA => return Err(Different),
            _ => return Err(Unavailable),
        }
        if kind != REG_SZ || !bytes.is_multiple_of(2) {
            return Err(Different);
        }
        data.truncate(bytes as usize / 2);
        if data.pop() != Some(0) || data.contains(&0) {
            return Err(Different);
        }
        String::from_utf16(&data).map_err(|_| Different)
    }
}

fn require(condition: bool) -> Check<()> {
    if condition { Ok(()) } else { Err(Different) }
}

fn read(root: &str, uri: bool, exe: &str) -> Check<(State, Option<&'static str>)> {
    let key = Key::open(HKEY_CURRENT_USER, root, Absent)?;
    let owner = key.string("CheKakObsOwner")?;
    require(
        owner.to_ascii_lowercase().ends_with(r"\chekakobs.exe")
            && std::path::Path::new(&owner).is_absolute()
            && !owner.contains('"')
            && !owner.chars().any(char::is_control),
    )?;
    let scope = if uri {
        require(
            key.counts()? == (2, 3)
                && key.string("")? == "URL:CheKakObs"
                && key.string("URL Protocol")?.is_empty(),
        )?;
        let icon = key.child("DefaultIcon")?;
        require(icon.counts()? == (0, 1) && icon.string("")? == format!("\"{owner}\",0"))?;
        None
    } else {
        require(key.counts()? == (2, 2) && key.string("FriendlyAppName")? == "CheKakObs")?;
        let types = key.child("SupportedTypes")?;
        match types.counts()? {
            (0, 1) if types.string(".md")?.is_empty() => Some("markdown"),
            (0, n) if n as usize == DOCUMENTS.len() => {
                for ext in DOCUMENTS {
                    require(types.string(ext)?.is_empty())?;
                }
                Some("documents")
            }
            _ => return Err(Different),
        }
    };
    let shell = key.child("shell")?;
    let open = shell.child("open")?;
    let command = open.child("command")?;
    let flag = if uri { "--open-uri" } else { "--open-file" };
    require(
        shell.counts()? == (1, 0)
            && open.counts()? == (1, 0)
            && command.counts()? == (0, 1)
            && command.string("")? == format!("\"{owner}\" {flag} \"%1\""),
    )?;
    Ok((
        if owner.eq_ignore_ascii_case(exe) {
            Current
        } else {
            Other
        },
        scope,
    ))
}

pub(super) fn inspect() -> Report {
    let Some(exe) = std::env::current_exe().ok().and_then(|p| {
        p.with_file_name("CheKakObs.exe")
            .to_str()
            .map(str::to_owned)
    }) else {
        return Report {
            uri: Unavailable,
            files: Unavailable,
            shortcut: Unavailable,
            scope: None,
        };
    };
    let exe = exe.strip_prefix(r"\\?\").unwrap_or(&exe);
    let get = |path, uri| read(path, uri, exe).unwrap_or_else(|state| (state, None));
    let (uri, _) = get(r"Software\Classes\chekakobs", true);
    let (files, scope) = get(r"Software\Classes\Applications\CheKakObs.exe", false);
    Report {
        uri,
        files,
        scope,
        shortcut: shortcut::inspect(exe),
    }
}
