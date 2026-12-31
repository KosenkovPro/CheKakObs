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
    comment: Option<comments::Comment>,
    named: Option<Named>,
    shown: RefCell<comments::Snippet>,
}

struct Named {
    end: Option<usize>,
    marker_byte: usize,
    search: String,
}

impl Entry {
    fn line_label(&self) -> String {
        let marker = self.marker + 1;
        let first = self.start.unwrap_or(self.marker) + 1;
        let end = self
            .named
            .as_ref()
            .and_then(|n| n.end)
            .or_else(|| self.comment.as_ref().map(|c| c.end_line))
            .unwrap_or(marker);
        let range = if first == end {
            first.to_string()
        } else {
            format!("{first}–{end}")
        };
        if marker > end {
            format!("{range} · ^{marker}")
        } else {
            range
        }
    }

    fn snippet(&self) -> comments::Snippet {
        self.shown.borrow().clone()
    }

    fn preview_for(&self, needle: &str) -> comments::Snippet {
        if let Some(c) = &self.comment {
            return comments::snippet(&c.flat, needle);
        }
        let query = if self
            .named
            .as_ref()
            .is_some_and(|n| !needle.is_empty() && n.search.contains(needle))
        {
            needle
        } else {
            ""
        };
        comments::snippet(&self.preview, query)
    }
}

pub(super) struct Index {
    entries: Vec<Entry>,
    cache: RefCell<Option<(String, Vec<usize>)>>,
    offset: Cell<usize>,
}

impl Index {
    pub(super) fn named(text: &str) -> Self {
        let markers = vault::block_markers(text);
        let mut entries = Vec::with_capacity(markers.len());
        if !markers.is_empty() {
            let (visible, _) = vault::project_comments(text);
            let mut offsets = vec![0];
            offsets.extend(text.match_indices('\n').map(|(i, _)| i + 1));
            let at = |row: usize| offsets.get(row).copied().unwrap_or(text.len());
            for m in markers {
                let marker_line = &text[at(m.row)..at(m.row + 1)];
                let marker_byte = at(m.row) + marker_line.trim_end().len() - m.id.len();
                let source = if let (Some(first), Some(end)) = (m.start, m.end) {
                    &visible[at(first)..at(end).min(marker_byte)]
                } else {
                    &visible[at(m.row)..marker_byte]
                };
                let preview = vault::suggest::flat_text(source);
                entries.push(Entry {
                    id: m.id.to_owned(),
                    marker: m.row,
                    start: m.start,
                    named: Some(Named {
                        end: m.end,
                        marker_byte,
                        search: preview.to_lowercase().replace('ё', "е"),
                    }),
                    preview,
                    duplicate: m.duplicate,
                    code: None,
                    comment: None,
                    shown: RefCell::default(),
                });
            }
        }
        Self {
            entries,
            cache: RefCell::new(None),
            offset: Cell::new(0),
        }
    }

    pub(super) fn new(text: &str, reading: bool) -> Self {
        let mut index = Self::named(text);
        let entries = &mut index.entries;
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
                named: None,
                shown: RefCell::default(),
                comment: None,
            });
        }
        if !reading {
            for data in comments::collect(text) {
                entries.push(Entry {
                    id: format!("%% {}:{}", data.line, data.column),
                    marker: data.line - 1,
                    start: Some(data.line - 1),
                    preview: String::new(),
                    duplicate: false,
                    code: None,
                    comment: Some(data),
                    named: None,
                    shown: RefCell::default(),
                });
            }
        }
        index
    }

    fn matches(&self, input: &str) -> Ref<'_, [usize]> {
        let input = input.trim();
        let q = if input.starts_with("%%") || input.starts_with("text:") {
            input
        } else {
            input
                .strip_prefix("[[#")
                .and_then(|s| s.strip_suffix("]]"))
                .unwrap_or(input)
                .split('|')
                .next()
                .unwrap_or("")
                .trim()
                .trim_start_matches('#')
        };
        if self
            .cache
            .borrow()
            .as_ref()
            .is_none_or(|(last, _)| last != q)
        {
            self.offset.set(0);
            let line = q.strip_prefix(':').and_then(|s| s.parse::<usize>().ok());
            let folded = comments::query(q);
            let comment_query = folded
                .strip_prefix("%%")
                .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "));
            let mut hits = Vec::new();
            for (i, e) in self.entries.iter().enumerate() {
                let rank = if let Some(search) = &comment_query {
                    e.comment
                        .as_ref()
                        .filter(|c| c.search.contains(search.as_str()))
                        .map(|_| 0)
                } else if e.comment.is_some() {
                    None
                } else if let Some(language) = q.strip_prefix("code:") {
                    let language = language.trim();
                    (e.code.is_some()
                        && (language.is_empty() || e.id.eq_ignore_ascii_case(language)))
                    .then_some(0)
                } else if e.code.is_some() {
                    None
                } else if let Some(text) = folded.strip_prefix("text:") {
                    e.named
                        .as_ref()
                        .filter(|n| n.search.contains(text.trim()))
                        .map(|_| 0)
                } else if let Some(id) = q.strip_prefix("id:") {
                    (id == e.id || id == &e.id[1..]).then_some(0)
                } else if let Some(line) = line {
                    (line == e.marker + 1).then_some(0)
                } else if q.is_empty() || q == "^" || q == e.id || q == &e.id[1..] {
                    Some(0)
                } else if q == "is:unique" {
                    e.start.is_some().then_some(0)
                } else if q == "is:duplicate" {
                    e.duplicate.then_some(0)
                } else if q == "is:orphan" {
                    (!e.duplicate && e.start.is_none()).then_some(0)
                } else if e.id.to_ascii_lowercase().contains(&folded) {
                    Some(1)
                } else if !q.starts_with('^')
                    && e.named.as_ref().is_some_and(|n| n.search.contains(&folded))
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

    pub(super) fn total(&self) -> usize {
        self.cache
            .borrow()
            .as_ref()
            .map_or(0, |(_, hits)| hits.len())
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
    fn needle(&self) -> String {
        self.cache
            .borrow()
            .as_ref()
            .map(|(q, _)| {
                comments::query(
                    q.strip_prefix("%%")
                        .or_else(|| q.strip_prefix("text:"))
                        .unwrap_or(q),
                )
            })
            .unwrap_or_default()
    }

    pub(super) fn rows(&self, query: &str, lang: vault::UiLanguage) -> Vec<(String, Cmd)> {
        let hits = self.matches(query);
        let offset = self.offset.get();
        let needle = self.needle();
        let mut rows: Vec<_> = hits
            .iter()
            .skip(offset)
            .take(PAGE)
            .map(|&i| {
                let e = &self.entries[i];
                e.shown.replace(e.preview_for(&needle));
                let flag = if e.comment.is_some() {
                    lang.text(" · Комментарий", " · Comment")
                } else if e.code.is_some() {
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
                        e.line_label(),
                        e.snippet().text
                    ),
                    Cmd::GoToBlock,
                )
            })
            .collect();
        page_buttons(&mut rows, offset, hits.len(), lang);
        rows
    }
}

pub(super) fn page(
    index: &Index,
    source: &Rope,
    token: &str,
    args: &serde_json::Value,
) -> chekakobs_mcp::Reply {
    use serde_json::json;
    let query = args["query"].as_str().unwrap_or("");
    let hits = index.matches(query);
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    if offset > hits.len() {
        return Err("Offset exceeds block count");
    }
    let limit = args["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
    let needle = index.needle();
    let last = source.byte_to_line_idx(source.len(), LineType::LF);
    let position = |row: usize| {
        if row > last {
            source.len_chars()
        } else {
            source.byte_to_char_idx(source.line_to_byte_idx(row, LineType::LF))
        }
    };
    let records = hits.iter().skip(offset).take(limit).map(|&i| {
        let entry = &index.entries[i];
        let named = entry.named.as_ref().expect("named-only index");
        let preview = entry.preview_for(&needle);
        let marks = preview.marks.iter().map(|r| [r.start,r.end]).collect::<Vec<_>>();
        let marker = named.marker_byte;
        let column = source.byte_to_utf16_idx(marker)
            - source.byte_to_utf16_idx(source.line_to_byte_idx(entry.marker,LineType::LF)) + 1;
        let marker_start = source.byte_to_char_idx(marker);
        json!({"id":entry.id,"status":if entry.duplicate {"duplicate"} else if entry.start.is_none() {"orphan"} else {"unique"},
            "markerLine":entry.marker+1,"markerColumnUtf16":column,"markerStart":marker_start,
            "markerEnd":marker_start+entry.id.chars().count(),"targetLine":entry.start.unwrap_or(entry.marker)+1,
            "endLine":named.end,"start":entry.start.map(position),"end":named.end.map(position),
            "preview":preview.text,"previewRanges":marks})
    });
    let (items, next) = crate::mcp_session::record_page(args, offset, hits.len(), records)?;
    Ok(
        json!({"token":token,"query":query,"offset":offset,"items":items,"total":hits.len(),"nextOffset":next}),
    )
}

impl Target {
    fn block_entry(&self, selected: usize) -> Option<&Entry> {
        let JumpIndex::Blocks(index) = self.index()? else {
            return None;
        };
        index.entry(selected)
    }

    pub(super) fn comment_column(&self, selected: usize) -> Option<usize> {
        Some(self.block_entry(selected)?.comment.as_ref()?.column)
    }

    pub(crate) fn block_info(&self, selected: usize) -> Option<serde_json::Value> {
        let e = self.block_entry(selected)?;
        if let Some(c) = &e.comment {
            let shown = e.snippet();
            let ranges = shown
                .marks
                .iter()
                .map(|r| [r.start, r.end])
                .collect::<Vec<_>>();
            return Some(
                serde_json::json!({"status":"comment","targetLine":e.marker+1,
                "column":c.column,"endLine":c.end_line,"startByte":c.span.start,
                "endByte":c.span.end,"comment":c.index,"preview":shown.text,"previewRanges":ranges}),
            );
        }
        if let Some(index) = e.code {
            return Some(serde_json::json!({"status":"code","codeBlock":index,
                "language":e.id.chars().take(256).collect::<String>(),
                "languageTruncated":e.id.chars().nth(256).is_some(),
                "targetLine":e.marker+1,"preview":e.preview}));
        }
        let shown = e.snippet();
        let ranges = shown
            .marks
            .iter()
            .map(|r| [r.start, r.end])
            .collect::<Vec<_>>();
        let named = e.named.as_ref()?;
        Some(serde_json::json!({
            "endLine":named.end,"markerByte":named.marker_byte,"previewRanges":ranges,
            "id":e.id.chars().take(256).collect::<String>(),
            "idTruncated":e.id.chars().nth(256).is_some(),
            "markerLine":e.marker+1, "targetLine":e.start.unwrap_or(e.marker)+1,
            "status":if e.duplicate {"duplicate"} else if e.start.is_none() {"orphan"} else {"unique"},
            "preview":shown.text
        }))
    }

    pub(crate) fn block_parts(
        &self,
        selected: usize,
        desk: &Desk,
    ) -> Option<(AnyElement, AnyElement)> {
        let e = self.block_entry(selected)?;
        let lang = desk.appearance.language;
        let flag = if e.comment.is_some() {
            Some(lang.text("Комментарий", "Comment"))
        } else if e.code.is_some() {
            Some(lang.text("Код", "Code"))
        } else if e.duplicate {
            Some(lang.text("Повтор", "Duplicate"))
        } else if e.start.is_none() {
            Some(lang.text("Нет блока", "Orphan"))
        } else {
            None
        };
        let shown = e.snippet();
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
            .when(!shown.text.is_empty(), |r| {
                r.child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(desk.muted_text())
                        .child(
                            picker::QuickLabel::paint_fields(
                                &shown.text,
                                "",
                                &shown.marks,
                                &[],
                                desk.appearance.light,
                            )
                            .0,
                        ),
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
            .child(format!("{} {}", lang.text("Стр.", "Ln"), e.line_label()));
        Some((title.into_any_element(), detail.into_any_element()))
    }
}
