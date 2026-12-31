//! Carry definitions needed by a saved Markdown excerpt, never other sections.
use super::Result;
use crate::{defined_links::Defined, footnote_index};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

const UNSAFE: &str =
    "Фрагмент обрывает ссылку или определение. Проверьте раздел или выберите дословную копию";

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Copied {
    pub kind: &'static str,
    pub first_line: usize,
    pub last_line: usize,
}

struct Use<'a> {
    at: Range<usize>,
    target: Option<Range<usize>>,
    kind: &'static str,
    value: &'a str,
}

fn collect_uses<'a>(src: &'a str, starts: &[usize]) -> Result<Vec<Use<'a>>> {
    let offset = |row: usize| starts.get(row).copied().unwrap_or(src.len());
    let links = Defined::parse(src);
    let mut uses = Vec::new();
    for (at, pos, value) in &links.uses {
        let i = links.definitions.partition_point(|r| r.end <= *pos);
        let target = links
            .definitions
            .get(i)
            .filter(|r| r.contains(pos))
            .cloned();
        uses.push(Use {
            at: at.clone(),
            target,
            kind: "link",
            value,
        });
    }
    let notes = footnote_index(src);
    let mut by_label = BTreeMap::new();
    let mut bodies = Vec::new();
    for n in notes.iter().filter(|n| !n.inline && !n.missing_definition) {
        let label = &src[n.label.clone().ok_or(UNSAFE)?];
        let span = offset(n.row as usize)..n.body.end;
        let target = (!n.duplicate_definition).then_some(span);
        by_label.insert(label, target.clone());
        bodies.push(n.body.clone());
        for (_, at) in &n.uses {
            uses.push(Use {
                at: at.clone(),
                target: target.clone(),
                kind: "footnote",
                value: label,
            });
        }
    }
    // The navigation index intentionally skips definition bodies. Include
    // references there too, but only those the Markdown parser recognizes.
    if !bodies.is_empty() {
        use pulldown_cmark::{Event, Options, Parser};
        bodies.sort_by_key(|r| r.start);
        let (projected, _) = crate::delimiters::project(src);
        let body = crate::properties::body(&projected);
        let base = src.len() - body.len();
        for (event, at) in Parser::new_ext(
            body,
            Options::ENABLE_FOOTNOTES | Options::ENABLE_MATH | Options::ENABLE_TABLES,
        )
        .into_offset_iter()
        {
            let Event::FootnoteReference(label) = event else {
                continue;
            };
            let at = base + at.start..base + at.end;
            let i = bodies.partition_point(|r| r.end <= at.start);
            if bodies
                .get(i)
                .is_some_and(|r| r.start <= at.start && at.end <= r.end)
                && let Some((&value, target)) = by_label.get_key_value(label.as_ref())
            {
                uses.push(Use {
                    at,
                    target: target.clone(),
                    kind: "footnote",
                    value,
                });
            }
        }
    }
    uses.sort_by_key(|u| u.at.start);
    Ok(uses)
}

// Positions are offsets in the normalized source. Restore the original
// line endings only after validating the assembled excerpt.
pub(super) fn excerpt(src: &str, rows: Range<usize>) -> Result<(String, Vec<Copied>)> {
    let mut starts = vec![0];
    starts.extend(src.match_indices('\n').map(|(i, _)| i + 1));
    let offset = |row: usize| starts.get(row).copied().unwrap_or(src.len());
    let part = offset(rows.start)..offset(rows.end);
    if part.is_empty() {
        return Err("Пустой фрагмент заметки".into());
    }
    let mut text = src[part.clone()].to_owned();
    if !src.contains("]:") {
        return Ok((text, vec![]));
    }
    let uses = collect_uses(src, &starts)?;
    let mut pending = vec![part.clone()];
    let mut added = BTreeMap::new();
    let mut expected = Vec::new();
    while let Some(range) = pending.pop() {
        let first = uses.partition_point(|u| u.at.start < range.start);
        for u in uses[first..].iter().take_while(|u| u.at.start < range.end) {
            if u.at.end > range.end {
                return Err(UNSAFE.into());
            }
            let target = u
                .target
                .as_ref()
                .ok_or("Неоднозначное определение сноски или ссылки")?;
            expected.push((
                range.start,
                u.at.start - range.start,
                u.kind,
                u.value,
                target.start,
            ));
            if part.start <= target.start && target.end <= part.end {
                continue;
            }
            if target.start < part.end && part.start < target.end {
                return Err(UNSAFE.into());
            }
            if let std::collections::btree_map::Entry::Vacant(slot) = added.entry(target.start) {
                slot.insert((target.clone(), u.kind));
                pending.push(target.clone());
            }
        }
    }
    let mut copied = Vec::new();
    let mut offsets = BTreeMap::from([(part.start, 0usize)]);
    let mut previous_end = 0;
    for (_, (span, kind)) in added {
        if span.start < previous_end {
            return Err(UNSAFE.into());
        }
        previous_end = span.end;
        if !text.ends_with('\n') {
            text.push('\n');
        }
        if !text.ends_with("\n\n") {
            text.push('\n');
        }
        offsets.insert(span.start, text.len());
        text.push_str(&src[span.clone()]);
        text.push('\n');
        copied.push(Copied {
            kind,
            first_line: starts.partition_point(|&p| p <= span.start),
            last_line: starts.partition_point(|&p| p < span.end),
        });
    }
    // Reparse in the new context. A definition swallowed by a fence, a
    // different definition taking precedence or a changed use must not pass.
    let mut result_starts = vec![0];
    result_starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    let actual: BTreeSet<_> = collect_uses(&text, &result_starts)?
        .into_iter()
        .filter_map(|u| Some((u.at.start, u.kind, u.value, u.target?.start)))
        .collect();
    if actual.len() != expected.len() {
        return Err(UNSAFE.into());
    }
    for (start, pos, kind, value, target) in expected {
        let at = offsets[&start] + pos;
        let destination = if part.contains(&target) {
            target - part.start
        } else {
            *offsets.get(&target).ok_or(UNSAFE)?
        };
        if !actual.contains(&(at, kind, value, destination)) {
            return Err(UNSAFE.into());
        }
    }
    Ok((text, copied))
}
