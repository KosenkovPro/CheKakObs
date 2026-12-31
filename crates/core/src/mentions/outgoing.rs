use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Suggestions {
    pub items: Vec<(String, Mention)>,
    pub skipped: usize,
    pub incomplete_headers: usize,
    pub first_incomplete: Option<String>,
    pub truncated: bool,
}

const LIMIT: usize = 2000;

impl Suggestions {
    /// Items are sorted by start and then decreasing length. Exclude every
    /// overlapping occurrence, including alternatives spanning a page boundary.
    pub fn repeated(&self, index: usize) -> Option<Vec<usize>> {
        if self.truncated || self.skipped != 0 {
            return None;
        }
        let (target, hit) = self.items.get(index)?;
        let spelling = hit.spelling();
        let mut end = 0;
        let mut matches = Vec::new();
        for (i, (path, item)) in self.items.iter().enumerate() {
            let overlaps = end > item.span.start
                || self
                    .items
                    .get(i + 1)
                    .is_some_and(|(_, next)| next.span.start < item.span.end);
            end = end.max(item.span.end);
            if !overlaps && item.can_link() && path == target && item.spelling() == spelling {
                matches.push(i);
            }
        }
        (matches.len() > 1 && matches.contains(&index)).then_some(matches)
    }

    /// All alternatives for the same source occurrence, including adjacent pages.
    pub fn alternatives(&self, index: usize) -> Option<Range<usize>> {
        let span = &self.items.get(index)?.1.span;
        let key = |m: &Mention| (m.span.start, std::cmp::Reverse(m.span.len()));
        let target = (span.start, std::cmp::Reverse(span.len()));
        let first = self.items.partition_point(|(_, m)| key(m) < target);
        let end = self.items.partition_point(|(_, m)| key(m) <= target);
        Some(first..end)
    }

    pub fn occurrences(&self) -> usize {
        usize::from(!self.items.is_empty())
            + self
                .items
                .windows(2)
                .filter(|pair| pair[0].1.span != pair[1].1.span)
                .count()
    }
}

impl Vault {
    /// Candidate aliases come from bounded headers. Only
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
        let mut fold = crate::index::Fold::default();
        let haystack = fold.text(properties::body(&note.text));
        let plain = PlainText::new(&note.text, blocked);
        if plain.spans.is_empty() {
            if self.changed(path, rev) {
                return Err("Исходная заметка изменилась".into());
            }
            return Ok(result);
        }
        // Keep the first LIMIT choices in document order. A common alias
        // encountered early in filename order must not crowd out earlier text.
        let mut choices = BTreeMap::new();
        let mut paths = self
            .paths
            .iter()
            .filter(|p| p.as_str() != path && !excluded.matches(p));
        loop {
            let mut candidates = BTreeMap::<String, Vec<&str>>::new();
            let mut incomplete = BTreeSet::new();
            let mut bytes = 0;
            for p in paths.by_ref().take(2048) {
                if cancel() {
                    return Err("Поиск отменён".into());
                }
                let filename = p.rsplit('/').next().unwrap();
                let stem = filename.rsplit_once('.').map_or(filename, |(s, _)| s);
                let aliases = self
                    .open_indexed_input(p)
                    .ok()
                    .and_then(|file| {
                        properties::read_mention_aliases(&mut std::io::BufReader::new(file))
                    })
                    .unwrap_or_else(|| {
                        incomplete.insert(p.as_str());
                        result.incomplete_headers += 1;
                        Vec::new()
                    });
                for name in std::iter::once(stem.to_owned()).chain(aliases) {
                    let key = fold.text(name.trim());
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
                    incomplete.insert(p);
                    continue;
                };
                let Ok(re) = names(&target) else {
                    incomplete.insert(p);
                    continue;
                };
                let revision: std::sync::Arc<str> = target.rev.into();
                for range in plain.matches(&re, LIMIT + 1) {
                    let key = (range.start, std::cmp::Reverse(range.len()), p);
                    if choices.len() == LIMIT {
                        result.truncated = true;
                        if choices
                            .last_key_value()
                            .is_some_and(|(last, _)| &key >= last)
                        {
                            break;
                        }
                        choices.pop_last();
                    }
                    choices.insert(key, revision.clone());
                }
            }
            if result.first_incomplete.is_none() {
                result.first_incomplete = incomplete.first().map(|path| (*path).to_owned());
            }
            result.skipped += incomplete.len();
        }
        if cancel() {
            return Err("Поиск отменён".into());
        }
        if !choices.is_empty() {
            let ranges = choices
                .iter()
                .map(|(&(start, std::cmp::Reverse(len), path), rev)| {
                    (start..start + len, path, rev.as_ref())
                });
            let hits = excerpts(
                &note,
                blake3::hash(note.text.as_bytes()),
                ranges,
                Some(&mut LongNames::new()),
                false,
            );
            result.items = choices
                .into_keys()
                .zip(hits)
                .map(|((_, _, path), hit)| (path.to_owned(), hit))
                .collect();
        }
        if self.changed(path, rev) {
            return Err("Исходная заметка изменилась".into());
        }
        Ok(result)
    }
}
