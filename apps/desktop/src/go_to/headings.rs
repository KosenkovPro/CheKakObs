use super::*;
use serde_json::{Value, json};
use std::cell::{Cell, Ref, RefCell};

pub(super) const PAGE: usize = 100;

pub(super) struct Index {
    headings: Vec<vault::NavigationHeading>,
    parents: Vec<Option<usize>>,
    titles: Vec<String>,
    markup: Vec<Option<String>>,
    offset: Cell<usize>,
    leaf: RefCell<String>,
    cache: RefCell<Option<(String, Vec<usize>)>>,
}

impl Index {
    pub(super) fn new(text: &str) -> Self {
        let headings = vault::navigation_outline(text);
        let mut path = Vec::new();
        let mut parents = Vec::with_capacity(headings.len());
        for (i, h) in headings.iter().enumerate() {
            path.truncate(h.depth);
            parents.push(path.last().copied());
            path.push(i);
        }
        let titles = headings
            .iter()
            .map(|h| vault::heading_key(&h.title).replace('ё', "е"))
            .collect();
        let markup = headings
            .iter()
            .map(|h| {
                (h.source_title != h.title)
                    .then(|| vault::heading_key(&h.source_title).replace('ё', "е"))
            })
            .collect();
        Self {
            titles,
            markup,
            headings,
            parents,
            offset: Cell::new(0),
            leaf: RefCell::default(),
            cache: RefCell::new(None),
        }
    }

    fn ancestors(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.parents[i], |&p| self.parents[p])
    }

    fn search(&self, query: &str) -> Vec<usize> {
        let rank = |parents: &[String], leaf: &str| {
            let mut scored: Vec<_> = self
                .titles
                .iter()
                .enumerate()
                .filter_map(|(i, title)| {
                    let mut path = self.ancestors(i);
                    if !parents.iter().rev().all(|wanted| {
                        path.next().is_some_and(|p| {
                            self.titles[p] == *wanted || self.markup[p].as_ref() == Some(wanted)
                        })
                    }) {
                        return None;
                    }
                    if self.markup[i].as_deref() == Some(leaf) {
                        return Some(((0, 0, 0), i));
                    }
                    hotkeys::score_normalized(title, title, leaf).map(|score| (score, i))
                })
                .collect();
            scored.sort_unstable();
            scored.into_iter().map(|(_, i)| i).collect::<Vec<_>>()
        };
        if let Some(mut parts) = vault::heading_fragment_parts(query)
            && parts.len() <= 64
            && parts.iter().all(|part| !part.is_empty())
        {
            for part in &mut parts {
                if part.contains('ё') {
                    *part = part.replace('ё', "е");
                }
            }
            if let Some((leaf, parents)) = parts.split_last() {
                let hits = rank(parents, leaf);
                if !hits.is_empty() || leaf == query {
                    self.leaf.replace(leaf.clone());
                    return hits;
                }
            }
        }
        // Literal hash in an ordinary title such as C#.
        self.leaf.replace(query.to_owned());
        rank(&[], query)
    }

    fn matches(&self, query: &str) -> Ref<'_, [usize]> {
        let query = query.trim();
        let query = query
            .strip_prefix("[[#")
            .and_then(|q| q.strip_suffix("]]"))
            .map(|q| q.split_once('|').map_or(q, |(target, _)| target))
            .unwrap_or(query)
            .trim_start_matches('#')
            .trim();
        let query = vault::heading_key(query).replace('ё', "е");
        if self
            .cache
            .borrow()
            .as_ref()
            .is_none_or(|(q, _)| *q != query)
        {
            self.offset.set(0);
            self.leaf.borrow_mut().clear();
            let hits = if query.is_empty() {
                (0..self.headings.len()).collect()
            } else if let Some(line) = query
                .strip_prefix(':')
                .and_then(|s| s.parse::<usize>().ok())
            {
                self.headings
                    .binary_search_by_key(&line, |h| h.row + 1)
                    .ok()
                    .into_iter()
                    .collect()
            } else {
                self.search(&query)
            };
            self.cache.replace(Some((query, hits)));
        }
        Ref::map(self.cache.borrow(), |c| c.as_ref().unwrap().1.as_slice())
    }

    pub(super) fn total(&self) -> usize {
        self.cache
            .borrow()
            .as_ref()
            .map_or(0, |(_, hits)| hits.len())
    }

    fn result(&self, selected: usize) -> Option<usize> {
        if selected >= PAGE {
            return None;
        }
        self.cache
            .borrow()
            .as_ref()?
            .1
            .get(self.offset.get() + selected)
            .copied()
    }

    pub(super) fn parts(&self, selected: usize, d: &Desk) -> Option<(AnyElement, AnyElement)> {
        let i = self.result(selected)?;
        let h = &self.headings[i];
        let lang = d.appearance.language;
        let mut trail = self
            .ancestors(i)
            .map(|p| self.headings[p].title.as_str())
            .collect::<Vec<_>>();
        trail.reverse();
        let title = if h.title.is_empty() {
            lang.text("Без названия", "Untitled")
        } else {
            &h.title
        };
        let marks = crate::outline::heading_ranges(&h.title, &self.leaf.borrow(), true);
        let (text, _) =
            picker::QuickLabel::paint_fields(title, "", &marks, &[], d.appearance.light);
        let name = div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(div().truncate().child(text))
            .when(!trail.is_empty(), |row| {
                row.child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(d.muted_text())
                        .child(trail.join(" › ")),
                )
            });
        let detail = div()
            .flex()
            .items_center()
            .gap_2()
            .text_xs()
            .child(
                div()
                    .rounded_sm()
                    .px_1()
                    .border_1()
                    .border_color(d.chrome_line())
                    .child(format!("H{}", h.level)),
            )
            .when(h.nested, |d| d.child(lang.text("Вложенный", "Nested")))
            .child(format!("{} {}", lang.text("Стр.", "Ln"), h.row + 1));
        Some((name.into_any_element(), detail.into_any_element()))
    }

    pub(super) fn info(&self, selected: usize) -> Option<Value> {
        let i = self.result(selected)?;
        let h = &self.headings[i];
        let mut ancestors = self
            .ancestors(i)
            .map(|p| {
                let parent = &self.headings[p];
                json!({"title":parent.title,"level":parent.level,"line":parent.row+1})
            })
            .collect::<Vec<_>>();
        ancestors.reverse();
        let ranges = crate::outline::heading_ranges(&h.title, &self.leaf.borrow(), true)
            .into_iter()
            .map(|r| [r.start, r.end])
            .collect::<Vec<_>>();
        Some(
            json!({"title":h.title,"level":h.level,"line":h.row+1,"depth":h.depth,"nested":h.nested,
            "syntax":if h.underline.is_some() {"setext"} else {"atx"},
            "ancestors":ancestors,"titleRanges":ranges}),
        )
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

    pub(super) fn nested_line(&self, line: usize) -> bool {
        self.headings
            .binary_search_by_key(&line, |h| h.row + 1)
            .is_ok_and(|i| self.headings[i].nested)
    }

    pub(super) fn line(&self, query: &str, index: usize) -> Option<usize> {
        let hits = self.matches(query);
        hits.get(self.offset.get() + index)
            .map(|&i| self.headings[i].row + 1)
    }

    pub(super) fn rows(&self, query: &str, lang: vault::UiLanguage) -> Vec<(String, Cmd)> {
        let short = |text: &str, limit: usize| {
            let mut chars = text.chars();
            let mut s: String = chars.by_ref().take(limit).collect();
            if chars.next().is_some() {
                s.push('…');
            }
            s
        };
        let hits = self.matches(query);
        let offset = self.offset.get();
        let mut rows: Vec<_> = hits
            .iter()
            .skip(offset)
            .take(PAGE)
            .map(|&i| {
                let h = &self.headings[i];
                let title = if h.title.is_empty() {
                    lang.text("Без названия", "Untitled").to_owned()
                } else {
                    short(&h.title, 90)
                };
                let mut trail: Vec<_> = self
                    .ancestors(i)
                    .map(|p| short(&self.headings[p].title, 32))
                    .collect();
                trail.reverse();
                let parent = if trail.is_empty() {
                    String::new()
                } else {
                    format!("   ·   {}", trail.join(" › "))
                };
                (
                    format!(
                        "H{}   {} {}   ·   {title}{parent}",
                        h.level,
                        lang.text("Стр.", "Ln"),
                        h.row + 1
                    ),
                    Cmd::GoToHeading,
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
    args: &Value,
) -> Result<Value, &'static str> {
    let query = args["query"].as_str().unwrap_or("");
    let hits = index.matches(query);
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    if offset > hits.len() {
        return Err("Offset exceeds heading count");
    }
    let limit = args["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
    let last = source.byte_to_line_idx(source.len(), LineType::LF);
    let position = |row: usize| {
        if row > last {
            source.len_chars()
        } else {
            source.byte_to_char_idx(source.line_to_byte_idx(row, LineType::LF))
        }
    };
    let records = hits.iter().skip(offset).take(limit).map(|&i| {
        let h = &index.headings[i];
        let parent = index.parents[i].map(|p| &index.headings[p]);
        let mut ancestor_lines: Vec<_> = index.ancestors(i).map(|p| index.headings[p].row + 1).collect();
        ancestor_lines.reverse();
        json!({"title":h.title, "line":h.row+1, "level":h.level, "depth":h.depth, "nested":h.nested,
            "start":position(h.row), "bodyStart":position(h.underline.unwrap_or(h.row)+1),
            "end":position(h.end), "ancestorLines":ancestor_lines, "parentLine":parent.map(|p|p.row+1), "parentTitle":parent.map(|p|&p.title),
            "syntax":if h.underline.is_some() {"setext"} else {"atx"},
            "underlineLine":h.underline.map(|r|r+1)})
    });
    let (items, next) = crate::mcp_session::record_page(args, offset, hits.len(), records)?;
    Ok(
        json!({"token":token,"query":query,"offset":offset,"total":hits.len(),"items":items,"nextOffset":next}),
    )
}

pub(super) fn page_buttons(
    rows: &mut Vec<(String, Cmd)>,
    offset: usize,
    total: usize,
    lang: vault::UiLanguage,
) {
    if offset + PAGE < total {
        rows.push((
            format!(
                "{}  {}–{} →",
                lang.text("Далее", "Next"),
                offset + PAGE + 1,
                (offset + 2 * PAGE).min(total)
            ),
            Cmd::Page(offset + PAGE),
        ));
    }
    if offset > 0 {
        rows.push((
            format!(
                "← {}  {}–{}",
                lang.text("Назад", "Previous"),
                offset - PAGE + 1,
                offset
            ),
            Cmd::Page(offset - PAGE),
        ));
    }
}
