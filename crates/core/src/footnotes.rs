use crate::{properties, references};
use std::{collections::BTreeMap, ops::Range, sync::LazyLock};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Footnote {
    pub row: u32,
    pub end_row: u32,
    /// Navigation target. Missing definitions use the first reference.
    pub body: Range<usize>,
    pub missing_definition: bool,
    pub inline: bool,
    /// Definition or first unresolved reference label, without [^ and ].
    pub label: Option<Range<usize>>,
    pub duplicate_definition: bool,
    pub uses: Vec<(u32, Range<usize>)>,
}

pub fn footnotes(text: &str) -> Vec<Footnote> {
    if !text.contains('^') {
        return vec![];
    }
    let (source, _) = crate::delimiters::project(text);
    parse(&source, &references::mask_code(&source))
}

/// Keep unresolved references separate from the numbered reading projection.
pub fn footnote_index(text: &str) -> Vec<Footnote> {
    if !text.contains('^') {
        return Vec::new();
    }
    let (source, _) = crate::delimiters::project(text);
    let start = source.len() - properties::body(&source).len();
    scan(&source, &references::mask_code(&source), start, true)
}

pub(super) fn parse(text: &str, visible: &str) -> Vec<Footnote> {
    parse_from(text, visible, text.len() - properties::body(text).len())
}
pub(super) fn parse_from(text: &str, visible: &str, start: usize) -> Vec<Footnote> {
    scan(text, visible, start, false)
}

fn scan(text: &str, visible: &str, start: usize, include_missing: bool) -> Vec<Footnote> {
    if !text.contains('^') {
        return vec![];
    }
    static MARK: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\[\^([^\s\[\]\^]+)\]|\^\[").unwrap());
    let mut defs = BTreeMap::new();
    let mut notes: Vec<Footnote> = vec![];
    let mut references = vec![];
    let mut paragraph_break = false;
    let mut previous: Option<usize> = None;
    // All callers project paired comments at byte-identical offsets before
    // masking code. Ignore markers inside an actual link, e.g. [[^block]].
    let mut links = crate::graph::visible_links(text, visible).peekable();
    for (row, line) in visible.lines().enumerate() {
        let base = line.as_ptr() as usize - visible.as_ptr() as usize;
        if base < start {
            continue;
        }
        let row = row as u32;
        let raw = &text[base..base + line.len()];
        if let Some(i) = previous.take() {
            // Commit blank lines only if the next paragraph belongs to the definition.
            if raw.trim().is_empty() {
                paragraph_break = true;
                previous = Some(i);
                continue;
            }
            let indent = if paragraph_break { "    " } else { "  " };
            paragraph_break = false;
            if raw.starts_with(indent) || raw.starts_with('\t') {
                notes[i].end_row = row;
                notes[i].body.end = base + raw.len();
                previous = Some(i);
                continue;
            }
        }
        let mut pairs = BTreeMap::new();
        if line.contains("^[") {
            let mut stack = vec![];
            let mut escape = false;
            for (i, c) in line.char_indices() {
                if escape {
                    escape = false;
                    continue;
                }
                match c {
                    '\\' => escape = true,
                    '[' => stack.push(i),
                    ']' => {
                        if let Some(open) = stack.pop()
                            && open > 0
                            && line.as_bytes()[open - 1] == b'^'
                        {
                            pairs.insert(open, i);
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut skip = 0;
        for cap in MARK.captures_iter(line) {
            let m = cap.get(0).unwrap();
            let at = base + m.start();
            while links.peek().is_some_and(|(r, ..)| r.end <= at) {
                links.next();
            }
            if links.peek().is_some_and(|(r, ..)| r.contains(&at))
                || m.start() < skip
                || line[..m.start()]
                    .bytes()
                    .rev()
                    .take_while(|b| *b == b'\\')
                    .count()
                    % 2
                    != 0
            {
                continue;
            }
            if let Some(label) = cap.get(1) {
                if raw[..m.start()].trim().is_empty() && line[m.end()..].starts_with(':') {
                    let rest = &raw[m.end() + 1..];
                    let body = base + raw.len() - rest.trim_start().len()..base + raw.len();
                    if let Some(&i) = defs.get(label.as_str()) {
                        let existing: &mut Footnote = &mut notes[i];
                        existing.duplicate_definition = true;
                    } else {
                        defs.insert(label.as_str(), notes.len());
                        previous = Some(notes.len());
                        notes.push(Footnote {
                            row,
                            end_row: row,
                            body,
                            inline: false,
                            missing_definition: false,
                            label: Some(base + label.start()..base + label.end()),
                            duplicate_definition: false,
                            uses: vec![],
                        });
                    }
                    break;
                }
                references.push((label.as_str(), row, base + m.start()..base + m.end()));
            } else if let Some(&end) = pairs.get(&(m.end() - 1)) {
                skip = end + 1;
                notes.push(Footnote {
                    row,
                    end_row: row,
                    body: base + m.end()..base + end,
                    inline: true,
                    missing_definition: false,
                    label: None,
                    duplicate_definition: false,
                    uses: vec![(row, base + m.start()..base + skip)],
                });
            }
        }
    }
    for (label, row, r) in references {
        if let Some(&i) = defs.get(label) {
            notes[i].uses.push((row, r))
        } else if include_missing {
            defs.insert(label, notes.len());
            notes.push(Footnote {
                row,
                end_row: row,
                label: Some(r.start + 2..r.end - 1),
                body: r.clone(),
                inline: false,
                missing_definition: true,
                duplicate_definition: false,
                uses: vec![(row, r)],
            });
        }
    }
    notes.sort_by_key(|n| {
        (
            n.missing_definition,
            n.uses.first().map_or(usize::MAX, |(_, r)| r.start),
        )
    });
    notes
}

mod convert;
pub use convert::{convert_footnote, define_footnote, footnote_labels};

fn free_labels(text: &str) -> impl Iterator<Item = String> + use<> {
    // Reserve even unresolved mentions so a new definition never binds them.
    let used = text
        .match_indices("[^")
        .filter_map(|(i, _)| {
            let rest = &text[i + 2..];
            let n = rest
                .as_bytes()
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            (rest.as_bytes().get(n) == Some(&b']'))
                .then(|| rest[..n].parse::<usize>().ok())
                .flatten()
        })
        .collect::<std::collections::BTreeSet<_>>();
    (1..)
        .filter(move |n| !used.contains(n))
        .map(|n| format!("[^{n}]"))
}

fn fresh_label(text: &str) -> String {
    free_labels(text).next().unwrap()
}
mod reading;
pub(super) use reading::Explanation;

/// Build one undoable Markdown change. A named footnote annotates the end
/// of the selection. Inline syntax wraps the selected explanation in place.
pub fn insert_footnote(
    text: &str,
    selections: &[(Range<usize>, bool)],
    inline: bool,
) -> crate::Result<crate::FormatEdit> {
    let mut ordered = selections.to_vec();
    ordered.sort_by_key(|(r, _)| (r.start, r.end));
    let invalid = "Здесь нельзя вставить сноску";
    let body = properties::body(text);
    if ordered.is_empty()
        || ordered.windows(2).any(|w| {
            w[0].0.end > w[1].0.start || w[0].0.start == w[1].0.start || w[0].0.end == w[1].0.end
        })
    {
        return Err("Выберите непересекающиеся места для сносок".into());
    }
    if ordered[0].0.start < text.len() - body.len()
        || ((text.starts_with("---\n") || text.starts_with("---\r\n")) && body.len() == text.len())
    {
        return Err("Вставьте сноску в текст заметки после свойств".into());
    }
    let (projected, _) = crate::delimiters::project(text);
    let visible = references::mask_code(&projected);
    let notes = parse(&projected, &visible);
    let links: Vec<_> = crate::graph::visible_links(text, &visible)
        .map(|(r, _, _)| r)
        .collect();
    let mut labels = (!inline).then(|| free_labels(text));
    let mut candidate = String::new();
    let mut markers = Vec::with_capacity(ordered.len());
    let mut focus = Vec::with_capacity(ordered.len());
    let mut last = 0;
    for (selection, reversed) in &ordered {
        let selected = text.get(selection.clone()).ok_or("Выделение изменилось")?;
        let at = if inline {
            selection.start
        } else {
            selection.end
        };
        if notes.iter().any(|note| {
            (!note.inline && (note.body.start..=note.body.end).contains(&at))
                || note.uses.iter().any(|(_, r)| {
                    (r.start < at && at < r.end)
                        || (inline && selection.start < r.end && selection.end > r.start)
                })
        }) {
            return Err("Вложенные сноски не поддерживаются".into());
        }
        if links.iter().any(|link| {
            (link.start < at && at < link.end)
                || (link.start < selection.end && selection.end < link.end)
        }) {
            return Err(invalid.into());
        }
        candidate.push_str(&text[last..at]);
        let start = candidate.len();
        if let Some(labels) = &mut labels {
            candidate.push_str(&labels.next().unwrap());
        } else {
            if selected.contains(['\n', '\r']) {
                return Err("Встроенная сноска занимает одну строку".into());
            }
            candidate.push_str("^[");
            candidate.push_str(selected);
            candidate.push(']');
            focus.push((start + 2..start + 2 + selected.len(), *reversed));
        }
        markers.push(start..candidate.len());
        last = selection.end;
    }
    let from = markers[0].start;
    let to = if inline { last } else { text.len() };
    candidate.push_str(&text[last..to]);
    if !inline {
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        if !candidate.ends_with('\n') {
            candidate.push_str(newline);
        }
        if !candidate.ends_with(&format!("{newline}{newline}")) {
            candidate.push_str(newline);
        }
        for (i, marker) in markers.iter().enumerate() {
            candidate.extend_from_within(marker.clone());
            candidate.push_str(": ");
            let at = candidate.len();
            focus.push((at..at, false));
            if i + 1 < markers.len() || text.ends_with('\n') {
                candidate.push_str(newline);
            }
        }
    }
    let end = candidate.len();
    candidate.push_str(&text[to..]);
    // Validate the final projection once. A single hidden or escaped marker
    // invalidates the entire change before it reaches any editor.
    let actual: BTreeMap<_, _> = footnotes(&candidate)
        .into_iter()
        .filter(|note| note.inline == inline && !note.duplicate_definition && note.uses.len() == 1)
        .map(|note| (note.uses[0].1.start, (note.uses[0].1.end, note.body)))
        .collect();
    for (marker, (body, _)) in markers.iter().zip(&focus) {
        if actual.get(&marker.start) != Some(&(marker.end, body.clone())) {
            return Err(invalid.into());
        }
    }
    Ok(crate::FormatEdit {
        range: from..to,
        text: candidate[from..end].to_owned(),
        selections: focus,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reading_numbers_and_returns() {
        let d = tempfile::tempdir().unwrap();
        let mut v = crate::Vault::open(d.path()).unwrap();
        let source = "Текст[^имя] ^[здесь] [^нет]\nЕщё[^имя]\n[^имя]: один\n  два";
        v.create("Чтение.md", source).unwrap();
        let rows = v.reading("Чтение.md").unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].text, "Текст[1] [2] [^нет]");
        assert_eq!(rows[1].text, "Ещё[1]");
        assert_eq!(rows[2].text, "1. один два  ↩1  ↩2");
        assert_eq!(rows[3].text, "2. здесь  ↩");
        assert!(matches!(rows[2].spans[1].1, crate::Inline::Return(0, 1)));
        assert_eq!(v.read("Чтение.md").unwrap().text, source);
    }
    #[test]
    fn positions_order_and_code() {
        let s = "---\nx: ^[yaml]\n---\n🧭[^名] ^[текст [[А]]] [^1] [^名]\n[^1]: один\n[^名]: два\n  три\n`^[код]` \\[^1] %% [^1] %%\n~~~\n^[x]\n~~~";
        let n = footnotes(s);
        assert_eq!(n.len(), 3);
        assert_eq!(n[0].uses.len(), 2);
        assert_eq!(n[0].row, 5);
        assert_eq!(n[0].end_row, 6);
        assert_eq!(&s[n[0].body.clone()], "два\n  три");
        assert_eq!(&s[n[1].body.clone()], "текст [[А]]");
        assert_eq!(&s[n[2].body.clone()], "один");
        assert_eq!(n[2].uses.len(), 1);
    }
}
