use serde_json::{Value, json};
use std::ops::Range;

pub(crate) fn width(args: &Value) -> Result<Option<usize>, &'static str> {
    args.get("contextChars")
        .map(|v| {
            v.as_u64()
                .filter(|n| *n <= 128)
                .map(|n| n as usize)
                .ok_or("contextChars must be an integer from 0 to 128")
        })
        .transpose()
}

// Walk outward from byte boundaries. Never scan an entire long line for each hit.
pub(crate) fn attach(
    item: &mut Value,
    text: &str,
    hit: Range<usize>,
    width: Option<usize>,
) -> Option<()> {
    let Some(width) = width else {
        return Some(());
    };
    let matched = text.get(hit.clone())?;
    let before = &text[..hit.start];
    let after = &text[hit.end..];
    let left = before
        .char_indices()
        .rev()
        .take(width)
        .last()
        .map_or(hit.start, |(i, _)| i);
    let right = after
        .char_indices()
        .nth(width)
        .map_or(after.len(), |(i, _)| i);
    let end = matched
        .char_indices()
        .nth(128)
        .map_or(matched.len(), |(i, _)| i);
    item["context"] = json!({"before": &before[left..], "match": &matched[..end],
        "after": &after[..right], "matchTruncated": end < matched.len()});
    Some(())
}

#[derive(Default)]
pub(crate) struct Page {
    pub(crate) items: Vec<Value>,
    bytes: usize,
}

impl Page {
    pub(crate) fn push(&mut self, item: Value) -> bool {
        self.bytes += item.to_string().len() + 1;
        if self.bytes > 32 * 1024 && !self.items.is_empty() {
            return false;
        }
        self.items.push(item);
        true
    }
}
