use regex::{RegexSet, RegexSetBuilder};
use std::collections::BTreeSet;

#[derive(Default)]
pub struct Exclusions {
    paths: BTreeSet<String>,
    patterns: Option<RegexSet>,
}
impl Exclusions {
    pub fn parse(raw: &str) -> crate::Result<Self> {
        if raw.len() > 8192 {
            return Err("Список исключений длиннее 8192 байт".into());
        }
        let mut rules = Self::default();
        let mut regex = Vec::new();
        for entry in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(pattern) = entry.strip_prefix('/') {
                let Some(pattern) = pattern.strip_suffix('/').filter(|p| !p.is_empty()) else {
                    return Err("Ожидается относительный путь или /выражение/".into());
                };
                regex.push(pattern);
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
    }
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty() && self.patterns.is_none()
    }
}
