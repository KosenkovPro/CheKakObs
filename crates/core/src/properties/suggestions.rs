//! Temporary, per-form value suggestions. Never persist property values.
use super::{Catalog, Kind, panel_fields, read};
use crate::{Exclusions, Vault};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::BufReader,
};

#[derive(Default)]
pub struct ValueSuggestions {
    values: BTreeMap<String, (usize, bool)>,
    pub skipped: usize,
    pub truncated: bool,
}

impl super::Field {
    pub fn suggests_values(&self, action: super::Action) -> bool {
        if self.read_only || crate::tags::tag_key(&self.key) {
            return false;
        }
        match action {
            super::Action::Value(i) => self.values.get(i).is_some_and(|v| v.kind == Kind::Text),
            super::Action::Append => self.list,
            _ => false,
        }
    }
}

impl Catalog {
    pub fn value_suggestions(
        &self,
        v: &Vault,
        from: &str,
        key: &str,
        snapshot: &str,
        excluded: &Exclusions,
        cancelled: impl Fn() -> bool,
    ) -> Option<ValueSuggestions> {
        if self.root != v.root || cancelled() {
            return None;
        }
        let folded = key.to_lowercase();
        let mut result = ValueSuggestions::default();
        let Ok(at) = self.keys.binary_search_by(|k| k.folded.cmp(&folded)) else {
            return Some(result);
        };
        if self.keys[at].is_group() {
            return Some(result);
        }
        let existing = panel_fields(snapshot)
            .ok()?
            .into_iter()
            .filter(|f| f.key.to_lowercase() == folded)
            .flat_map(|f| f.values)
            .map(|v| v.text.to_lowercase())
            .collect::<BTreeSet<_>>();
        let mut budget = 16usize * 1024 * 1024;
        for path in &self.keys[at].files {
            if cancelled() {
                return None;
            }
            if path.as_ref() == from {
                continue;
            }
            let load = || {
                let file = File::open(v.checked(path).ok()?).ok()?;
                let header = read::header(&mut BufReader::new(file), 1_048_576).ok()?;
                let text = std::str::from_utf8(&header)
                    .ok()?
                    .trim_start_matches('\u{feff}');
                panel_fields(text)
                    .ok()?
                    .into_iter()
                    .find(|f| f.key.to_lowercase() == folded)
            };
            let Some(field) = load() else {
                result.skipped += 1;
                continue;
            };
            let hidden = excluded.matches(path);
            let mut seen = BTreeSet::new();
            for value in field.values {
                let text = &value.text;
                if value.kind != Kind::Text
                    || value.link_text().is_some()
                    || text.trim().is_empty()
                    || text.len() > 32000
                    || text.chars().any(|c| {
                        c.is_control()
                            || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                    })
                    || existing.contains(&text.to_lowercase())
                    || !seen.insert(text.clone())
                {
                    continue;
                }
                if !result.values.contains_key(text) {
                    let Some(left) = budget.checked_sub(text.len() + 96) else {
                        result.truncated = true;
                        continue;
                    };
                    budget = left;
                }
                let row = result.values.entry(value.text).or_insert((0, hidden));
                row.0 += 1;
                row.1 &= hidden;
            }
        }
        Some(result)
    }
}

impl ValueSuggestions {
    pub fn matches(
        &self,
        query: &str,
        omitted: &BTreeSet<String>,
        cancelled: impl Fn() -> bool,
    ) -> Vec<(String, usize, bool)> {
        let needle = query.trim().to_lowercase();
        let mut best = Vec::new();
        for (text, &(count, hidden)) in &self.values {
            if cancelled() {
                return Vec::new();
            }
            let lower = text.to_lowercase();
            if text == query || omitted.contains(&lower) || !lower.contains(&needle) {
                continue;
            }
            let item = (
                hidden,
                !lower.starts_with(&needle),
                Reverse(count),
                lower,
                text,
            );
            let pos = best.partition_point(|x| x < &item);
            if pos < 6 {
                best.insert(pos, item);
                best.truncate(6);
            }
        }
        best.into_iter()
            .map(|(hidden, _, Reverse(count), _, text)| (text.clone(), count, hidden))
            .collect()
    }
}
