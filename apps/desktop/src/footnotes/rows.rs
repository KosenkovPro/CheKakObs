use super::*;
use crate::sidebar::link_cursor::{Cursor, EXCERPTS, Step};
pub(crate) enum Action {
    Jump(u32, std::ops::Range<usize>, bool),
    Duplicate(u32, std::ops::Range<usize>),
    Page(usize, usize),
}
pub(crate) struct Entry {
    pub(crate) note: vault::Footnote,
    label: String,
    preview: String,
    search: String,
}
impl Entry {
    pub(crate) fn title(&self, index: usize, lang: vault::UiLanguage) -> String {
        let label = if self.note.inline { lang.text("Встроенная", "Inline") } else { &self.label };
        format!("{}. {}  {}", index + 1, label, self.preview)
    }
    pub(crate) fn matches(&self, query: &str) -> bool {
        query.is_empty() || self.search.contains(query)
    }
}

#[derive(Default)]
pub(crate) struct Entries {
    pub(crate) data: Arc<Vec<Entry>>,
    filter: std::cell::RefCell<(String, Vec<usize>)>,
}
impl Entries {
    // Reuse the matching indices across paints. Replacing the parsed snapshot
    // also replaces its cache, so indices never refer to a different document.
    pub(crate) fn results(&self, query: &str) -> std::cell::Ref<'_, Vec<usize>> {
        if self.filter.borrow().0 != query {
            let hits = self
                .data
                .iter()
                .enumerate()
                .filter_map(|(i, e)| e.matches(query).then_some(i))
                .collect();
            self.filter.replace((query.to_owned(), hits));
        }
        std::cell::Ref::map(self.filter.borrow(), |f| &f.1)
    }
    pub(crate) fn action(
        &self,
        query: &str,
        cursor: &Cursor,
        start: usize,
        limit: usize,
        secondary: bool,
    ) -> Option<Action> {
        let hits = (!query.is_empty()).then(|| self.results(query));
        let (id, occ) = cursor.selected.unwrap_or((
            match &hits {
                Some(h) => *h.get(start)?,
                None => start,
            },
            None,
        ));
        let rank = match &hits {
            Some(h) => h.binary_search(&id).ok()?,
            None => id,
        };
        if !(start..start + limit).contains(&rank) {
            return None;
        }
        let n = &self.data.get(id)?.note;
        Some(if let Some(j) = occ {
            let (row, range) = n.uses.get(j)?;
            Action::Jump(*row, range.clone(), secondary)
        } else if secondary {
            Action::Duplicate(n.row, n.body.clone())
        } else {
            Action::Jump(n.row, n.body.clone(), true)
        })
    }
    pub(crate) fn step(
        &self,
        query: &str,
        cursor: &Cursor,
        start: usize,
        limit: usize,
        expanded: Option<(usize, usize)>,
        scroll: &ScrollHandle,
        direction: &str,
    ) -> Option<Step> {
        let hits = (!query.is_empty()).then(|| self.results(query));
        cursor.group_step(
            self.data.len(),
            hits.as_deref().map(Vec::as_slice),
            |id| self.data[id].note.uses.len(),
            start,
            limit,
            expanded,
            scroll,
            direction,
        )
    }
}

pub(crate) fn parse(text: &str) -> Entries {
    let data = vault::footnotes(text)
        .into_iter()
        .map(|note| {
            let label = if note.inline {
                "Встроенная"
            } else {
                text[..note.body.start]
                    .rsplit_once('\n')
                    .map_or(&text[..note.body.start], |(_, last)| last)
                    .trim()
                    .trim_end_matches(':')
            };
            let body = &text[note.body.clone()];
            let search = if note.inline {
                format!("{label} inline {body}").to_lowercase()
            } else {
                format!("{label} {body}").to_lowercase()
            };
            let mut preview: String = body.chars().take(500).collect();
            if preview.len() < body.len() {
                preview.push('…');
            }
            Entry {
                note,
                label: label.to_owned(),
                preview,
                search,
            }
        })
        .collect();
    Entries {
        data: Arc::new(data),
        filter: Default::default(),
    }
}

impl Desk {
    pub(crate) fn render_footnotes(
        &self,
        notes: &Entries,
        cursor: &Cursor,
        scroll: &ScrollHandle,
        display_start: usize,
        limit: usize,
        expanded: Option<(usize, usize)>,
        query: &str,
        action: impl Fn(&mut Desk, Action, &mut Window, &mut Context<Desk>) + Clone + 'static,
        cx: &Context<Self>,
    ) -> (Vec<Div>, usize) {
        let lang = self.appearance.language;
        let accent = self.accent();
        let hover = self.chrome_hover();
        let mut rows = vec![];
        let hits = (!query.is_empty()).then(|| notes.results(query));
        let count = hits.as_ref().map_or(notes.data.len(), |v| v.len());
        for pos in display_start..(display_start + limit).min(count) {
            let i = hits.as_ref().map_or(pos, |v| v[pos]);
            let entry = &notes.data[i];
            let n = &entry.note;
            let jump = |row: u32, range: std::ops::Range<usize>, body: bool| {
                let action = action.clone();
                cx.listener(move |d, event: &ClickEvent, w, cx| {
                    let secondary = event.modifiers().control || event.modifiers().platform;
                    let target = if body && secondary {
                        Action::Duplicate(row, range.clone())
                    } else {
                        Action::Jump(row, range.clone(), body || secondary)
                    };
                    action(d, target, w, cx)
                })
            };
            let title = entry.title(i, lang);
            let mut item = div()
                .border_b_1()
                .border_color(self.chrome_line())
                .pb_2()
                .child(
                    cursor.row(
                        div().child(
                            div()
                                .id(("window-footnote", i))
                                .aria_label(title.clone())
                                .role(Role::Button)
                                .p_2()
                                .cursor_pointer()
                                .rounded_md()
                                .hover(move |d| d.bg(hover))
                                .child(title)
                                .on_click(jump(n.row, n.body.clone(), true)),
                        ),
                        (i, None),
                        scroll,
                        self,
                    ),
                );
            let mut uses = div().flex().flex_wrap().gap_1().text_color(accent);
            let start = expanded.filter(|(k, _)| *k == i).map_or(0, |(_, at)| at);
            for (j, (row, range)) in n.uses.iter().enumerate().skip(start).take(EXCERPTS) {
                uses = uses.child(
                    cursor.row(
                        div().child(
                            div()
                                .id((SharedString::from(format!("window-use-{i}")), j))
                                .role(Role::Button)
                                .px_1()
                                .cursor_pointer()
                                .hover(move |d| d.bg(hover))
                                .aria_label(format!("{} {} {} {}", lang.text("Упоминание", "Reference"), j + 1, lang.text("на строке", "on line"), row + 1))
                                .child(format!("↩ {} · {} {}", j + 1, lang.text("стр.", "line"), row + 1))
                                .on_click(jump(*row, range.clone(), false)),
                        ),
                        (i, Some(j)),
                        scroll,
                        self,
                    ),
                );
            }
            if n.uses.is_empty() {
                item = item.child(div().text_xs().child(lang.text("Нет упоминаний", "No references")));
            }
            for (key, label, to) in [
                ("prev", "←", start.checked_sub(EXCERPTS)),
                (
                    "next",
                    "→",
                    (start + EXCERPTS < n.uses.len()).then_some(start + EXCERPTS),
                ),
            ] {
                if let Some(to) = to {
                    let action = action.clone();
                    uses = uses.child(
                        div()
                            .id((SharedString::from(format!("window-use-{key}")), i))
                            .aria_label(if key == "prev" {
                                lang.text("Предыдущие упоминания", "Previous references")
                            } else {
                                lang.text("Следующие упоминания", "Next references")
                            })
                            .role(Role::Button)
                            .px_1()
                            .cursor_pointer()
                            .child(label)
                            .on_click(cx.listener(move |d, _, w, cx| {
                                action(d, Action::Page(i, to), w, cx)
                            })),
                    );
                }
            }
            rows.push(item.child(uses));
        }

        (rows, count)
    }
}
