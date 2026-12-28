use crate::{LocalMedia, Vault};
use std::collections::BTreeSet;

pub const SWITCHER_TYPES: [&str; 7] = ["note", "canvas", "base", "pdf", "image", "audio", "video"];

/// Double quotes within a quoted name. Backslashes remain path separators,
/// including a Windows path ending in a backslash before the closing quote.
pub fn folder_filter(folder: &str) -> String {
    let path = if folder.is_empty() { "/" } else { folder };
    format!("folder:\"{}\" ", path.replace('"', "\"\""))
}

/// Consume a single leading folder filter. Paths retain their case and spaces.
pub fn folder_prefix(input: &str) -> Option<(String, &str)> {
    if !input.get(..7)?.eq_ignore_ascii_case("folder:") {
        return None;
    }
    let body = &input[7..];
    let (path, rest) = if let Some(mut quoted) = body.strip_prefix('"') {
        let mut path = String::new();
        loop {
            let (part, tail) = quoted.split_once('"')?;
            path.push_str(part);
            if let Some(next) = tail.strip_prefix('"') {
                path.push('"');
                quoted = next;
            } else if tail.is_empty() || tail.starts_with(char::is_whitespace) {
                break (path, tail);
            } else {
                return None;
            }
        }
    } else {
        let (part, tail) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
        if part.contains('"') {
            return None;
        }
        (part.to_owned(), tail)
    };
    if path.is_empty() || path.chars().any(char::is_control) {
        return None;
    }
    Some((path.replace('\\', "/").trim_matches('/').to_owned(), rest))
}

pub fn in_folder(path: &str, folder: &str) -> bool {
    if folder.is_empty() {
        return !path.contains('/');
    }
    path.strip_prefix(folder)
        .is_some_and(|tail| tail.starts_with('/'))
}

pub fn switcher_type(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map_or("", |(_, ext)| ext);
    if ext.eq_ignore_ascii_case("md") {
        return "note";
    }
    if ext.eq_ignore_ascii_case("canvas") {
        return "canvas";
    }
    if ext.eq_ignore_ascii_case("base") {
        return "base";
    }
    match Vault::indexed_media_kind(path) {
        Some(LocalMedia::Picture) => "image",
        Some(LocalMedia::Audio) => "audio",
        Some(LocalMedia::Video) => "video",
        Some(LocalMedia::Pdf) => "pdf",
        None => "file",
    }
}

#[derive(Clone, Default)]
pub struct SwitcherQuery {
    pub text: String,
    pub folder: Option<String>,
    pub types: BTreeSet<&'static str>,
}

impl SwitcherQuery {
    pub fn parse(mut input: &str) -> Self {
        let mut scope = Self::default();
        input = input.trim_start();
        while !input.is_empty() {
            if let Some((folder, rest)) = folder_prefix(input) {
                scope.folder = Some(folder);
                input = rest.trim_start();
                continue;
            }
            let (word, rest) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
            let Some((key, value)) = word.split_once(':') else {
                break;
            };
            if !key.eq_ignore_ascii_case("type") {
                break;
            }
            let Some(kind) = SWITCHER_TYPES
                .into_iter()
                .find(|k| k.eq_ignore_ascii_case(value))
            else {
                break;
            };
            scope.types.insert(kind);
            input = rest.trim_start();
        }
        scope.text = input.to_owned();
        scope
    }

    pub fn uses_aliases(&self) -> bool {
        !self.text.trim().is_empty() && (self.types.is_empty() || self.types.contains("note"))
    }

    pub fn filtered(&self) -> bool {
        self.folder.is_some() || !self.types.is_empty()
    }

    pub(super) fn accepts(&self, path: &str) -> bool {
        self.folder.as_ref().is_none_or(|f| in_folder(path, f))
            && (self.types.is_empty() || self.types.contains(switcher_type(path)))
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        for kind in &self.types {
            out.push_str(&format!("type:{kind} "));
        }
        if let Some(folder) = &self.folder {
            out.push_str(&folder_filter(folder));
        }
        out.push_str(&self.text);
        out
    }

    pub fn folder_query(&self, path: &str) -> Option<String> {
        let folder = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        self.with_folder(folder)
    }

    pub fn with_folder(&self, folder: &str) -> Option<String> {
        let folder = folder.trim_matches('/');
        if folder.contains('\\') || folder.chars().any(char::is_control) {
            return None;
        }
        let mut next = self.clone();
        next.folder = Some(folder.to_owned());
        let value = next.render();
        (value.chars().count() <= 4096).then_some(value)
    }
}
