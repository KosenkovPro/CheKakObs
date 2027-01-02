//! Vault-wide read-only property inventory. Never retain note bodies or values.
use super::{Format, Kind, nested, panel_fields, read};
use crate::{Result, Vault};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::BufReader,
    sync::Arc,
};

// Retain the safe writer's classification separately from the display
// label. The nested fallback cannot certify a lossless conversion.
type Observation = (String, &'static str, Option<Format>);

struct Header {
    stamp: crate::index::Stamp,
    read_at: std::time::Instant,
    fields: Arc<Vec<Observation>>,
}

pub struct Catalog {
    pub recovery: Option<super::PropertyRename>,
    pub recovery_states: BTreeMap<String, &'static str>,
    pub(super) root: std::path::PathBuf,
    cache: BTreeMap<Arc<str>, Header>,
    pub watch: Arc<crate::QueryWatch>,
    pub keys: Vec<CatalogKey>,
    pub skipped: usize,
    pub scanned: usize,
}
pub struct CatalogKey {
    pub name: String,
    pub folded: String,
    pub types: BTreeSet<&'static str>,
    pub files: Vec<Arc<str>>,
    formats: Vec<Option<Format>>,
    counts: [usize; 6],
}

impl CatalogKey {
    pub fn is_group(&self) -> bool {
        self.types.contains("Объект")
    }

    pub fn file_format(&self, index: usize) -> Option<Format> {
        self.formats.get(index).copied().flatten()
    }

    pub fn mismatches(&self, expected: Option<Format>) -> usize {
        expected.map_or(0, |kind| {
            self.counts.iter().sum::<usize>() - self.counts[kind as usize]
        })
    }

    pub fn file_mismatch(&self, index: usize, expected: Option<Format>) -> bool {
        self.file_format(index)
            .zip(expected)
            .is_some_and(|(actual, wanted)| actual != wanted)
    }

    /// Restrict suggestions to keys the lossless form writer can create.
    /// Empty values carry no type evidence. Never guess a mixed type.
    pub fn suggested_format(&self) -> Option<super::Format> {
        use super::Format;
        if self.name.contains('.')
            && (self.name.len() > 1024
                || self.name.matches('.').count() > 16
                || self.formats.iter().all(Option::is_none))
        {
            return None;
        }
        for part in self.name.split('.') {
            super::changes::check_name(&[], part, None).ok()?;
        }
        let mut kinds = self.types.iter().copied().filter(|kind| *kind != "Пусто");
        let kind = kinds.next();
        if kinds.next().is_some() {
            return None;
        }
        match kind {
            Some("Число") => Some(Format::Number),
            Some("Флажок") => Some(Format::Boolean),
            Some("Дата") => Some(Format::Date),
            Some("Дата и время") => Some(Format::DateTime),
            Some("Список") => Some(Format::List),
            Some("Текст") | None => Some(Format::Text),
            _ => None,
        }
    }
}

/// Distinct mapping paths, including intermediate groups shared by several leaves.
pub fn group_paths(fields: &[super::Field]) -> BTreeSet<&str> {
    fields
        .iter()
        .filter(|f| !f.read_only)
        .flat_map(|f| f.key.match_indices('.').map(move |(i, _)| &f.key[..i]))
        .collect()
}

fn kinds(text: &str) -> Option<Vec<Observation>> {
    if let Ok(fields) = panel_fields(text) {
        let mut observed = group_paths(&fields)
            .into_iter()
            .map(|name| (name.to_owned(), "Объект", None))
            .collect::<Vec<Observation>>();
        observed.extend(fields.into_iter().map(|f| {
            let kind = if f.list {
                "Список"
            } else {
                match f.values.first().map(|v| v.kind) {
                    None => "Пусто",
                    Some(Kind::Number) => "Число",
                    Some(Kind::Boolean) => "Флажок",
                    Some(Kind::Date) => "Дата",
                    Some(Kind::DateTime) => "Дата и время",
                    Some(Kind::Text) => "Текст",
                }
            };
            let format = f.format();
            (f.key, kind, format)
        }));
        return Some(observed);
    }
    Some(
        nested(text)?
            .into_iter()
            .map(|(key, v)| {
                (
                    key,
                    match v {
                        Value::Array(_) => "Список",
                        Value::Object(_) => "Объект",
                        Value::Null => "Пусто",
                        Value::Bool(_) => "Флажок",
                        Value::Number(_) => "Число",
                        Value::String(_) => "Текст",
                    },
                    None,
                )
            })
            .collect(),
    )
}

impl Vault {
    pub fn property_catalog(
        &self,
        previous: Option<&Catalog>,
        cancel: impl Fn() -> bool,
    ) -> Result<Catalog> {
        let mut keys = BTreeMap::new();
        let previous = previous.filter(|p| p.root == self.root);
        let watch = crate::QueryWatch::capture(self, &cancel).ok_or("Сбор свойств отменён")?;
        let recovery = self.pending_property_rename()?;
        let recovery_states = recovery
            .as_ref()
            .map(|plan| plan.recovery_states(self, &cancel))
            .transpose()?
            .unwrap_or_default();
        let mut catalog = Catalog {
            root: self.root.clone(),
            recovery,
            recovery_states,
            cache: Default::default(),
            watch: Arc::new(watch),
            keys: Vec::new(),
            skipped: 0,
            scanned: 0,
        };
        let mut cache_budget = 32usize * 1024 * 1024;
        let mut budget = 64usize * 1024 * 1024;
        for (index, path) in self.paths.iter().enumerate() {
            if cancel() {
                return Err("Сбор свойств отменён".into());
            }
            let read = || {
                let file = File::open(self.checked(path).ok()?).ok()?;
                let bytes = read::header(&mut BufReader::new(file), 1_048_576).ok()?;
                let text = std::str::from_utf8(&bytes)
                    .ok()?
                    .trim_start_matches('\u{feff}');
                kinds(text)
            };
            let stamp = catalog.watch.stamp_at(index);
            let reuse = previous
                .and_then(|p| p.cache.get(path.as_str()))
                .filter(|old| {
                    Some(old.stamp) == stamp && old.read_at.elapsed() < crate::index::LIFETIME
                });
            let (fields, read_at) = if let Some(old) = reuse {
                (old.fields.clone(), old.read_at)
            } else {
                let read_at = std::time::Instant::now();
                let Some(fields) = read() else {
                    catalog.skipped += 1;
                    continue;
                };
                (Arc::new(fields), read_at)
            };
            catalog.scanned += 1;
            let path: Arc<str> = Arc::from(path.as_str());
            if let Some(stamp) = stamp {
                let cost = path.len()
                    + 160
                    + fields
                        .iter()
                        .map(|(name, _, _)| name.len() + 56)
                        .sum::<usize>();
                if cost <= cache_budget {
                    cache_budget -= cost;
                    catalog.cache.insert(
                        path.clone(),
                        Header {
                            stamp,
                            read_at,
                            fields: fields.clone(),
                        },
                    );
                }
            }
            if fields.is_empty() {
                continue;
            }
            budget = budget.saturating_sub(path.len() + 32);
            for (name, kind, format) in fields.iter() {
                let folded = name.to_lowercase();
                let entry = keys.entry(folded.clone()).or_insert_with(|| {
                    budget = budget.saturating_sub(400 + name.len() + 2 * folded.len());
                    CatalogKey {
                        name: name.clone(),
                        folded,
                        types: Default::default(),
                        files: vec![],
                        formats: vec![],
                        counts: [0; 6],
                    }
                });
                budget = budget
                    .checked_sub(36)
                    .ok_or("Слишком большой список свойств")?;
                entry.types.insert(*kind);
                entry.files.push(path.clone());
                entry.formats.push(*format);
                if let Some(kind) = format {
                    entry.counts[*kind as usize] += 1;
                }
            }
        }
        catalog.keys = keys.into_values().collect();
        Ok(catalog)
    }
}

/// Fall back to a read-only projection when no lossless field edit is available.
pub fn preview_fields(text: &str) -> Result<Vec<super::Field>> {
    let error = match super::panel_fields(text) {
        Ok(fields) => return Ok(fields),
        Err(error) => error,
    };
    let Some(entries) = super::located_fields(text).filter(|v| !v.is_empty()) else {
        return Err(error);
    };
    let mut row = 0;
    let mut offset = 0;
    let mut out = Vec::new();
    for field in entries {
        let (key, span, value) = (field.name, field.anchor, field.value);
        row += text[offset..span.start]
            .bytes()
            .filter(|&b| b == b'\n')
            .count();
        offset = span.start;
        let list = value.is_array();
        let items = match value {
            Value::Array(values) => values,
            Value::Null => vec![],
            other => vec![other],
        };
        let values = items
            .into_iter()
            .map(|value| {
                let text = match value {
                    Value::String(s) => s,
                    other => other.to_string(),
                };
                super::Value {
                    text,
                    kind: Kind::Text,
                    span: span.clone(),
                    quote: None,
                }
            })
            .collect();
        out.push(super::Field {
            key,
            row,
            list,
            values,
            read_only: true,
        });
    }
    Ok(out)
}

#[test]
fn catalog_lists_nested_leaves_and_preserves_groups() {
    // The YAML reader treats unquoted y as true. A disagreement with
    // the lossless form parser must leave the entire mapping read-only.
    let ambiguous = kinds("---\na: {b: 1, c: [x, y]}\nstatus: 'active'\n---\n").unwrap();
    assert!(ambiguous.iter().all(|(_, _, format)| format.is_none()));
    let labels = kinds("---\na: {b: 1, c: [x, 'y']}\nstatus: 'active'\n---\n").unwrap();
    assert!(labels.contains(&("a".into(), "Объект", None)));
    assert!(labels.contains(&("a.b".into(), "Число", Some(Format::Number))));
    assert!(labels.contains(&("a.c".into(), "Список", Some(Format::List))));
    assert_eq!(labels.len(), 4);
    let labels = kinds("---\na: {b: {c: 1, d: 2}}\n---\n").unwrap();
    assert!(labels.contains(&("a.b".into(), "Объект", None)));
    assert_eq!(labels.len(), 4);
}
