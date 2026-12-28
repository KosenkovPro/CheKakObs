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
pub(crate) fn encode_url(raw: &str) -> String {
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
pub(super) fn encode_trail<'a>(parts: impl IntoIterator<Item = &'a str>, markdown: bool) -> String {
    parts
        .into_iter()
        .map(|part| {
            let escaped = if markdown {
                encode_url(part)
            } else {
                part.replace('%', "%25")
            };
            escaped.replace('#', "%23")
        })
        .collect::<Vec<_>>()
        .join("#")
}

pub(super) fn valid_view_name(name: &str) -> bool {
    !name.is_empty() && name.trim() == name && !name.chars().any(char::is_control)
        && !name.contains(['[', ']', '|', '\\']) && !name.contains("%%")
}

impl Vault {
    /// The destination of a paste is unknown. A document-relative fallback
    /// or a path shadowed by a nested note would silently change its target.
    pub fn clipboard_link(&self, path: &str, markdown: bool) -> Result<String> {
        self.clipboard_links(&[path], markdown)
    }

    /// Check all possible vault-relative targets together. Each existing file
    /// contributes its component suffixes once, regardless of selection size.
    pub fn clipboard_links(&self, paths: &[&str], markdown: bool) -> Result<String> {
        if let Some(path) = paths.iter().find(|p| !self.paths.contains(**p)) {
            return Err(format!("Невозможно создать ссылку · {path}"));
        }
        self.clipboard_file_links(paths, markdown)
    }

    /// Keep attachment extensions. A raw or URL-decoded candidate may
    /// coincide with the target itself, never with a second file.
    pub fn clipboard_file_links(&self, paths: &[&str], markdown: bool) -> Result<String> {
        use std::collections::HashMap;
        let ambiguous = "Путь неоднозначен. Скопируйте путь от корня хранилища";
        let mut notes = HashMap::new();
        let mut attachments = HashMap::new();
        let mut text = String::new();
        for &path in paths {
            let note = self.paths.contains(path);
            if !(note || self.assets.contains(path) || self.canvases.contains(path))
                || path.contains(['#', '|', '[', ']', '\r', '\n'])
                || (!note && (path.contains([':', '\\', '?']) || path.chars().any(char::is_control)))
            {
                return Err(format!("Невозможно создать ссылку · {path}"));
            }
            let name = path.rsplit('/').next().unwrap();
            let title = if note { &name[..name.len() - 3] } else { name };
            let short = path
                .strip_suffix(".md")
                .filter(|p| !p.to_ascii_lowercase().ends_with(".md") && !title.is_empty())
                .unwrap_or(path);
            let link = if markdown {
                format!("[{title}]({})", encode_url(path))
            } else {
                format!("[[{short}]]")
            };
            let (_, _, raw) = graph::inline_links(&link)
                .find(|(r, _, _)| *r == (0..link.len()))
                .ok_or_else(|| format!("Не удалось разобрать ссылку · {path}"))?;
            let decoded = percent_encoding::percent_decode_str(raw).decode_utf8_lossy();
            if note {
                if self.resolve(path, raw).as_deref() != Some(path) {
                    return Err(format!("{ambiguous} · {path}"));
                }
            } else if (raw != path && decoded != path) || !name.contains('.')
                || (path.contains('/') && !self.attachment_target(path, raw).is_some_and(|r| r.as_deref() == Ok(path)))
            {
                return Err(format!("{ambiguous} · {path}"));
            }
            for candidate in [raw, decoded.as_ref()] {
                if candidate.split('/').any(|p| matches!(p, "." | ".."))
                    || candidate.starts_with('/')
                {
                    return Err(ambiguous.into());
                }
                let key = if candidate.to_ascii_lowercase().ends_with(".md") {
                    candidate.to_owned()
                } else {
                    format!("{candidate}.md")
                };
                if notes.insert(key, path).is_some_and(|other| other != path) {
                    return Err(format!("{ambiguous} · {path}"));
                }
                if candidate.contains('.')
                    && attachments.insert(candidate.to_owned(), path).is_some_and(|other| other != path)
                {
                    return Err(format!("{ambiguous} · {path}"));
                }
            }
            if !text.is_empty() {
                text.push('\n')
            }
            text.push_str(&link);
        }
        fn suffixes(p: &str) -> impl Iterator<Item = usize> + '_ {
            std::iter::once(0).chain(p.match_indices('/').map(|(i, _)| i + 1))
        }
        for file in &self.paths {
            for i in suffixes(file) {
                if let Some(target) = notes.get(&file[i..])
                    && *target != file.as_str()
                {
                    return Err(format!("{ambiguous} · {target}"));
                }
            }
        }
        if !attachments.is_empty() {
            for file in self.assets.iter().chain(&self.canvases) {
                if suffixes(file).any(|i| attachments.get(&file[i..]).is_some_and(|p| *p != file.as_str())) {
                    return Err(format!("{ambiguous} · {file}"));
                }
            }
        }
        Ok(text)
    }

    /// Clipboard links may be pasted into a different folder. A shorter
    /// suffix is safe only when every relative resolution points here.
    pub fn clipboard_base_view(
        &self,
        path: &str,
        doc: &crate::bases::Document,
        markdown: bool,
    ) -> Result<String> {
        let name = doc.link_name().ok_or("Нужно уникальное имя представления")?;
        let revision = doc.file_revision().ok_or("Нужен файл базы")?;
        if self.base_changed(path, revision) || self.revision(path, doc.source.as_bytes()) != revision {
            return Err("Обновите базу перед копированием".into());
        }
        let fragment = encode_trail(["", name], markdown);
        for candidate in [path.rsplit('/').next().unwrap_or(path), path] {
            let raw = if markdown || candidate.contains(['#', '[', ']', '|', '%']) {
                encode_url(candidate).replace('#', "%23")
            } else {
                candidate.to_owned()
            };
            let shadowed = |file: &str| [candidate, raw.as_str()].iter().any(|suffix| {
                file == *suffix || file.strip_suffix(*suffix).is_some_and(|s| s.ends_with('/'))
            });
            if self.assets.iter().chain(&self.canvases).any(|p| p != path && shadowed(p))
                || self.paths.iter().any(|p| shadowed(&p[..p.len() - 3]))
            {
                continue;
            }
            let link = if markdown {
                format!("[{name}]({raw}{fragment})")
            } else {
                format!("[[{raw}{fragment}]]")
            };
            if graph::inline_links(&link).any(|(span, _, target)| {
                span == (0..link.len())
                    && self.base_target("", target).is_some_and(|p| p.as_deref() == Ok(path))
                    && crate::bases::view_fragment(target).ok().flatten().as_deref() == Some(name)
            }) {
                return Ok(link);
            }
        }
        Err("Нельзя однозначно указать представление базы".into())
    }

    /// The paste destination is unknown, so reject paths shadowed in any subfolder.
    pub fn clipboard_audio_time(
        &self,
        path: &str,
        frame: u32,
        rate: u32,
        markdown: bool,
    ) -> Result<String> {
        if self.local_media(path) != Some(LocalMedia::Audio) || rate == 0 {
            return Err("Аудиозапись недоступна".into());
        }
        let ms = u64::from(frame) * 1000 / u64::from(rate);
        self.media_link_at(path, ms, markdown, false)
    }
    pub fn clipboard_video_time(&self, path: &str, ms: u64, markdown: bool) -> Result<String> {
        match self.local_media(path) {
            Some(LocalMedia::Video) => self.media_link_at(path, ms, markdown, true),
            Some(LocalMedia::Audio) if crate::mixed_container(path) => {
                self.media_link_at(path, ms, markdown, false)
            }
            _ => Err("Видео недоступно".into()),
        }
    }
    fn media_link_at(&self, path: &str, ms: u64, markdown: bool, video: bool) -> Result<String> {
        let stamp = format!("{}.{:03}", ms / 1000, ms % 1000);
        let name = path.rsplit('/').next().unwrap_or(path);
        let label = format!("{}:{:02}", ms / 60000, ms / 1000 % 60);
        let invalid = "Не удалось однозначно записать ссылку на медиа";
        for candidate in [name, path] {
            let raw = if markdown || candidate.contains(['#', '[', ']', '|', '%']) {
                encode_url(candidate).replace('#', "%23")
            } else {
                candidate.to_owned()
            };
            if self.assets.iter().chain(&self.canvases).any(|p| {
                p != path
                    && [candidate, raw.as_str()].iter().any(|suffix| {
                        p == suffix || p.strip_suffix(*suffix).is_some_and(|s| s.ends_with('/'))
                    })
            }) {
                continue;
            }
            let link = if markdown {
                format!("[{label}]({raw}#t={stamp})")
            } else {
                format!("[[{raw}#t={stamp}|{label}]]")
            };
            if graph::inline_links(&link).any(|(span, _, target)| {
                span == (0..link.len())
                    && target
                        .split('|')
                        .next()
                        .is_some_and(|s| s.ends_with(&format!("#t={stamp}")))
                    && (if video {
                        self.video_target("", target)
                    } else {
                        self.audio_target("", target)
                    })
                    .is_some_and(|r| r.as_deref() == Ok(path))
            }) {
                return Ok(link);
            }
        }
        Err(invalid.into())
    }

    /// A link copied out of a reading page must work outside that note.
    pub fn clipboard_fragment(
        &self,
        mark: &Bookmark,
        text: &str,
        markdown: bool,
    ) -> Result<String> {
        let (path, fragment) = match mark {
            Bookmark::Block { path, id } => (path, encode_trail([id.as_str()], markdown)),
            Bookmark::Heading { path, trail, .. } => {
                if trail.iter().any(|part| {
                    part.trim().is_empty() || part.contains(['|', '[', ']', '\n', '\r'])
                }) {
                    return Err("Заголовок нельзя однозначно записать в ссылке".into());
                }
                (
                    path,
                    encode_trail(trail.iter().map(String::as_str), markdown),
                )
            }
            _ => return Err("Нужен раздел или блок".into()),
        };
        let row = mark.row(text)?;
        let mut link = self.clipboard_link(path, markdown)?;
        let at = link.len() - if markdown { 1 } else { 2 };
        link.insert_str(at, &format!("#{fragment}"));
        let valid = graph::inline_links(&link).any(|(span, _, target)| {
            span == (0..link.len())
                && self.resolve(path, target).as_ref() == Some(path)
                && fragment_row(text, target) == Some(row)
        });
        if !valid {
            return Err("Ссылка не ведёт к выбранному разделу или блоку".into());
        }
        Ok(link)
    }

    /// The caller inserts the leading exclamation mark for an embed.
    pub fn new_link(
        &self,
        from: &str,
        to: &str,
        fragment: &str,
        caption: Option<&str>,
        format: LinkFormat,
    ) -> Result<String> {
        let encoded = if self.is_base(to) && !fragment.is_empty() {
            let view = fragment.strip_prefix('#').filter(|name| valid_view_name(name))
                .ok_or("Недопустимое имя представления")?;
            if Self::named_views(&self.read_definition(to)?, view)?.len() != 1 {
                return Err("Представление отсутствует или имя неоднозначно".into());
            }
            encode_trail(["", view], format.markdown)
        } else {
            encode_trail(fragment.split('#'), format.markdown)
        };
        self.link_with_fragment(from, to, fragment, &encoded, caption, format)
    }

    pub(super) fn link_with_fragment(
        &self,
        from: &str,
        to: &str,
        fragment: &str,
        encoded: &str,
        caption: Option<&str>,
        format: LinkFormat,
    ) -> Result<String> {
        let note = self.paths.contains(to);
        let base_view = self.is_base(to) && !fragment.is_empty();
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
                && ((!note && !pdf && !base_view) || !fragment.starts_with('#') || fragment.len() == 1)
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
            if base_view && crate::bases::view_fragment(raw).ok().flatten().as_deref() != fragment.strip_prefix('#') {
                return false;
            }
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
                format!("{}{encoded}", encode_url(&path))
            } else {
                format!("{path}{encoded}")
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
