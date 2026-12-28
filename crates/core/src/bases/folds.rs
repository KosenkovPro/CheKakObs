use super::{Row, Scalar, Table};
use std::collections::{BTreeSet, HashMap};

/// Local UI state. Keep group text, paths and property names out of layout files.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FoldSnapshot {
    property: String,
    closed: bool,
    exceptions: Vec<String>,
}

impl FoldSnapshot {
    pub(super) fn valid(&self) -> bool {
        let digest = |s: &str| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit());
        digest(&self.property)
            && self.exceptions.len() <= 1024
            && self.exceptions.iter().all(|id| digest(id))
    }
}

// Use the same equivalence as Row::same_group. In particular, text and
// "other" compare by display string, but times and numbers do not.
fn identity(row: &Row, order: &[super::Value]) -> [u8; 16] {
    let mut hash = blake3::Hasher::new();
    if let Some(value) = row.rank.and_then(|index| order.get(index)) {
        // Use the member of groupOrder, not its mutable ordinal position.
        // views::ranks has already checked and deduplicated these keys.
        if let Ok(key) = super::views::rank_key(value) {
            hash.update(b"rank")
                .update(blake3::hash(key.as_bytes()).as_bytes());
        }
    }
    match row.group_key {
        Scalar::Number(n) => {
            hash.update(b"n").update(&n.to_bits().to_le_bytes());
        }
        Scalar::Instant(ms) => {
            hash.update(b"t").update(&ms.to_le_bytes());
        }
        Scalar::Span { months, elapsed } => {
            hash.update(b"s")
                .update(&months.to_le_bytes())
                .update(&elapsed.to_le_bytes());
        }
        Scalar::Text | Scalar::Other => {
            hash.update(b"v")
                .update(row.group.as_deref().unwrap_or_default().as_bytes());
        }
    }
    hash.finalize().as_bytes()[..16].try_into().unwrap()
}

#[derive(Default, Debug)]
pub(super) struct Groups {
    property: String,
    by_key: HashMap<[u8; 16], (usize, usize)>,
    by_start: Vec<(usize, [u8; 16])>,
}

impl Groups {
    pub(super) fn range(&self, index: usize, total: usize) -> Option<std::ops::Range<usize>> {
        let next = self.by_start.partition_point(|(start, _)| *start <= index);
        let start = self.by_start.get(next.checked_sub(1)?)?.0;
        let end = self.by_start.get(next).map_or(total, |(start, _)| *start);
        (index < end).then_some(start..end)
    }

    pub(super) fn new(property: &str, rows: &[Row], order: &[super::Value]) -> Self {
        let mut by_key = HashMap::new();
        let mut by_start = Vec::new();
        let mut start = 0;
        while start < rows.len() {
            let mut end = start + 1;
            while end < rows.len() && rows[start].same_group(&rows[end]) {
                end += 1;
            }
            let key = identity(&rows[start], order);
            by_key.insert(key, (start, end - start));
            by_start.push((start, key));
            start = end;
        }
        Self {
            property: blake3::hash(property.as_bytes()).to_hex()[..32].to_owned(),
            by_key,
            by_start,
        }
    }
}

impl Table {
    pub fn capture_folds(
        &self,
        closed: bool,
        exceptions: &BTreeSet<usize>,
    ) -> Option<FoldSnapshot> {
        if self.group_label.is_none() || (!closed && exceptions.is_empty()) {
            return None;
        }
        let mut keys = Vec::with_capacity(exceptions.len());
        for &offset in exceptions {
            let at = self
                .groups
                .by_start
                .binary_search_by_key(&offset, |(start, _)| *start)
                .ok()?;
            let id = self.groups.by_start[at].1;
            keys.push(format!("{:032x}", u128::from_be_bytes(id)));
        }
        Some(FoldSnapshot {
            property: self.groups.property.clone(),
            closed,
            exceptions: keys,
        })
    }

    pub fn resolve_folds(&self, saved: &FoldSnapshot) -> Option<(bool, BTreeSet<usize>, usize)> {
        if self.group_label.is_none() || self.groups.property != saved.property {
            return None;
        }
        let mut starts = BTreeSet::new();
        let mut count = 0;
        for key in &saved.exceptions {
            let id = u128::from_str_radix(key, 16).ok()?.to_be_bytes();
            if let Some(&(start, len)) = self.groups.by_key.get(&id)
                && starts.insert(start)
            {
                count += len;
            }
        }
        Some((
            saved.closed,
            starts,
            if saved.closed {
                self.rows.len() - count
            } else {
                count
            },
        ))
    }
}
