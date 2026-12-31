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
fn property_map(tokens: &[&str]) -> bool {
    let owner = match tokens {
        [owner @ .., ".", "properties"] => owner,
        [owner @ .., "[", key, "]"] if super::expr::string(key).as_deref() == Ok("properties") => {
            owner
        }
        _ => return false,
    };
    match owner {
        [head @ .., "file"] => head.last() != Some(&".") || head.ends_with(&["this", "."]),
        [head @ .., "value"] => callback(head).is_some(),
        [.., ")"] => {
            let mut depth = 0;
            for (i, &token) in owner.iter().enumerate().rev() {
                match token {
                    ")" => depth += 1,
                    "(" => {
                        depth -= 1;
                        if depth == 0 {
                            return i > 0 && matches!(owner[i - 1], "file" | "asFile");
                        }
                    }
                    _ => {}
                }
            }
            false
        }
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
    "split(separator)",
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

fn identifier(c: char) -> bool {
    c == '_' || c.is_alphanumeric() || unicode_normalization::char::is_combining_mark(c)
}

// A comma only ends the callback at its own nesting level. For example,
// reduce(if(..., value, acc), initial) can see acc inside the if, whereas
// an inner map masks the outer frame. Strings and regexes are single tokens.
fn callback(tokens: &[&str]) -> Option<bool> {
    let mut stack = Vec::new();
    for (i, &token) in tokens.iter().enumerate() {
        match token {
            "(" | "[" => {
                let frame = if token == "(" && i >= 2 && tokens[i - 2] == "." {
                    match tokens[i - 1] {
                        "map" | "filter" => Some(false),
                        "reduce" => Some(true),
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

impl KeySlot {
    // Complete just the unfinished string for the lexer. This avoids
    // interpreting brackets inside ordinary strings or patterns as fields.
    fn quoted(source: &str, cursor: usize) -> Option<Self> {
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
            return Self::parse(source, start, cursor, before, prefix, Some(quote));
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
    ) -> Option<Self> {
        let (namespace, close) = match tokens {
            [.., ".", "hasProperty", "("] if quote.is_some() => ("note", ')'),
            [owner @ .., "["] if property_map(owner) && (quote.is_some() || prefix.is_empty()) => {
                ("note", ']')
            }
            [owner @ .., ".", "contains", "("] if quote.is_some() && property_map(owner) => {
                ("note", ')')
            }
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
        columns.complete(source, cursor, self.referenced_properties.iter(), |name| {
            self.entries.contains_key(name) && !excluded.contains(name)
        })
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
        self.complete(source, cursor, std::iter::empty(), |name| {
            current != Some(name)
        })
    }

    fn complete<'a>(
        &'a self,
        source: &str,
        cursor: usize,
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
        let (tokens, slot) = match Parser::tokens(before) {
            Ok(tokens) => {
                let slot = KeySlot::parse(source, start, end, &tokens, left[start..].into(), None);
                (tokens, slot)
            }
            Err(_) => match KeySlot::quoted(source, cursor) {
                Some(slot) => (Vec::new(), Some(slot)),
                None => return Ok(vec![]),
            },
        };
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
        let scope = if let Some(key) = &slot {
            key.namespace
        } else if dot && property_map(&tokens[..tokens.len() - 1]) {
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
        let functions = match scope {
            _ if slot.is_some() => &[][..],
            "" => GLOBAL,
            "file" => FILE,
            "properties" => OBJECT_METHODS,
            "method" => METHODS,
            _ => &[],
        };
        let file_methods = if scope == "method" && matches!(parent, ")" | "]" | "value") {
            FILE
        } else {
            &[]
        };
        for &signature in functions.iter().chain(file_methods) {
            let Some((name, args)) = signature.split_once('(') else {
                continue;
            };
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
        if scope.is_empty()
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
                if ns != "file" || !matches!(parent, ")" | "]" | "value") {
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
