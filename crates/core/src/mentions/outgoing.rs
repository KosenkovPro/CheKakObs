use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Suggestions {
    pub items: Vec<(String, Mention)>,
    pub skipped: usize,
    pub truncated: bool,
}

impl Vault {
    /// Candidate aliases come from the bounded quick-switcher reader. Only
    /// authoritative names from the full, revision-bound note allow an edit.
    pub fn outgoing_mentions(
        &self,
        path: &str,
        rev: &str,
        rules: &str,
        cancel: impl Fn() -> bool,
    ) -> Result<Suggestions> {
        let excluded = Exclusions::parse(rules)?;
        let note = self.read(path)?;
        if note.rev != rev {
            return Err("Исходная заметка изменилась".into());
        }
        let mut result = Suggestions::default();
        if excluded.matches(path) || note.text.is_empty() {
            return Ok(result);
        }
        let blocked: Vec<_> = crate::defined_links::occurrences(&note.text)
            .map(|(r, ..)| r)
            .collect();
        let lower = |text: &str| {
            text.chars()
                .flat_map(char::to_lowercase)
                .collect::<String>()
        };
        let haystack = lower(properties::body(&note.text));
        let mut budget = 2000;
        let mut paths = self
            .paths
            .iter()
            .filter(|p| p.as_str() != path && !excluded.matches(p));
        loop {
            let mut candidates = BTreeMap::<String, Vec<&str>>::new();
            let mut bytes = 0;
            for p in paths.by_ref().take(2048) {
                if cancel() {
                    return Err("Поиск отменён".into());
                }
                let filename = p.rsplit('/').next().unwrap();
                let stem = filename.rsplit_once('.').map_or(filename, |(s, _)| s);
                for name in std::iter::once(stem.to_owned()).chain(crate::quick::aliases(self, p)) {
                    let key = lower(name.trim());
                    if key.is_empty() {
                        continue;
                    }
                    bytes += key.len();
                    candidates.entry(key).or_default().push(p);
                }
                if bytes >= 512 * 1024 {
                    break;
                }
            }
            if candidates.is_empty() {
                break;
            }
            let matcher = aho_corasick::AhoCorasick::new(candidates.keys()).map_err(err)?;
            let groups: Vec<_> = candidates.into_values().collect();
            let mut seen = BTreeSet::new();
            let mut found = BTreeSet::new();
            for m in matcher.find_overlapping_iter(&haystack) {
                if cancel() {
                    return Err("Поиск отменён".into());
                }
                if seen.insert(m.pattern()) {
                    found.extend(groups[m.pattern().as_usize()].iter().copied());
                    if seen.len() == groups.len() {
                        break;
                    }
                }
            }
            for p in found {
                if cancel() {
                    return Err("Поиск отменён".into());
                }
                let Ok(target) = self.read(p) else {
                    result.skipped += 1;
                    continue;
                };
                let Ok(re) = names(&target) else {
                    result.skipped += 1;
                    continue;
                };
                let ranges = plain_ranges(&note.text, &re, blocked.clone());
                if ranges.is_empty() {
                    continue;
                }
                let group = source(&note, &target, ranges, true, false, 0, &mut budget);
                result.truncated |= group.count > group.hits.len();
                result
                    .items
                    .extend(group.hits.into_iter().map(|hit| (p.to_owned(), hit)));
                if budget == 0 {
                    result.truncated = true;
                    break;
                }
            }
            if budget == 0 {
                break;
            }
        }
        result.items.sort_by(|(p, a), (q, b)| {
            a.span
                .start
                .cmp(&b.span.start)
                .then_with(|| b.span.len().cmp(&a.span.len()))
                .then_with(|| p.cmp(q))
        });
        if self.changed(path, rev) {
            return Err("Исходная заметка изменилась".into());
        }
        Ok(result)
    }
}
