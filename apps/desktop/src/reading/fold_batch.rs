use serde_json::Value;
use std::collections::BTreeMap;
use vault::ReadingLine;

// Validate the entire batch before touching the visible view. The order of
// the JSON array must not change the result of a parent and child override.
pub(super) fn apply(rows: &mut [ReadingLine], changes: &[Value]) -> Result<(), &'static str> {
    let mut updates = BTreeMap::new();
    for change in changes {
        let i = change["index"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("Expected zero-based index")?;
        let row = rows.get(i).ok_or("Unknown reading row")?;
        let callout = match change["kind"].as_str() {
            Some("block") if row.layout.fold_end.is_some() => false,
            Some("callout") if row.callout.as_ref().is_some_and(|c| c.fold.is_some()) => true,
            _ => return Err("No such fold on this row"),
        };
        let closed = change["folded"]
            .as_bool()
            .ok_or("Expected folded boolean")?;
        let nested = match change.get("nested") {
            Some(value) => value.as_bool().ok_or("Expected nested boolean")?,
            None => false,
        };
        if updates.insert((i, callout), (closed, nested)).is_some() {
            return Err("Duplicate reading fold");
        }
    }

    // Sparse updates without descendants don't need a document-sized index.
    if !updates.values().any(|&(_, nested)| nested) {
        for ((i, callout), (closed, _)) in updates {
            if callout {
                if let Some(c) = &mut rows[i].callout {
                    c.fold = Some(closed);
                }
            } else {
                rows[i].layout.folded = closed;
            }
        }
        return Ok(());
    }

    // Visit each row once. Block ends are exclusive, while callout ancestry
    // follows parent links across embeds, including non-collapsible callouts.
    let mut blocks: Vec<(usize, usize, bool)> = Vec::new();
    let mut branches: Vec<Option<(usize, bool)>> = Vec::with_capacity(rows.len());
    let count = rows.len();
    for (i, row) in rows.iter_mut().enumerate() {
        while blocks.last().is_some_and(|&(_, end, _)| end <= i) {
            blocks.pop();
        }
        let parent = row
            .parent_callout
            .and_then(|p| branches.get(p).copied().flatten());
        let block = blocks.last().map(|&(start, _, closed)| (start, closed));
        let inherited = match (block, parent) {
            (Some((b, value)), Some((c, _))) if b > c => Some(value),
            (_, Some((_, value))) => Some(value),
            _ => block.map(|(_, value)| value),
        };
        if let Some(end) = row.layout.fold_end {
            if let Some(&(closed, nested)) = updates.get(&(i, false)) {
                row.layout.folded = closed;
                if nested && end > i + 1 && end <= count {
                    blocks.push((i, end, closed));
                }
            } else if let Some(value) = inherited {
                row.layout.folded = value;
            }
        }
        let mut branch = parent;
        if let Some(fold) = row.callout.as_mut().and_then(|c| c.fold.as_mut()) {
            if let Some(&(closed, nested)) = updates.get(&(i, true)) {
                *fold = closed;
                if nested {
                    branch = Some((i, closed));
                }
            } else if let Some(value) = inherited {
                *fold = value;
            }
        }
        branches.push(branch);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn child_exceptions_are_order_independent_and_invalid_batches_do_nothing() {
        let mut rows = [0; 6].map(|_| ReadingLine::default());
        for (i, end) in [(0, 5), (2, 4), (3, 4), (4, 5), (5, 6)] {
            rows[i].layout.fold_end = Some(end);
        }
        rows[1].callout = Some(vault::Callout {
            identifier: "note".into(),
            kind: "note",
            fold: Some(false),
        });
        rows[2].parent_callout = Some(1);
        rows[3].parent_callout = Some(1);
        let mut commands = [
            json!({"index":2,"kind":"block","folded":true}),
            json!({"index":1,"kind":"callout","folded":false,"nested":true}),
            json!({"index":0,"kind":"block","folded":true,"nested":true}),
        ];
        for _ in 0..2 {
            apply(&mut rows, &commands).unwrap();
            assert_eq!(
                rows.each_ref().map(|r| r.layout.folded),
                [true, false, true, false, true, false]
            );
            assert_eq!(rows[1].callout.as_ref().unwrap().fold, Some(false));
            commands.reverse();
            for row in &mut rows {
                row.layout.folded = false;
            }
        }
        commands[2]["nested"] = json!(1);
        assert!(apply(&mut rows, &commands).is_err());
        assert!(rows.iter().all(|r| !r.layout.folded));
    }
}
