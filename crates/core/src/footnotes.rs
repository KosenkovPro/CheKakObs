use crate::{properties, references};
use std::{collections::BTreeMap, ops::Range, sync::LazyLock};

#[derive(Debug, Clone)]
pub struct Footnote {
    pub row: u32,
    pub end_row: u32,
    pub body: Range<usize>,
    pub inline: bool,
    pub uses: Vec<(u32, Range<usize>)>,
}

pub fn footnotes(text: &str) -> Vec<Footnote> {
    if !text.contains('^') {
        return vec![];
    }
    parse(text, &references::mask_code(text))
}

pub(super) fn parse(text: &str, visible: &str) -> Vec<Footnote> {
    if !text.contains('^') {
        return vec![];
    }
    static MARK: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\[\^([^\s\[\]\^]+)\]|\^\[").unwrap());
    let mut defs = BTreeMap::new();
    let mut notes: Vec<Footnote> = vec![];
    let mut references = vec![];
    let start = text.len() - properties::body(text).len();
    let mut previous: Option<usize> = None;
    let mut comment = false;
    for (row, line) in visible.lines().enumerate() {
        let base = line.as_ptr() as usize - visible.as_ptr() as usize;
        if base < start {
            continue;
        }
        let row = row as u32;
        let raw = &text[base..base + line.len()];
        if let Some(i) = previous.take()
            && (raw.starts_with("  ") || raw.starts_with('\t'))
            && !raw.trim().is_empty()
        {
            notes[i].end_row = row;
            notes[i].body.end = base + raw.len();
            previous = Some(i);
            continue;
        }
        let mut comments = line.match_indices("%%").peekable();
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
            while comments.next_if(|(i, _)| *i < m.start()).is_some() {
                comment = !comment
            }
            if comment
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
                if line[..m.start()].trim().is_empty() && line[m.end()..].starts_with(':') {
                    let rest = &raw[m.end() + 1..];
                    let body = base + raw.len() - rest.trim_start().len()..base + raw.len();
                    if let std::collections::btree_map::Entry::Vacant(slot) =
                        defs.entry(label.as_str())
                    {
                        slot.insert(notes.len());
                        previous = Some(notes.len());
                        notes.push(Footnote {
                            row,
                            end_row: row,
                            body,
                            inline: false,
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
                    uses: vec![(row, base + m.start()..base + skip)],
                });
            }
        }
        if comments.count() % 2 == 1 {
            comment = !comment
        }
    }
    for (label, row, r) in references {
        if let Some(&i) = defs.get(label) {
            notes[i].uses.push((row, r))
        }
    }
    notes.sort_by_key(|n| n.uses.first().map_or(usize::MAX, |(_, r)| r.start));
    notes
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
