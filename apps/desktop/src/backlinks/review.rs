use super::*;
use std::collections::BTreeSet;
use vault::{LinkFormat, mentions::Source};

#[derive(Clone, Copy)]
pub(crate) enum Mark {
    One(usize, bool),
    All(bool),
    Invert,
    Tables(bool),
}

pub(super) struct Selection {
    pub group: usize,
    pub seed: usize,
    pub format: LinkFormat,
    pub stamp: Weak<()>,
    pub members: BTreeSet<usize>,
    pub selected: BTreeSet<usize>,
    tables: BTreeSet<usize>,
    markup: [Option<String>; 2],
}

impl Selection {
    pub fn new(
        group: usize,
        seed: usize,
        g: &Source,
        v: &Vault,
        format: LinkFormat,
    ) -> vault::Result<Self> {
        let members: BTreeSet<_> = g
            .repeated(seed)
            .ok_or("Обновите упоминания")?
            .into_iter()
            .collect();
        let mut tables = BTreeSet::new();
        let mut markup = [None, None];
        for &j in &members {
            let hit = &g.hits[j];
            if hit.in_table() {
                tables.insert(j);
            }
            let slot = &mut markup[hit.in_table() as usize];
            if slot.is_none() {
                *slot = Some(v.mention_markup(hit, format)?);
            }
        }
        Ok(Self {
            group,
            seed,
            format,
            stamp: Weak::new(),
            selected: members.clone(),
            members,
            tables,
            markup,
        })
    }

    pub fn replacement(&self, j: usize) -> Option<&str> {
        if !self.members.contains(&j) {
            return None;
        }
        self.markup[self.tables.contains(&j) as usize].as_deref()
    }

    pub fn mark(&mut self, action: Mark) -> bool {
        match action {
            Mark::One(j, enabled) => {
                if !self.members.contains(&j) {
                    return false;
                }
                if enabled {
                    self.selected.insert(j);
                } else {
                    self.selected.remove(&j);
                }
            }
            Mark::All(true) => self.selected.clone_from(&self.members),
            Mark::All(false) => self.selected.clear(),
            Mark::Invert => {
                self.selected = self.members.difference(&self.selected).copied().collect()
            }
            Mark::Tables(true) => self.selected.clone_from(&self.tables),
            Mark::Tables(false) => {
                self.selected = self.members.difference(&self.tables).copied().collect()
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn marks_preserve_seed_and_never_include_unrelated_hits() {
        let mut r = Selection {
            group: 2,
            seed: 1,
            format: Default::default(),
            stamp: Weak::new(),
            members: [1, 3, 5].into(),
            selected: [1, 3, 5].into(),
            tables: [3].into(),
            markup: [Some("text".into()), Some("table".into())],
        };
        assert!(!r.mark(Mark::One(2, true)));
        assert!(r.mark(Mark::One(1, false)));
        assert_eq!(r.selected, [3, 5].into());
        r.mark(Mark::Invert);
        assert_eq!(r.selected, [1].into());
        r.mark(Mark::Tables(true));
        assert_eq!(r.selected, [3].into());
        assert_eq!(r.replacement(3), Some("table"));
        assert_eq!(r.replacement(2), None);
        r.mark(Mark::Tables(false));
        assert_eq!(r.selected, [1, 5].into());
        r.mark(Mark::All(false));
        assert!(r.selected.is_empty());
        r.mark(Mark::All(true));
        assert_eq!(r.selected, r.members);
        assert_eq!(r.seed, 1);
    }
}
