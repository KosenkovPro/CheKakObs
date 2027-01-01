//! Callback construction is inert. Desktop offers a user-reviewed handoff.
use super::{BTreeMap, Vault};
use crate::Result;
use url::Url;

pub struct Callback(Url);
pub struct Hook {
    pub success: Option<Callback>,
    pub error: Option<Callback>,
}
impl Callback {
    pub(super) fn parse(raw: String) -> Result<Self> {
        let invalid = "Некорректный адрес обратного вызова";
        if raw.len() > 2048
            || raw.contains(['\\', '"', '\'', '\x60'])
            || raw.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(invalid.into());
        }
        let url = Url::parse(&raw).map_err(|_| invalid)?;
        let host = url.host_str().ok_or(invalid)?;
        if url.scheme() != "https"
            && !(matches!(
                url.scheme(),
                "hook" | "shortcuts" | "drafts" | "bear" | "things" | "omnifocus" | "ia-writer"
            ) && host == "x-callback-url")
        {
            return Err(
                "Для обратного вызова нужен HTTPS или поддерживаемый x-callback-url".into(),
            );
        }
        if url.fragment().is_some()
            || url.password().is_some()
            || !url.username().is_empty()
            || url.query_pairs().any(|(key, _)| {
                matches!(
                    key.to_ascii_lowercase().as_str(),
                    "name"
                        | "url"
                        | "file"
                        | "errorcode"
                        | "errormessage"
                        | "x-success"
                        | "x-error"
                        | "x-cancel"
                )
            })
        {
            return Err(invalid.into());
        }
        Ok(Self(url))
    }
    pub fn endpoint(&self) -> &str {
        self.0.as_str()
    }
    pub fn no_note(&self) -> String {
        let mut dest = self.0.clone();
        dest.query_pairs_mut()
            .append_pair("errorCode", "1")
            .append_pair("errorMessage", "No active note");
        dest.into()
    }
    pub fn for_note(&self, v: &Vault, path: &str) -> Result<String> {
        let uri = v.obsidian_note_uri(path).ok_or("Нет ссылки на заметку")?;
        let absolute = v.tree_absolute_path(path).ok_or("Нет пути заметки")?;
        let file = Url::from_file_path(absolute).map_err(|_| "Нет локального URL")?;
        let mut dest = self.0.clone();
        dest.query_pairs_mut()
            .append_pair("name", stem(path)?)
            .append_pair("url", &uri)
            .append_pair("file", file.as_str());
        if dest.as_str().len() > 32768 {
            return Err("Слишком длинная ссылка".into());
        }
        Ok(dest.into())
    }
}
fn stem(path: &str) -> Result<&str> {
    std::path::Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "Нет имени заметки".into())
}
impl Hook {
    pub(super) fn parse(params: &mut BTreeMap<&str, String>) -> Result<Self> {
        Ok(Self {
            success: params
                .remove("x-success")
                .map(Callback::parse)
                .transpose()?,
            error: params.remove("x-error").map(Callback::parse).transpose()?,
        })
    }
    pub fn markdown(v: &Vault, path: &str) -> Result<String> {
        let uri = v.obsidian_note_uri(path).ok_or("Нет ссылки на заметку")?;
        let mut label = String::new();
        for ch in stem(path)?.chars() {
            if ch.is_ascii_punctuation() {
                label.push('\\');
            }
            label.push(ch);
        }
        Ok(format!("[{label}]({uri})"))
    }
}
