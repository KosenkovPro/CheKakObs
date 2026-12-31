use super::*;
use serde::Deserialize;

// Paths here are lookup keys only. Opening a result always uses the live index.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchPosition {
    path: String,
    hit: Option<HitKey>,
    #[serde(default, skip_serializing_if = "is_zero")]
    line_offset: usize,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HitKey {
    location: String,
    excerpt: String,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

fn digest(hit: &Hit, exact: bool) -> String {
    let mut h = blake3::Hasher::new();
    match &hit.canvas {
        None => {
            h.update(&[0]);
        }
        Some(CanvasMatch::Node(id)) => {
            h.update(&[1]);
            field(&mut h, id);
        }
        Some(CanvasMatch::Edge(id)) => {
            h.update(&[2]);
            field(&mut h, id);
        }
    }
    if exact {
        h.update(hit.revision.as_bytes());
        h.update(&hit.row.to_le_bytes());
        h.update(&(hit.span.start as u64).to_le_bytes());
        h.update(&(hit.span.end as u64).to_le_bytes());
    } else {
        for text in [&hit.before, &hit.matched, &hit.after] {
            field(&mut h, text);
        }
    }
    h.finalize().to_hex().to_string()
}
fn field(h: &mut blake3::Hasher, s: &str) {
    h.update(&(s.len() as u64).to_le_bytes());
    h.update(s.as_bytes());
}

impl SearchPosition {
    pub(super) fn has_hit(&self) -> bool {
        self.hit.is_some()
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn path_mut(&mut self) -> &mut String {
        &mut self.path
    }

    pub fn new(path: &str, hit: Option<&Hit>) -> Self {
        Self {
            path: path.to_owned(),
            line_offset: hit.map_or(0, |h| h.line_offset),
            hit: hit.map(|hit| HitKey {
                location: digest(hit, true),
                excerpt: digest(hit, false),
            }),
        }
    }
    pub(super) fn line_offset(&self, path: &str) -> usize {
        if self.path == path
            && self.hit.is_some()
            && self.line_offset.is_multiple_of(Group::SIZE)
            && self.line_offset < usize::MAX - Group::SIZE
        {
            self.line_offset
        } else {
            0
        }
    }
    pub(crate) fn valid(&self) -> bool {
        Self::valid_path(&self.path)
            && self.line_offset(&self.path) == self.line_offset
            && self.hit.as_ref().is_none_or(|key| {
                [&key.location, &key.excerpt]
                    .iter()
                    .all(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            })
    }
    pub(crate) fn valid_path(path: &str) -> bool {
        path.len() <= 4096
            && !path.chars().any(char::is_control)
            && !path.contains(['\\', ':'])
            && path.split('/').all(|c| !matches!(c, "" | "." | ".."))
    }
    pub fn page(&self, results: &Results) -> Option<usize> {
        results
            .paths
            .iter()
            .position(|p| p == &self.path)
            .map(|i| i / WindowSearch::PAGE * WindowSearch::PAGE)
    }
    pub fn resolve(&self, results: &Results) -> Option<(String, Option<Hit>)> {
        let group = results.groups.iter().find(|g| g.path == self.path)?;
        let Some(key) = &self.hit else {
            return Some((group.path.clone(), None));
        };
        let hit = if let Some(hit) = group
            .lines
            .iter()
            .find(|hit| digest(hit, true) == key.location)
        {
            hit
        } else {
            // Identical snippets on another page cannot establish identity.
            if group.line_offset != self.line_offset {
                return None;
            }
            let mut candidates = group
                .lines
                .iter()
                .filter(|hit| digest(hit, false) == key.excerpt);
            let one = candidates.next()?;
            if candidates.next().is_some() {
                return None;
            }
            one
        };
        Some((group.path.clone(), Some(hit.clone())))
    }
}
