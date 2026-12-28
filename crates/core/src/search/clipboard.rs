use super::Results;
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SearchCopy {
    Paths,
    Absolute,
    Uris,
    ObsidianUris,
    Wiki,
    Markdown,
    NumberedWiki,
    NumberedMarkdown,
}

impl SearchCopy {
    pub const ALL: [Self; 8] = [
        Self::Wiki,
        Self::Markdown,
        Self::NumberedWiki,
        Self::NumberedMarkdown,
        Self::Paths,
        Self::Absolute,
        Self::Uris,
        Self::ObsidianUris,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Paths => "paths",
            Self::Absolute => "absolute",
            Self::Uris => "uris",
            Self::ObsidianUris => "obsidianUris",
            Self::Wiki => "wiki",
            Self::Markdown => "markdown",
            Self::NumberedWiki => "numberedWiki",
            Self::NumberedMarkdown => "numberedMarkdown",
        }
    }

    pub fn copy_error(self, lang: crate::UiLanguage) -> &'static str {
        match self {
            Self::Uris | Self::ObsidianUris => lang.text(
                "Для URI нужна полная выдача только из заметок. Для других файлов выберите пути.",
                "URIs require complete results containing only notes. Use paths for other files.",
            ),
            Self::Absolute => lang.text(
                "Не удалось получить все полные пути. Обновите поиск или выберите относительные пути.",
                "Some absolute paths are unavailable. Refresh search or use relative paths.",
            ),
            _ => lang.text("Обновите поиск для копирования", "Refresh search before copying"),
        }
    }

    pub fn label(self, lang: crate::UiLanguage) -> &'static str {
        match self {
            Self::Paths => lang.text("Пути к файлам", "File paths"),
            Self::Absolute => lang.text("Полные пути", "Absolute paths"),
            Self::Uris => lang.text("URI заметок CheKakObs", "CheKakObs note URIs"),
            Self::ObsidianUris => lang.text("URI заметок Obsidian", "Obsidian note URIs"),
            Self::Wiki => lang.text("Вики-ссылки", "Wikilinks"),
            Self::Markdown => lang.text("Ссылки Markdown", "Markdown links"),
            Self::NumberedWiki => lang.text("1. Вики-ссылки", "1. Wikilinks"),
            Self::NumberedMarkdown => lang.text("1. Ссылки Markdown", "1. Markdown links"),
        }
    }
}

impl Results {
    pub fn copy_text(&self, wiki: bool) -> Option<String> {
        self.copy_formatted(if wiki {
            SearchCopy::Wiki
        } else {
            SearchCopy::Paths
        })
    }

    pub fn copy_in(&self, vault: &crate::Vault, format: SearchCopy) -> Option<String> {
        if self.error.is_some() || self.paths.is_empty() || self.files != self.paths.len() {
            return None;
        }
        match format {
            SearchCopy::Absolute | SearchCopy::Uris | SearchCopy::ObsidianUris => {
                vault.clipboard_locations(self.paths.iter().map(String::as_str), format)
            }
            _ => self.copy_formatted(format),
        }
    }

    pub fn copy_formatted(&self, format: SearchCopy) -> Option<String> {
        if self.error.is_some() || self.paths.is_empty() || self.files != self.paths.len() {
            return None;
        }
        let mut output = String::new();
        for (index, path) in self.paths.iter().enumerate() {
            if path.contains(['\r', '\n', '\0']) {
                return None;
            }
            if index != 0 {
                output.push('\n');
            }
            match format {
                SearchCopy::Absolute | SearchCopy::Uris | SearchCopy::ObsidianUris => return None,
                SearchCopy::Paths => {
                    output.push_str(path);
                    continue;
                }
                SearchCopy::NumberedWiki | SearchCopy::NumberedMarkdown => {
                    write!(&mut output, "{}. ", index + 1).ok()?;
                }
                _ => output.push_str("- "),
            }
            if matches!(format, SearchCopy::Markdown | SearchCopy::NumberedMarkdown) {
                let name = path.rsplit('/').next()?;
                let title = name
                    .strip_suffix(".md")
                    .filter(|s| !s.is_empty())
                    .unwrap_or(name);
                output.push('[');
                for c in title.chars() {
                    if matches!(
                        c,
                        '\\' | '[' | ']' | '*' | '_' | '\x60' | '<' | '>' | '~' | '|' | '&' | '$'
                    ) {
                        output.push('\\');
                    }
                    output.push(c);
                }
                output.push_str("](");
                let address =
                    crate::link_format::encode_trail([path.as_str()], true).replace(':', "%3A");
                output.push_str(&address);
                output.push(')');
            } else {
                output.push_str("[[");
                let short = path
                    .strip_suffix(".md")
                    .filter(|p| !p.to_ascii_lowercase().ends_with(".md"))
                    .unwrap_or(path);
                for c in short.chars() {
                    match c {
                        '#' => output.push_str("%23"),
                        '|' => output.push_str("%7C"),
                        '[' => output.push_str("%5B"),
                        ']' => output.push_str("%5D"),
                        '%' => output.push_str("%25"),
                        _ => output.push(c),
                    }
                }
                output.push_str("]]");
            }
        }
        Some(output)
    }
}

impl crate::Vault {
    pub fn clipboard_locations<'a>(
        &self,
        paths: impl IntoIterator<Item = &'a str>,
        format: SearchCopy,
    ) -> Option<String> {
        let mut output = String::new();
        for path in paths {
            let value = match format {
                SearchCopy::Absolute => self.tree_absolute_path(path)?,
                SearchCopy::Uris => self.note_uri(path)?,
                SearchCopy::ObsidianUris => self.obsidian_note_uri(path)?,
                _ => return None,
            };
            if !output.is_empty() {
                output.push('\n');
            }
            output.push_str(&value);
        }
        (!output.is_empty()).then_some(output)
    }
}
