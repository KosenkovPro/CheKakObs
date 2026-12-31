use crate::search::context::Context;
use regex::{RegexSet, RegexSetBuilder};
use std::{collections::BTreeSet, sync::Arc};

#[derive(Clone, Default)]
pub struct Exclusions {
    paths: BTreeSet<String>,
    patterns: Option<RegexSet>,
    contexts: Vec<Arc<Context>>,
}
impl Exclusions {
    pub fn valid_sample(path: &str) -> bool {
        !path.is_empty()
            && path.len() <= 4096
            && !path.contains(['\\', ':'])
            && !path.chars().any(|c| {
                c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
            && !path.split('/').any(|p| matches!(p, "" | "." | ".."))
    }

    pub fn parse(raw: &str) -> crate::Result<Self> {
        if raw.len() > 8192 {
            return Err("Список исключений длиннее 8192 байт".into());
        }
        let mut rules = Self::default();
        let mut regex = Vec::new();
        // A valid legacy path never ended in a backslash and a regex
        // always ended in '/'. Consume only the slash added by the encoder.
        let mut start = 0;
        for end in raw.match_indices(';').map(|(i, _)| i).chain([raw.len()]) {
            if end < raw.len() && raw[..end].ends_with('\\') {
                continue;
            }
            let decoded = raw[start..end].replace("\\;", ";");
            start = end + 1;
            let entry = decoded.trim();
            if entry.is_empty() {
                continue;
            }
            if let Some(pattern) = entry.strip_prefix('/') {
                let Some(pattern) = pattern.strip_suffix('/').filter(|p| !p.is_empty()) else {
                    return Err("Ожидается относительный путь или /выражение/".into());
                };
                if let Some(context) = Context::path_rule(pattern)? {
                    if rules.contexts.len() >= 4 {
                        return Err("Допускается до четырёх правил с проверкой контекста".into());
                    }
                    rules.contexts.push(Arc::new(context));
                } else {
                    regex.push(pattern.to_owned());
                }
            } else {
                let path = entry.trim_end_matches('/');
                if path.contains(['\\', ':', '\n', '\r'])
                    || path.split('/').any(|s| matches!(s, "" | "." | ".."))
                {
                    return Err("Проверьте относительные пути исключений".into());
                }
                rules.paths.insert(path.to_owned());
            }
        }
        if !regex.is_empty() {
            rules.patterns = Some(
                RegexSetBuilder::new(regex)
                    .size_limit(1 << 20)
                    .dfa_size_limit(1 << 20)
                    .build()
                    .map_err(|_| "Проверьте синтаксис и сложность выражений".to_string())?,
            )
        }
        Ok(rules)
    }
    pub fn matches(&self, path: &str) -> bool {
        (!self.paths.is_empty()
            && (self.paths.contains(path)
                || path
                    .match_indices('/')
                    .any(|(i, _)| self.paths.contains(&path[..i]))))
            || self.patterns.as_ref().is_some_and(|set| set.is_match(path))
            || self.contexts.iter().any(|re| re.matches_path(path))
    }

    /// Decoded matches for a single preview. Keep bulk filtering allocation-free.
    pub fn matching_rules(&self, path: &str) -> Vec<String> {
        let mut matches = Vec::new();
        for end in path.match_indices('/').map(|(i, _)| i).chain([path.len()]) {
            if self.paths.contains(&path[..end]) {
                matches.push(path[..end].to_owned());
            }
        }
        if let Some(set) = &self.patterns {
            for index in set.matches(path).iter() {
                matches.push(format!("/{}/", set.patterns()[index]));
            }
        }
        for re in &self.contexts {
            if re.matches_path(path) {
                matches.push(format!("/{}/", re.source()));
            }
        }
        matches
    }

    pub(crate) fn same_rules(&self, other: &Self) -> bool {
        self.paths == other.paths
            && self
                .contexts
                .iter()
                .map(|re| re.source())
                .eq(other.contexts.iter().map(|re| re.source()))
            && self.patterns.as_ref().map(RegexSet::patterns)
                == other.patterns.as_ref().map(RegexSet::patterns)
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty() && self.patterns.is_none() && self.contexts.is_empty()
    }
}
