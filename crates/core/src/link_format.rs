//! Syntax and address selection for newly inserted links only.
use super::*;
use serde::Deserialize;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum LinkPath {
    #[default]
    Shortest,
    Relative,
    Vault,
}
impl LinkPath {
    pub fn label(self) -> &'static str {
        match self {
            Self::Shortest => "Кратчайший уникальный",
            Self::Relative => "Относительно заметки",
            Self::Vault => "От корня хранилища",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Shortest => Self::Relative,
            Self::Relative => Self::Vault,
            Self::Vault => Self::Shortest,
        }
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct LinkFormat {
    pub path: LinkPath,
    pub markdown: bool,
}
fn encode_url(raw: &str) -> String {
    use percent_encoding::{AsciiSet, CONTROLS};
    const ESCAPE: &AsciiSet = &CONTROLS
        .add(b' ')
        .add(b'%')
        .add(b'(')
        .add(b')')
        .add(b'<')
        .add(b'>')
        .add(b'"')
        .add(b'?')
        .add(b'\\')
        .add(b'[')
        .add(b']')
        .add(b'|');
    let mut result = String::new();
    for c in raw.chars() {
        if c.is_ascii() {
            result.extend(percent_encoding::percent_encode(&[c as u8], ESCAPE))
        } else {
            result.push(c)
        }
    }
    result
}
impl Vault {
    /// The caller inserts the leading exclamation mark for an embed.
    pub fn new_link(
        &self,
        from: &str,
        to: &str,
        fragment: &str,
        caption: Option<&str>,
        format: LinkFormat,
    ) -> Result<String> {
        let note = self.paths.contains(to);
        let pdf = self.local_media(to) == Some(LocalMedia::Pdf);
        if pdf && !fragment.is_empty() {
            PdfTarget::new(to.to_owned()).fragment(fragment)?;
        }
        if !self.paths.contains(from)
            || !(note || self.assets.contains(to) || self.canvases.contains(to))
        {
            return Err("Не найдена цель ссылки".into());
        }
        if to.contains(['#', '|', '[', ']', '\r', '\n'])
            || !fragment.is_empty()
                && ((!note && !pdf) || !fragment.starts_with('#') || fragment.len() == 1)
            || fragment.contains(['|', '[', ']', '\r', '\n'])
            || caption.is_some_and(|s| s.contains(['[', ']', '\n', '\r']))
        {
            return Err("Неподдерживаемые символы в ссылке".into());
        }
        let base = to.rsplit('/').next().unwrap();
        let short = if note { &base[..base.len() - 3] } else { base };
        let unique = if note {
            self.paths
                .iter()
                .filter(|p| p.rsplit('/').next() == Some(base))
                .take(2)
                .count()
                == 1
        } else {
            self.assets
                .iter()
                .chain(&self.canvases)
                .filter(|p| p.rsplit('/').next() == Some(base))
                .take(2)
                .count()
                == 1
        };
        let local = from == to && !fragment.is_empty();
        let matches = |raw: &str| {
            if note {
                self.resolve(from, raw).as_deref() == Some(to)
                    && self
                        .attachment_target(from, raw.split('#').next().unwrap())
                        .is_none()
            } else {
                self.attachment_target(from, raw.split('#').next().unwrap())
                    .is_some_and(|r| r.as_deref() == Ok(to))
                    && self.resolve(from, raw).is_none()
            }
        };
        let mut paths = Vec::new();
        if local {
            paths.push(String::new())
        } else {
            if format.path == LinkPath::Shortest && unique {
                paths.push(base.to_owned())
            }
            if format.path != LinkPath::Relative && (unique || to.contains('/')) {
                paths.push(to.to_owned())
            }
            let mut relative = rename::relative(from, to);
            if !relative.starts_with("../") {
                relative.insert_str(0, "./")
            }
            paths.push(relative);
        }
        for mut path in paths {
            if note
                && !format.markdown
                && !local
                && path.ends_with(".md")
                && !path[..path.len() - 3].to_ascii_lowercase().ends_with(".md")
            {
                path.truncate(path.len() - 3);
            }
            if !local && path.is_empty() {
                continue;
            }
            let raw = if format.markdown {
                encode_url(&format!("{path}{fragment}"))
            } else {
                format!("{path}{}", fragment.replace('%', "%25"))
            };
            if !matches(&raw) {
                continue;
            }
            let label = caption.filter(|s| !s.is_empty());
            let rendered = if format.markdown {
                let default = if local {
                    fragment[1..].to_string()
                } else {
                    format!("{short}{fragment}")
                };
                format!("[{}]({raw})", label.unwrap_or(&default))
            } else if let Some(label) = label.filter(|s| *s != raw) {
                format!("[[{raw}|{label}]]")
            } else {
                format!("[[{raw}]]")
            };
            if graph::inline_links(&rendered)
                .any(|(r, _, target)| r == (0..rendered.len()) && matches(target))
            {
                return Ok(rendered);
            }
        }
        Err("Нельзя однозначно указать цель ссылки".into())
    }
}
