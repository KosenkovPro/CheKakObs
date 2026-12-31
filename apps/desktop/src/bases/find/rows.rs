use super::{Document, Query, Row, fold};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::bases) enum Field {
    Path,
    Group,
    Cell(usize),
}

#[derive(Clone, Copy)]
enum Presence {
    Present,
    Missing,
    Empty,
    Filled,
}

impl Presence {
    fn parse(word: &str) -> Option<Self> {
        match word {
            "@present" => Some(Self::Present),
            "@missing" => Some(Self::Missing),
            "@empty" => Some(Self::Empty),
            "@filled" => Some(Self::Filled),
            _ => None,
        }
    }

    fn accepts(self, present: bool, value: &str) -> bool {
        match self {
            Self::Present => present,
            Self::Missing => !present,
            Self::Empty => present && value.is_empty(),
            Self::Filled => present && !value.is_empty(),
        }
    }
}

#[derive(Default)]
struct Rules {
    presence: Vec<(Presence, bool)>,
    include: Vec<String>,
    exclude: Vec<String>,
    highlight: Query,
    empty: bool,
    nonempty: bool,
}

impl Rules {
    fn accepts(&self, value: &str) -> bool {
        (!self.empty || value.is_empty())
            && (!self.nonempty || !value.is_empty())
            && self.include.iter().all(|word| value.contains(word))
            && self.exclude.iter().all(|word| !value.contains(word))
    }
}

pub(in crate::bases) struct RowQuery {
    rules: BTreeMap<Option<Field>, Rules>,
    fallback: Query,
    pub(in crate::bases) issue: Option<Issue>,
    repair: Option<std::ops::Range<usize>>,
}

#[derive(Clone, Copy)]
pub(in crate::bases) enum Issue {
    Incomplete,
    Unknown,
    Ambiguous,
    NotProperty,
}

impl Issue {
    pub(in crate::bases) fn code(self) -> &'static str {
        match self {
            Self::Incomplete => "incompleteColumnFilter",
            Self::Unknown => "unknownColumn",
            Self::Ambiguous => "ambiguousColumn",
            Self::NotProperty => "notNoteProperty",
        }
    }
}

pub(in crate::bases) fn column_prefix(table: &vault::bases::Table, index: usize) -> String {
    if let Some(key) = table.column_key(index)
        && !key.is_empty()
        && !key.chars().any(char::is_control)
        && !(0..table.headers.len()).any(|i| i != index && table.column_key(i) == Some(key))
    {
        return format!("key:{}:", serde_json::json!(key));
    }
    format!("col:{}:", index + 1)
}

// Keep the remainder even for an invalid selector, so picking a column can
// preserve the search value, leading minus and following predicates.
fn selector(rest: &str) -> (String, &str) {
    if rest.starts_with('"') {
        let (name, tail) = value(rest);
        return match tail.strip_prefix(':') {
            Some(body) => (name, body),
            None => (String::new(), tail),
        };
    }
    let end = rest
        .find(|c: char| c == ':' || c.is_whitespace())
        .unwrap_or(rest.len());
    let tail = &rest[end..];
    match tail.strip_prefix(':') {
        Some(body) => (rest[..end].to_owned(), body),
        None => (String::new(), tail),
    }
}

fn scope<'a>(text: &'a str, doc: &Document) -> Result<(Option<Field>, &'a str), Issue> {
    if let Some(value) = text.strip_prefix("path:") {
        return Ok((Some(Field::Path), value));
    }
    if let Some(value) = text.strip_prefix("group:") {
        return Ok((Some(Field::Group), value));
    }
    let Some((kind, rest)) = ["key", "header", "col"].into_iter().find_map(|kind| {
        text.strip_prefix(kind)?
            .strip_prefix(':')
            .map(|rest| (kind, rest))
    }) else {
        return Ok((None, text));
    };
    let (name, body) = selector(rest);
    if name.is_empty() || body.is_empty() || body.starts_with(char::is_whitespace) {
        return Err(Issue::Incomplete);
    }
    let table = doc.table.as_ref().map_err(|_| Issue::Unknown)?;
    let index = if kind == "col" {
        name.parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .filter(|&n| n < table.headers.len())
            .ok_or(Issue::Unknown)?
    } else {
        let mut matches = (0..table.headers.len()).filter(|&i| {
            if kind == "key" {
                table.column_key(i) == Some(name.as_str())
            } else {
                table.headers[i] == name
            }
        });
        let index = matches.next().ok_or(Issue::Unknown)?;
        if matches.next().is_some() {
            return Err(Issue::Ambiguous);
        }
        index
    };
    Ok((Some(Field::Cell(index)), body))
}

// Only interpret escapes inside quoted values. Bare paths and negative
// numbers retain literal meaning. A pending closing quote is fine while typing.
fn value(text: &str) -> (String, &str) {
    let Some(quoted) = text.strip_prefix('"') else {
        let end = text.find(char::is_whitespace).unwrap_or(text.len());
        return (text[..end].to_owned(), &text[end..]);
    };
    let mut chars = quoted.chars().peekable();
    let mut out = String::new();
    let mut used = 0;
    while let Some(c) = chars.next() {
        used += c.len_utf8();
        if c == '"' {
            break;
        }
        if c == '\\' && matches!(chars.peek(), Some('"' | '\\')) {
            used += 1;
            out.push(chars.next().unwrap());
        } else {
            out.push(c)
        }
    }
    (out, &quoted[used..])
}

impl RowQuery {
    pub(in crate::bases) fn new(text: &str, doc: &Document) -> Self {
        let mut issue = None;
        let mut repair = None;
        let mut rules = BTreeMap::<Option<Field>, Rules>::new();
        let mut rest = text.trim_start();
        while !rest.is_empty() {
            let negative = rest.strip_prefix('-').is_some_and(|s| {
                s.starts_with(|c: char| !c.is_whitespace() && !c.is_ascii_digit() && c != '.')
            });
            let term = if negative { &rest[1..] } else { rest };
            let (field, body) = match scope(term, doc) {
                Ok(pair) => pair,
                Err(error) => {
                    issue = Some(error);
                    if let Some((_, rest)) = term.split_once(':') {
                        let (_, tail) = selector(rest);
                        repair = Some(text.len() - term.len()..text.len() - tail.len());
                    }
                    break;
                }
            };
            let (field, body) = if body.is_empty() || body.starts_with(char::is_whitespace) {
                (None, term)
            } else {
                (field, body)
            };
            let (word, tail) = value(body);
            rest = tail.trim_start();
            if let Some(Field::Cell(index)) = field
                && body.starts_with('@')
                && let Some(predicate) = Presence::parse(&word)
            {
                if doc
                    .table
                    .as_ref()
                    .ok()
                    .and_then(|t| t.property_name(index))
                    .is_none()
                {
                    issue = Some(Issue::NotProperty);
                    repair = Some(text.len() - term.len()..text.len() - body.len());
                    break;
                }
                rules
                    .entry(field)
                    .or_default()
                    .presence
                    .push((predicate, negative));
                continue;
            }
            if word.is_empty() {
                if field.is_some() && body.starts_with("\"\"") {
                    let rule = rules.entry(field).or_default();
                    if negative {
                        rule.nonempty = true
                    } else {
                        rule.empty = true
                    }
                }
                continue;
            }
            let rule = rules.entry(field).or_default();
            if negative {
                rule.exclude.push(fold(&word))
            } else {
                rule.include.push(fold(&word))
            }
        }
        let mut fallback = Query::default();
        for rule in rules.values_mut() {
            for list in [&mut rule.include, &mut rule.exclude] {
                list.sort_unstable();
                list.dedup();
            }
        }
        if let Some(global) = rules.get(&None) {
            fallback.shared = global.include.clone().into();
        }
        for (field, rule) in &mut rules {
            if field.is_some() {
                rule.highlight = Query {
                    words: rule.include.clone(),
                    shared: fallback.shared.clone(),
                };
            }
        }
        Self {
            rules,
            fallback,
            issue,
            repair,
        }
    }

    pub(in crate::bases) fn insert_presence(
        &self,
        text: &str,
        prefix: &str,
        predicate: &str,
    ) -> String {
        if let Some(range) = &self.repair {
            let (_, rest) = value(&text[range.end..]);
            return format!("{}{prefix}{predicate}{rest}", &text[..range.start]);
        }
        let query = text.trim_end();
        let gap = if query.is_empty() { "" } else { " " };
        format!("{query}{gap}{prefix}{predicate}")
    }

    pub(in crate::bases) fn insert_column(&self, text: &str, prefix: &str) -> (String, usize) {
        if let Some(range) = &self.repair {
            let tail = &text[range.end..];
            let mut query = text[..range.start].to_owned();
            query.push_str(prefix);
            let mut caret = query.len();
            if tail.is_empty() || tail.starts_with(char::is_whitespace) {
                query.push_str("\"\"");
                caret += 1;
            } else {
                caret += usize::from(tail.starts_with('"'));
            }
            query.push_str(tail);
            return (query, caret);
        }
        let mut query = text.trim_end().to_owned();
        if !query.is_empty() {
            query.push(' ')
        }
        query.push_str(prefix);
        query.push_str("\"\"");
        let caret = query.len() - 1;
        (query, caret)
    }

    pub(in crate::bases) fn has_cell_terms(&self) -> bool {
        !self.fallback.shared.is_empty()
            || self.rules.iter().any(|(field, rule)| {
                matches!(field, Some(Field::Cell(_))) && !rule.highlight.words.is_empty()
            })
    }

    pub(in crate::bases) fn matches_cell(&self, field: Field, text: &str) -> bool {
        self.for_field(field).matches_field(text)
            || self.rules.get(&Some(field)).is_some_and(|r| {
                (r.empty && text.is_empty())
                    || (r.nonempty && !text.is_empty())
                    || !r.presence.is_empty()
            })
    }

    pub(in crate::bases) fn for_field(&self, field: Field) -> &Query {
        self.rules
            .get(&Some(field))
            .map(|r| &r.highlight)
            .unwrap_or(&self.fallback)
    }

    fn accepts(&self, row: &Row) -> bool {
        for (field, rule) in &self.rules {
            let text = match field {
                Some(Field::Path) => fold(&row.path),
                Some(Field::Group) => fold(row.group.as_deref().unwrap_or_default()),
                Some(Field::Cell(i)) => {
                    let Some(cell) = row.cells.get(*i) else {
                        return false;
                    };
                    if !rule.presence.is_empty() {
                        // Negation never turns a non-note or unknown field into a match.
                        let Some(present) = row.property_present(*i) else {
                            return false;
                        };
                        if rule.presence.iter().any(|(predicate, negated)| {
                            predicate.accepts(present, cell) == *negated
                        }) {
                            return false;
                        }
                        if rule.include.is_empty()
                            && rule.exclude.is_empty()
                            && !rule.empty
                            && !rule.nonempty
                        {
                            continue;
                        }
                    }
                    fold(cell)
                }
                None => {
                    let mut fields = fold(&row.path);
                    for value in row.group.iter().chain(&row.cells) {
                        fields.push('\n');
                        fields.push_str(&fold(value));
                    }
                    fields
                }
            };
            if !rule.accepts(&text) {
                return false;
            }
        }
        true
    }

    pub(in crate::bases) fn rows(&self, doc: &Document) -> Vec<usize> {
        if self.issue.is_some() {
            return Vec::new();
        }
        let Ok(table) = &doc.table else {
            return Vec::new();
        };
        table
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| self.accepts(row).then_some(i))
            .collect()
    }

    pub(in crate::bases) fn matching_columns(&self, row: &Row) -> Vec<usize> {
        row.cells
            .iter()
            .enumerate()
            .filter_map(|(i, value)| self.matches_cell(Field::Cell(i), value).then_some(i))
            .collect()
    }

    pub(in crate::bases) fn row_hits(&self, row: &Row) -> Vec<serde_json::Value> {
        if self.rules.is_empty() {
            return vec![];
        }
        std::iter::once((Field::Path, &row.path))
            .chain(row.group.iter().map(|g| (Field::Group, g)))
            .chain(
                row.cells
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (Field::Cell(i), c)),
            )
            .flat_map(|(source, text)| {
                let (field, column) = match source {
                    Field::Path => ("path", None),
                    Field::Group => ("group", None),
                    Field::Cell(i) => ("cell", Some(i)),
                };
                self.for_field(source).spans(text).into_iter().map(move |r| {
                    serde_json::json!({"field":field,"column":column,"start":r.start,"end":r.end})
                })
            })
            .take(65)
            .collect()
    }
}
