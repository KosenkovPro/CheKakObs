//! Typed keys for list operations and the built-in Unique summary.
//! Keep the original value for display and subsequent chained operations.
use super::{BTreeSet, Ordering, Value, collections, computed, temporal};

#[derive(Debug, Clone, Copy, PartialEq)]
struct Number(f64);
// serde_json::Number cannot represent NaN. Treat signed zeros as equal,
// consistent with formula comparisons.
impl Eq for Number {}
impl PartialOrd for Number {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Number {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.partial_cmp(&other.0).unwrap_or(Ordering::Equal)
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key<T> {
    Number(Number),
    Instant(i64),
    Span(i32, i64),
    Boolean(bool),
    Text(T),
    Link(T, T),
    File(T),
    Regexp(T),
    List(Box<[Key<T>]>),
    Object(Box<[(T, Key<T>)]>),
    Missing,
    Opaque(String),
}

fn key(v: &Value) -> Option<Key<&str>> {
    typed_key(v)
}

// YAML mappings have no semantic field order. Always compare in key order,
// including when another dependency enables serde_json's preserve_order.
pub(in crate::bases) fn fields(value: &Value) -> Vec<(&str, &Value)> {
    let mut fields: Vec<_> = value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, item)| (name.as_str(), item))
        .collect();
    fields.sort_unstable_by_key(|(name, _)| *name);
    fields
}

pub(in crate::bases) fn plain_object(value: &Value) -> bool {
    value.is_object() && collections::kind(value) == "object"
}

fn typed_key<'a, T: From<&'a str>>(v: &'a Value) -> Option<Key<T>> {
    if let Some(items) = v.as_array() {
        // The evaluator bounds depth and total weight before list operations.
        // Compare elements in sequence, with shorter equal prefixes first.
        // Borrow labels and addresses rather than sorting rendered text.
        items
            .iter()
            .map(typed_key::<T>)
            .collect::<Option<Box<[_]>>>()
            .map(Key::List)
    } else if let Some(n) = v.as_f64() {
        Some(Key::Number(Number(n)))
    } else if let Some(ms) = temporal::millis(v) {
        Some(Key::Instant(ms))
    } else if let Some((months, elapsed)) = temporal::span_key(v) {
        Some(Key::Span(months, elapsed))
    } else if let Some(b) = v.as_bool() {
        Some(Key::Boolean(b))
    } else if let Some(path) = computed::path(v) {
        Some(Key::Link(path.into(), computed::fragment(v).into()))
    } else if let Some(s) = computed::string_ref(v) {
        Some(Key::Text(s.into()))
    } else if let Some(file) = computed::file_path(v) {
        Some(Key::File(file.into()))
    } else if let Some(source) = computed::regexp(v) {
        Some(Key::Regexp(source.into()))
    } else if plain_object(v) {
        fields(v)
            .into_iter()
            .map(|(name, value)| Some((T::from(name), typed_key::<T>(value)?)))
            .collect::<Option<Box<[_]>>>()
            .map(Key::Object)
    } else if v.is_null() {
        Some(Key::Missing)
    } else {
        None
    }
}

// Formula calls borrow strings, while a table retains only the typed keys
// needed for sorting after its row evaluator has gone away.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::bases) struct StructuredOrder(Structure);

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Structure {
    List(Box<[Key<String>]>),
    Object(Box<[(String, Key<String>)]>),
}

impl StructuredOrder {
    pub(in crate::bases) fn read(value: &Value, bytes: &mut usize) -> Option<Self> {
        if !value.is_array() && !plain_object(value) {
            return None;
        }
        let key = typed_key::<String>(value)?;
        fn extra(key: &Key<String>) -> usize {
            match key {
                Key::Text(s) | Key::File(s) | Key::Regexp(s) => s.capacity(),
                Key::Link(path, part) => path.capacity() + part.capacity(),
                Key::List(items) => {
                    std::mem::size_of_val(items.as_ref()) + items.iter().map(extra).sum::<usize>()
                }
                Key::Object(fields) => {
                    std::mem::size_of_val(fields.as_ref())
                        + fields
                            .iter()
                            .map(|(name, value)| name.capacity() + extra(value))
                            .sum::<usize>()
                }
                _ => 0,
            }
        }
        *bytes += std::mem::size_of::<(usize, Self)>() + extra(&key);
        match key {
            Key::List(items) => Some(Self(Structure::List(items))),
            Key::Object(fields) => Some(Self(Structure::Object(fields))),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Seen<'a> {
    keys: BTreeSet<Key<&'a str>>,
    indexed: BTreeSet<&'a str>,
}

impl<'a> Seen<'a> {
    fn insert(&mut self, value: &'a Value) -> bool {
        let k = key(value).unwrap_or_else(|| Key::Opaque(value.to_string()));
        // Indexed addresses are also equal to their full string. Two
        // indexed links still use their actual file/fragment boundary.
        if let Some(address) = computed::indexed_address(value) {
            if self.keys.contains(&Key::Text(address)) || !self.keys.insert(k) {
                return false;
            }
            self.indexed.insert(address);
            return true;
        }
        if let Key::Text(s) = &k
            && self.indexed.contains(s)
        {
            return false;
        }
        self.keys.insert(k)
    }
}

pub(in crate::bases) fn distinct_count<'a>(values: impl Iterator<Item = &'a Value>) -> usize {
    let mut seen = Seen::default();
    values.filter(|value| seen.insert(value)).count()
}

pub(super) fn unique(list: &mut Vec<Value>) {
    let keep = {
        let mut seen = Seen::default();
        list.iter()
            .map(|value| seen.insert(value))
            .collect::<Vec<_>>()
    };
    let mut flags = keep.into_iter();
    list.retain(|_| flags.next().unwrap());
}

pub(super) fn sort(list: &mut [Value]) -> bool {
    // Cache borrowed keys once. The original index breaks ties, preserving
    // captions, date-only flags and calendar components of equal values.
    let mut keys = Vec::with_capacity(list.len());
    for (index, value) in list.iter().enumerate() {
        let Some(k) = key(value) else {
            return false;
        };
        keys.push((k, index));
    }
    keys.sort_unstable();
    let mut destinations = vec![0; keys.len()];
    for (to, (_, from)) in keys.into_iter().enumerate() {
        destinations[from] = to;
    }
    for i in 0..list.len() {
        while destinations[i] != i {
            let j = destinations[i];
            list.swap(i, j);
            destinations.swap(i, j);
        }
    }
    true
}
