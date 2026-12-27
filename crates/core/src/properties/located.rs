use serde::{Deserialize, de};
use serde_json::Value;
use serde_saphyr::Spanned;
use std::{collections::BTreeMap, ops::Range};

// Use the original top-level key as a navigation anchor. Never convert
// decoded scalar lengths to source byte offsets.
fn anchors(text: &str) -> BTreeMap<String, Range<usize>> {
    let header = &text[..text.len() - super::body(text).len()];
    let mut result = BTreeMap::new();
    let mut indent = None;
    for line in header.lines().skip(1) {
        let key = line.trim_start();
        if key.is_empty() || key.starts_with('#') {
            continue;
        }
        let width = line.len() - key.len();
        if *indent.get_or_insert(width) != width {
            continue;
        }
        let Some((raw, Some(_))) = super::split(key, ':') else {
            continue;
        };
        let raw = raw.trim_end();
        let name = if raw.starts_with(['\'', '"']) {
            let Some(v) = super::atom(text, raw) else {
                continue;
            };
            v.text
        } else {
            raw.to_string()
        };
        if !name.is_empty() {
            let start = raw.as_ptr() as usize - text.as_ptr() as usize;
            result.entry(name).or_insert(start..start + raw.len());
        }
    }
    result
}

pub(crate) struct LocatedField {
    pub name: String,
    pub anchor: Range<usize>,
    pub value: Value,
    pub scalars: Vec<Scalar>,
}
pub(crate) struct Scalar {
    pub text: Option<String>,
    pub span: Range<usize>,
    // Only a standalone string or an immediate list element can be a tag.
    pub direct: bool,
}

pub(crate) enum Node<K = String> {
    Scalar(Value),
    List(Vec<Spanned<Node<K>>>),
    Object(Vec<(K, Spanned<Node<K>>)>),
}
impl<'de, K: Deserialize<'de>> Deserialize<'de> for Node<K> {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Reader<K>(std::marker::PhantomData<K>);
        impl<'de, K: Deserialize<'de>> de::Visitor<'de> for Reader<K> {
            type Value = Node<K>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a YAML property")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Node<K>, E> {
                Ok(Node::Scalar(Value::Null))
            }
            fn visit_none<E: de::Error>(self) -> Result<Node<K>, E> {
                self.visit_unit()
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Node<K>, E> {
                Ok(Node::Scalar(v.into()))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Node<K>, E> {
                Ok(Node::Scalar(v.into()))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Node<K>, E> {
                Ok(Node::Scalar(v.into()))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Node<K>, E> {
                if !v.is_finite() {
                    return Err(E::custom("Не поддерживается число YAML"));
                }
                Ok(Node::Scalar(v.into()))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Node<K>, E> {
                Ok(Node::Scalar(v.into()))
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Node<K>, A::Error> {
                let mut values = Vec::new();
                while let Some(item) = seq.next_element()? {
                    values.push(item);
                }
                Ok(Node::List(values))
            }
            fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Node<K>, A::Error> {
                let mut values = Vec::new();
                while let Some(pair) = map.next_entry()? {
                    values.push(pair);
                }
                Ok(Node::Object(values))
            }
        }
        d.deserialize_any(Reader::<K>(std::marker::PhantomData))
    }
}

fn range(node: &Spanned<Node>, base: usize, header: &str) -> Option<Range<usize>> {
    let span = node.defined.span();
    let start = base.checked_add(span.byte_offset()? as usize)?;
    let end = start.checked_add(span.byte_len()? as usize)?;
    header.get(start..end).filter(|s| !s.is_empty())?;
    Some(start..end)
}

fn project(
    node: Spanned<Node>,
    base: usize,
    header: &str,
    anchor: &Range<usize>,
    depth: usize,
    scalars: &mut Vec<Scalar>,
) -> Value {
    let span = range(&node, base, header).unwrap_or_else(|| anchor.clone());
    match node.value {
        Node::Scalar(value) => {
            let text = match &value {
                Value::Null => None,
                Value::String(s) => Some(s.clone()),
                other => Some(other.to_string()),
            };
            scalars.push(Scalar {
                text,
                span,
                direct: depth <= 1 && value.is_string(),
            });
            value
        }
        Node::List(items) => Value::Array(
            items
                .into_iter()
                .map(|n| project(n, base, header, anchor, depth + 1, scalars))
                .collect(),
        ),
        Node::Object(items) => Value::Object(
            items
                .into_iter()
                .map(|(key, n)| (key, project(n, base, header, anchor, depth + 2, scalars)))
                .collect(),
        ),
    }
}

pub(crate) fn located_fields(text: &str) -> Option<Vec<LocatedField>> {
    let (base, fields) = super::read::mapping::<Spanned<Node>>(text)?;
    let header = &text[..text.len() - super::body(text).len()];
    let mut keys = anchors(text);
    let mut result = Vec::new();
    for (name, node) in fields {
        let Some(anchor) = keys.remove(&name).or_else(|| range(&node, base, header)) else {
            continue;
        };
        let mut scalars = vec![];
        let value = project(node, base, header, &anchor, 0, &mut scalars);
        result.push(LocatedField {
            name,
            anchor,
            value,
            scalars,
        });
    }
    result.sort_by_key(|f| f.anchor.start);
    Some(result)
}
