//! Decode supplied settings only. Do not locate or open plugin configuration files.
use crate::{DateLocale, Journal, Vault, shortcut_import::UniqueEntries};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Section {
    Daily,
    Templates,
    Unique,
    Random,
    Composer,
}

pub struct Draft {
    pub journal: Journal,
    pub ignored: usize,
    pub supplied: usize,
}

impl Section {
    pub fn format_presets(self, field: &str) -> &'static [&'static str] {
        match (self, field) {
            (Self::Daily, "format") => &[
                "YYYY-MM-DD",
                "YYYY/MM/YYYY-MM-DD",
                "D MMMM YYYY",
                "GGGG-[W]WW-E",
                "gggg-[w]ww-e",
                "gggg/[w]ww/YYYY-MM-DD",
            ],
            (Self::Templates, "dateFormat") => &[
                "YYYY-MM-DD",
                "DD.MM.YYYY",
                "dddd, D MMMM YYYY",
                "LL",
                "gggg-[w]ww-e",
            ],
            (Self::Templates, "timeFormat") => &["HH:mm", "HH:mm:ss", "h:mm A", "LT"],
            (Self::Unique, "format") => &[
                "YYYYMMDDHHmm",
                "YYYYMMDD-HHmmss",
                "YYYY/MM/DD-HHmmss-SSS",
                "gggg/[w]ww/e-HHmmss",
            ],
            _ => &[],
        }
    }

    pub fn snapshot(self, j: &Journal) -> Value {
        match self {
            Self::Daily => {
                json!({"autorun":j.autorun,"folder":j.folder,"format":j.format,"template":j.template,"locale":j.daily_locale})
            }
            Self::Templates => {
                json!({"folder":j.library,"dateFormat":j.date,"timeFormat":j.time,"locale":j.template_locale})
            }
            Self::Unique => {
                json!({"folder":j.unique_folder,"format":j.unique_format,"template":j.unique_template,"locale":j.unique_locale})
            }
            Self::Random => json!({"excluded":j.excluded}),
            Self::Composer => json!({"template":j.composer_template}),
        }
    }

    pub fn draft(self, j: &Journal, source: &str) -> Result<Draft, &'static str> {
        if source.len() > 65536 {
            return Err("Settings exceed 64 KiB");
        }
        let UniqueEntries(mut input) =
            serde_json::from_str::<UniqueEntries<Value>>(source.trim_start_matches('\u{feff}'))
                .map_err(|_| "Expected a JSON object with up to 512 unique fields")?;
        let mut next = j.clone();
        let initial = input.len();
        for key in self.snapshot(j).as_object().unwrap().keys() {
            let Some(v) = input.remove(key) else { continue };
            if key == "autorun" {
                next.autorun = v.as_bool().ok_or("Expected boolean autorun")?;
                continue;
            }
            let text = v.as_str().ok_or("Settings must be strings")?;
            if text.len()>4096 || text.trim()!=text || text.chars().any(|c|c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{2028}'|'\u{2029}')){
                return Err("Invalid or oversized setting");
            }
            // The import is a patch. An absent format keeps the user's value,
            // while an explicitly empty one restores the section default.
            let value = match key.as_str() {
                "format" if text.is_empty() && self == Self::Daily => Journal::default().format,
                "format" if text.is_empty() && self == Self::Unique => {
                    Journal::default().unique_format
                }
                "dateFormat" if text.is_empty() => Journal::default().date,
                "timeFormat" if text.is_empty() => Journal::default().time,
                "template" if !text.is_empty() && !text.to_ascii_lowercase().ends_with(".md") => {
                    format!("{text}.md")
                }
                "locale" => {
                    let locale = match text {
                        "en" => DateLocale::En,
                        "ru" => DateLocale::Ru,
                        _ => return Err("Expected en or ru"),
                    };
                    match self {
                        Self::Daily => next.daily_locale = locale,
                        Self::Templates => next.template_locale = locale,
                        Self::Unique => next.unique_locale = locale,
                        _ => return Err("Invalid locale section"),
                    }
                    continue;
                }
                _ => text.to_owned(),
            };
            let target = match (self, key.as_str()) {
                (Self::Daily, "format") => &mut next.format,
                (Self::Daily, "folder") => &mut next.folder,
                (Self::Daily, "template") => &mut next.template,
                (Self::Templates, "folder") => &mut next.library,
                (Self::Templates, "dateFormat") => &mut next.date,
                (Self::Templates, "timeFormat") => &mut next.time,
                (Self::Unique, "format") => &mut next.unique_format,
                (Self::Unique, "folder") => &mut next.unique_folder,
                (Self::Unique, "template") => &mut next.unique_template,
                (Self::Random, "excluded") => &mut next.excluded,
                (Self::Composer, "template") => &mut next.composer_template,
                _ => return Err("Unknown field"),
            };
            *target = value;
        }
        Ok(Draft {
            journal: next,
            ignored: input.len(),
            supplied: initial - input.len(),
        })
    }

    pub fn validate(self, v: &Vault, old: &Journal, j: &Journal) -> crate::Result<()> {
        // A missing template must never trap the user in automatic creation.
        if self == Self::Daily && old.autorun && !j.autorun {
            let mut disabled = old.clone();
            disabled.autorun = false;
            if &disabled == j {
                return Ok(());
            }
        }
        match self {
            Self::Daily => v.validate_daily_settings(j)?,
            Self::Templates => v.validate_template_settings(j)?,
            Self::Unique => v.validate_unique(j)?,
            Self::Random => {
                j.exclusion_count()?;
            }
            Self::Composer => {
                if !j.composer_template.is_empty() {
                    v.read(&j.composer_template)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_distinguishes_empty_formats_from_absent_fields() {
        let saved = Journal {
            format: "D-M-YYYY".into(),
            unique_format: "YYMMDDHHmmss".into(),
            date: "LL".into(),
            time: "LTS".into(),
            ..Journal::default()
        };
        let defaults = Journal::default();
        let patch = Section::Templates
            .draft(&saved, r#"{"dateFormat":"","future":2}"#)
            .unwrap();
        assert_eq!((patch.supplied, patch.ignored), (1, 1));
        assert_eq!(patch.journal.date, defaults.date);
        assert_eq!(patch.journal.time, saved.time);
        assert_eq!(
            Section::Templates
                .draft(&saved, r#"{"timeFormat":""}"#)
                .unwrap()
                .journal
                .time,
            defaults.time
        );
        assert_eq!(
            Section::Daily
                .draft(&saved, r#"{"format":""}"#)
                .unwrap()
                .journal
                .format,
            defaults.format
        );
        assert_eq!(
            Section::Unique
                .draft(&saved, r#"{"format":""}"#)
                .unwrap()
                .journal
                .unique_format,
            defaults.unique_format
        );
        assert!(Section::Daily.draft(&saved, r#"{"format":" "}"#).is_err());
    }
}
