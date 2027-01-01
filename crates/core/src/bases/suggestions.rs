//! Completion only reads the loaded column catalog. It never evaluates user input.
use super::{Columns, Result, expr::Parser};
use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Debug, Serialize)]
pub struct Suggestion {
    pub kind: &'static str,
    pub label: String,
    pub insert: String,
    pub start: usize,
    pub end: usize,
    pub cursor: usize,
}

const GLOBAL: &[&str] = &[
    "if(condition, yes, no)",
    "date(text)",
    "duration(text)",
    "file(path)",
    "link(path, display)",
    "image(path)",
    "icon(name)",
    "html(text)",
    "escapeHTML(text)",
    "list(value)",
    "min(a, b)",
    "max(a, b)",
    "number(value)",
    "today()",
    "now()",
    "random()",
];
const FILE: &[&str] = &[
    "asLink(display)",
    "hasLink(target)",
    "hasProperty(name)",
    "hasTag(tag)",
    "inFolder(path)",
];
const OBJECT_METHODS: &[&str] = &[
    "keys()",
    "values()",
    "contains(key)",
    "isEmpty()",
    "isType(type)",
    "isTruthy()",
    "toString()",
];

// Keep the catalog local even for file("...").properties. Completion never
// resolves links or reads another file while the expression is being typed.
fn property_map(tokens: &[&str], hints: &mut receiver::Inference) -> bool {
    if hints.kind(tokens) == Receiver::Properties {
        return true;
    }
    let owner = match tokens {
        [owner @ .., ".", "properties"] => owner,
        [owner @ .., "[", key, "]"] if super::expr::string(key).as_deref() == Ok("properties") => {
            owner
        }
        _ => return false,
    };
    match hints.kind(owner) {
        Receiver::File => true,
        Receiver::Unknown => matches!(owner, [head @ .., "value"] if callback(head).is_some()),
        _ => false,
    }
}

const METHODS: &[&str] = &[
    "isEmpty()",
    "isType(type)",
    "isTruthy()",
    "toString()",
    "contains(value)",
    "containsAll(a, b)",
    "containsAny(a, b)",
    "startsWith(text)",
    "endsWith(text)",
    "lower()",
    "upper()",
    "trim()",
    "title()",
    "reverse()",
    "repeat(count)",
    "replace(pattern, replacement)",
    "slice(start, end)",
    "split(separator, limit?)",
    "filter(expression)",
    "map(expression)",
    "reduce(expression, initial)",
    "flat()",
    "join(separator)",
    "unique()",
    "sort()",
    "sum()",
    "mean()",
    "median()",
    "stddev()",
    "min()",
    "max()",
    "abs()",
    "floor()",
    "ceil()",
    "round(digits)",
    "toFixed(digits)",
    "format(pattern)",
    "date()",
    "time()",
    "relative()",
    "asFile()",
    "linksTo(file)",
    "keys()",
    "values()",
    "matches(value)",
];

mod receiver;
use receiver::Receiver;

impl Receiver {
    fn accepts(self, name: &str) -> bool {
        if matches!(name, "isType" | "isEmpty" | "isTruthy" | "toString") {
            return true;
        }
        match self {
            Self::Unknown => true,
            Self::Scalar | Self::Duration => false,
            Self::Properties => OBJECT_METHODS
                .iter()
                .any(|f| f.split_once('(').is_some_and(|(key, _)| key == name)),
            Self::Address => Self::Link.accepts(name) || Self::Text.accepts(name),
            Self::Pattern => name == "matches",
            Self::Link => matches!(name, "linksTo" | "asFile" | "path" | "display" | "fragment"),
            Self::File => FILE
                .iter()
                .any(|f| f.split_once('(').is_some_and(|(key, _)| key == name)),
            Self::Number => matches!(name, "abs" | "ceil" | "floor" | "round" | "toFixed"),
            Self::Date => matches!(
                name,
                "date"
                    | "time"
                    | "format"
                    | "relative"
                    | "year"
                    | "month"
                    | "day"
                    | "hour"
                    | "minute"
                    | "second"
                    | "millisecond"
            ),
            Self::Text | Self::List
                if matches!(
                    name,
                    "length" | "slice" | "contains" | "containsAny" | "containsAll" | "reverse"
                ) =>
            {
                true
            }
            Self::Text => matches!(
                name,
                "startsWith"
                    | "endsWith"
                    | "trim"
                    | "lower"
                    | "upper"
                    | "replace"
                    | "title"
                    | "repeat"
                    | "split"
            ),
            Self::List => matches!(
                name,
                "filter"
                    | "map"
                    | "reduce"
                    | "flat"
                    | "join"
                    | "sort"
                    | "unique"
                    | "sum"
                    | "mean"
                    | "median"
                    | "stddev"
                    | "min"
                    | "max"
            ),
        }
    }
}

fn identifier(c: char) -> bool {
    c == '_' || c.is_alphanumeric() || unicode_normalization::char::is_combining_mark(c)
}

// A comma only ends the callback at its own nesting level. For example,
// reduce(if(..., value, acc), initial) can see acc inside the if, whereas
// an inner map masks the outer frame. Strings and regexes are single tokens.
fn callback(tokens: &[&str]) -> Option<bool> {
    callback_frame(tokens).map(|(_, reduce)| reduce)
}

fn callback_frame(tokens: &[&str]) -> Option<(usize, bool)> {
    let mut stack = Vec::new();
    for (i, &token) in tokens.iter().enumerate() {
        match token {
            "(" | "[" => {
                let frame = if token == "(" && i >= 2 && tokens[i - 2] == "." {
                    match tokens[i - 1] {
                        "map" | "filter" => Some((i - 2, false)),
                        "reduce" => Some((i - 2, true)),
                        _ => None,
                    }
                } else {
                    None
                };
                stack.push(frame);
            }
            "," => *stack.last_mut()? = None,
            ")" | "]" => {
                stack.pop()?;
            }
            _ => {}
        }
    }
    stack.into_iter().rev().flatten().next()
}

struct KeySlot {
    namespace: &'static str,
    prefix: String,
    start: usize,
    end: usize,
    close: char,
}

fn replacement_suggestions(
    source: &str,
    cursor: usize,
    pattern: &str,
    left: &str,
) -> Vec<Suggestion> {
    let Some((before, partial)) = left.rsplit_once('$') else {
        return vec![];
    };
    if before.bytes().rev().take_while(|&b| b == b'$').count() % 2 == 1
        || !(partial.starts_with('<') || partial.bytes().all(|b| b.is_ascii_digit()))
    {
        return vec![];
    }
    let start = cursor - partial.len() - 1;
    let prefix = &source[start..cursor];
    let tail = &source[cursor..];
    let mut end = cursor;
    if partial.starts_with('<') {
        let n = tail
            .trim_start_matches(|c: char| identifier(c) || matches!(c, '.' | '[' | ']'))
            .len();
        if tail[tail.len() - n..].starts_with('>') {
            end += tail.len() - n + 1;
        }
    }
    Parser::replacement_keys(pattern)
        .into_iter()
        .filter(|key| {
            key.starts_with(prefix)
                && *key != source[start..end]
                && source.len() - (end - start) + key.len() <= 8192
        })
        .map(|insert| Suggestion {
            kind: "regexReplacement",
            label: insert.clone(),
            cursor: start + insert.len(),
            insert,
            start,
            end,
        })
        .collect()
}

// Offer complete patterns only at the end of the literal. Never consume a
// custom suffix, a following argument or a closing parenthesis.
fn literal_suggestions(
    source: &str,
    cursor: usize,
    hints: &receiver::Inference,
) -> Vec<Suggestion> {
    const PATTERNS: &[&str] = &[
        "YYYY-MM-DD",
        "YYYY-MM-DD HH:mm",
        "YYYY-MM-DD[T]HH:mm:ssZ",
        "YYYY-MM-DD[T]HH:mm:ss.SSSZ",
        "DD.MM.YYYY",
        "D MMMM YYYY",
        "GGGG-[W]WW",
        "HH:mm",
        "HH:mm:ss",
        "HH:mm:ss ZZ",
        "Z",
        "ZZ",
        "X",
        "x",
    ];
    for quote in ['"', '\''] {
        let probe = format!("{}{quote}", &source[..cursor]);
        let Ok(tokens) = Parser::tokens(&probe) else {
            continue;
        };
        if let [before @ .., ",", literal] = tokens.as_slice()
            && literal.starts_with(quote)
            && literal.ends_with(quote)
            && let Some(pattern) = (match before {
                [.., ".", "replace", "(", pattern] => Some(*pattern),
                [.., ".", "replace", "(", "formula", ".", _] => {
                    hints.pattern_literal(&before[before.len() - 3..])
                }
                [.., ".", "replace", "(", "formula", "[", _, "]"] => {
                    hints.pattern_literal(&before[before.len() - 4..])
                }
                _ => None,
            })
        {
            return replacement_suggestions(
                source,
                cursor,
                pattern,
                &literal[1..literal.len() - 1],
            );
        }
        let [.., ".", method, "(", literal] = tokens.as_slice() else {
            continue;
        };
        let (kind, choices) = match *method {
            "format" => ("dateFormat", PATTERNS),
            "isType" => (
                "valueType",
                &[
                    "string", "number", "boolean", "date", "duration", "list", "object", "link",
                    "file", "url", "regexp", "image", "icon", "html", "null",
                ][..],
            ),
            _ => continue,
        };
        if !literal.starts_with(quote) || !literal.ends_with(quote) {
            continue;
        }
        let tail = &source[cursor..];
        let closed = tail.starts_with(quote);
        if !closed && !tail.is_empty() && !tail.starts_with(')') {
            continue;
        }
        let Ok(prefix) = super::expr::string(literal) else {
            continue;
        };
        let start = probe.len() - literal.len();
        let end = cursor + usize::from(closed);
        return choices
            .iter()
            .filter(|pattern| pattern.starts_with(&prefix))
            .filter_map(|pattern| {
                let insert = format!("{quote}{pattern}{quote}");
                if source[start..end] == insert
                    || source.len() - (end - start) + insert.len() > 8192
                {
                    return None;
                }
                Some(Suggestion {
                    kind,
                    label: (*pattern).to_owned(),
                    cursor: start + insert.len(),
                    insert,
                    start,
                    end,
                })
            })
            .collect();
    }
    Vec::new()
}

impl KeySlot {
    // Complete just the unfinished string for the lexer. This avoids
    // interpreting brackets inside ordinary strings or patterns as fields.
    fn quoted(source: &str, cursor: usize, hints: &mut receiver::Inference) -> Option<Self> {
        for quote in ['"', '\''] {
            let probe = format!("{}{quote}", &source[..cursor]);
            let Ok(tokens) = Parser::tokens(&probe) else {
                continue;
            };
            let Some((literal, before)) = tokens.split_last() else {
                continue;
            };
            if !literal.starts_with(quote) || !literal.ends_with(quote) {
                continue;
            }
            let start = probe.len() - literal.len();
            let prefix = super::expr::string(literal).ok()?;
            return Self::parse(source, start, cursor, before, prefix, Some(quote), hints);
        }
        None
    }

    fn parse(
        source: &str,
        start: usize,
        mut end: usize,
        tokens: &[&str],
        prefix: String,
        quote: Option<char>,
        hints: &mut receiver::Inference,
    ) -> Option<Self> {
        let (namespace, close) = match tokens {
            [.., ".", "hasProperty", "("] if quote.is_some() => ("note", ')'),
            [owner @ .., "["]
                if property_map(owner, hints) && (quote.is_some() || prefix.is_empty()) =>
            {
                ("note", ']')
            }
            [owner @ .., ".", "contains", "("] if quote.is_some() && property_map(owner, hints) => {
                ("note", ')')
            }
            [owner @ .., "["] if hints.kind(owner) == Receiver::File => ("file", ']'),
            [head @ .., name, "["] => {
                if head.last() == Some(&".")
                    && (!head.ends_with(&["this", "."]) || *name == "formula")
                {
                    return None;
                }
                (
                    match *name {
                        "file" => "file",
                        "note" => "note",
                        "formula" => "formula",
                        _ => return None,
                    },
                    ']',
                )
            }
            _ => return None,
        };
        if let Some(q) = quote {
            let mut escaped = false;
            for (at, c) in source[end..].char_indices() {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == q {
                    end += at + 1;
                    break;
                }
            }
        }
        // Never eat the expression to the right of an unfinished key.
        let tail = source[end..].trim_start();
        if tail.starts_with(close) {
            end = source.len() - tail.len() + 1;
        } else if !tail.is_empty() {
            return None;
        }
        Some(Self {
            namespace,
            prefix: prefix.to_lowercase(),
            start,
            end,
            close,
        })
    }
}

impl super::FormulaCatalog {
    /// Suggest only existing definitions that cannot lead back to the
    /// expression being edited. Include unresolved references to a new name.
    pub fn suggestions(
        &self,
        columns: &Columns,
        source: &str,
        cursor: usize,
        current: Option<&str>,
    ) -> Result<Vec<Suggestion>> {
        let mut excluded = std::collections::BTreeSet::new();
        if let Some(name) = current {
            let mut pending = vec![name];
            if !self.entries.contains_key(name) {
                pending.extend(
                    self.entries.iter().filter_map(|(key, info)| {
                        info.missing.contains(name).then_some(key.as_str())
                    }),
                );
            }
            while let Some(key) = pending.pop() {
                if excluded.insert(key)
                    && let Some(info) = self.entries.get(key)
                {
                    pending.extend(info.dependents.iter().map(String::as_str));
                }
            }
        }
        columns.complete(
            source,
            cursor,
            Some(self),
            self.referenced_properties.iter(),
            |name| self.entries.contains_key(name) && !excluded.contains(name),
        )
    }
}

impl Columns {
    /// All offsets are UTF-8 bytes, including the caret after the replacement.
    pub fn formula_suggestions(
        &self,
        source: &str,
        cursor: usize,
        current: Option<&str>,
    ) -> Result<Vec<Suggestion>> {
        self.complete(source, cursor, None, std::iter::empty(), |name| {
            current != Some(name)
        })
    }

    fn complete<'a>(
        &'a self,
        source: &str,
        cursor: usize,
        catalog: Option<&super::FormulaCatalog>,
        properties: impl Iterator<Item = &'a String>,
        allow_formula: impl Fn(&str) -> bool,
    ) -> Result<Vec<Suggestion>> {
        if source.len() > 8192 || !source.is_char_boundary(cursor) {
            return Err("Проверьте длину формулы и позицию курсора".into());
        }
        let left = &source[..cursor];
        let start = left.trim_end_matches(identifier).len();
        let end = source.len() - source[cursor..].trim_start_matches(identifier).len();
        let before = &source[..start];
        let mut hints = receiver::Inference::new(catalog, &allow_formula);
        let (tokens, slot) = match Parser::tokens(before) {
            Ok(tokens) => {
                let slot = KeySlot::parse(
                    source,
                    start,
                    end,
                    &tokens,
                    left[start..].into(),
                    None,
                    &mut hints,
                );
                (tokens, slot)
            }
            Err(_) => match KeySlot::quoted(source, cursor, &mut hints) {
                Some(slot) => (Vec::new(), Some(slot)),
                None => return Ok(literal_suggestions(source, cursor, &hints)),
            },
        };
        let word_end = end;
        let computed_key = !tokens.is_empty()
            && slot.as_ref().is_some_and(|key| {
                matches!(key.namespace, "note" | "file") && !key.prefix.is_empty()
            });
        let (prefix, end) = match &slot {
            Some(key) => (key.prefix.clone(), key.end),
            None => (left[start..].to_lowercase(), end),
        };
        let dot = tokens.last() == Some(&".");
        let parent = if dot && tokens.len() > 1 {
            tokens[tokens.len() - 2]
        } else {
            ""
        };
        let inferred = if dot {
            hints.at_cursor(&tokens[..tokens.len() - 1], source)
        } else {
            Receiver::Unknown
        };
        let scope = if let Some(key) = &slot {
            key.namespace
        } else if inferred == Receiver::Properties
            || dot
                && inferred == Receiver::Unknown
                && property_map(&tokens[..tokens.len() - 1], &mut hints)
        {
            "properties"
        } else {
            match parent {
                "file" | "note" | "formula" | "this"
                    if tokens.len() == 2
                        || tokens.get(tokens.len().saturating_sub(3)) != Some(&".")
                        || (matches!(parent, "note" | "file")
                            && tokens.ends_with(&["this", ".", parent, "."])) =>
                {
                    parent
                }
                _ if dot => "method",
                _ => "",
            }
        };
        if slot.is_none()
            && !dot
            && !matches!(
                tokens.last().copied(),
                None | Some(
                    "(" | "["
                        | ","
                        | "!"
                        | "+"
                        | "-"
                        | "*"
                        | "/"
                        | "%"
                        | "=="
                        | "!="
                        | "<"
                        | ">"
                        | "<="
                        | ">="
                        | "&&"
                        | "||"
                )
            )
        {
            return Ok(vec![]);
        }
        let mut choices = Vec::new();
        let mut add =
            |kind, label: String, key: &str, insert: String, inset: usize, from: usize| {
                // Keep the closing bracket while completing an expression.
                let end = if computed_key && matches!(kind, "keyword" | "function") {
                    word_end
                } else {
                    end
                };
                if source.len() - (end - from) + insert.len() > 8192
                    || insert.contains(['\n', '\r'])
                {
                    return;
                }
                let lower = key.to_lowercase();
                let rank = if lower == prefix {
                    0
                } else if lower.starts_with(&prefix) {
                    1
                } else if lower.contains(&prefix) || label.to_lowercase().contains(&prefix) {
                    2
                } else {
                    return;
                };
                if source[from..end] == insert {
                    return;
                }
                choices.push((
                    rank,
                    Suggestion {
                        kind,
                        label,
                        cursor: from + insert.len() - inset,
                        insert,
                        start: from,
                        end,
                    },
                ));
            };
        let receiver = if scope == "method" {
            inferred
        } else {
            Receiver::Unknown
        };
        let functions = match scope {
            _ if computed_key => GLOBAL,
            _ if slot.is_some() => &[][..],
            "" => GLOBAL,
            "file" => FILE,
            "properties" => OBJECT_METHODS,
            "method" => METHODS,
            _ => &[],
        };
        let file_methods = if scope == "method"
            && (receiver == Receiver::File || matches!(parent, ")" | "]" | "value"))
        {
            FILE
        } else {
            &[]
        };
        for &signature in functions.iter().chain(file_methods) {
            let Some((name, args)) = signature.split_once('(') else {
                continue;
            };
            if !receiver.accepts(name) {
                continue;
            }
            let existing = source[end..].trim_start().starts_with('(');
            let insert = if existing {
                name.to_owned()
            } else {
                format!("{name}()")
            };
            add(
                if dot { "method" } else { "function" },
                signature.into(),
                name,
                insert,
                usize::from(!existing && args != ")"),
                start,
            );
        }
        let literals: &[&str] = match scope {
            _ if computed_key => &["file.", "note.", "formula.", "this."],
            "" => &[
                "file.", "note.", "formula.", "this.", "true", "false", "null",
            ],
            "this" => &["file.", "note."],
            "properties" => &["length"],
            "method" => &[
                "length",
                "year",
                "month",
                "day",
                "hour",
                "minute",
                "second",
                "millisecond",
                "path",
                "display",
                "fragment",
            ],
            _ => &[],
        };
        if (scope.is_empty() || computed_key)
            && let Some(reduce) = callback(&tokens)
        {
            for key in ["value", "index", "acc"]
                .into_iter()
                .take(if reduce { 3 } else { 2 })
            {
                add("keyword", key.into(), key, key.into(), 0, start);
            }
        }
        for &key in literals {
            if !receiver.accepts(key) {
                continue;
            }
            let insert = if source[end..].starts_with('.') {
                key.trim_end_matches('.')
            } else {
                key
            };
            add("keyword", key.into(), key, insert.into(), 0, start);
        }
        for raw in self
            .titles
            .keys()
            .chain(properties.filter(|key| {
                !self.titles.contains_key(*key)
                    && !key.strip_prefix("note.").is_some_and(|name| {
                        crate::bases::property_name(name) == Some(name)
                            && self.titles.contains_key(name)
                    })
            }))
            .map(String::as_str)
            .chain(["file.properties"])
        {
            let (ns, name) = match raw.split_once('.') {
                Some((ns @ ("file" | "formula" | "note"), name)) => (ns, name),
                _ => ("note", raw),
            };
            if ns == "formula" && !allow_formula(name) || name.is_empty() {
                continue;
            }
            if scope == "method" {
                if !matches!(receiver, Receiver::Unknown | Receiver::File)
                    || ns != "file"
                    || (receiver != Receiver::File && !matches!(parent, ")" | "]" | "value"))
                {
                    continue;
                }
            } else if scope == "properties" {
                if ns != "note" || source[end..].trim_start().starts_with('(') {
                    continue;
                }
            } else if !scope.is_empty() && scope != ns {
                continue;
            }
            // .length counts the object's keys. A real property named
            // "length" requires an explicit string index.
            let simple = !(scope == "properties" && name == "length")
                && name.starts_with(|c: char| c == '_' || c.is_alphabetic())
                && name.chars().all(identifier)
                && (name.is_ascii() || Parser::tokens(name).is_ok_and(|tokens| tokens == [name]));
            let field = if simple {
                format!(".{name}")
            } else {
                format!("[{}]", Value::from(name))
            };
            let full = if scope == "properties" {
                format!("file.properties{field}")
            } else {
                format!("{ns}{field}")
            };
            let label = match self.titles.get(raw) {
                Some(title) if !title.trim().is_empty() && title != name && title != raw => {
                    format!("{full} · {title}")
                }
                _ => full.clone(),
            };
            let (from, insert) = if let Some(key) = &slot {
                (key.start, format!("{}{}", Value::from(name), key.close))
            } else if !dot {
                (start, full.clone())
            } else if simple {
                (start, name.into())
            } else {
                (before.trim_end().len() - 1, field)
            };
            add(
                if ns == "formula" {
                    "formula"
                } else {
                    "property"
                },
                label,
                name,
                insert,
                0,
                from,
            );
        }
        choices.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.insert.cmp(&b.1.insert)));
        choices.dedup_by(|a, b| a.1.insert == b.1.insert && a.1.start == b.1.start);
        Ok(choices.into_iter().map(|(_, item)| item).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Columns {
        Columns {
            order: vec![],
            titles: [
                "note.Моя цена",
                "note.Стоимость",
                "formula.Сумма",
                "formula.Итог",
                "file.name",
            ]
            .into_iter()
            .map(|key| (key.into(), String::new()))
            .collect(),
            custom_titles: Default::default(),
        }
    }

    #[test]
    fn replacement_completion_uses_only_visible_capture_groups() {
        let cols = catalog();
        let query = |s: &str| cols.formula_suggestions(s, s.len(), None).unwrap();
        let prefix = r#"file.name.replace(/(?<=№)(?<num>\d+)(?=шт)/g, "цена $<n"#;
        let mut source = format!("{prefix}umX> руб.\")");
        let choices = cols
            .formula_suggestions(&source, prefix.len(), None)
            .unwrap();
        let choice = &choices[0];
        source.replace_range(choice.start..choice.end, &choice.insert);
        assert!(source.ends_with(r#"цена $<num> руб.")"#));
        assert_eq!(&source[choice.cursor..], r#" руб.")"#);
        let keys = query("file.name.replace(/(a)(?=b)/, '$");
        assert!(keys.iter().any(|k| k.insert == "$1"));
        assert!(
            !keys
                .iter()
                .any(|k| k.insert == "$2" || k.insert.contains('<'))
        );
        assert!(query("file.name.replace(/(a)/, '$$").is_empty());
        assert!(query("file.name.replace('abc', '$").is_empty());
    }

    #[test]
    fn cursor_and_replacement_are_utf8_bytes() {
        let cols = catalog();
        let source = "this.note.Моячужая + 1";
        let found = cols
            .formula_suggestions(source, "this.note.Моя".len(), None)
            .unwrap();
        let choice = &found[0];
        let mut next = source.to_owned();
        next.replace_range(choice.start..choice.end, &choice.insert);
        assert_eq!(next, "this.note[\"Моя цена\"] + 1");
        assert_eq!(&next[choice.cursor..], " + 1");
        assert!(cols.formula_suggestions("Я", 1, None).is_err());
    }

    #[test]
    fn map_keys_keep_the_receiver_and_escape_reserved_names() {
        let mut cols = catalog();
        cols.titles.insert("note.length".into(), String::new());
        cols.titles.insert("note.А\"Б".into(), String::new());
        for (source, prefix, expected) in [
            (
                "this.file.properties.Моя + 1",
                "this.file.properties.Моя",
                "this.file.properties[\"Моя цена\"] + 1",
            ),
            (
                "file.links.map(value.asFile())[0].properties.Моя",
                "file.links.map(value.asFile())[0].properties.Моя",
                "file.links.map(value.asFile())[0].properties[\"Моя цена\"]",
            ),
            (
                "if(done, file, this.file).properties.Сто",
                "if(done, file, this.file).properties.Сто",
                "if(done, file, this.file).properties.Стоимость",
            ),
            (
                "file.properties.len",
                "file.properties.len",
                "file.properties[\"length\"]",
            ),
            (
                "file.properties.contains(\"А\")",
                "file.properties.contains(\"А",
                "file.properties.contains(\"А\\\"Б\")",
            ),
            (
                "file(\"A\").properties['Сто']",
                "file(\"A\").properties['Сто",
                "file(\"A\").properties[\"Стоимость\"]",
            ),
            (
                "file[\"properties\"].Сто",
                "file[\"properties\"].Сто",
                "file[\"properties\"].Стоимость",
            ),
        ] {
            let choices = cols
                .formula_suggestions(source, prefix.len(), None)
                .unwrap();
            let found = choices.iter().find(|item| item.kind == "property").unwrap();
            let mut applied = source.to_owned();
            applied.replace_range(found.start..found.end, &found.insert);
            assert_eq!(applied, expected);
            Parser::rename_formula(&applied, "missing", "new").unwrap();
        }
        let query = "file.properties.";
        let choices = cols.formula_suggestions(query, query.len(), None).unwrap();
        assert!(choices.iter().any(|c| c.insert == "keys()"));
        assert!(
            !choices
                .iter()
                .any(|c| c.insert == "lower()" || c.kind == "formula")
        );
    }

    #[test]
    fn completion_tracks_chains_and_scoped_callback_types() {
        let cols = catalog();
        let query = |s: &str| cols.formula_suggestions(s, s.len(), None).unwrap();
        for (prefix, yes, no) in [
            ("file(\"План\").mtime.", "format()", "lower()"),
            ("file(\"План\")[\"ctime\"].month.", "round()", "time()"),
            (
                "this.file.tags.filter(value.isTruthy()).reverse()[0].",
                "lower()",
                "map()",
            ),
            ("file.tags.map(value.", "trim()", "asFile()"),
            ("file.links.filter(value.", "asFile()", "round()"),
            ("file.links.filter(value.", "fragment", "round()"),
            ("file.backlinks[0].path.", "lower()", "asFile()"),
            (
                "file.backlinks.map(value.asFile()).filter(value.",
                "hasTag()",
                "lower()",
            ),
            ("[1, 2, 3].slice(0, 1).map(value.", "ceil()", "lower()"),
            ("[1, 2].map(file.tags.map(value.", "lower()", "abs()"),
            ("file.tags.reduce(acc + index.", "floor()", "trim()"),
            ("[1, 2].reduce(acc + value, 0).", "round()", "trim()"),
            ("file.tags.reduce(acc + value, '').", "trim()", "abs()"),
            ("file.tags.reduce(acc, file.links)[0].", "asFile()", "abs()"),
            (
                "[1].reduce(if(true, acc, now()), today()).",
                "format()",
                "map()",
            ),
            (
                "[1].map([2].reduce(acc + value, value))[0].",
                "ceil()",
                "lower()",
            ),
            ("if(true, now(), today()).", "time()", "join()"),
            ("(file.name).split(\".\")[0].", "upper()", "round()"),
            ("/foo/i.", "matches()", "split()"),
            ("[[1, 2], [3]].flat()[0].", "round()", "trim()"),
            ("[[[1]]].flat()[0].", "map()", "abs()"),
            (
                "[file.tags, this.file.tags].map(value[0].",
                "lower()",
                "ceil()",
            ),
            (
                "file.links.map(value.asFile().tags).flat().filter(value.",
                "trim()",
                "abs()",
            ),
            ("[file.links].flat().map(value.", "asFile()", "round()"),
            (
                "file.tags.map(value.split(\"/\")).map(value[0].",
                "title()",
                "map()",
            ),
            ("[file.properties].map(value.", "keys()", "upper()"),
            (
                "file.links.map(value.asFile().properties)[0].",
                "values()",
                "split()",
            ),
            (
                "if(true, file.properties, this.file.properties).",
                "keys()",
                "abs()",
            ),
            ("[today(), now()].min().", "format()", "round()"),
            ("[1, 2].max().", "abs()", "date()"),
            ("link(file, \"Открыть\").", "asFile()", "ceil()"),
            ("file.links.map(link(value))[0].", "linksTo()", "lower()"),
        ] {
            let items = query(prefix);
            assert!(
                items.iter().any(|c| c.insert == yes),
                "{prefix} needs {yes}"
            );
            assert!(
                !items.iter().any(|c| c.insert == no),
                "{prefix} excludes {no}"
            );
        }
        let fields = query("file.links.map(value.asFile())[0][\"na");
        assert!(fields.iter().any(|c| c.insert == "\"name\"]"));
        let fields = query("file.links.map(value.asFile().properties)[0][\"Сто");
        assert!(fields.iter().any(|c| c.insert == "\"Стоимость\"]"));
        for prefix in [
            "if(true, now(), 3).",
            "note.value.",
            "[1, \"x\"][0].",
            "[[1], [\"x\"]].flat()[0].",
            "if(true, file.tags, [1])[0].",
        ] {
            let items = query(prefix);
            assert!(items.iter().any(|c| c.insert == "lower()"), "{prefix}");
            assert!(items.iter().any(|c| c.insert == "abs()"), "{prefix}");
        }
    }

    #[test]
    fn accumulator_completion_reads_seed_after_cursor() {
        let cols = catalog();
        for (prefix, suffix, yes, no) in [
            ("file.tags.reduce(acc.", ", 0)", "abs()", "lower()"),
            (
                "file.tags.map([1].reduce(acc.",
                ", value))",
                "trim()",
                "abs()",
            ),
            (
                "[1].reduce([2].reduce(acc.",
                ", acc), now())",
                "format()",
                "join()",
            ),
            (
                "[1].reduce(if(true, acc.",
                ", value), 'x,y')",
                "trim()",
                "abs()",
            ),
            ("[1].reduce(acc[0].", ", file.links)", "asFile()", "ceil()"),
            ("[1].reduce(acc.", ", file.properties)", "keys()", "abs()"),
            (
                "[1].reduce(acc.",
                ", if(true, now(), today()))",
                "format()",
                "join()",
            ),
        ] {
            let source = format!("{prefix}{suffix}");
            let items = cols
                .formula_suggestions(&source, prefix.len(), None)
                .unwrap();
            assert!(
                items.iter().any(|c| c.insert == yes),
                "{source} needs {yes}"
            );
            assert!(
                items.iter().all(|c| c.insert != no),
                "{source} excludes {no}"
            );
            assert!(items.iter().all(|c| c.end == prefix.len()));
        }
    }

    #[test]
    fn type_completion_preserves_quotes_and_remaining_expression() {
        let cols = catalog();
        let source = "note.Имя.isType('reg') && true";
        let at = source.find("reg").unwrap() + 3;
        let items = cols.formula_suggestions(source, at, None).unwrap();
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.kind, "valueType");
        let mut edited = source.to_string();
        edited.replace_range(item.start..item.end, &item.insert);
        assert_eq!(edited, "note.Имя.isType('regexp') && true");
        assert_eq!(&edited[item.cursor..], ") && true");
    }

    #[test]
    fn completion_preserves_arguments_and_avoids_literals_and_self() {
        let cols = catalog();
        let query = |s: &str| cols.formula_suggestions(s, s.len(), Some("Итог")).unwrap();
        let names = query("formula.");
        assert_eq!(names.len(), 1);
        assert_eq!(names[0].insert, "Сумма");
        assert!(query("if(\"file.na").is_empty());
        assert!(query("file.name.lo").iter().any(|v| v.insert == "lower()"));
        let call = query("escap");
        assert_eq!(call[0].insert, "escapeHTML()");
        assert_eq!(call[0].cursor, "escapeHTML(".len());
        let edited = cols
            .formula_suggestions("loWRONG(note.Стоимость)", 2, None)
            .unwrap();
        assert!(edited.iter().all(|v| !v.insert.ends_with("()")));
        let edited = cols.formula_suggestions("ifx(true,1,2)", 2, None).unwrap();
        assert_eq!(edited[0].insert, "if");
        assert_eq!(edited[0].end, 3);
    }
}
