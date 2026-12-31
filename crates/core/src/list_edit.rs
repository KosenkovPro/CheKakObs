//! Structural edits for Markdown list items. All ranges refer to the unchanged
//! source. None delegates the action to the normal editor (code, IME, etc.).
use crate::{FormatEdit, lines, properties, templates};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    sync::LazyLock,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKey {
    Enter,
    Continue,
    Backspace,
    Indent,
    Outdent,
    Renumber,
}

struct Item<'a> {
    row: usize,
    last: usize,
    list: usize,
    parent: Option<usize>,
    // Quote prefix stays at the margin when the list is indented.
    quote: &'a str,
    indent: &'a str,
    marker: &'a str,
    space: &'a str,
    task: Option<&'a str>,
    body: usize,
}
impl<'a> Item<'a> {
    fn parse(
        line: &'a str,
        row: usize,
        last: usize,
        list: usize,
        parent: Option<usize>,
    ) -> Option<Self> {
        static PREFIX: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(
            r"^((?:[ \t]*>[ \t]?)*)((?:[ \t])*)([-*+]|[0-9]{1,9}[.)])([ \t]+|$)(?:\[[^\[\]\p{Cc}]\]([ \t]+|$))?"
        ).unwrap()
        });
        let c = PREFIX.captures(line)?;
        Some(Self {
            row,
            last,
            list,
            parent,
            quote: c.get(1)?.as_str(),
            indent: c.get(2)?.as_str(),
            marker: c.get(3)?.as_str(),
            space: c.get(4)?.as_str(),
            task: c.get(5).map(|s| s.as_str()),
            body: c.get(0)?.end(),
        })
    }
    fn number(&self) -> Option<u32> {
        self.marker[..self.marker.len() - 1].parse().ok()
    }
    fn marker_at(&self, start: usize) -> usize {
        start + self.quote.len() + self.indent.len()
    }
    fn digits(&self, n: u32) -> String {
        let width = if self.marker.starts_with('0') {
            self.marker.len() - 1
        } else {
            0
        };
        format!("{n:0width$}")
    }
    fn continuation(&self) -> String {
        // Only the list marker contributes to CommonMark's content column.
        // Padding a checkbox as well would turn its continuation into code.
        let mut prefix = format!("{}{}", self.quote, self.indent);
        let pad = self.content_column(self.marker.len()) - width(&prefix, 4);
        prefix.push_str(&" ".repeat(pad));
        prefix
    }
    fn next(&self, number: Option<u32>) -> String {
        let mut result = format!("{}{}", self.quote, self.indent);
        if let Some(n) = number {
            result.push_str(&format!(
                "{}{}",
                self.digits(n),
                self.marker.as_bytes()[self.marker.len() - 1] as char
            ));
        } else {
            result.push_str(self.marker);
        }
        result.push_str(if self.space.is_empty() {
            " "
        } else {
            self.space
        });
        if let Some(space) = self.task {
            result.push_str("[ ]");
            result.push_str(if space.is_empty() { " " } else { space });
        }
        result
    }
}
pub(crate) fn width(indent: &str, tab: usize) -> usize {
    indent
        .bytes()
        .fold(0, |n, b| if b == b'\t' { n + tab - n % tab } else { n + 1 })
}

mod columns;
pub(super) mod conversion;
mod reorder;
pub(crate) mod tasks;
pub use reorder::{LineAction, copy_lines, paste_lines, reorder_lines};

struct Structure<'a> {
    items: BTreeMap<usize, Item<'a>>,
    quotes: Vec<Range<usize>>,
    blocked: Vec<Range<usize>>,
}

fn structure<'a>(
    src: &'a str,
    base: usize,
    starts: &[usize],
    line: impl Fn(usize) -> &'a str,
) -> Option<Structure<'a>> {
    let body = &src[base..];
    let row_at = |pos: usize| starts.partition_point(|&i| i <= pos) - 1;
    let mut items = BTreeMap::new();
    let mut parents = Vec::new();
    let mut lists = Vec::new();
    let mut quotes = Vec::new();
    let mut blocked = Vec::new();
    let opt = Options::ENABLE_TASKLISTS | Options::ENABLE_MATH | Options::ENABLE_TABLES;
    for (event, span) in Parser::new_ext(body, opt).into_offset_iter() {
        let start = base + span.start;
        let end = base + span.end;
        match event {
            Event::Start(Tag::List(_)) => lists.push(start),
            Event::End(TagEnd::List(_)) => {
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                let row = row_at(start);
                let last = row_at(start + src[start..end].trim_end().len().saturating_sub(1));
                if let Some(item) = Item::parse(
                    line(row),
                    row,
                    last,
                    *lists.last()?,
                    parents.last().copied(),
                ) {
                    items.entry(row).or_insert(item);
                }
                parents.push(row);
            }
            Event::End(TagEnd::Item) => {
                parents.pop();
            }
            Event::Start(Tag::BlockQuote(_)) => quotes.push(start..end),
            Event::Start(Tag::CodeBlock(_) | Tag::Table(_) | Tag::HtmlBlock)
            | Event::DisplayMath(_) => blocked.push(start..end),
            _ => {}
        }
    }
    Some(Structure {
        items,
        quotes,
        blocked,
    })
}

fn quote_prefix(raw: &str) -> Option<(usize, &str, &str)> {
    let mut tail = raw;
    let mut last = None;
    while let Some(rest) = tail.trim_start_matches(' ').strip_prefix('>') {
        last = Some(raw.len() - rest.len() - 1);
        tail = rest.strip_prefix([' ', '\t']).unwrap_or(rest);
    }
    Some((last?, &raw[..raw.len() - tail.len()], tail))
}

pub fn list_edit(
    src: &str,
    selections: &[(Range<usize>, bool)],
    key: ListKey,
    tab: usize,
    hard: bool,
) -> Option<FormatEdit> {
    list_key_edit(src, selections, key, tab, hard, true)
}

/// Keyboard handling keeps blockquote continuation independent of smart lists.
pub fn list_key_edit(
    src: &str,
    selections: &[(Range<usize>, bool)],
    key: ListKey,
    tab: usize,
    hard: bool,
    smart_lists: bool,
) -> Option<FormatEdit> {
    if selections.is_empty() || !(1..=8).contains(&tab) {
        return None;
    }
    let body = properties::body(src);
    let base = src.len() - body.len();
    let starts: Vec<_> = std::iter::once(0)
        .chain(src.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let row_at = |pos: usize| starts.partition_point(|&i| i <= pos) - 1;
    let line = |row: usize| {
        src[starts[row]..starts.get(row + 1).copied().unwrap_or(src.len())]
            .trim_end_matches(['\r', '\n'])
    };
    let mut selected = BTreeSet::new();
    for (r, _) in selections {
        src.get(r.clone())?;
        templates::check_body_position(src, r.start).ok()?;
        let first = row_at(r.start);
        if matches!(key, ListKey::Enter | ListKey::Continue) && first != row_at(r.end) {
            return None;
        }
        selected.extend(first..=row_at(r.end.saturating_sub(usize::from(!r.is_empty()))));
    }
    let comments = if body.contains("%%") {
        crate::delimiters::comments(&crate::references::mask_code(src), base)
    } else {
        vec![]
    };
    if selected.iter().any(|&row| {
        let at = starts[row];
        comments
            .get(comments.partition_point(|r| r.end <= at))
            .is_some_and(|r| r.start < at + line(row).len().max(1))
    }) {
        return None;
    }
    let Structure {
        items,
        quotes,
        blocked,
    } = structure(src, base, &starts, line)?;
    let items = if smart_lists { items } else { BTreeMap::new() };
    let mut changes = Vec::new();
    let mut shifts = columns::Shifts::default();
    let mut cursors = selections.to_vec();
    let hidden = |pos: usize| {
        comments
            .get(comments.partition_point(|r| r.end <= pos))
            .is_some_and(|r| r.contains(&pos))
    };
    if key == ListKey::Backspace {
        // Only intercept a collapsed caret exactly at a structural boundary.
        // Never eat a literal bracketed label or part of the user's text.
        for (r, _) in selections {
            if !r.is_empty() {
                return None;
            }
            let row = row_at(r.start);
            let start = starts[row];
            let raw = line(row);
            let pos = r.start - start;
            if blocked
                .iter()
                .any(|b| b.start < r.start && r.start <= b.end)
            {
                return None;
            }
            let from = if let Some(item) = items.get(&row) {
                let marker = item.marker_at(0);
                let after_marker = marker + item.marker.len() + item.space.len();
                if pos == after_marker {
                    marker
                } else if pos == item.body
                    && item.task.is_some()
                    && matches!(raw[after_marker..pos].trim_end(), "[ ]" | "[x]" | "[X]")
                {
                    after_marker
                } else {
                    return None;
                }
            } else {
                if !quotes
                    .iter()
                    .any(|q| q.start <= r.start && r.start <= q.end)
                {
                    return None;
                }
                let (last, prefix, _) = quote_prefix(raw)?;
                if pos != prefix.len() {
                    return None;
                }
                last
            };
            changes.push((start + from..r.start, String::new()));
        }
    } else if key == ListKey::Renumber {
        // A caret targets its own list. Touch a nested list only when a
        // selected item belongs to it, never just because its parent changed.
        let lists: BTreeSet<_> = selected
            .iter()
            .filter_map(|row| items.get(row))
            .filter(|item| item.number().is_some())
            .map(|item| item.list)
            .collect();
        if lists.is_empty() {
            return None;
        }
        let mut counters = BTreeMap::<usize, u32>::new();
        for item in items.values().filter(|item| lists.contains(&item.list)) {
            let n = item.number()?;
            let at = item.marker_at(starts[item.row]);
            if hidden(at) {
                return None;
            }
            let counter = counters.entry(item.list).or_insert(n);
            if *counter > 999_999_999 {
                return None;
            }
            if n != *counter {
                let digits = item.digits(*counter);
                shifts.add(item, item.row + 1..item.last + 1, digits.len() + 1, line);
                changes.push((at..at + item.marker.len() - 1, digits));
            }
            *counter += 1;
        }
        if changes.is_empty() {
            return Some(FormatEdit {
                range: 0..0,
                text: String::new(),
                selections: cursors,
            });
        }
    } else if matches!(key, ListKey::Enter | ListKey::Continue) {
        let newline = if src.contains("\r\n") { "\r\n" } else { "\n" };
        let mut splits = BTreeSet::new();
        let mut generated = Vec::new();
        let mut numbered = BTreeMap::<usize, (usize, bool, usize)>::new();
        for (r, rev) in &mut cursors {
            let row = row_at(r.start);
            let start = starts[row];
            let raw = line(row);
            if !splits.insert(row)
                || blocked.iter().any(|b| {
                    b.start <= r.start
                        && (r.start < b.end || (r.start == b.end && !src[..b.end].ends_with('\n')))
                })
            {
                return None;
            }
            let mut replace = r.clone();
            let value = if let Some(item) = items.get(&row) {
                if r.start < start + item.body {
                    return None;
                }
                if key == ListKey::Continue {
                    format!("{newline}{}", item.continuation())
                } else if raw[item.body..].trim().is_empty() && r.start == r.end {
                    // A second Enter leaves a list. A nested empty item
                    // returns to its parent, preserving the outer list style.
                    replace = start..start + raw.len();
                    if let Some(parent) = item
                        .parent
                        .and_then(|p| items.get(&p))
                        .filter(|p| p.quote == item.quote)
                    {
                        if parent.number().is_some()
                            && numbered
                                .insert(parent.row, (changes.len(), true, row))
                                .is_some()
                        {
                            return None;
                        }
                        generated.push((changes.len(), parent.row));
                        parent.next(parent.number().map(|n| n + 1))
                    } else {
                        item.quote.to_string()
                    }
                } else {
                    let number = item.number().map(|n| n + 1);
                    if number.is_some()
                        && numbered.insert(row, (changes.len(), false, row)).is_some()
                    {
                        return None;
                    }
                    generated.push((changes.len(), item.row));
                    format!("{newline}{}", item.next(number))
                }
            } else if let Some(item) = items.range(..row).rev().map(|(_, item)| item).find(|item| {
                row <= item.last || (row == item.last + 1 && raw == item.continuation())
            }) && !hidden(item.marker_at(starts[item.row]))
                && let Some(rest) = raw.strip_prefix(item.quote)
                && rest.starts_with([' ', '\t'])
                && !rest.trim_start().starts_with('>')
            {
                let leading = raw.len() - rest.trim_start_matches([' ', '\t']).len();
                if r.start < start + leading {
                    return None;
                }
                if key == ListKey::Continue {
                    format!("{newline}{}", item.continuation())
                } else {
                    if !splits.insert(item.row) {
                        return None;
                    }
                    let number = item.number().map(|n| n + 1);
                    if number.is_some()
                        && numbered
                            .insert(item.row, (changes.len(), false, row))
                            .is_some()
                    {
                        return None;
                    }
                    generated.push((changes.len(), item.row));
                    format!("{newline}{}", item.next(number))
                }
            } else {
                if !quotes
                    .iter()
                    .any(|q| q.start <= r.start && r.start <= q.end)
                {
                    return None;
                }
                let (last, prefix, tail) = quote_prefix(raw)?;
                if r.start < start + prefix.len() {
                    return None;
                }
                if key == ListKey::Enter && tail.trim().is_empty() && r.start == r.end {
                    replace = start + last..start + raw.len();
                    String::new()
                } else {
                    format!("{newline}{prefix}")
                }
            };
            *r = replace.start..replace.start;
            *rev = false;
            changes.push((replace, value));
        }
        // Each Markdown list has its own counter, even when nested. Only
        // advance a contiguous existing sequence, never normalize manual gaps.
        if !numbered.is_empty() {
            let mut repeated = BTreeSet::new();
            let mut previous = BTreeMap::new();
            for item in items.values() {
                if let Some((prev, Some(1))) = previous.insert(item.list, (item.row, item.number()))
                    && item.number() == Some(1)
                {
                    repeated.insert(prev);
                    repeated.insert(item.row);
                }
            }
            let mut counters = BTreeMap::<usize, (u32, u32)>::new();
            for item in items.values() {
                let Some(n) = item.number() else { continue };
                let (prev, delta) = counters.entry(item.list).or_insert((n, 0));
                if hidden(item.marker_at(starts[item.row])) {
                    *delta = 0;
                    continue;
                }
                if prev.checked_add(1) != Some(n) {
                    *delta = 0;
                }
                *prev = n;
                if *delta > 0 && (!splits.contains(&item.row) || numbered.contains_key(&item.row)) {
                    let at = item.marker_at(starts[item.row]);
                    let v = n.checked_add(*delta).filter(|v| *v <= 999_999_999)?;
                    let digits = item.digits(v);
                    let last = numbered.get(&item.row).map_or(item.last, |entry| entry.2);
                    shifts.add(item, item.row + 1..last + 1, digits.len() + 1, line);
                    changes.push((at..at + item.marker.len() - 1, digits));
                }
                if let Some(&(i, exit, split)) = numbered.get(&item.row) {
                    let v = if repeated.contains(&item.row) {
                        1
                    } else {
                        *delta += 1;
                        n.checked_add(*delta).filter(|v| *v <= 999_999_999)?
                    };
                    shifts.add(
                        item,
                        split + 1..item.last + 1,
                        item.digits(v).len() + 1,
                        line,
                    );
                    let lead = if exit { "" } else { newline };
                    changes[i].1 = format!("{lead}{}", item.next(Some(v)));
                }
            }
        }
        // A second caret may split a child while an ancestor gains a digit.
        // Its new sibling follows the same shift as its source header.
        for (index, row) in generated {
            let item = items.get(&row)?;
            shifts.adjust_generated(item, &mut changes[index].1)?;
        }
    } else {
        // Use the nearest stationary sibling as the new parent. When
        // moving multiple siblings the whole selection needs the same level.
        let mut stationary = BTreeMap::new();
        let mut preceding = BTreeMap::new();
        if key == ListKey::Indent {
            for item in items.values() {
                if selected.contains(&item.row) {
                    if let Some(&previous) = stationary.get(&item.list) {
                        preceding.insert(item.row, previous);
                    }
                } else {
                    stationary.insert(item.list, item.row);
                }
            }
        }
        let mut covered = None;
        for &row in &selected {
            if covered.is_some_and(|last| row <= last) {
                continue;
            }
            let item = items.get(&row)?;
            let depth = width(item.indent, 4);
            let parent = item
                .parent
                .and_then(|p| items.get(&p))
                .filter(|p| p.quote == item.quote);
            let step = match key {
                ListKey::Outdent if depth == 0 => return None,
                ListKey::Outdent => parent.map_or(depth.min(if hard { 4 } else { tab }), |p| {
                    depth.saturating_sub(width(p.indent, 4))
                }),
                _ => {
                    if let Some(previous) = preceding.get(&row).and_then(|row| items.get(row)) {
                        // A long ordered marker can be wider than one tab.
                        // Additional indentation of four spaces would instead
                        // form an indented code block in the new parent.
                        let min = width(previous.indent, 4)
                            + previous.marker.len()
                            + previous.space.len().clamp(1, 4);
                        let current = width(item.indent, 4);
                        let existing = items
                            .range(previous.row + 1..row)
                            .map(|(_, i)| i)
                            .find(|child| {
                                child.parent == Some(previous.row) && child.quote == item.quote
                            })
                            .map(|child| width(child.indent, 4));
                        let desired = existing
                            .unwrap_or(current + if hard { 4 } else { tab })
                            .clamp(min, min + 3);
                        desired.saturating_sub(current)
                    } else if hard {
                        4
                    } else {
                        tab
                    }
                }
            };
            if step == 0 {
                return None;
            }
            for (child, &start) in starts.iter().enumerate().take(item.last + 1).skip(item.row) {
                let raw = line(child);
                if raw.trim().is_empty() {
                    continue;
                }
                let rest = raw.strip_prefix(item.quote)?;
                let at = start + item.quote.len();
                if key == ListKey::Indent {
                    changes.push((
                        at..at,
                        if hard && step >= 4 {
                            format!("{}{}", "\t".repeat(step / 4), " ".repeat(step % 4))
                        } else {
                            " ".repeat(step)
                        },
                    ));
                } else {
                    let mut removed = 0;
                    let mut bytes = 0;
                    for b in rest.bytes() {
                        if removed >= step {
                            break;
                        }
                        match b {
                            b' ' => removed += 1,
                            b'\t' => removed += 4 - removed % 4,
                            _ => break,
                        }
                        bytes += 1;
                    }
                    if bytes > 0 {
                        changes.push((at..at + bytes, " ".repeat(removed.saturating_sub(step))));
                    }
                }
            }
            covered = Some(item.last);
        }
    }
    shifts.apply(&starts, line, &mut changes)?;
    changes.sort_by_key(|(r, _)| (r.start, r.end));
    if changes.windows(2).any(|p| p[0].0.end > p[1].0.start) {
        return None;
    }
    let guard_yaml = key == ListKey::Backspace && changes.first()?.0.start == 0;
    lines::apply_prefixes(src, &cursors, changes, guard_yaml).ok()
}
