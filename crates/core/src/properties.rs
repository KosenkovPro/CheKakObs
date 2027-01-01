//! Editable subset of YAML. Never serialize the document or guess at nested structures.
use crate::Result;
use jiff::civil::Date;
use std::ops::Range;
mod batch;
mod catalog;
mod suggestions;
pub use suggestions::ValueSuggestions;
mod usage;
pub use batch::PropertyRename;
mod changes;
mod links;
mod merge;
pub mod type_import;
pub use links::PropertyLink;
pub(crate) use merge::merge_header;
mod located;
mod leaves;
pub use leaves::{can_delete_field, panel_fields, values_only};
pub(crate) use leaves::{located_leaves, replace_leaf_list, sibling_name};
mod read;
mod reorder;
pub use reorder::can_move_field;
pub use catalog::{Catalog, CatalogKey, group_paths, preview_fields};
pub use changes::{Action, Format, change, change_staged};
pub use changes::{fill_blank, removal};
pub(crate) use located::{Node as LocatedNode, located_fields, project_plain_dates};
pub(crate) use read::{
    ALIAS_HEADER, MAX_HEADER, alias_block, alias_header, mention_aliases, nested,
    read_mention_aliases,
};
pub use read::{aliases, property_values};

pub(crate) fn body(text: &str) -> &str {
    let mut lines = text.split_inclusive('\n');
    if let Some(open @ ("---\n" | "---\r\n")) = lines.next() {
        let mut start = open.len();
        for line in lines {
            start += line.len();
            if matches!(line.trim_end_matches(['\r', '\n']), "---" | "...") {
                return &text[start..];
            }
        }
    }
    text
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub read_only: bool,
    pub key: String,
    pub row: usize,
    pub values: Vec<Value>,
    pub list: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value {
    pub text: String,
    pub kind: Kind,
    pub(crate) span: Range<usize>,
    quote: Option<char>,
}
/// Offsets in the original YAML header, excluding scalar quotes.
/// Most values need only an offset. An escape changes the correspondence.
pub struct ScalarSource {
    start: usize,
    end: usize,
    escaped: Option<Vec<usize>>,
}

impl ScalarSource {
    pub fn range(&self, decoded: Range<usize>) -> Option<Range<usize>> {
        let offset = |i: usize| match &self.escaped {
            Some(map) => map.get(i).copied().filter(|&n| n >= self.start),
            None => self.start.checked_add(i).filter(|&n| n <= self.end),
        };
        let range = offset(decoded.start)?..offset(decoded.end)?;
        (!range.is_empty()).then_some(range)
    }
}

impl Value {
    /// Use the same header passed to fields() and UTF-8 boundaries in self.text.
    pub fn source_boundaries(&self, source: &str) -> Option<ScalarSource> {
        let scalar = source.get(self.span.clone())?;
        let raw = match self.quote {
            Some(q) => scalar.strip_prefix(q)?.strip_suffix(q)?,
            None => scalar,
        };
        let base = self.span.start + usize::from(self.quote.is_some());
        let end = base + raw.len();
        if raw == self.text {
            return Some(ScalarSource {
                start: base,
                end,
                escaped: None,
            });
        }
        let mut offsets = vec![0; self.text.len() + 1];
        let mut pos = 0;
        for (byte, ch) in self.text.char_indices() {
            offsets[byte] = base + pos;
            let rest = raw.get(pos..)?;
            let width = match self.quote {
                Some('\'') if rest.starts_with("''") && ch == '\'' => 2,
                Some('"') if rest.starts_with('\\') => {
                    let len = if rest.starts_with("\\u") {
                        if ch.len_utf16() == 2 { 12 } else { 6 }
                    } else {
                        2
                    };
                    let escape = rest.get(..len)?;
                    let decoded = serde_json::from_str::<String>(&format!("\"{escape}\"")).ok()?;
                    if !decoded.chars().eq([ch]) {
                        return None;
                    }
                    len
                }
                _ if rest.starts_with(ch) => ch.len_utf8(),
                _ => return None,
            };
            pos += width;
        }
        offsets[self.text.len()] = base + pos;
        (pos == raw.len()).then_some(ScalarSource {
            start: base,
            end,
            escaped: Some(offsets),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Number,
    Boolean,
    Date,
    DateTime,
}

// The search parser limits input in bytes, including punctuation and escapes.
fn query_size(key: &str, value: Option<&str>) -> Option<usize> {
    fn quoted_size(text: &str) -> Option<usize> {
        if text.len() > 4096 || text.chars().any(char::is_control) {
            return None;
        }
        Some(2 + text.len() + text.matches(['\\', '"']).count())
    }
    if key.is_empty() {
        return None;
    }
    let mut size = 2 + quoted_size(key)?;
    if let Some(text) = value {
        size += 1 + quoted_size(text)?;
    }
    (size <= 4096).then_some(size)
}

pub fn searchable(key: &str, value: Option<&str>) -> bool {
    query_size(key, value).is_some()
}

/// Literal predicates never interpret values as regex, null or operators.
pub fn search_query(key: &str, value: Option<&str>) -> Option<String> {
    fn quote(out: &mut String, text: &str) {
        out.push('"');
        for c in text.chars() {
            if matches!(c, '\\' | '"') {
                out.push('\\');
            }
            out.push(c);
        }
        out.push('"');
    }
    let mut query = String::with_capacity(query_size(key, value)?);
    query.push('[');
    quote(&mut query, key);
    if let Some(text) = value {
        query.push(':');
        quote(&mut query, text);
    }
    query.push(']');
    Some(query)
}

/// Expand a relative range once at insertion so saved searches retain the
/// same bounds when opened on a different device.
pub fn current_date_bounds(period: &str) -> Option<(Date, Date)> {
    date_bounds(period, crate::templates::now().ok()?.date())
}

fn date_bounds(period: &str, today: Date) -> Option<(Date, Date)> {
    let shift = |day: Date, days: i32| day.checked_add(jiff::Span::new().days(days)).ok();
    let (first, length) = match period {
        "yesterday" => (shift(today, -1)?, 1),
        "today" => (today, 1),
        "tomorrow" => (shift(today, 1)?, 1),
        "lastWeek" | "thisWeek" | "nextWeek" => {
            let monday = -i32::from(today.weekday().to_monday_zero_offset());
            let offset = match period {
                "lastWeek" => -7,
                "nextWeek" => 7,
                _ => 0,
            };
            (shift(today, monday + offset)?, 7)
        }
        "lastMonth" | "thisMonth" | "nextMonth" => {
            let first = today.first_of_month();
            let month = match period {
                "lastMonth" => shift(first, -1)?.first_of_month(),
                "nextMonth" => shift(first, i32::from(first.days_in_month()))?,
                _ => first,
            };
            (month, i32::from(month.days_in_month()))
        }
        _ => return None,
    };
    Some((first, shift(first, length - 1)?))
}

impl Field {
    pub fn search_query(&self, item: Option<usize>) -> Option<String> {
        let value = match item {
            Some(i) => Some(self.values.get(i)?.text.as_str()),
            None => None,
        };
        search_query(&self.key, value)
    }
}

fn kind(s: &str) -> Kind {
    if matches!(s, "true" | "false") {
        Kind::Boolean
    } else if s.len() == 10 && s.parse::<Date>().is_ok() {
        Kind::Date
    } else if matches!(s.len(), 16 | 19)
        && s.as_bytes()[10] == b'T'
        && s.as_bytes()[13] == b':'
        && (s.len() == 16 || (s.as_bytes()[16] == b':' && s.as_bytes()[17] < b'6'))
        && s.parse::<jiff::civil::DateTime>().is_ok()
    {
        Kind::DateTime
    } else if s.parse::<f64>().is_ok_and(f64::is_finite) {
        Kind::Number
    } else {
        Kind::Text
    }
}

fn plain(s: &str) -> bool {
    !s.is_empty()
        && s.trim() == s
        && !s.starts_with(['-', '?', ':', '@', '%'])
        && s.chars()
            .all(|c| c.is_alphanumeric() || " _-./+".contains(c))
        && !matches!(
            s.to_ascii_lowercase().as_str(),
            "null" | "yes" | "no" | "on" | "off" | "true" | "false" | ".inf" | ".nan"
        )
}

fn atom(src: &str, raw: &str) -> Option<Value> {
    let s = raw.trim();
    let start = s.as_ptr() as usize - src.as_ptr() as usize;
    let quote = s.chars().next().filter(|c| matches!(c, '\'' | '"'));
    let text = match quote {
        Some('"') => serde_json::from_str::<String>(s).ok()?,
        Some('\'') => {
            let inside = s.strip_prefix('\'')?.strip_suffix('\'')?;
            if inside.replace("''", "").contains('\'') {
                return None;
            }
            inside.replace("''", "'")
        }
        _ if plain(s) || kind(s) != Kind::Text => s.into(),
        _ => return None,
    };
    if text.chars().any(char::is_control) {
        return None;
    }
    Some(Value {
        kind: if quote.is_some() { Kind::Text } else { kind(s) },
        text,
        quote,
        span: start..start + s.len(),
    })
}

// Return the first delimiter outside single/double quoted atoms.
fn split(s: &str, delimiter: char) -> Option<(&str, Option<&str>)> {
    let mut quote = None;
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match quote {
            Some('"') if c == '\\' => {
                chars.next()?;
            }
            Some('\'') if c == '\'' && chars.peek().is_some_and(|(_, ch)| *ch == '\'') => {
                chars.next();
            }
            Some(q) if c == q => quote = None,
            None if matches!(c, '\'' | '"') => quote = Some(c),
            None if c == delimiter
                && (c != '#' || i == 0 || s[..i].ends_with(char::is_whitespace)) =>
            {
                return Some((&s[..i], Some(&s[i + 1..])));
            }
            _ => (),
        }
    }
    quote.is_none().then_some((s, None))
}

fn parse(src: &str) -> Option<Vec<Field>> {
    let mut fields: Vec<Field> = vec![];
    let mut lines = src.lines();
    if lines.next() != Some("---") {
        return Some(fields);
    }
    let mut block = false;
    let mut indent = None;
    let mut keys = std::collections::BTreeSet::new();
    for (row, line) in lines.enumerate() {
        if matches!(line, "---" | "...") {
            return Some(fields);
        }
        let line = split(line, '#')?.0.trim_end();
        if line.is_empty() {
            continue;
        }
        if line.contains('\t') {
            return None;
        }
        if block && let Some(s) = line.trim_start().strip_prefix("- ") {
            let width = line.len() - line.trim_start().len();
            if *indent.get_or_insert(width) != width {
                return None;
            }
            let f = fields.last_mut()?;
            f.list = true;
            f.values.push(atom(src, s)?);
            continue;
        }
        let (key, raw) = line.split_once(':')?;
        if key.is_empty()
            || key.trim() != key
            || !key
                .chars()
                .all(|c| c.is_alphanumeric() || " _-".contains(c))
            || key.starts_with("- ")
            || !keys.insert(key.to_lowercase())
            || (!raw.is_empty() && !raw.starts_with(' '))
        {
            return None;
        }
        let s = raw.trim();
        block = s.is_empty();
        indent = None;
        let mut values = vec![];
        let flow = s.starts_with('[');
        if flow && s.strip_prefix('[')?.strip_suffix(']')?.trim().is_empty() {
            // An empty sequence is distinct from a missing scalar.
        } else if flow {
            let mut rest = s.strip_prefix('[')?.strip_suffix(']')?;
            loop {
                let (v, next) = split(rest, ',')?;
                values.push(atom(src, v)?);
                if let Some(n) = next { rest = n } else { break }
            }
        } else if !block {
            values.push(atom(src, s)?);
        }
        fields.push(Field {
            read_only: false,
            key: key.into(),
            row: row + 1,
            values,
            list: flow,
        });
    }
    None
}

pub fn fields(src: &str) -> Result<Vec<Field>> {
    parse(src).ok_or_else(|| "Сложный или неполный YAML. Откройте исходный текст".into())
}

pub fn edit(src: &str, key: &str, index: usize, input: &str) -> Result<(Range<usize>, String)> {
    let data = match fields(src) {
        Ok(fields) => fields,
        Err(error) => return leaves::edit_leaf(src, key, index, input, error),
    };
    let v = data
        .iter()
        .find(|f| f.key == key)
        .and_then(|f| f.values.get(index))
        .ok_or("Свойство не найдено")?;
    edit_value(src, v, input)
}

pub(crate) fn edit_value(src: &str, v: &Value, input: &str) -> Result<(Range<usize>, String)> {
    if input.chars().any(char::is_control) {
        return Err("Введите одну строку".into());
    }
    if input == v.text {
        return Ok((v.span.clone(), src[v.span.clone()].to_owned()));
    }
    let token = match v.quote {
        Some('\'') => format!("'{}'", input.replace('\'', "''")),
        Some(_) => serde_json::to_string(input).map_err(crate::err)?,
        None if v.kind == Kind::Text => {
            if plain(input) && kind(input) == Kind::Text && input.starts_with(char::is_alphabetic) {
                input.into()
            } else {
                serde_json::to_string(input).map_err(crate::err)?
            }
        }
        None if v.kind == kind(input) => input.into(),
        _ => {
            return Err(match v.kind {
                Kind::DateTime => "Нужны дата и время ГГГГ-ММ-ДДTчч:мм или ГГГГ-ММ-ДДTчч:мм:сс",
                Kind::Date => "Нужна дата ГГГГ-ММ-ДД",
                Kind::Boolean => "Введите true или false",
                _ => "Введите число",
            }
            .into());
        }
    };
    Ok((v.span.clone(), token))
}

pub struct Month {
    pub first: Date,
    pub offset: usize,
    pub days: u8,
}
/// Change civil time without applying a time zone or losing seconds.
pub fn step_time(value: &str, minutes: i32) -> Result<String> {
    let datetime = if value.is_empty() {
        crate::templates::now()?
    } else if kind(value) == Kind::DateTime {
        value.parse::<jiff::civil::DateTime>().map_err(crate::err)?
    } else {
        return Err("Введите дату и время в формате ГГГГ-ММ-ДДTчч:мм".into());
    };
    let next = datetime
        .checked_add(jiff::Span::new().minutes(minutes))
        .map_err(crate::err)?;
    if next.year() < 0 {
        return Err("Дата за пределами календаря".into());
    }
    let pattern = if value.len() == 19 {
        "%Y-%m-%dT%H:%M:%S"
    } else {
        "%Y-%m-%dT%H:%M"
    };
    Ok(next.strftime(pattern).to_string())
}

pub fn shift_calendar_day(value: &str, days: i32) -> Option<String> {
    let date = value.parse::<Date>().ok()?;
    if date.to_string() != value {
        return None;
    }
    let next = date.checked_add(jiff::Span::new().days(days)).ok()?;
    (next.year() >= 0).then(|| next.to_string())
}

pub fn month(value: &str, step: i32) -> Option<Month> {
    let date = value
        .parse::<Date>()
        .ok()?
        .first_of_month()
        .checked_add(jiff::Span::new().months(step))
        .ok()?;
    if !(0..=9999).contains(&date.year()) {
        return None;
    }
    Some(Month {
        first: date,
        offset: date.weekday().to_monday_zero_offset() as usize,
        days: date.days_in_month() as u8,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar_presets_cross_years_and_leap_days() {
        for (day, period, start, end) in [
            ("2024-03-01", "yesterday", "2024-02-29", "2024-02-29"),
            ("2024-12-31", "tomorrow", "2025-01-01", "2025-01-01"),
            ("2024-01-01", "lastWeek", "2023-12-25", "2023-12-31"),
            ("2024-12-29", "nextWeek", "2024-12-30", "2025-01-05"),
            ("2024-03-31", "lastMonth", "2024-02-01", "2024-02-29"),
            ("2023-01-31", "nextMonth", "2023-02-01", "2023-02-28"),
            ("2024-12-31", "nextMonth", "2025-01-01", "2025-01-31"),
        ] {
            let bounds = date_bounds(period, day.parse().unwrap()).unwrap();
            assert_eq!(
                bounds,
                (start.parse::<Date>().unwrap(), end.parse::<Date>().unwrap())
            );
        }
        assert!(date_bounds("yesterday", Date::MIN).is_none());
        assert!(date_bounds("nextMonth", Date::MAX).is_none());
    }

    #[test]
    fn lists_dates_and_escaping() {
        let mut src="---\naliases: [Карта, 'А, Б', \"#код\"]  # комментарий\ntags:\n  - город/тест\n  - 'it''s'\ndate: 2026-12-15\nactive: true\nn: -12.7\n---\n# Тело".to_string();
        let data = fields(&src).unwrap();
        assert_eq!(data.len(), 5);
        assert_eq!(data[0].values[1].text, "А, Б");
        assert_eq!(data[1].values[1].text, "it's");
        assert_eq!(data[2].values[0].kind, Kind::Date);
        assert!(edit(&src, "date", 0, "2026-02-29").is_err());
        assert!(edit(&src, "active", 0, "да").is_err());
        assert!(edit(&src, "n", 0, "NaN").is_err());
        let (r, t) = edit(&src, "aliases", 0, "007 # a: b").unwrap();
        src.replace_range(r, &t);
        assert!(src.contains("[\"007 # a: b\", 'А, Б', \"#код\"]  # комментарий"));
        let (r, t) = edit(&src, "tags", 1, "a'b").unwrap();
        src.replace_range(r, &t);
        assert!(src.contains("- 'a''b'"));
        assert_eq!(fields(&src).unwrap()[1].values[1].text, "a'b");
        let feb = month("2028-01-31", 1).unwrap();
        assert_eq!((feb.days, feb.offset), (29, 1));
        assert!(month("9999-12-31", 1).is_none());
    }
    #[test]
    fn reject_ambiguous_documents() {
        for raw in [
            "a: 1\na: 2",
            "a: |\n  text",
            "a: &x 7",
            "a: [b, [c]]",
            "a:\n  b: c",
            "a: \"open",
            "- a: 1",
            "a: {x: 1}",
        ] {
            let src = format!("---\n{raw}\n---\n");
            assert!(fields(&src).is_err(), "{raw}");
            assert!(edit(&src, "a", 0, "b").is_err());
        }
        assert!(fields("---\na: 1").is_err());
        assert!(fields("Текст\n---\na: 1\n---").unwrap().is_empty());
    }
}
