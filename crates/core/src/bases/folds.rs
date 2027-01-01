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

// A rendered comma is not a list boundary. Preserve order and type, and
// compare computed links by destination rather than by their optional alias.
pub(super) fn value_identity(value: &super::Value) -> Option<[u8; 16]> {
    use super::{Value, computed, temporal};
    fn field(hash: &mut blake3::Hasher, tag: u8, text: &str) {
        hash.update(&[tag])
            .update(&(text.len() as u64).to_le_bytes())
            .update(text.as_bytes());
    }
    fn append(hash: &mut blake3::Hasher, value: &Value) {
        if let Some(items) = value.as_array() {
            hash.update(b"[")
                .update(&(items.len() as u64).to_le_bytes());
            for item in items {
                append(hash, item);
            }
        } else if let Some(path) = computed::path(value) {
            field(hash, b'l', path);
            field(hash, b'#', computed::fragment(value));
        } else if let Some(url) = computed::url(value) {
            field(hash, b'u', url);
        } else if let Some(path) = computed::file_path(value) {
            field(hash, b'f', path);
        } else if let Some(ms) = temporal::millis(value) {
            hash.update(b"t").update(&ms.to_le_bytes());
        } else if let Some((months, elapsed)) = temporal::span_key(value) {
            hash.update(b"d")
                .update(&months.to_le_bytes())
                .update(&elapsed.to_le_bytes());
        } else if let Some(n) = value.as_f64() {
            let n = if n == 0. { 0. } else { n };
            hash.update(b"n").update(&n.to_le_bytes());
        } else if let Some(text) = value.as_str() {
            field(hash, b's', text);
        } else if super::expr::order::plain_object(value) {
            let fields = super::expr::order::fields(value);
            hash.update(b"{")
                .update(&(fields.len() as u64).to_le_bytes());
            for (name, item) in fields {
                field(hash, b'k', name);
                append(hash, item);
            }
        } else {
            field(hash, b'j', &value.to_string());
        }
    }
    if !value.is_array()
        && !super::expr::order::plain_object(value)
        && value.as_str() != Some("")
        && !value.is_boolean()
        && computed::path(value).is_none()
        && computed::url(value).is_none()
        && computed::file_path(value).is_none()
    {
        return None;
    }
    let mut hash = blake3::Hasher::new();
    append(&mut hash, value);
    Some(hash.finalize().as_bytes()[..16].try_into().unwrap())
}

// Match Row::same_group, including the typed identity of structured values.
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
    if let Some(id) = row.group_identity {
        hash.update(b"structured").update(&id);
        return hash.finalize().as_bytes()[..16].try_into().unwrap();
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
        Scalar::Text | Scalar::Empty | Scalar::Other => {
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
