//! Property lookup for one normalized document. Drop the parsed header with
//! that document, including failures. Canvas cards have independent headers.
use crate::properties;
use std::{collections::HashMap, ops::Range};

pub(super) struct Property {
    pub path_alias: bool,
    pub key: String,
    pub anchor: Range<usize>,
    pub values: Vec<(Option<String>, Range<usize>)>,
}

fn parse(text: &str) -> Option<Vec<Property>> {
    if let Ok(fields) = properties::fields(text) {
        let mut lines = text.split_inclusive('\n');
        let mut start = 0;
        let mut row = 0;
        let mut result = Vec::with_capacity(fields.len());
        for field in fields {
            while row < field.row {
                start += lines.next()?.len();
                row += 1;
            }
            let anchor = start..start + field.key.len();
            let values = if !field.list && field.values.is_empty() {
                vec![(None, anchor.clone())]
            } else {
                field
                    .values
                    .into_iter()
                    .map(|v| (Some(v.text), v.span))
                    .collect()
            };
            result.push(Property {
                path_alias: false,
                key: field.key,
                anchor,
                values,
            });
        }
        return Some(result);
    }

    // Only the value of the named property can be null. A null element
    // inside a sequence or nested mapping does not empty its container.
    let mut result: Vec<_> = properties::located_fields(text)?
        .into_iter()
        .map(|field| {
            let empty = field.value.is_null();
            let values = field
                .scalars
                .into_iter()
                .filter(|s| empty || s.text.is_some())
                .map(|s| (s.text, s.span))
                .collect();
            Property {
                path_alias: false,
                key: field.name,
                anchor: field.anchor,
                values,
            }
        })
        .collect();
    if let Some((leaves, mut anchors)) = properties::located_leaves(text) {
        for leaf in leaves.into_iter().filter(|f| f.key.contains('.')) {
            let anchor = anchors.remove(&leaf.key.to_lowercase())?;
            let values = if !leaf.list && leaf.values.is_empty() {
                vec![(None, anchor.clone())]
            } else {
                leaf.values
                    .into_iter()
                    .map(|v| (Some(v.text), v.span))
                    .collect()
            };
            result.push(Property {
                path_alias: true,
                anchor,
                key: leaf.key,
                values,
            });
        }
        result.sort_by_key(|field| field.anchor.start);
    }
    Some(result)
}

#[derive(Default)]
pub(super) struct PropertyCache {
    // A note or single card needs no hash table allocation.
    root: Option<Option<Vec<Property>>>,
    cards: HashMap<(usize, usize), Option<Vec<Property>>>,
}

impl PropertyCache {
    pub fn fields(&mut self, text: &str, base: usize) -> Option<&[Property]> {
        // Avoid allocating an entry for plain text or every label on a board.
        if !text.starts_with("---\n") && !text.starts_with("---\r\n") {
            return Some(&[]);
        }
        if base == 0 {
            return self.root.get_or_insert_with(|| parse(text)).as_deref();
        }
        self.cards
            .entry((base, text.len()))
            .or_insert_with(|| parse(text))
            .as_deref()
    }
}
