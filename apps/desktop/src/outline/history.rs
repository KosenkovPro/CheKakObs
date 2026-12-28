use super::*;
use std::collections::{HashMap, VecDeque};
use vault::SectionOrder;

pub(super) type Digest = [u8; 32];

#[derive(Clone)]
pub(crate) struct Transition {
    before: Digest,
    after: Digest,
    moves: Arc<[SectionOrder]>,
}

impl Transition {
    pub(crate) fn new(before: &str, after: &str, moves: Vec<SectionOrder>) -> Self {
        Self {
            before: vault::outline_digest(before),
            after: vault::outline_digest(after),
            moves: moves.into(),
        }
    }
}

#[derive(Default)]
pub(super) struct History {
    pub(super) current: Option<Digest>,
    pub(super) dormant: BTreeSet<usize>,
    steps: VecDeque<Transition>,
}

pub(super) struct Projection {
    pub(super) folds: BTreeSet<usize>,
    pub(super) dormant: BTreeSet<usize>,
    pub(super) destination: Option<usize>,
}

impl History {
    pub(super) fn record(&mut self, step: Transition) {
        if step.before == step.after {
            return;
        }
        self.steps.push_back(step);
        // Keep one large operation intact while bounding accumulated history.
        let mut count = self.steps.iter().map(|s| s.moves.len()).sum::<usize>();
        while self.steps.len() > 1 && (self.steps.len() > 64 || count > 65536) {
            count -= self.steps.pop_front().unwrap().moves.len();
        }
    }

    // Parsing is debounced. Several commands, undos or redos may have been
    // applied between visible snapshots. Only follow a complete chain.
    fn path(&self, to: Digest) -> Option<Vec<(&Transition, bool)>> {
        let start = self.current?;
        if start == to {
            return Some(Vec::new());
        }
        let mut queue = VecDeque::from([start]);
        let mut prev = HashMap::new();
        while let Some(key) = queue.pop_front() {
            for step in self.steps.iter().rev() {
                let reverse = step.after == key;
                let next = if reverse {
                    step.before
                } else if step.before == key {
                    step.after
                } else {
                    continue;
                };
                if next == start || prev.contains_key(&next) {
                    continue;
                }
                prev.insert(next, (key, step, reverse));
                if next == to {
                    let mut path = Vec::new();
                    let mut cursor = to;
                    while cursor != start {
                        let (parent, step, reverse) = prev[&cursor];
                        path.push((step, reverse));
                        cursor = parent;
                    }
                    path.reverse();
                    return Some(path);
                }
                queue.push_back(next);
            }
        }
        None
    }

    pub(super) fn project(
        &self,
        to: Digest,
        folds: &BTreeSet<usize>,
        next: &[vault::Heading],
    ) -> Option<Projection> {
        let path = self.path(to)?;
        let mut mapped = folds.clone();
        mapped.extend(&self.dormant);
        let mut destination = None;
        let mut apply = |order: SectionOrder| {
            let old = mapped.range(order.affected()).copied().collect::<Vec<_>>();
            for index in &old {
                mapped.remove(index);
            }
            mapped.extend(old.into_iter().map(|i| order.remap(i)));
            destination = Some(order.destination());
        };
        for (step, reverse) in path {
            if reverse {
                for &order in step.moves.iter().rev() {
                    apply(order.inverse());
                }
            } else {
                for &order in step.moves.iter() {
                    apply(order);
                }
            }
        }
        // A move across branches or a level edit can leave a former
        // parent with no children. Never hide its new neighbour.
        let (folds, dormant) = mapped
            .into_iter()
            .filter(|&i| i < next.len())
            .partition(|&i| next.get(i + 1).is_some_and(|h| h.depth > next[i].depth));
        Some(Projection {
            folds,
            dormant,
            destination,
        })
    }
}
