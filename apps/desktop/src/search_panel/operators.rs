use super::*;
use std::ops::Range;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Operator(pub vault::SearchOperator);

impl Operator {
    pub(crate) fn all() -> impl Iterator<Item = Self> {
        vault::SearchOperator::ALL.iter().copied().map(Self)
    }

    pub(crate) fn label(self, lang: vault::UiLanguage) -> &'static str {
        self.0.label(lang)
    }

    pub(crate) fn insert(
        self,
        input: &Entity<InputState>,
        w: &mut Window,
        cx: &mut App,
    ) -> Result<(), &'static str> {
        self.insert_into(input, false, w, cx)
    }

    pub(crate) fn insert_graph(
        self,
        input: &Entity<InputState>,
        w: &mut Window,
        cx: &mut App,
    ) -> Result<(), &'static str> {
        self.insert_into(input, true, w, cx)
    }

    fn insert_into(
        self,
        input: &Entity<InputState>,
        graph: bool,
        w: &mut Window,
        cx: &mut App,
    ) -> Result<(), &'static str> {
        let field = input.read(cx);
        if field.is_composing() || field.selections().len() != 1 {
            return Err("Finish composition and use one selection");
        }
        let text = field.value();
        let range = field.selected_range();
        let selected = text.get(range.clone()).ok_or("Invalid search selection")?;
        let context = match self.0.id {
            "precededBy" => Some(("(?<=", true)),
            "notPrecededBy" => Some(("(?<!", true)),
            "followedBy" => Some(("(?=", false)),
            "notFollowedBy" => Some(("(?!", false)),
            _ => None,
        };
        let selected = match self.0.id {
            _ if context.is_some() => selected,
            "phrase" | "regex" => selected,
            _ => selected.trim(),
        };
        let selected = if matches!(self.0.id, "wiki" | "embed") {
            let target = selected
                .strip_prefix("![[")
                .or_else(|| selected.strip_prefix("[["))
                .and_then(|s| s.strip_suffix("]]"))
                .unwrap_or(selected);
            if target.contains(['[', ']', '\n', '\r']) {
                return Err("Select a single wiki link or its target");
            }
            target
        } else {
            selected
        };
        let before = &text[..range.start];
        let after = &text[range.end..];
        let mut replacement = String::new();
        if before.ends_with(|c: char| !c.is_whitespace() && !matches!(c, '(' | '-' | ':')) {
            replacement.push(' ');
        }
        let calendar = self.0.calendar;
        let date_suffix;
        let (prefix, suffix) = match self.0.id {
            _ if calendar => {
                let (first, last) = vault::properties::current_date_bounds(self.0.id)
                    .ok_or("Current calendar date unavailable")?;
                date_suffix = format!("\":(>={first} <={last})]");
                ("[\"", date_suffix.as_str())
            }
            "exactTag" => ("tag:/^", "$/"),
            "property" => ("[", "]"),
            "wiki" => ("[[", "]]"),
            "embed" => ("![[", "]]"),
            "group" => ("(", ")"),
            "exclude" => ("-(", ")"),
            "phrase" => ("\"", "\""),
            _ if context.is_some() => ("/", "/"),
            "regex" => ("/", "/"),
            _ => {
                replacement.push_str(self.0.id);
                if selected.is_empty() {
                    (":", "")
                } else {
                    (":(", ")")
                }
            }
        };
        replacement.push_str(prefix);
        let mut start = range.start + replacement.len();
        match self.0.id {
            _ if calendar => {
                let key = if selected.is_empty() {
                    "date"
                } else {
                    selected
                };
                if !vault::properties::searchable(key, None) {
                    return Err("Select a single property name");
                }
                replacement.push_str(&key.replace('\\', "\\\\").replace('"', "\\\""));
            }
            _ if context.is_some() => {}
            "exactTag" => {
                let name = selected.strip_prefix("tag:").unwrap_or(selected);
                let name = if name.is_empty() || name == "#" {
                    "tag"
                } else {
                    vault::tags::property_tag("tags", name).ok_or("Select one tag name")?
                };
                replacement.push_str(&crate::tags::exact_pattern(name));
            }
            "phrase" => replacement.push_str(&selected.replace('\\', "\\\\").replace('"', "\\\"")),
            "regex" => replacement.push_str(&regex::escape(selected).replace('/', "\\/")),
            _ => replacement.push_str(selected),
        }
        let mut end = range.start + replacement.len();
        if let Some((marker, behind)) = context {
            let placeholder = if behind { "prefix" } else { "suffix" };
            let term = if selected.is_empty() {
                "word"
            } else {
                selected
            };
            let term = regex::escape(term).replace('/', "\\/");
            let look = format!("{marker}{placeholder})");
            // With a selection, keep the literal body and select the context.
            // At an empty caret, let typing replace the example body first.
            if selected.is_empty() {
                if behind {
                    start += look.len();
                }
                end = start + term.len();
            } else {
                start += marker.len() + if behind { 0 } else { term.len() };
                end = start + placeholder.len();
            }
            if behind {
                replacement.push_str(&look);
            }
            replacement.push_str(&term);
            if !behind {
                replacement.push_str(&look);
            }
        }
        replacement.push_str(suffix);
        if after.starts_with(|c: char| !c.is_whitespace() && !matches!(c, ')' | ']')) {
            replacement.push(' ');
        }
        if before.len() + replacement.len() + after.len() > 4096 {
            return Err("Search exceeds 4096 UTF-8 bytes");
        }
        let utf16 = if graph
            && (context.is_some()
                || matches!(
                    self.0.id,
                    "phrase" | "regex" | "group" | "exclude" | "wiki" | "embed"
                ))
            && vault::graph::is_path_filter(&format!("{before}{replacement}{after}"))
        {
            // Activate query syntax without changing how saved plain path filters are read.
            replacement = format!("({before}{replacement}{after})");
            if replacement.len() > 4096 {
                return Err("Search exceeds 4096 UTF-8 bytes");
            }
            start += 1;
            end += 1;
            0..text.encode_utf16().count()
        } else {
            before.encode_utf16().count()..text[..range.end].encode_utf16().count()
        };
        input.update(cx, |field, cx| {
            field.replace_text_in_range(Some(utf16), &replacement, w, cx);
            field.set_selected_range(start..end, cx);
            field.focus(w, cx);
        });
        Ok(())
    }
}

pub(crate) fn query_message(message: &str, lang: vault::UiLanguage) -> &str {
    if lang != vault::UiLanguage::En {
        return message;
    }
    match message {
        "Пустой запрос" => "Empty query",
        "Запрос длиннее 4096 байт" => "The query exceeds 4096 bytes",
        "Ожидается слово, фраза или группа" => {
            "Enter a word, phrase or group"
        }
        "Слишком сложный запрос" => "The query is too complex",
        "Лишняя закрывающая скобка" => "Unexpected closing parenthesis",
        "Не закрыта группа (…)" => "Missing closing parenthesis (…)",
        "Не закрыта ссылка [[…]]" => "Unclosed link [[…]]",
        "Укажите адрес внутри [[…]]" => "Enter a link target inside [[…]]",
        "Не закрыто условие свойства […]" => {
            "Unclosed property filter […]"
        }
        "Укажите число, ГГГГ-ММ-ДД или дату со временем через T" => {
            "Enter a number, YYYY-MM-DD or a date and time separated by T"
        }
        "Проверка назад допустима в начале, проверка вперёд — в конце выражения" => {
            "Put lookbehind at the beginning and lookahead at the end of the expression"
        }
        "Слишком сложная проверка контекста в регулярном выражении" => {
            "The regular expression context is too complex"
        }
        "Для проверки контекста укажите последовательность символов или классов фиксированной длины" => {
            "Use a fixed-length sequence of characters or classes for this assertion"
        }
        "Между проверками контекста укажите непустое совпадение" => {
            "Use a nonempty match between context assertions"
        }
        "Проверьте регулярное выражение или его размер" => {
            "Invalid or oversized regular expression"
        }
        "Не закрыто регулярное выражение /…/" => {
            "Unclosed regular expression /…/"
        }
        "Не закрыта кавычка" => "Missing closing quote",
        "Проверьте исключения в настройках файлов" => {
            "Check exclusions in file settings"
        }
        _ => message,
    }
}

pub(crate) fn error_link(
    input: &Entity<InputState>,
    results: &vault::Results,
    lang: vault::UiLanguage,
    cx: &App,
) -> Option<Stateful<Div>> {
    let query = input.read(cx).value();
    let range = results.error_range(&query)?;
    let input = input.clone();
    let label = if range.is_empty() {
        lang.text("Перейти к ошибке", "Go to error")
    } else {
        lang.text("Выделить ошибку", "Select error")
    };
    Some(
        div()
            .id(("search-error-location", input.entity_id()))
            .role(Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .underline()
            .child(label)
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            .on_click(move |_, w, cx| {
                if input.read(cx).value() == query {
                    let _ = select_text(&input, range.clone(), w, cx);
                }
            }),
    )
}

pub(crate) fn select_text(
    input: &Entity<InputState>,
    range: Range<usize>,
    w: &mut Window,
    cx: &mut App,
) -> Result<(), &'static str> {
    let field = input.read(cx);
    if field.is_composing() || field.value().get(range.clone()).is_none() {
        return Err("Expected UTF-8 byte boundaries in the current query");
    }
    input.update(cx, |field, cx| {
        field.set_selected_range(range, cx);
        field.focus(w, cx);
    });
    Ok(())
}
