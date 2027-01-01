use super::*;

pub const LIMIT: usize = 64;
const SUFFIX: &str = " / --callout-color";
pub(super) const DEFAULT: &str = ".callout / --callout-color";

pub(super) fn valid(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

fn key(id: &str) -> String {
    format!(".callout[data-callout=\"{id}\"]{SUFFIX}")
}

// Only allow the canonical spelling in persisted profiles and CSS exports.
pub(super) fn allowed(name: &str) -> bool {
    name == DEFAULT
        || name
            .strip_suffix(SUFFIX)
            .and_then(|s| s.strip_prefix(".callout[data-callout=\""))
            .and_then(|s| s.strip_suffix("\"]"))
            .is_some_and(valid)
}

pub(super) fn rules(list: &[&str]) -> Vec<(String, [u8; 2])> {
    let mut result = BTreeMap::new();
    for s in list {
        let Some((prefix, rest)) = s.split_once(".callout") else {
            continue;
        };
        let ranks = if prefix.is_empty() {
            [1, 1]
        } else if prefix.ends_with(char::is_whitespace) {
            scope::palette(prefix.trim()).map(|rank| rank & !scope::BODY)
        } else {
            continue;
        };
        if ranks == [0, 0] {
            continue;
        }
        let (name, weight) = if rest.is_empty() {
            (DEFAULT.to_owned(), 0)
        } else {
            let Some(value) = rest
                .strip_prefix("[data-callout")
                .and_then(|v| v.strip_suffix(']'))
                .and_then(|v| v.trim().strip_prefix('='))
            else {
                continue;
            };
            let v = value.trim();
            let id = v
                .strip_prefix('"')
                .and_then(|x| x.strip_suffix('"'))
                .or_else(|| v.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))
                .unwrap_or(v);
            if !valid(id) {
                continue;
            }
            (key(id), 4)
        };
        let entry = result.entry(name).or_insert([0u8; 2]);
        for i in 0..2 {
            if ranks[i] != 0 {
                entry[i] = entry[i].max(ranks[i] + weight);
            }
        }
        if result.len() > LIMIT {
            break;
        }
    }
    result.into_iter().collect()
}

impl Colors {
    pub fn callout_samples(&self, light: bool) -> impl Iterator<Item = (&str, Option<u32>)> {
        let map = if light { &self.light } else { &self.dark };
        let ids = map
            .keys()
            .map(String::as_str)
            .filter(|k| allowed(k) || *k == "--callout-color")
            .chain(self.callout_styles(light).keys())
            .filter_map(|name| {
                let Some((selector, _)) = name.split_once(" / ") else {
                    return Some("");
                };
                if selector == ".callout" {
                    return Some("");
                }
                selector
                    .strip_prefix(".callout[data-callout=\"")?
                    .strip_suffix("\"]")
            })
            .collect::<std::collections::BTreeSet<_>>();
        ids.into_iter().map(move |id| (id, self.callout(light, id)))
    }
    pub fn callout_keys(&self) -> std::collections::BTreeSet<&str> {
        self.light
            .keys()
            .chain(self.dark.keys())
            .map(String::as_str)
            .filter(|k| allowed(k))
            .collect()
    }
    pub fn review_keys<'a>(&'a self, other: &'a Self) -> impl Iterator<Item = &'a str> {
        let mut extra = self.callout_keys();
        extra.extend(other.callout_keys());
        keys().chain(extra)
    }
    pub fn callout(&self, light: bool, id: &str) -> Option<u32> {
        let palette = if light { &self.light } else { &self.dark };
        if palette.is_empty() {
            return None;
        }
        if valid(id)
            && let Some(&value) = palette.get(&key(id))
        {
            return Some(value);
        }
        palette
            .get(DEFAULT)
            .copied()
            .or_else(|| palette.get("--callout-color").copied())
    }
}
