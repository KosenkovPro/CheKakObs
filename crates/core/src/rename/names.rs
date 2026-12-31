use super::{RenamePlan, Vault};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Names<'a> {
    files: HashMap<std::borrow::Cow<'a, str>, Candidates<'a>>,
}

#[derive(Default)]
struct Candidates<'a> {
    first: Option<&'a str>,
    second: Option<&'a str>,
    affected: Option<&'a str>,
    review: std::cell::Cell<bool>,
}

impl<'a> Names<'a> {
    // Share one basename index across the whole plan, including sync batches.
    // Keep an affected path even when it sorts after the first two matches.
    pub(super) fn new(vault: &'a Vault, plan: Option<&RenamePlan>) -> Self {
        let mut names = Self::default();
        for path in files(vault) {
            let item = names.files.entry(name_key(path)).or_default();
            if item.first.is_none() {
                item.first = Some(path);
            } else if item.second.is_none() {
                item.second = Some(path);
            }
            if item.affected.is_none() && plan.is_some_and(|p| p.remap(path).is_some()) {
                item.affected = Some(path);
            }
        }
        names
    }

    // A third (or later) new match may leave both the preferred path and
    // the first alternative unchanged. Track additions independently.
    pub(super) fn projected(previous: &Vault, next: &'a Vault) -> Self {
        let mut names = Self::new(next, None);
        for path in files(next).filter(|path| !contains(previous, path)) {
            if let Some(item) = names.files.get_mut(name_key(path).as_ref()) {
                item.affected.get_or_insert(path);
            }
        }
        names
    }

    pub(super) fn note(&self, vault: &Vault, from: &str, raw: &str) -> Option<String> {
        vault.resolve(from, raw)
    }

    // A bare attachment filename has no preferred match, even in the
    // current folder. Keep one witness and whether the set itself changed.
    // As in Vault::attachment_target, literal names win over URL decoding.
    pub(super) fn attachment(
        &self,
        vault: &Vault,
        from: &str,
        raw: &str,
    ) -> Option<Result<String, (&'a str, bool)>> {
        vault.attachment_with(from, raw, |name| {
            let item = self.files.get(crate::file_paths::key(name).as_ref())?;
            let path = item.first?;
            if !vault.assets.contains(path) && !vault.canvases.contains(path) {
                return None;
            }
            if item.second.is_some() {
                Some(Err((
                    item.affected.unwrap_or(path),
                    item.affected.is_some(),
                )))
            } else {
                Some(Ok(path.to_owned()))
            }
        })
    }

    pub(super) fn review(&self, path: &str) {
        if let Some(item) = self.files.get(name_key(path).as_ref()) {
            item.review.set(true);
        }
    }

    pub(super) fn conflict(&self, path: &str) -> Option<(&str, bool)> {
        let item = self.files.get(name_key(path).as_ref())?;
        let other = item
            .affected
            .filter(|p| *p != path)
            .or_else(|| item.first.filter(|p| *p != path))
            .or_else(|| item.second.filter(|p| *p != path))?;
        Some((other, item.affected.is_some()))
    }
}

impl RenamePlan {
    pub(super) fn collect_matches(
        &mut self,
        before: &Vault,
        after: &Vault,
        names: &(Names<'_>, Names<'_>),
    ) {
        for link in &self.dependencies {
            for path in [&link.alternative_before, &link.alternative_after]
                .into_iter()
                .flatten()
            {
                names.0.review(path);
                names.1.review(path);
            }
        }
        // One row per path, even if thousands of links use the same name.
        self.matches = files(before)
            .chain(files(after).filter(|path| !contains(before, path)))
            .filter(|path| {
                let key = name_key(path);
                [&names.0, &names.1].iter().any(|index| {
                    index
                        .files
                        .get(key.as_ref())
                        .is_some_and(|item| item.review.get())
                })
            })
            .map(|path| (path.clone(), contains(before, path), contains(after, path)))
            .collect();
        self.matches.sort_unstable_by(|a, b| {
            name_key(&a.0)
                .cmp(&name_key(&b.0))
                .then_with(|| a.0.cmp(&b.0))
        });
    }

    pub fn match_kind(path: &str) -> &'static str {
        match path
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "md" => "note",
            "canvas" => "canvas",
            "base" => "base",
            _ => "attachment",
        }
    }

    /// Vault path, present before, present after. Grouped by lookup name.
    pub fn name_matches(&self) -> &[(String, bool, bool)] {
        &self.matches
    }
}

fn files(vault: &Vault) -> impl Iterator<Item = &String> {
    vault
        .paths
        .iter()
        .chain(&vault.assets)
        .chain(&vault.canvases)
}

fn contains(vault: &Vault, path: &str) -> bool {
    vault.paths.contains(path) || vault.assets.contains(path) || vault.canvases.contains(path)
}

fn name_key(path: &str) -> std::borrow::Cow<'_, str> {
    crate::file_paths::key(basename(path))
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
