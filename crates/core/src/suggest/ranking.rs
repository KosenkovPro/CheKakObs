use super::*;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

// Bound retained suggestions per live query. This estimate includes owned text,
// the rendered link, and allowance for the heap and output vector during transfer.
pub(super) const RESULT_BYTES: usize = 32 * 1024 * 1024;

struct Hit {
    rank: u8,
    ordinal: usize,
    bytes: usize,
    choice: Choice,
}

impl Hit {
    fn key(&self) -> (bool, u8, &str, usize) {
        (
            self.choice.excluded,
            self.rank,
            &self.choice.path,
            self.ordinal,
        )
    }
}

impl Ord for Hit {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key().cmp(&other.key())
    }
}
impl PartialOrd for Hit {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Hit {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}
impl Eq for Hit {}

#[derive(Default)]
pub(super) struct Ranking {
    hits: BinaryHeap<Hit>,
    bytes: usize,
    count: usize,
    // Preserve a contiguous prefix even when a later match has a smaller label.
    cutoff: Option<Hit>,
}

impl Ranking {
    pub fn push(&mut self, rank: u8, choice: Choice, from: &str, label: Option<&str>) {
        self.count += 1;
        let bytes = 3 * std::mem::size_of::<Hit>()
            + choice.path.len() * 2
            + from.len()
            + choice.label.capacity()
            + choice.rev.as_ref().map_or(0, String::capacity)
            + choice.alias.as_ref().map_or(0, String::capacity)
            + label.or(choice.alias.as_deref()).map_or(0, str::len)
            + 2 * choice.fragment.as_ref().map_or(0, String::capacity)
            + if choice.needs_id() { 128 } else { 0 };
        let hit = Hit {
            rank,
            choice,
            bytes,
            ordinal: self.count,
        };
        if self.cutoff.as_ref().is_some_and(|cut| &hit >= cut) {
            return;
        }
        self.bytes += bytes;
        self.hits.push(hit);
        while self.bytes > RESULT_BYTES && self.hits.len() > 1 {
            let removed = self.hits.pop().unwrap();
            self.bytes -= removed.bytes;
            self.cutoff = Some(removed);
        }
    }

    pub fn finish(self) -> (usize, impl Iterator<Item = Choice>) {
        (
            self.count,
            self.hits.into_sorted_vec().into_iter().map(|h| h.choice),
        )
    }
}
