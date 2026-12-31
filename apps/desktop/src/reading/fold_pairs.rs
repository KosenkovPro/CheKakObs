//! Carry reading choices only within the same document and embed occurrence.
//! Borrow labels for one refresh. No note text is stored in the workspace.
use std::collections::HashMap;
use vault::{ListMarker, ReadingLine};

#[derive(Hash, Eq, PartialEq)]
struct Header<'a> {
    path: &'a str,
    occurrence: usize,
    section: usize,
    callout_parent: usize,
    text: &'a str,
    heading: usize,
    quotes: usize,
    list: usize,
    indent: Option<usize>,
    marker: Option<Option<u64>>,
    callout: Option<&'a str>,
    code: Option<(&'a str, bool)>,
}

// The scope ID is shared between both passes. Repeated transclusions have
// different parent rows, even when both show the same range of the same file.
#[derive(Hash, Eq, PartialEq)]
struct Embed<'a> {
    parent: usize,
    path: &'a str,
    target: &'a str,
    label: &'a str,
    section: usize,
    callout: usize,
    repeated: Option<(&'a str, u32)>,
}

fn target(header: &ReadingLine) -> Option<&str> {
    match header.spans.as_slice() {
        [(_, vault::Inline::Link { target, .. })] => Some(target),
        _ => None,
    }
}

#[derive(Default)]
struct Scopes<'a> {
    embeds: HashMap<Embed<'a>, usize>,
    headers: HashMap<Header<'a>, usize>,
}

type Matches = HashMap<usize, Vec<usize>>;

impl<'a> Scopes<'a> {
    fn index(&mut self, rows: &'a [ReadingLine]) -> Matches {
        // Count actual occurrences, not ordinary links. A unique embed may
        // follow an insertion above it. For duplicates pin the parent revision.
        let mut counts = HashMap::new();
        for pair in rows.windows(2) {
            let header = &pair[0];
            if pair[1].depth > header.depth
                && let Some(origin) = &header.origin
                && let Some(link) = target(header)
            {
                *counts
                    .entry((std::sync::Arc::as_ptr(origin), link))
                    .or_insert(0usize) += 1;
            }
        }
        let mut result = Matches::new();
        let mut route = vec![0];
        let mut sections: Vec<(usize, usize)> = Vec::new();
        let mut ids = vec![0; rows.len()];
        for (i, row) in rows.iter().enumerate() {
            while sections.last().is_some_and(|&(end, _)| end <= i) {
                sections.pop();
            }
            route.truncate(row.depth + 1);
            let Some(&occurrence) = route.get(row.depth) else {
                continue;
            };
            let Some(origin) = &row.origin else { continue };
            let section = sections.last().map_or(0, |&(_, id)| id);
            let callout_parent = row
                .parent_callout
                .and_then(|p| ids.get(p))
                .copied()
                .unwrap_or(0);
            if rows.get(i + 1).is_some_and(|next| next.depth > row.depth)
                && let Some(link) = target(row)
            {
                let unique = counts.get(&(std::sync::Arc::as_ptr(origin), link)) == Some(&1);
                let key = Embed {
                    parent: occurrence,
                    path: &origin.path,
                    target: link,
                    label: &row.text,
                    section,
                    callout: callout_parent,
                    repeated: (!unique).then_some((origin.revision.as_str(), row.source_row)),
                };
                let next_id = self.embeds.len() + 1;
                route.push(*self.embeds.entry(key).or_insert(next_id));
            }

            let end = row.layout.fold_end;
            if end.is_none() && row.callout.is_none() {
                continue;
            }
            let key = Header {
                path: &origin.path,
                occurrence,
                section,
                callout_parent,
                text: &row.text,
                heading: row.heading_level,
                quotes: row.layout.quotes,
                list: row.layout.list_depth,
                indent: row.layout.indent_columns,
                marker: row.layout.marker.map(|m| match m {
                    ListMarker::Bullet => None,
                    ListMarker::Number(n) => Some(n),
                }),
                callout: row.callout.as_ref().map(|c| c.identifier.as_ref()),
                code: row
                    .code
                    .as_ref()
                    .map(|c| (c.info.language.as_ref(), c.info.fenced)),
            };
            let next_id = self.headers.len() + 1;
            let id = *self.headers.entry(key).or_insert(next_id);
            ids[i] = id;
            if let Some(end) = end {
                sections.push((end, id));
            }
            if end.is_some() || row.callout.as_ref().is_some_and(|c| c.fold.is_some()) {
                result.entry(id).or_default().push(i);
            }
        }
        result
    }
}

pub(in crate::reading) fn fold_pairs(
    old: &[ReadingLine],
    new: &[ReadingLine],
) -> Vec<(usize, usize)> {
    if old.is_empty() || new.is_empty() {
        return Vec::new();
    }
    let mut scopes = Scopes::default();
    let before = scopes.index(old);
    if before.is_empty() {
        return Vec::new();
    }
    let mut pairs = Vec::new();
    for (id, targets) in scopes.index(new) {
        let Some(sources) = before.get(&id) else {
            continue;
        };
        if let ([a], [b]) = (sources.as_slice(), targets.as_slice()) {
            pairs.push((*a, *b));
            continue;
        }
        // Equal labels alone cannot distinguish duplicates across edits.
        // On an unchanged owner use its actual source positions, never the
        // rendered indices (an intervening embed may have grown).
        if sources.len() == targets.len() && sources.iter().zip(&targets).all(|(&a, &b)| {
            old[a].source_row == new[b].source_row &&
                matches!((&old[a].origin, &new[b].origin), (Some(x), Some(y)) if x.revision == y.revision)
        }) {
            pairs.extend(sources.iter().copied().zip(targets));
        }
    }
    pairs
}
