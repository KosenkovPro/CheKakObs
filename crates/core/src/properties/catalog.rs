//! Vault-wide read-only property inventory. Never retain note bodies or values.
use super::{Kind, fields, nested, read};
use crate::{Result, Vault};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::BufReader,
    sync::Arc,
};

struct Header {
    stamp: crate::index::Stamp,
    read_at: std::time::Instant,
    fields: Arc<Vec<(String, &'static str)>>,
}

pub struct Catalog {
    pub recovery: Option<super::PropertyRename>,
    root: std::path::PathBuf,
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
}

fn kinds(text: &str) -> Option<Vec<(String, &'static str)>> {
    if let Ok(fields) = fields(text) {
        return Some(
            fields
                .into_iter()
                .map(|f| {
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
                    (f.key, kind)
                })
                .collect(),
        );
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
        let mut catalog = Catalog {
            root: self.root.clone(),
            recovery: self.pending_property_rename()?,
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
                        .map(|(name, _)| name.len() + 48)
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
            for (name, kind) in fields.iter() {
                let folded = name.to_lowercase();
                let entry = keys.entry(folded.clone()).or_insert_with(|| {
                    budget = budget.saturating_sub(320 + name.len() + 2 * folded.len());
                    CatalogKey {
                        name: name.clone(),
                        folded,
                        types: Default::default(),
                        files: vec![],
                    }
                });
                budget = budget
                    .checked_sub(32)
                    .ok_or("Слишком большой список свойств")?;
                entry.types.insert(*kind);
                entry.files.push(path.clone());
            }
        }
        catalog.keys = keys.into_values().collect();
        Ok(catalog)
    }
}

/// A read-only view for the property rails. All edits still reparse the
/// original document with fields(), which accepts only lossless operations.
pub fn preview_fields(text: &str) -> Result<Vec<super::Field>> {
    let error = match fields(text) {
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
