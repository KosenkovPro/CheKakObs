//! Follow saved switches and ordering for CSS sources already reviewed by the current window.
use super::{Appearance, Vault};
use std::io::Read;
use std::time::{Duration, Instant, SystemTime};

#[derive(Default)]
pub struct SnippetWatch {
    seen: Option<(SystemTime, u64, Instant)>,
}

impl SnippetWatch {
    /// Called off the UI thread. Recheck even matching metadata periodically
    /// because two atomic replacements may have the same timestamp and length.
    pub fn poll(&mut self, vault: &Vault, current: &Appearance) -> Option<Appearance> {
        let path = vault.appearance_dir().ok()?.join("settings.json");
        const LIMIT: u64 = super::APPEARANCE_LIMIT as u64;
        let stamp = || {
            let m = path.symlink_metadata().ok()?;
            if !m.is_file() || m.len() > LIMIT {
                return None;
            }
            Some((m.modified().ok()?, m.len()))
        };
        let (modified, len) = stamp()?;
        if self.seen.is_some_and(|(m, l, last)| {
            m == modified && l == len && last.elapsed() < Duration::from_secs(30)
        }) {
            return None;
        }
        let mut bytes = Vec::new();
        std::fs::File::open(&path)
            .ok()?
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 != len || stamp()? != (modified, len) {
            return None;
        }
        self.seen = Some((modified, len, Instant::now()));
        let saved = serde_json::from_slice::<Appearance>(&bytes)
            .ok()?
            .for_current_platform()
            .ok()?;
        reviewed_edits_only(current, saved)
    }
}

fn reviewed_edits_only(current: &Appearance, saved: Appearance) -> Option<Appearance> {
    let catalog_changed = current.themes != saved.themes;
    if !catalog_changed && current.css_snippets == saved.css_snippets {
        return None;
    }
    saved.validate_themes().ok()?;
    let base = saved.theme_base();
    if base != current.theme_base()
        && (!catalog_changed || (saved.themes.active().is_empty() && !base.is_empty()))
    {
        return None;
    }
    let mut next = current.clone();
    next.themes = saved.themes.clone();
    next.theme_colors = match (&current.css_snippets, &saved.css_snippets) {
        (None, None) => base.clone(),
        (Some(old), Some(new))
            if old.same_sources(new) || (catalog_changed && old.same_sheets(new)) =>
        {
            saved.themes.resolve_snippets(new).ok()?.colors
        }
        _ => return None,
    };
    next.css_snippets = saved.css_snippets.clone();
    if next.theme_colors.selector_count() > crate::theme_colors::CALLOUT_LIMIT
        || next.persisted() != saved
    {
        return None;
    }
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme_colors::snippets::{Action, Snippets};

    #[test]
    fn catalog_can_refresh_without_snippets_but_not_with_unrelated_preferences() {
        let start = Appearance {
            system_theme: true,
            light: true,
            ..Default::default()
        };
        let colors = crate::theme_colors::parse("body { --text-normal: #123456; }")
            .unwrap()
            .colors;
        let (installed, _) = start
            .preview_theme_install("Test", "1", colors, true)
            .unwrap();
        let mut unrelated = installed.persisted();
        unrelated.ribbon = !unrelated.ribbon;
        assert!(reviewed_edits_only(&start, unrelated).is_none());
        let next = reviewed_edits_only(&start, installed.persisted()).unwrap();
        assert_eq!(next, installed);
        let (removed, _) = next.preview_theme_removal("Test").unwrap();
        assert_eq!(reviewed_edits_only(&next, removed.persisted()), Some(start));
    }

    #[test]
    fn only_reviewed_snippets_can_refresh_a_running_window() {
        let set = Snippets::add(
            None,
            &Default::default(),
            vec![
                ("one.css".into(), "body { --text-normal: #123456; }".into()),
                ("two.css".into(), "body { --text-normal: #abcdef; }".into()),
            ],
        )
        .unwrap();
        let original = Appearance {
            system_theme: true,
            light: true,
            theme_colors: set.parse_enabled().unwrap().colors,
            css_snippets: Some(set.clone()),
            ..Default::default()
        };
        let disabled = set.change(1, Action::Disable).unwrap().unwrap();
        let mut saved = original.persisted();
        saved.theme_colors = disabled.parse_enabled().unwrap().colors;
        saved.css_snippets = Some(disabled);
        let refreshed = reviewed_edits_only(&original, saved.clone()).unwrap();
        assert!(refreshed.light);
        assert_eq!(refreshed.persisted(), saved);
        assert!(reviewed_edits_only(&refreshed, saved.clone()).is_none());
        let mut unrelated = saved.clone();
        unrelated.ribbon = !unrelated.ribbon;
        assert!(reviewed_edits_only(&original, unrelated).is_none());
        let mut wrong = saved.clone();
        wrong.theme_colors.dark.insert("unexpected".into(), 1);
        assert!(reviewed_edits_only(&original, wrong).is_none());
        let reordered = set.change(1, Action::Earlier).unwrap().unwrap();
        saved.theme_colors = reordered.parse_enabled().unwrap().colors;
        saved.css_snippets = Some(reordered);
        let moved = reviewed_edits_only(&original, saved.clone()).unwrap();
        assert_eq!(
            moved
                .css_snippets
                .as_ref()
                .unwrap()
                .rows()
                .next()
                .unwrap()
                .0,
            "two.css"
        );
        let replaced = Snippets::add(
            Some(&set),
            &Default::default(),
            vec![("two.css".into(), "body { --text-normal: #654321; }".into())],
        )
        .unwrap();
        saved.theme_colors = replaced.parse_enabled().unwrap().colors;
        saved.css_snippets = Some(replaced);
        assert!(reviewed_edits_only(&original, saved).is_none());
    }
}
