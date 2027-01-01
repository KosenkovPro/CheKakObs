//! Match groups without modifying their original spellings or occurrence indices.
use crate::{Outgoing, file_paths::key, references::address};

const FLAGS: &[&str] = &[
    "is:embed",
    "is:link",
    "is:repeated",
    "is:fragment",
    "is:block",
    "is:web",
    "is:uri",
    "is:self",
    "is:wiki",
    "is:inline",
    "is:reference",
];
const FIELDS: &[&str] = &["target:", "label:", "text:", "context:"];

pub struct OutgoingFilter {
    flags: Vec<(&'static str, bool)>,
    phrase: String,
}

// Only leading operators are special. Leave spaces, colons and any further
// operator-like words in the caption or URL untouched.
fn split(mut input: &str) -> (Vec<(&'static str, bool)>, &str) {
    let mut flags = Vec::new();
    input = input.trim();
    while !input.is_empty() {
        let end = input.find(char::is_whitespace).unwrap_or(input.len());
        let word = &input[..end];
        let negative = word.starts_with('-');
        let name = word.strip_prefix('-').unwrap_or(word);
        let Some(&flag) = FLAGS.iter().find(|f| f.eq_ignore_ascii_case(name)) else {
            break;
        };
        if !flags.contains(&(flag, negative)) {
            flags.push((flag, negative));
        }
        input = input[end..].trim_start();
    }
    (flags, input)
}

impl OutgoingFilter {
    pub fn new(input: &str) -> Self {
        let (flags, phrase) = split(input);
        Self {
            flags,
            phrase: key(phrase).into_owned(),
        }
    }

    /// Menu state and the query after selecting a menu item. Never use the
    /// normalized search key when editing the user's original phrase.
    pub fn menu_item(input: &str, item: &str) -> (bool, String) {
        if item.is_empty() {
            return (input.trim().is_empty(), String::new());
        }
        let (mut flags, phrase) = split(input);
        let mut tail = phrase.to_owned();
        let checked = if let Some(&flag) = FLAGS.iter().find(|&&f| f == item) {
            let checked = flags.contains(&(flag, false));
            flags.retain(|(f, _)| *f != flag);
            if !checked {
                flags.push((flag, false));
            }
            checked
        } else if FIELDS.contains(&item) {
            let old = FIELDS.iter().copied().find(|field| {
                phrase
                    .get(..field.len())
                    .is_some_and(|s| s.eq_ignore_ascii_case(field))
            });
            let term = old.map_or(phrase, |f| &phrase[f.len()..]);
            let checked = old == Some(item);
            if checked {
                tail = term.trim_start().to_owned();
                // Removing a field must not turn a literal caption into a flag.
                if !split(&tail).0.is_empty()
                    || FIELDS.iter().any(|f| {
                        tail.get(..f.len())
                            .is_some_and(|s| s.eq_ignore_ascii_case(f))
                    })
                {
                    tail.insert_str(0, "text:");
                }
            } else {
                tail = format!("{item}{term}");
            }
            checked
        } else {
            return (false, input.to_owned());
        };
        let mut query = String::new();
        for (f, negative) in flags {
            if negative {
                query.push('-');
            }
            query.push_str(f);
            query.push(' ');
        }
        query.push_str(&tail);
        (checked, query.trim_end().to_owned())
    }

    /// Use the same snapshot as the panel. Keep group and occurrence IDs
    /// unchanged even if the matching excerpt is on a later page.
    pub fn context_hit(&self, link: &Outgoing, text: &str) -> Option<usize> {
        let needle = self.phrase.strip_prefix("context:")?.trim();
        if needle.is_empty() {
            return Some(0);
        }
        (0..link.count).find(|&index| {
            link.context(text, index).is_some_and(|(before, after)| {
                key(before).contains(needle) || key(after).contains(needle)
            })
        })
    }

    pub fn matches_in(&self, link: &Outgoing, text: &str) -> bool {
        self.matches_source(link, Some(text))
    }

    pub fn matches(&self, link: &Outgoing) -> bool {
        self.matches_source(link, None)
    }

    fn matches_source(&self, link: &Outgoing, text: Option<&str>) -> bool {
        use crate::references::LinkSyntax;
        let q = self.phrase.as_str();
        let target = address(&link.target);
        for &(flag, negative) in &self.flags {
            let matched = match flag {
                "is:wiki" => link.has_syntax(LinkSyntax::Wiki),
                "is:inline" => link.has_syntax(LinkSyntax::Inline),
                "is:reference" => link.has_syntax(LinkSyntax::Reference),
                "is:embed" => link.embed_count > 0,
                "is:link" => link.embed_count < link.count,
                "is:repeated" => link.count > 1,
                "is:fragment" => target.contains('#'),
                "is:self" => target.starts_with('#'),
                "is:web" => crate::web::address(target).is_ok(),
                "is:uri" => crate::launch::is_uri(target),
                "is:block" => target.split_once('#').is_some_and(|(_, fragment)| {
                    percent_encoding::percent_decode_str(fragment)
                        .decode_utf8()
                        .is_ok_and(|id| crate::references::block_id(&id) == Some(id.as_ref()))
                }),
                _ => return false,
            };
            if matched == negative {
                return false;
            }
        }
        let matches_target = |needle: &str| {
            key(target).contains(needle)
                || target.contains('%')
                    && percent_encoding::percent_decode_str(target)
                        .decode_utf8()
                        .is_ok_and(|s| key(&s).contains(needle))
        };
        match q {
            "" => true,
            _ => match q.split_once(':') {
                Some(("context", term)) => {
                    term.trim().is_empty()
                        || text.is_some_and(|s| self.context_hit(link, s).is_some())
                }
                Some(("target", term)) => matches_target(term.trim()),
                Some(("label", term)) => key(&link.label).contains(term.trim()),
                Some(("text", term)) => {
                    key(&link.label).contains(term.trim())
                        || key(&link.target).contains(term.trim())
                }
                _ => {
                    matches_target(q)
                        || key(&link.label).contains(q)
                        || target.len() != link.target.len() && key(&link.target).contains(q)
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combine_group_flags_without_reindexing_occurrences() {
        let text =
            "[[А#^id|Мой план]] ![[А#^id|Мой план]] [[#^next]] [Сайт](https://example.org/a#b)";
        let links = crate::outgoing(text);
        let matching = |query: &str| {
            let filter = OutgoingFilter::new(query);
            links
                .iter()
                .enumerate()
                .filter_map(|(i, link)| filter.matches(link).then_some(i))
                .collect::<Vec<_>>()
        };
        assert_eq!(matching("is:embed is:link IS:REPEATED label:мой план"), [0]);
        assert_eq!(matching("is:block -is:self"), [0]);
        assert_eq!(matching("is:self is:block"), [1]);
        assert_eq!(matching("is:web is:fragment -is:embed"), [2]);
        assert_eq!(links[0].spelling(text, 1), Some("![[А#^id|Мой план]]"));
    }

    #[test]
    fn syntax_and_context_keep_the_original_group_and_offset() {
        let text = "[[Doc]]\r\n[Doc](Doc)\r\n🧭 Задача [Doc][key] итог\r\n\r\n[key]: Doc";
        let links = crate::outgoing(text);
        assert_eq!(links.len(), 1);
        let row = &links[0];
        let query = OutgoingFilter::new("is:wiki is:inline is:reference context:заДАча");
        assert!(query.matches_in(row, text));
        assert_eq!(query.context_hit(row, text), Some(2));
        assert_eq!(row.spelling(text, 2), Some("[Doc][key]"));
        assert!(OutgoingFilter::new("context:ИТОГ").matches_in(row, text));
        assert!(!OutgoingFilter::new("context:Doc").matches_in(row, text));
        assert!(!OutgoingFilter::new("-is:reference").matches_in(row, text));
        assert_eq!(
            OutgoingFilter::menu_item("context:is:wiki", "context:").1,
            "text:is:wiki"
        );
    }

    #[test]
    fn menu_preserves_search_phrase_and_literal_operator_names() {
        let toggle = OutgoingFilter::menu_item;
        let (_, added) = toggle("label:Мой План", "is:embed");
        assert_eq!(added, "is:embed label:Мой План");
        assert_eq!(
            toggle(&added, "target:"),
            (false, "is:embed target:Мой План".into())
        );
        assert_eq!(toggle(&added, "is:embed"), (true, "label:Мой План".into()));
        assert_eq!(toggle("label:is:embed", "label:").1, "text:is:embed");
        assert_eq!(
            toggle("-is:web target:Docs", "is:web").1,
            "is:web target:Docs"
        );
        assert_eq!(toggle(&added, "").1, "");
    }
}
