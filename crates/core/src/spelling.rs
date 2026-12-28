use super::*;
use std::collections::BTreeSet;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpellingLanguages {
    #[default]
    Both,
    Ru,
    En,
}

impl SpellingLanguages {
    pub const ALL: [Self; 3] = [Self::Both, Self::Ru, Self::En];

    pub fn is_default(&self) -> bool {
        *self == Self::Both
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Both => "both",
            Self::Ru => "ru",
            Self::En => "en",
        }
    }

    pub fn accepts(self, russian: bool) -> bool {
        self == Self::Both || (self == Self::Ru) == russian
    }

    pub fn from_locales(values: &[serde_json::Value]) -> Option<Self> {
        let (mut ru, mut en) = (false, false);
        for value in values {
            match value
                .as_str()?
                .replace('_', "-")
                .to_ascii_lowercase()
                .as_str()
            {
                "ru" | "ru-ru" => ru = true,
                "en" | "en-us" => en = true,
                _ => return None,
            }
        }
        match (ru, en) {
            (true, true) => Some(Self::Both),
            (true, false) => Some(Self::Ru),
            (false, true) => Some(Self::En),
            _ => None,
        }
    }
}

impl Vault {
    pub fn spelling_dictionary(&self) -> Result<BTreeSet<String>> {
        let words: BTreeSet<String> = preferences::read(&self.state_dir("spelling", &self.root)?)?;
        if words.len() > 50_000 || words.iter().any(|w| !valid(w)) {
            return Err("Проверьте личный словарь".into());
        }
        Ok(words)
    }

    pub fn learn_spelling(&self, word: &str) -> Result<()> {
        let old = self.spelling_dictionary()?;
        self.edit_spelling_dictionary(&old, word, true)
    }

    pub fn edit_spelling_dictionary(
        &self,
        old: &BTreeSet<String>,
        word: &str,
        add: bool,
    ) -> Result<()> {
        let word = word.to_lowercase();
        if !valid(&word) {
            return Err("Недопустимое слово".into());
        }
        if old.contains(&word) == add {
            return if add {
                Ok(())
            } else {
                Err("Слово уже удалено".into())
            };
        }
        if add && old.len() >= 50_000 {
            return Err("Личный словарь заполнен".into());
        }
        let mut next = old.clone();
        if add {
            next.insert(word);
        } else {
            next.remove(&word);
        }
        preferences::store(&self.state_dir("spelling", &self.root)?, old, &next)
    }
}

fn valid(word: &str) -> bool {
    word.len() <= 96
        && word.chars().next().is_some_and(char::is_alphabetic)
        && word.chars().last().is_some_and(char::is_alphabetic)
        && word.chars().count() > 1
        && word
            .chars()
            .all(|c| c.is_ascii_alphabetic() || matches!(c, 'А'..='я' | 'ё' | 'Ё' | '\'' | '’'))
}

// Keep original byte coordinates. Never offer replacements spanning syntax.
pub fn spelling_words(text: &str, mut check: impl FnMut(Range<usize>)) {
    use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
    let body = properties::body(text);
    let base = text.len() - body.len();
    if templates::check_body_position(text, base).is_err() {
        return;
    }
    let visible = references::mask_code(body);
    let mut markers = delimiters::comment_markers(&visible, 0).peekable();
    let mut comment = false;
    let mut literal = false;
    let mut wiki = false;
    let mut blocked = 0;
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_MATH
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_TASKLISTS;
    for (event, span) in Parser::new_ext(body, options).into_offset_iter() {
        match event {
            Event::Start(
                Tag::CodeBlock(_)
                | Tag::HtmlBlock
                | Tag::Link {
                    link_type: LinkType::Autolink | LinkType::Email,
                    ..
                },
            ) => literal = true,
            Event::End(TagEnd::CodeBlock | TagEnd::HtmlBlock | TagEnd::Link) => literal = false,
            Event::Text(_) if !literal => {
                let piece = &body[span.clone()];
                for (rel, token) in piece.split_word_bound_indices() {
                    let at = span.start + rel;
                    while markers.next_if(|&m| m <= at).is_some() {
                        comment = !comment;
                    }
                    if comment {
                        continue;
                    }
                    if body[at..].starts_with("[[") {
                        wiki = true;
                    }
                    if body[at..].starts_with("]]") || token.contains('\n') {
                        wiki = false;
                    }
                    if wiki || at < blocked || !valid(token) {
                        continue;
                    }
                    let end = at + token.len();
                    let before = body[..at].chars().next_back();
                    if body[end..].starts_with("://")
                        || body[at..].starts_with("www.")
                        || body[end..].starts_with('@')
                        || matches!(before, Some('#' | '@' | '^'))
                    {
                        blocked = at
                            + body[at..]
                                .find(char::is_whitespace)
                                .unwrap_or(body.len() - at);
                        continue;
                    }
                    if matches!(before, Some('/' | '\\')) {
                        continue;
                    }
                    check(base + at..base + end);
                }
            }
            Event::SoftBreak | Event::HardBreak => wiki = false,
            _ => {}
        }
    }
}
