//! Decode a user-supplied hotkeys.json document. Never access a vault config directory.
use serde::{
    Deserialize, Deserializer,
    de::{Error, MapAccess, Visitor},
};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shortcut {
    pub key: String,
    pub modifiers: Vec<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum KeyItem {
    Valid(Shortcut),
    Invalid(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum Entry {
    // Preserve positions even if one object has unknown fields or bad types.
    // An invalid item must never turn a list into a request to unbind.
    Keys(Vec<KeyItem>),
    Unsupported(serde::de::IgnoredAny),
}

pub type Shortcuts = UniqueEntries<Entry>;
pub struct UniqueEntries<T>(pub BTreeMap<String, T>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for UniqueEntries<T> {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        struct Commands<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Commands<T> {
            type Value = UniqueEntries<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("settings map")
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<UniqueEntries<T>, A::Error> {
                let mut entries = BTreeMap::new();
                while let Some((id, entry)) = map.next_entry::<String, T>()? {
                    if entries.len() >= 512
                        || id.is_empty()
                        || id.len() > 256
                        || id.chars().any(|c| {
                            c.is_control()
                                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                        })
                        || entries.insert(id, entry).is_some()
                    {
                        return Err(A::Error::custom("invalid or duplicate key"));
                    }
                }
                Ok(UniqueEntries(entries))
            }
        }
        de.deserialize_map(Commands(std::marker::PhantomData))
    }
}

pub fn parse(input: &str) -> Result<Shortcuts, &'static str> {
    if input.len() > 65536 {
        return Err("Hotkey document exceeds 64 KiB");
    }
    serde_json::from_str(input.trim_start_matches('\u{feff}'))
        .map_err(|_| "Expected hotkeys.json with up to 512 unique command IDs")
}
