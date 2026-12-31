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
    PlainWiki,
    PlainMarkdown,
    BulletPaths,
    NumberedPaths,
}

impl SearchCopy {
    pub const ALL: [Self; 12] = [
        Self::Wiki,
        Self::Markdown,
        Self::NumberedWiki,
        Self::NumberedMarkdown,
        Self::Paths,
        Self::Absolute,
        Self::Uris,
        Self::ObsidianUris,
        Self::PlainWiki,
        Self::PlainMarkdown,
        Self::BulletPaths,
        Self::NumberedPaths,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::PlainWiki => "plainWiki",
            Self::PlainMarkdown => "plainMarkdown",
            Self::BulletPaths => "bulletPaths",
            Self::NumberedPaths => "numberedPaths",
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

    fn link_style(self) -> Option<bool> {
        match self {
            Self::Wiki | Self::NumberedWiki | Self::PlainWiki => Some(true),
            Self::Markdown | Self::NumberedMarkdown | Self::PlainMarkdown => Some(false),
            _ => None,
        }
    }

    pub fn copy_error(self, lang: crate::UiLanguage) -> &'static str {
        match self {
            Self::Uris | Self::ObsidianUris => lang.text(
                "Не для всех результатов доступен URI. Обновите поиск или скопируйте пути.",
                "Some results have no URI. Refresh search or copy paths.",
            ),
            Self::Absolute => lang.text(
                "Не удалось получить все полные пути. Обновите поиск или выберите относительные пути.",
                "Some absolute paths are unavailable. Refresh search or use relative paths.",
            ),
            _ if self.link_style().is_some() => lang.text(
                "Ссылка неоднозначна или недоступна. Обновите поиск или скопируйте пути.",
                "A link is ambiguous or unavailable. Refresh search or copy paths.",
            ),
            _ => lang.text("Обновите поиск для копирования", "Refresh search before copying"),
        }
    }

    pub fn label(self, lang: crate::UiLanguage) -> &'static str {
        match self {
            Self::PlainWiki => lang.text("Вики-ссылки без маркеров", "Wikilinks without bullets"),
            Self::PlainMarkdown => lang.text("Markdown без маркеров", "Markdown without bullets"),
            Self::BulletPaths => lang.text("• Пути к файлам", "• File paths"),
            Self::NumberedPaths => lang.text("1. Пути к файлам", "1. File paths"),
            Self::Paths => lang.text("Пути к файлам", "File paths"),
            Self::Absolute => lang.text("Полные пути", "Absolute paths"),
            Self::Uris => lang.text("URI файлов CheKakObs", "CheKakObs file URIs"),
            Self::ObsidianUris => lang.text("URI файлов Obsidian", "Obsidian file URIs"),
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
            _ if format.link_style().is_some() => {
                self.checked_link_rows(vault, format, 0, self.files)
            }
            _ => self.copy_formatted(format),
        }
    }

    fn checked_link_rows(
        &self,
        vault: &crate::Vault,
        format: SearchCopy,
        offset: usize,
        limit: usize,
    ) -> Option<String> {
        let wiki = format.link_style()?;
        let paths = self
            .paths
            .iter()
            .skip(offset)
            .take(limit)
            .map(String::as_str);
        let links = vault
            .checked_clipboard_links(paths, |path, _| {
                Self::result_link(path, wiki).ok_or_else(|| "Недопустимый путь".to_string())
            })
            .ok()?;
        if matches!(format, SearchCopy::PlainWiki | SearchCopy::PlainMarkdown) {
            return Some(links);
        }
        let mut output = String::new();
        for (i, link) in links.lines().enumerate() {
            if i != 0 {
                output.push('\n');
            }
            Self::write_prefix(&mut output, offset + i, format)?;
            output.push_str(link);
        }
        Some(output)
    }

    /// A page of agent previews shares the same ambiguity check. Invalid
    /// batches expose paths but no pasteable links. Recheck all rows on copy.
    pub fn copy_page(
        &self,
        vault: &crate::Vault,
        format: SearchCopy,
        offset: usize,
        limit: usize,
    ) -> Vec<Option<String>> {
        let count = self.paths.len().saturating_sub(offset).min(limit);
        if count == 0 || self.error.is_some() || self.files != self.paths.len() {
            return vec![None; count];
        }
        if format.link_style().is_some() {
            let Some(links) = self.checked_link_rows(vault, format, offset, count) else {
                return vec![None; count];
            };
            return links.lines().map(|line| Some(line.to_owned())).collect();
        }
        (offset..offset + count)
            .map(|i| self.copy_row(vault, format, i))
            .collect()
    }

    pub fn checked_result_link(vault: &crate::Vault, path: &str, wiki: bool) -> Option<String> {
        vault
            .checked_clipboard_links([path], |path, _| {
                Self::result_link(path, wiki).ok_or_else(|| "Недопустимый путь".to_string())
            })
            .ok()
    }

    pub fn copy_formatted(&self, format: SearchCopy) -> Option<String> {
        if self.error.is_some() || self.paths.is_empty() || self.files != self.paths.len() {
            return None;
        }
        let mut output = String::new();
        for (index, path) in self.paths.iter().enumerate() {
            if index != 0 {
                output.push('\n');
            }
            Self::write_path(&mut output, index, path, format)?;
        }
        Some(output)
    }

    /// Render one vault-relative search result without list markup.
    pub fn result_link(path: &str, wiki: bool) -> Option<String> {
        let mut output = String::new();
        let format = if wiki {
            SearchCopy::PlainWiki
        } else {
            SearchCopy::PlainMarkdown
        };
        Self::write_path(&mut output, 0, path, format)?;
        Some(output)
    }

    /// Formatting sample for the toolbar. No index scan during rendering.
    /// Use copy_page for agent output and copy_in for clipboard writes.
    pub fn copy_row(
        &self,
        vault: &crate::Vault,
        format: SearchCopy,
        index: usize,
    ) -> Option<String> {
        if self.error.is_some() || self.files != self.paths.len() {
            return None;
        }
        let path = self.paths.get(index)?;
        match format {
            SearchCopy::Absolute | SearchCopy::Uris | SearchCopy::ObsidianUris => {
                vault.clipboard_locations([path.as_str()], format)
            }
            _ => {
                let mut output = String::new();
                Self::write_path(&mut output, index, path, format)?;
                Some(output)
            }
        }
    }

    fn write_prefix(output: &mut String, index: usize, format: SearchCopy) -> Option<()> {
        use SearchCopy::*;
        match format {
            Absolute | Uris | ObsidianUris => return None,
            NumberedWiki | NumberedMarkdown | NumberedPaths => {
                write!(output, "{}. ", index + 1).ok()?
            }
            Wiki | Markdown | BulletPaths => output.push_str("- "),
            Paths | PlainWiki | PlainMarkdown => {}
        }
        Some(())
    }

    fn write_path(output: &mut String, index: usize, path: &str, format: SearchCopy) -> Option<()> {
        use SearchCopy::*;
        if path.contains(['\r', '\n', '\0']) {
            return None;
        }
        Self::write_prefix(output, index, format)?;
        if matches!(format, Paths | BulletPaths | NumberedPaths) {
            output.push_str(path);
        } else if matches!(format, Markdown | NumberedMarkdown | PlainMarkdown) {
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
            let address = crate::link_format::encode_trail([path], true).replace(':', "%3A");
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
        Some(())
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
                SearchCopy::Uris => self.document_uri(path, false)?,
                SearchCopy::ObsidianUris => self.document_uri(path, true)?,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn ambiguous_search_links_do_not_replace_the_requested_target() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("Sub")).unwrap();
        for path in ["Map.md", "Sub/Map.md", "Only.md", "A B.md", "Sub/A%20B.md"] {
            fs::write(root.path().join(path), "text").unwrap();
        }
        let v = crate::Vault::open(root.path()).unwrap();
        let rows = Results {
            files: 2,
            paths: vec!["Only.md".into(), "Map.md".into()],
            ..Default::default()
        };
        for f in [
            SearchCopy::Wiki,
            SearchCopy::PlainMarkdown,
            SearchCopy::NumberedWiki,
        ] {
            assert!(rows.copy_in(&v, f).is_none());
            assert_eq!(rows.copy_page(&v, f, 0, 2), vec![None, None]);
        }
        assert_eq!(
            rows.copy_in(&v, SearchCopy::Paths).as_deref(),
            Some("Only.md\nMap.md")
        );
        assert!(Results::checked_result_link(&v, "A B.md", false).is_none());
        assert!(Results::checked_result_link(&v, "Gone.md", true).is_none());
        assert_eq!(
            Results::checked_result_link(&v, "Sub/Map.md", true).as_deref(),
            Some("[[Sub/Map]]")
        );
    }

    #[test]
    fn numbered_search_previews_keep_global_ordinals_and_escaping() {
        let root = tempfile::tempdir().unwrap();
        let rows = Results {
            files: 2,
            paths: vec!["One.md".into(), "Два слова.md".into()],
            ..Default::default()
        };
        for path in &rows.paths {
            fs::write(root.path().join(path), "text").unwrap();
        }
        let v = crate::Vault::open(root.path()).unwrap();
        let f = SearchCopy::NumberedMarkdown;
        let output = rows.copy_in(&v, f).unwrap();
        assert_eq!(output, "1. [One](One.md)\n2. [Два слова](Два%20слова.md)");
        assert_eq!(
            rows.copy_page(&v, f, 1, 25),
            vec![Some(output.lines().nth(1).unwrap().to_string())]
        );
    }
}
