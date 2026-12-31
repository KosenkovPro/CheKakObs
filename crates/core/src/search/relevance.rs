use super::{Group, eval::Found};
use std::cmp::Reverse;
use std::collections::BTreeMap;

// Break ties by the incoming case-folded filename/path order, never by
// filesystem iteration order. A required term only influences rank after
// the full query has matched, so it cannot change result membership.
type Rank = (u8, Reverse<usize>, usize, usize);

pub(super) struct Ranked<'a> {
    literal: Option<String>,
    entries: Vec<(Rank, &'a str, Option<blake3::Hash>)>,
    first: BTreeMap<Rank, Group>,
}

impl<'a> Ranked<'a> {
    pub fn new(literal: Option<&str>) -> Self {
        Self {
            literal: literal.filter(|s| !s.is_empty()).map(str::to_lowercase),
            entries: Vec::new(),
            first: BTreeMap::new(),
        }
    }

    fn rank(&self, path: &str, found: &Found) -> Rank {
        let name = path.rsplit('/').next().unwrap_or(path);
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        let title = if let Some(term) = &self.literal {
            let lower = stem.to_lowercase();
            if lower == *term {
                0
            } else if lower.starts_with(term) {
                1
            } else if lower.contains(term) {
                2
            } else {
                3
            }
        } else {
            let start = path.len() - name.len();
            found
                .path_matches
                .iter()
                .map(|r| {
                    if r.start == start && r.end >= start + stem.len() {
                        0
                    } else if r.start == start {
                        1
                    } else if r.end > start {
                        2
                    } else {
                        3
                    }
                })
                .min()
                .unwrap_or(3)
        };
        (
            title,
            Reverse(found.count),
            found.marks.first().map_or(usize::MAX, |r| r.start),
            self.entries.len(),
        )
    }

    pub fn add(
        &mut self,
        path: &'a str,
        found: &Found,
        revision: Option<blake3::Hash>,
        limit: usize,
    ) -> Option<Rank> {
        let rank = self.rank(path, found);
        self.entries.push((rank, path, revision));
        if revision.is_some() {
            return None;
        }
        if self.first.len() == limit {
            if self.first.last_key_value()?.0 <= &rank {
                return None;
            }
            self.first.pop_last();
        }
        Some(rank)
    }

    pub fn retain(&mut self, rank: Rank, group: Group) {
        self.first.insert(rank, group);
    }

    pub fn preview(&self) -> Vec<Group> {
        self.first.values().cloned().collect()
    }

    pub fn finish(
        mut self,
    ) -> (
        Vec<Group>,
        impl Iterator<Item = (&'a str, Option<blake3::Hash>)>,
    ) {
        self.entries.sort_unstable_by_key(|item| item.0);
        (
            self.first.into_values().collect(),
            self.entries.into_iter().map(|(_, path, rev)| (path, rev)),
        )
    }
}
