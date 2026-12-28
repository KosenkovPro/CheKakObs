use super::*;
use headings::{PAGE, page_buttons};
use std::cell::{Cell, Ref, RefCell};

struct Entry {
    id: String,
    marker: usize,
    start: Option<usize>,
    preview: String,
    duplicate: bool,
    code: Option<usize>,
}

pub(super) struct Index {
    entries: Vec<Entry>,
    cache: RefCell<Option<(String, Vec<usize>)>>,
    offset: Cell<usize>,
}

impl Index {
    pub(super) fn new(text: &str) -> Self {
        let markers = vault::block_markers(text);
        let lines: Vec<_> = if markers.is_empty() {
            vec![]
        } else {
            text.lines().collect()
        };
        let mut previous = 0;
        let mut context = None;
        let mut entries: Vec<Entry> = markers
            .into_iter()
            .map(|m| {
                for i in previous..m.row {
                    if !lines[i].trim().is_empty() {
                        context = Some(i);
                    }
                }
                previous = m.row;
                let source = if lines[m.row].trim() == m.id {
                    m.start
                        .or(context)
                        .and_then(|i| lines.get(i))
                        .copied()
                        .unwrap_or("")
                } else {
                    lines[m.row]
                        .trim_end()
                        .strip_suffix(m.id)
                        .unwrap_or_default()
                };
                let mut chars = source.trim().chars();
                let mut preview: String = chars.by_ref().take(120).collect();
                if chars.next().is_some() {
                    preview.push('…');
                }
                Entry {
                    id: m.id.to_owned(),
                    marker: m.row,
                    start: m.start,
                    preview,
                    duplicate: m.duplicate,
                    code: None,
                }
            })
            .collect();
        let mut at = 0;
        let mut row = 0;
        for (index, block) in vault::code_sections(text).into_iter().enumerate() {
            row += text[at..block.range.start]
                .bytes()
                .filter(|&b| b == b'\n')
                .count();
            at = block.range.start;
            let first = block
                .contents
                .lines()
                .map(str::trim)
                .find(|s| !s.is_empty())
                .unwrap_or("");
            let mut chars = first.chars();
            let mut preview: String = chars.by_ref().take(120).collect();
            if chars.next().is_some() {
                preview.push('…');
            }
            entries.push(Entry {
                id: block.language,
                marker: row,
                start: Some(row),
                preview,
                duplicate: false,
                code: Some(index),
            });
        }
        Self {
            entries,
            cache: RefCell::new(None),
            offset: Cell::new(0),
        }
    }

    fn matches(&self, input: &str) -> Ref<'_, [usize]> {
        let input = input.trim();
        let q = input
            .strip_prefix("[[#")
            .and_then(|s| s.strip_suffix("]]"))
            .unwrap_or(input)
            .split('|')
            .next()
            .unwrap_or("")
            .trim()
            .trim_start_matches('#');
        if self
            .cache
            .borrow()
            .as_ref()
            .is_none_or(|(last, _)| last != q)
        {
            self.offset.set(0);
            let line = q.strip_prefix(':').and_then(|s| s.parse::<usize>().ok());
            let folded = q.to_lowercase().replace('ё', "е");
            let mut hits = Vec::new();
            for (i, e) in self.entries.iter().enumerate() {
                let rank = if let Some(language) = q.strip_prefix("code:") {
                    let language = language.trim();
                    (e.code.is_some()
                        && (language.is_empty() || e.id.eq_ignore_ascii_case(language)))
                    .then_some(0)
                } else if e.code.is_some() {
                    None
                } else if let Some(id) = q.strip_prefix("id:") {
                    (id == e.id || id == &e.id[1..]).then_some(0)
                } else if let Some(line) = line {
                    (line == e.marker + 1).then_some(0)
                } else if q.is_empty() || q == "^" || q == e.id || q == &e.id[1..] {
                    Some(0)
                } else if q == "is:duplicate" {
                    e.duplicate.then_some(0)
                } else if q == "is:orphan" {
                    (!e.duplicate && e.start.is_none()).then_some(0)
                } else if e.id.to_ascii_lowercase().contains(&folded) {
                    Some(1)
                } else if !q.starts_with('^')
                    && e.preview.to_lowercase().replace('ё', "е").contains(&folded)
                {
                    Some(2)
                } else {
                    None
                };
                if let Some(rank) = rank {
                    hits.push((rank, i));
                }
            }
            hits.sort_unstable();
            self.cache.replace(Some((
                q.to_owned(),
                hits.into_iter().map(|(_, i)| i).collect(),
            )));
        }
        Ref::map(self.cache.borrow(), |c| c.as_ref().unwrap().1.as_slice())
    }

    fn entry(&self, selected: usize) -> Option<&Entry> {
        if selected >= PAGE {
            return None;
        }
        let cache = self.cache.borrow();
        let hits = &cache.as_ref()?.1;
        self.entries.get(*hits.get(self.offset.get() + selected)?)
    }

    pub(super) fn offset(&self) -> usize {
        self.offset.get()
    }
    pub(super) fn turn(&self, offset: usize) -> bool {
        if self.offset.get().abs_diff(offset) != PAGE
            || self
                .cache
                .borrow()
                .as_ref()
                .is_none_or(|(_, hits)| offset >= hits.len())
        {
            return false;
        }
        self.offset.set(offset);
        true
    }
    pub(super) fn line(&self, query: &str, selected: usize) -> Option<usize> {
        let hits = self.matches(query);
        let e = &self.entries[*hits.get(self.offset.get() + selected)?];
        Some(e.start.unwrap_or(e.marker) + 1)
    }
    pub(super) fn rows(&self, query: &str, lang: vault::UiLanguage) -> Vec<(String, Cmd)> {
        let hits = self.matches(query);
        let offset = self.offset.get();
        let mut rows: Vec<_> = hits
            .iter()
            .skip(offset)
            .take(PAGE)
            .map(|&i| {
                let e = &self.entries[i];
                let flag = if e.code.is_some() {
                    lang.text(" · Код", " · Code")
                } else if e.duplicate {
                    lang.text(" · Повтор", " · Duplicate")
                } else if e.start.is_none() {
                    lang.text(" · Нет блока", " · Orphan")
                } else {
                    ""
                };
                let id: String = e.id.chars().take(80).collect();
                let suffix = if id.len() < e.id.len() { "…" } else { "" };
                (
                    format!(
                        "{} {}   ·   {id}{suffix}{flag}   ·   {}",
                        lang.text("Стр.", "Ln"),
                        e.marker + 1,
                        e.preview
                    ),
                    Cmd::GoToBlock,
                )
            })
            .collect();
        page_buttons(&mut rows, offset, hits.len(), lang);
        rows
    }
}

impl Target {
    fn block_entry(&self, selected: usize) -> Option<&Entry> {
        let JumpIndex::Blocks(index) = self.index()? else {
            return None;
        };
        index.entry(selected)
    }

    pub(crate) fn block_info(&self, selected: usize) -> Option<serde_json::Value> {
        let e = self.block_entry(selected)?;
        if let Some(index) = e.code {
            return Some(serde_json::json!({"status":"code","codeBlock":index,
                "language":e.id.chars().take(256).collect::<String>(),
                "languageTruncated":e.id.chars().nth(256).is_some(),
                "targetLine":e.marker+1,"preview":e.preview}));
        }
        Some(serde_json::json!({
            "id":e.id.chars().take(256).collect::<String>(),
            "idTruncated":e.id.chars().nth(256).is_some(),
            "markerLine":e.marker+1, "targetLine":e.start.unwrap_or(e.marker)+1,
            "status":if e.duplicate {"duplicate"} else if e.start.is_none() {"orphan"} else {"unique"},
            "preview":e.preview
        }))
    }

    pub(crate) fn block_parts(
        &self,
        selected: usize,
        desk: &Desk,
    ) -> Option<(AnyElement, AnyElement)> {
        let e = self.block_entry(selected)?;
        let lang = desk.appearance.language;
        let flag = if e.code.is_some() {
            Some(lang.text("Код", "Code"))
        } else if e.duplicate {
            Some(lang.text("Повтор", "Duplicate"))
        } else if e.start.is_none() {
            Some(lang.text("Нет блока", "Orphan"))
        } else {
            None
        };
        let title = div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(
                div()
                    .truncate()
                    .child(if e.code.is_some() && e.id.is_empty() {
                        lang.text("Без языка", "Unlabelled").to_owned()
                    } else {
                        e.id.chars().take(256).collect::<String>()
                    }),
            )
            .when(!e.preview.is_empty(), |r| {
                r.child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(desk.muted_text())
                        .child(e.preview.clone()),
                )
            });
        let detail = div()
            .flex()
            .gap_2()
            .items_center()
            .when_some(flag, |r, label| {
                r.child(
                    div()
                        .rounded_sm()
                        .px_1()
                        .border_1()
                        .border_color(desk.chrome_line())
                        .child(label),
                )
            })
            .child(format!("{} {}", lang.text("Стр.", "Ln"), e.marker + 1));
        Some((title.into_any_element(), detail.into_any_element()))
    }
}
