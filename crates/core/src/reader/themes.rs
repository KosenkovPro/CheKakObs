use super::*;
use crate::{Appearance, theme_colors};

/// The confirmation covers both palettes, the entire shared profile and the
/// input bytes. The second CLI invocation reloads the file before comparing.
pub struct ThemeChange {
    owner: PathBuf,
    old: Appearance,
    next: Appearance,
    token: String,
    pub issues: Vec<theme_colors::Issue>,
    pub skipped: usize,
}

impl ThemeChange {
    pub fn install(
        reader: &VaultReader,
        name: &str,
        version: &str,
        path: PathBuf,
        enable: bool,
    ) -> Result<Self> {
        let old = reader.saved_appearance()?;
        let (_, text) = theme_colors::files::read_files(vec![path])?
            .pop()
            .ok_or("Нет файла темы")?;
        let (next, snippets) = old.preview_theme_css(name, Some(version), &text, enable)?;
        let mut plan = Self::prepare(reader, old, next, name, "install", &hash(text.as_bytes()))?;
        plan.issues = snippets.issues;
        plan.skipped = snippets.skipped_rules;
        Ok(plan)
    }

    pub fn select(reader: &VaultReader, name: &str) -> Result<Self> {
        let old = reader.saved_appearance()?;
        let (next, snippets) = old.preview_theme(name)?;
        let mut plan = Self::prepare(reader, old, next, name, "set", "")?;
        plan.skipped = snippets.skipped_rules;
        plan.issues = snippets.issues;
        Ok(plan)
    }

    pub fn remove(reader: &VaultReader, name: &str) -> Result<Self> {
        let old = reader.saved_appearance()?;
        let (next, snippets) = old.preview_theme_removal(name)?;
        let mut plan = Self::prepare(reader, old, next, name, "uninstall", "")?;
        plan.skipped = snippets.skipped_rules;
        plan.issues = snippets.issues;
        Ok(plan)
    }

    fn prepare(
        reader: &VaultReader,
        old: Appearance,
        next: Appearance,
        name: &str,
        action: &str,
        source: &str,
    ) -> Result<Self> {
        let token = hash(
            &serde_json::to_vec(&(
                "theme-edit",
                reader.local_root()?,
                action,
                name,
                source,
                &old,
                &next,
            ))
            .map_err(err)?,
        );
        Ok(Self {
            owner: reader.root.clone(),
            old,
            next,
            token,
            issues: Vec::new(),
            skipped: 0,
        })
    }

    pub fn active(&self) -> &str {
        self.next.themes.active()
    }
    pub fn token(&self) -> &str {
        &self.token
    }
    pub fn changed(&self) -> bool {
        self.old != self.next
    }
    pub fn changes(&self) -> Vec<serde_json::Value> {
        snippet_preview::palette_changes(&self.old.theme_colors, &self.next.theme_colors)
    }
    pub fn catalog_changes(&self) -> Vec<serde_json::Value> {
        let old = &self.old.themes;
        let new = &self.next.themes;
        let blank = theme_colors::Colors::default();
        old.changed_names(new)
            .map(|name| {
                let action = match (old.colors(name), new.colors(name)) {
                    (None, _) => "add",
                    (_, None) => "remove",
                    _ => "replace",
                };
                let changes = snippet_preview::palette_changes(
                    old.colors(name).unwrap_or(&blank),
                    new.colors(name).unwrap_or(&blank),
                );
                serde_json::json!({"name":name, "action":action,
                "beforeVersion":old.version(name), "afterVersion":new.version(name),
                "sourceBytes":new.source_bytes(name), "changes":changes})
            })
            .collect()
    }
    pub fn apply(self, reader: &VaultReader, confirmation: &str) -> Result<()> {
        if self.owner != reader.root || self.token != confirmation {
            return Err("Тема или профиль изменились. Повторите просмотр".into());
        }
        if self.changed() {
            reader
                .profile_owner()?
                .save_appearance(&self.old, &self.next)?;
        }
        Ok(())
    }
}
