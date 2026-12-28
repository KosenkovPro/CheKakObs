use super::Results;
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SearchCopy {
    Paths,
    Wiki,
    Markdown,
    NumberedWiki,
    NumberedMarkdown,
}

impl SearchCopy {
    pub const ALL: [Self; 5] = [
        Self::Wiki,
        Self::Markdown,
        Self::NumberedWiki,
        Self::NumberedMarkdown,
        Self::Paths,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Paths => "paths",
            Self::Wiki => "wiki",
            Self::Markdown => "markdown",
            Self::NumberedWiki => "numberedWiki",
            Self::NumberedMarkdown => "numberedMarkdown",
        }
    }

    pub fn label(self, lang: crate::UiLanguage) -> &'static str {
        match self {
            Self::Paths => lang.text("Пути к файлам", "File paths"),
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
