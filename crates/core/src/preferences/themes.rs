//! Named, inert theme palettes. Snippets remain an independent layer.
use super::{Appearance, Deserialize, Result, Serialize};
use crate::theme_colors::{CALLOUT_LIMIT, Colors, Import, PLATFORM_CLASS};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Theme {
    version: String,
    colors: Colors,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    platform: String,
}

// Preview fingerprints include source-only edits without exposing raw CSS in
// diagnostics or allocating a debug-escaped copy of the complete catalog.
impl std::fmt::Debug for Theme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Theme")
            .field("version", &self.version)
            .field("colors", &self.colors)
            .field("platform", &self.platform)
            .field("source_hash", &blake3::hash(self.source.as_bytes()))
            .finish()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Catalog {
    active: String,
    items: BTreeMap<String, Theme>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThemeCatalog(Arc<Catalog>);

impl Serialize for ThemeCatalog {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.0.as_ref().serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for ThemeCatalog {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(Self(Arc::new(Catalog::deserialize(d)?)))
    }
}

fn valid(value: &str) -> bool {
    value.len() <= 128 && value.trim() == value && !value.chars().any(|c| {
        c.is_control()
            || matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{2028}'|'\u{2029}')
    })
}

impl ThemeCatalog {
    pub fn is_empty(&self) -> bool {
        self.0.items.is_empty() && self.0.active.is_empty()
    }

    pub fn entries(&self) -> impl ExactSizeIterator<Item = (&str, &str)> {
        self.0
            .items
            .iter()
            .map(|(name, t)| (name.as_str(), t.version.as_str()))
    }

    pub fn active(&self) -> &str {
        &self.0.active
    }

    pub fn colors(&self, name: &str) -> Option<&Colors> {
        self.0.items.get(name).map(|t| &t.colors)
    }

    pub fn source_bytes(&self, name: &str) -> usize {
        self.0.items.get(name).map_or(0, |t| t.source.len())
    }

    pub fn resolve_snippets(
        &self,
        set: &crate::theme_colors::snippets::Snippets,
    ) -> std::result::Result<Import, &'static str> {
        self.resolve_for(self.active(), set)
    }

    fn resolve_for(
        &self,
        name: &str,
        set: &crate::theme_colors::snippets::Snippets,
    ) -> std::result::Result<Import, &'static str> {
        let theme = self.0.items.get(name);
        if theme.is_some_and(|t| &t.colors != set.base()) {
            return Err("Refresh the active theme before updating snippets");
        }
        let source = theme.map(|t| t.source.as_str()).filter(|s| !s.is_empty());
        let mut report = set.parse_layers(source)?;
        // Overlay only legacy palettes. A new cascade can invalidate a base
        // property, so restoring the previous computed value would be wrong.
        if source.is_none() || !set.rows().any(|(_, enabled, _)| enabled) {
            report.colors = set.base().clone().overlay(report.colors);
        }
        Ok(report)
    }

    pub fn version(&self, name: &str) -> Option<&str> {
        self.0.items.get(name).map(|t| t.version.as_str())
    }

    /// Includes version-only replacements and automatic backups.
    pub fn changed_names<'a>(&'a self, next: &'a Self) -> impl Iterator<Item = &'a str> {
        self.0
            .items
            .iter()
            .filter(move |(key, item)| next.0.items.get(*key) != Some(*item))
            .map(|(key, _)| key.as_str())
            .chain(
                next.0
                    .items
                    .keys()
                    .filter(move |key| !self.0.items.contains_key(*key))
                    .map(String::as_str),
            )
    }

    pub fn clear_selection(&mut self) {
        if !self.active().is_empty() {
            Arc::make_mut(&mut self.0).active.clear();
        }
    }
}

impl Appearance {
    pub fn theme_base(&self) -> &Colors {
        self.css_snippets
            .as_ref()
            .map_or(&self.theme_colors, |set| set.base())
    }

    pub(super) fn validate_themes(&self) -> Result<()> {
        let catalog = &self.themes.0;
        if catalog.items.len() > 64
            || catalog.items.iter().any(|(name, t)| {
                name.is_empty()
                    || !valid(name)
                    || !valid(&t.version)
                    || t.source.len() > crate::theme_colors::MAX_BYTES
                    || t.source.contains('\0')
                    || (t.colors.is_empty() && t.source.is_empty())
                    || t.colors.selector_count() > CALLOUT_LIMIT
            })
            || (!catalog.active.is_empty()
                && self.themes.colors(&catalog.active) != Some(self.theme_base()))
        {
            return Err("Проверьте каталог тем оформления".into());
        }
        Ok(())
    }

    // A profile may have been copied from another desktop OS. Keep the
    // original sources, never resolve a path or write settings during load.
    pub(super) fn for_current_platform(mut self) -> Result<Self> {
        self.validate_fonts()?;
        let stale = |t: &Theme| !t.source.is_empty() && t.platform != PLATFORM_CLASS;
        let active = self.themes.active().to_owned();
        let refresh = self.themes.0.items.get(&active).is_some_and(stale)
            || self
                .css_snippets
                .as_ref()
                .is_some_and(|s| s.needs_platform_refresh());
        if self.themes.0.items.values().any(stale) {
            for theme in Arc::make_mut(&mut self.themes.0).items.values_mut() {
                if stale(theme) {
                    // A platform-specific sheet may have no declarations on
                    // this host. Keep it installed for the return trip.
                    theme.colors = crate::theme_colors::parse(&theme.source)?.colors;
                    theme.platform = PLATFORM_CLASS.into();
                }
            }
        }
        if refresh {
            if active.is_empty() {
                // A custom palette need not be a catalog entry.
                if let Some(set) = &self.css_snippets {
                    let updated = set.with_base(set.base().clone())?;
                    self.theme_colors = self.themes.resolve_snippets(&updated)?.colors;
                    self.css_snippets = Some(updated);
                }
            } else {
                self.set_base(&active)?;
            }
        }
        if self.theme_colors.selector_count() > CALLOUT_LIMIT {
            return Err("Слишком много селекторов выносок".into());
        }
        self.validate_themes()?;
        Ok(self)
    }

    fn set_base(&mut self, name: &str) -> Result<Import> {
        let base = if name.is_empty() {
            Colors::default()
        } else {
            self.themes
                .colors(name)
                .ok_or("Тема не установлена")?
                .clone()
        };
        let snippets = self
            .css_snippets
            .as_ref()
            .map(|s| s.with_base(base.clone()))
            .transpose()?;
        let mut report = snippets
            .as_ref()
            .map(|set| self.themes.resolve_for(name, set))
            .transpose()?
            .unwrap_or_else(|| Import {
                colors: base,
                ..Default::default()
            });
        let colors = std::mem::take(&mut report.colors);
        if colors.selector_count() > CALLOUT_LIMIT {
            return Err("Слишком много селекторов выносок".into());
        }
        self.theme_colors = colors;
        self.css_snippets = snippets;
        Arc::make_mut(&mut self.themes.0).active = name.into();
        Ok(report)
    }

    fn checked_theme(self) -> Result<Self> {
        self.validate_themes()?;
        if serde_json::to_vec_pretty(&self).map_err(crate::err)?.len() > super::APPEARANCE_LIMIT {
            return Err("Профиль тем превышает 8 МиБ".into());
        }
        Ok(self)
    }

    pub fn with_theme(&self, name: &str) -> Result<Self> {
        self.preview_theme(name).map(|(next, _)| next)
    }

    pub fn preview_theme(&self, name: &str) -> Result<(Self, Import)> {
        if !name.is_empty() && self.themes.colors(name).is_none() {
            return Err("Тема не установлена".into());
        }
        let mut next = self.clone();
        let base = self.theme_base();
        if self.themes.active().is_empty()
            && !base.is_empty()
            && !self.themes.0.items.values().any(|t| &t.colors == base)
        {
            let backup = (1..=65)
                .map(|n| format!("Custom {n}"))
                .find(|key| self.themes.colors(key).is_none())
                .ok_or("Каталог тем заполнен")?;
            Arc::make_mut(&mut next.themes.0).items.insert(
                backup,
                Theme {
                    version: String::new(),
                    colors: base.clone(),
                    source: String::new(),
                    platform: String::new(),
                },
            );
        }
        let report = next.set_base(name)?;
        Ok((next.checked_theme()?, report))
    }

    pub fn preview_theme_install(
        &self,
        name: &str,
        version: &str,
        colors: Colors,
        enable: bool,
    ) -> Result<(Self, Import)> {
        self.install_palette(name, version, colors, "", enable)
    }

    pub fn preview_theme_css(
        &self,
        name: &str,
        version: Option<&str>,
        source: &str,
        enable: bool,
    ) -> Result<(Self, Import)> {
        let mut parsed = crate::theme_colors::parse(source)?;
        let version = version
            .or_else(|| {
                self.themes
                    .0
                    .items
                    .get(name)
                    .filter(|t| {
                        t.colors == parsed.colors && (t.source.is_empty() || t.source == source)
                    })
                    .map(|t| t.version.as_str())
            })
            .unwrap_or_default();
        let (next, combined) = self.install_palette(
            name,
            version,
            std::mem::take(&mut parsed.colors),
            source,
            enable,
        )?;
        if next.themes.active() == name
            && next
                .css_snippets
                .as_ref()
                .is_some_and(|s| s.rows().any(|(_, enabled, _)| enabled))
        {
            Ok((next, combined))
        } else {
            Ok((next, parsed))
        }
    }

    fn install_palette(
        &self,
        name: &str,
        version: &str,
        colors: Colors,
        source: &str,
        enable: bool,
    ) -> Result<(Self, Import)> {
        if name.is_empty() || !valid(name) || !valid(version) || colors.is_empty() {
            return Err("Проверьте имя, версию и поддерживаемые стили темы".into());
        }
        let mut next = self.clone();
        Arc::make_mut(&mut next.themes.0).items.insert(
            name.into(),
            Theme {
                version: version.into(),
                colors,
                source: source.into(),
                platform: if source.is_empty() {
                    String::new()
                } else {
                    PLATFORM_CLASS.into()
                },
            },
        );
        if enable || name == self.themes.active() {
            next.preview_theme(name)
        } else {
            Ok((next.checked_theme()?, Import::default()))
        }
    }

    pub fn preview_theme_removal(&self, name: &str) -> Result<(Self, Import)> {
        let mut next = self.clone();
        Arc::make_mut(&mut next.themes.0)
            .items
            .remove(name)
            .ok_or("Тема не установлена")?;
        let report = if name == self.themes.active() {
            next.set_base("")?
        } else {
            Import::default()
        };
        Ok((next.checked_theme()?, report))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme_colors::{parse, snippets::Snippets};

    #[test]
    fn copied_profile_recomputes_catalog_and_snippets_without_changing_sources() {
        let local = PLATFORM_CLASS;
        let other = if local == "is-win" {
            "is-linux"
        } else {
            "is-win"
        };
        let css = format!(
            "body {{ --ink: #123456; --text-normal: var(--ink); }}
            .{local} {{ --ink: #abcdef; }}"
        );
        let (mut current, _) = Appearance::default()
            .preview_theme_css("Day", Some("1"), &css, true)
            .unwrap();
        let stale = parse("body { --text-normal: #123456; }").unwrap().colors;
        let theme = Arc::make_mut(&mut current.themes.0)
            .items
            .get_mut("Day")
            .unwrap();
        theme.colors = stale.clone();
        theme.platform = other.into();
        let set = Snippets::add(
            None,
            &stale,
            vec![(
                "platform.css".into(),
                format!(".{local} {{ --text-muted: var(--ink); }}"),
            )],
        )
        .unwrap();
        current.css_snippets = Some(set);
        current.theme_colors = stale;
        let local_profile = current.clone().for_current_platform().unwrap();
        assert_eq!(
            local_profile.theme_base().get(false, "--text-normal"),
            Some(0xabcdefff)
        );
        assert_eq!(
            local_profile.theme_colors.get(true, "--text-muted"),
            Some(0xabcdefff)
        );
        assert_eq!(local_profile.themes.0.items["Day"].source, css);
        assert_eq!(local_profile.themes.0.items["Day"].platform, local);
        assert_eq!(
            local_profile.clone().for_current_platform().unwrap(),
            local_profile
        );
        assert_eq!(current.themes.0.items["Day"].platform, other);
    }

    #[test]
    fn copied_snippets_keep_an_unnamed_palette() {
        let base = parse("body { --text-normal: #123456; }").unwrap().colors;
        let set = Snippets::add(
            None,
            &base,
            vec![(
                "local.css".into(),
                format!(".{PLATFORM_CLASS} {{ --text-muted: var(--text-normal); }}"),
            )],
        )
        .unwrap();
        let mut data = serde_json::to_value(&set).unwrap();
        data.as_object_mut().unwrap().remove("platform");
        let a = Appearance {
            theme_colors: base.clone(),
            css_snippets: Some(serde_json::from_value(data).unwrap()),
            ..Default::default()
        }
        .for_current_platform()
        .unwrap();
        assert_eq!(a.theme_base(), &base);
        assert_eq!(a.theme_colors.get(true, "--text-muted"), Some(0x123456ff));
        assert!(a.themes.is_empty());
    }

    #[test]
    fn catalog_sources_recompute_dependencies_and_keep_priority_after_reload() {
        let css =
            "body { --ink: #123456; --text-normal: var(--ink); --text-muted: #abcdef !important; }
                   .theme-dark { --ink: #222222; }";
        let (mut current, _) = Appearance::default()
            .preview_theme_css("Ink", Some("1"), css, true)
            .unwrap();
        current.css_snippets = Some(Snippets::add(None, current.theme_base(),
            vec![("accent.css".into(), "body { --ink: #334455; --text-muted: #000000; } .theme-dark { --text-normal: var(--ink); --ink: #556677; }".into())]).unwrap());
        let reload: Appearance =
            serde_json::from_slice(&serde_json::to_vec(&current).unwrap()).unwrap();
        let (next, report) = reload.preview_theme("Ink").unwrap();
        assert!(report.issues.is_empty());
        assert_eq!(
            next.theme_colors.get(true, "--text-normal"),
            Some(0x334455ff)
        );
        assert_eq!(
            next.theme_colors.get(false, "--text-normal"),
            Some(0x556677ff)
        );
        assert_eq!(
            next.theme_colors.get(true, "--text-muted"),
            Some(0xabcdefff)
        );
        let off = next
            .css_snippets
            .as_ref()
            .unwrap()
            .change(0, crate::theme_colors::snippets::Action::Disable)
            .unwrap()
            .unwrap();
        assert_eq!(
            &next.themes.resolve_snippets(&off).unwrap().colors,
            next.theme_base()
        );
        assert!(!next.theme_colors.to_css().contains("--ink"));
    }

    #[test]
    fn removal_reports_unresolved_snippet_variables() {
        let colors = parse("body { --text-normal: #123456; }").unwrap().colors;
        let (mut current, _) = Appearance::default()
            .preview_theme_install("Day", "1", colors, true)
            .unwrap();
        current.css_snippets = Some(
            Snippets::add(
                None,
                current.theme_base(),
                vec![(
                    "link.css".into(),
                    "body { --text-muted: var(--text-normal); }".into(),
                )],
            )
            .unwrap(),
        );
        let (enabled, initial) = current.preview_theme("Day").unwrap();
        assert!(initial.issues.is_empty());
        assert_eq!(
            enabled.theme_colors.get(true, "--text-muted"),
            Some(0x123456ff)
        );
        let (removed, report) = enabled.preview_theme_removal("Day").unwrap();
        assert!(removed.css_snippets.is_some());
        assert_eq!(removed.theme_colors.get(true, "--text-muted"), None);
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.variable == "--text-muted")
        );
    }

    #[test]
    fn switching_preserves_custom_base_and_snippet_overrides() {
        let base = parse("body { --text-normal: #123456; }").unwrap().colors;
        let set = Snippets::add(
            None,
            &base,
            vec![(
                "override.css".into(),
                "body { --text-muted: #abcdef; }".into(),
            )],
        )
        .unwrap();
        let original = Appearance {
            theme_colors: base.clone().overlay(set.parse_enabled().unwrap().colors),
            css_snippets: Some(set),
            ..Default::default()
        };
        assert!(original.with_theme("Custom 1").is_err());
        let colors = parse("body { --text-muted: #333333; }").unwrap().colors;
        let (selected, _) = original
            .preview_theme_install("Night", "1", colors.clone(), true)
            .unwrap();
        assert_eq!(selected.themes.colors("Custom 1"), Some(&base));
        assert_eq!(
            selected.theme_colors.get(true, "--text-muted"),
            Some(0xabcdefff)
        );
        let (updated, _) = selected
            .preview_theme_install("Night", "2", colors, false)
            .unwrap();
        assert_eq!(
            selected
                .themes
                .changed_names(&updated.themes)
                .collect::<Vec<_>>(),
            vec!["Night"]
        );
        let saved: Appearance =
            serde_json::from_slice(&serde_json::to_vec(&updated).unwrap()).unwrap();
        assert_eq!(saved, updated);
        let (removed, _) = saved.preview_theme_removal("Night").unwrap();
        assert!(removed.theme_base().is_empty());
        assert_eq!(
            removed.theme_colors.get(true, "--text-muted"),
            Some(0xabcdefff)
        );
        let restored = removed.with_theme("Custom 1").unwrap();
        assert_eq!(restored.theme_colors, original.theme_colors);
        assert_eq!(restored.css_snippets, original.css_snippets);
    }
}
