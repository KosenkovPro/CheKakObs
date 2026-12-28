//! Import user-supplied property preferences without touching the configuration directory.
use super::{Format, changes};
use crate::{Workspace, shortcut_import::UniqueEntries};
use std::collections::BTreeSet;

#[derive(serde::Deserialize)]
struct Document {
    types: UniqueEntries<serde_json::Value>,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    pub before: Option<Format>,
    pub after: Option<Format>,
    pub selected: bool,
    configured: Option<(String, Format)>,
}
impl Item {
    pub fn selectable(&self) -> bool {
        self.after.is_some() && self.before != self.after
    }
}

#[derive(Clone, Debug)]
pub struct Preview(pub Vec<Item>);

impl Preview {
    pub fn parse(w: &Workspace, source: &str) -> Result<Self, &'static str> {
        if source.len() > 65536 {
            return Err("types.json exceeds 64 KiB");
        }
        let doc: Document = serde_json::from_str(source.trim_start_matches('\u{feff}'))
            .map_err(|_| "Expected types.json with up to 512 unique names")?;
        let mut seen = BTreeSet::new();
        let mut rows = Vec::new();
        for (name, value) in doc.types.0 {
            let key = name.to_lowercase();
            if !seen.insert(key.clone()) {
                return Err("Duplicate property name ignoring case");
            }
            let before = w.new_property_type(&name);
            let after = if changes::check_name(&[], &name, None).is_err() {
                None
            } else {
                match value.as_str() {
                    Some("text") => Some(Format::Text),
                    Some("number") => Some(Format::Number),
                    Some("multitext") => Some(Format::List),
                    Some("aliases") if key == "aliases" => Some(Format::List),
                    Some("tags") if key == "tags" => Some(Format::List),
                    Some("checkbox") => Some(Format::Boolean),
                    Some("date") => Some(Format::Date),
                    Some("datetime") => Some(Format::DateTime),
                    _ => None,
                }
            };
            rows.push(Item {
                configured: w.property_types.get(&key).cloned(),
                name,
                before,
                after,
                selected: after.is_some() && before != after,
            });
        }
        Ok(Self(rows))
    }
    pub fn count(&self) -> usize {
        self.0.iter().filter(|r| r.selected).count()
    }
    pub fn apply(&self, w: &mut Workspace) -> Result<(), &'static str> {
        if self.count() == 0
            || self.0.iter().any(|r| {
                w.property_types.get(&r.name.to_lowercase()) != r.configured.as_ref()
                    || r.selected && !r.selectable()
            })
        {
            return Err("Review selection again");
        }
        for r in &self.0 {
            if r.selected
                && let Some(kind) = r.after
            {
                let key = r.name.to_lowercase();
                let name = r
                    .configured
                    .as_ref()
                    .map(|(name, _)| name)
                    .unwrap_or(&r.name);
                w.property_types.insert(key, (name.clone(), kind));
            }
        }
        Ok(())
    }
}
