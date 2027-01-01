//! Local, inert CSS snapshots. The original source is required to resolve
//! cross-file variables when an earlier fragment is disabled or moved.
use super::{Colors, Import, MAX_BYTES, MAX_SOURCES, parse_over};
use crate::file_paths::key;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, sync::Arc};

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
struct Sheet {
    name: String,
    text: String,
    enabled: bool,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
struct Data {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    platform: String,
    base: Colors,
    sheets: Vec<Sheet>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Snippets(Arc<Data>);

impl std::fmt::Debug for Snippets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Snippets")
            .field("count", &self.0.sheets.len())
            .finish()
    }
}
impl Serialize for Snippets {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.as_ref().serialize(s)
    }
}
impl<'de> Deserialize<'de> for Snippets {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::checked(Data::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Enable,
    Disable,
    Earlier,
    Later,
    Remove,
}

const BAD: &str = "Expected up to 32 uniquely named UTF-8 CSS snippets totalling at most 512 KiB";
const STALE: &str = "Refresh CSS snippets and check the row and action";

impl Snippets {
    fn checked(data: Data) -> Result<Self, &'static str> {
        if data.sheets.is_empty()
            || data.sheets.len() > MAX_SOURCES
            || data.base.selector_count() > super::CALLOUT_LIMIT
        {
            return Err(BAD);
        }
        let mut remaining = MAX_BYTES;
        let mut seen = BTreeSet::new();
        for sheet in &data.sheets {
            let name = &sheet.name;
            if name.trim()!=name || name.len()>1024 || !name.to_ascii_lowercase().ends_with(".css")
                || name.len()<=4 || name.contains(['/', '\\',':']) || name.chars().any(|c|c.is_control() ||
                    matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{2028}'|'\u{2029}'))
                || !seen.insert(name.to_lowercase()) || sheet.text.contains('\0') {return Err(BAD);}
            remaining = remaining.checked_sub(sheet.text.len()).ok_or(BAD)?;
        }
        Ok(Self(Arc::new(data)))
    }

    pub fn add(
        current: Option<&Self>,
        base: &Colors,
        files: Vec<(String, String)>,
    ) -> Result<Self, &'static str> {
        if !(1..=MAX_SOURCES).contains(&files.len()) {
            return Err(BAD);
        }
        let mut data = current
            .map(|set| set.0.as_ref().clone())
            .unwrap_or_else(|| Data {
                platform: super::PLATFORM_CLASS.into(),
                base: base.clone(),
                sheets: Vec::new(),
            });
        let mut names = BTreeSet::new();
        for (name, text) in files {
            let identity = key(&name).into_owned();
            if !names.insert(identity.clone()) {
                return Err(BAD);
            }
            // Preserve legacy sets with canonically equivalent names on read.
            // Never guess which saved sheet to overwrite in such a set.
            let mut candidates = data
                .sheets
                .iter_mut()
                .filter(|old| key(&old.name) == identity);
            if let Some(old) = candidates.next() {
                if candidates.next().is_some() {
                    return Err("Ambiguous CSS snippet name. Remove the duplicate before updating");
                }
                old.text = text;
                old.name = name;
            } else {
                data.sheets.push(Sheet {
                    name,
                    text,
                    enabled: true,
                });
            }
        }
        Self::checked(data)
    }

    pub fn change(&self, index: usize, action: Action) -> Result<Option<Self>, &'static str> {
        let mut data = self.0.as_ref().clone();
        let enabled = data.sheets.get(index).ok_or(STALE)?.enabled;
        match action {
            Action::Enable if !enabled => data.sheets[index].enabled = true,
            Action::Disable if enabled => data.sheets[index].enabled = false,
            Action::Earlier if index > 0 => data.sheets.swap(index, index - 1),
            Action::Later if index + 1 < data.sheets.len() => data.sheets.swap(index, index + 1),
            Action::Remove => {
                data.sheets.remove(index);
            }
            _ => return Err(STALE),
        }
        if data.sheets.is_empty() {
            Ok(None)
        } else {
            Self::checked(data).map(Some)
        }
    }

    pub fn rows(&self) -> impl ExactSizeIterator<Item = (&str, bool, usize)> {
        self.0
            .sheets
            .iter()
            .map(|s| (s.name.as_str(), s.enabled, s.text.len()))
    }
    pub fn has_name(&self, name: &str) -> bool {
        let identity = key(name);
        self.0
            .sheets
            .iter()
            .any(|sheet| key(&sheet.name) == identity)
    }
    pub fn same_source(&self, other: &Self, name: &str) -> bool {
        let identity = key(name);
        let find = |set: &Self| {
            set.0
                .sheets
                .iter()
                .position(|sheet| sheet.name == name)
                .or_else(|| {
                    set.0
                        .sheets
                        .iter()
                        .position(|sheet| key(&sheet.name) == identity)
                })
        };
        match (find(self), find(other)) {
            (Some(i), Some(j)) => self.0.sheets[i].text == other.0.sheets[j].text,
            _ => false,
        }
    }
    pub(crate) fn same_sources(&self, other: &Self) -> bool {
        self.base() == other.base() && self.same_sheets(other)
    }

    pub(crate) fn needs_platform_refresh(&self) -> bool {
        self.0.platform != super::PLATFORM_CLASS
    }

    pub(crate) fn with_base(&self, base: Colors) -> Result<Self, &'static str> {
        let mut next = self.0.as_ref().clone();
        next.platform = super::PLATFORM_CLASS.into();
        next.base = base;
        Self::checked(next)
    }

    pub(crate) fn same_sheets(&self, other: &Self) -> bool {
        self.0.sheets.len() == other.0.sheets.len()
            && self.0.sheets.iter().all(|a| {
                other
                    .0
                    .sheets
                    .iter()
                    .any(|b| a.name == b.name && a.text == b.text)
            })
    }

    pub fn base(&self) -> &Colors {
        &self.0.base
    }
    pub fn revision(&self) -> String {
        blake3::hash(&serde_json::to_vec(self).expect("serializable CSS settings"))
            .to_hex()
            .to_string()
    }
    pub fn parse_enabled(&self) -> Result<Import, &'static str> {
        self.parse_layers(None)
    }

    pub(crate) fn parse_layers(&self, theme: Option<&str>) -> Result<Import, &'static str> {
        let active = self
            .0
            .sheets
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>();
        if active.is_empty() {
            Ok(Import::default())
        } else if let Some(css) = theme {
            super::parse_cascade(&active, None, Some(css))
        } else {
            parse_over(&active, Some(self.base()))
        }
    }
}
