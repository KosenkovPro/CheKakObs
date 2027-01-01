use super::*;
use crate::search_panel::{SearchOpen, SearchPlace};
use crate::sidebar::link_cursor::{Cursor, EXCERPTS, Step};
mod menu;
pub(crate) use menu::{describe_menu, part_range};

#[derive(Clone)]
pub(crate) enum Action {
    Copy(std::ops::Range<usize>),
    Jump(u32, std::ops::Range<usize>, bool),
    Duplicate(u32, std::ops::Range<usize>),
    Place(u32, std::ops::Range<usize>, SearchPlace),
    Page(usize, usize),
}
impl Action {
    fn open(row: u32, range: std::ops::Range<usize>, body: bool, modifiers: Modifiers) -> Self {
        match crate::sidebar::link_menu::source_open(modifiers) {
            SearchOpen::Place(place) => Self::Place(row, range, place),
            SearchOpen::Duplicate if body => Self::Duplicate(row, range),
            // Preserve Ctrl/Cmd on a marker as edit-in-place.
            SearchOpen::Duplicate => Self::Jump(row, range, true),
            SearchOpen::Current => Self::Jump(row, range, body),
        }
    }
}

pub(crate) struct Entry {
    pub(crate) note: vault::Footnote,
    pub(crate) label: String,
    preview: String,
    search: String,
}
impl Entry {
    pub(crate) fn title(&self, index: usize, lang: vault::UiLanguage) -> String {
        let label = if self.note.inline {
            lang.text("Встроенная", "Inline").to_owned()
        } else {
            format!("[^{}]", self.label)
        };
        if self.note.missing_definition {
            return format!(
                "⚠ {} · {label} · {} {}",
                lang.text("Нет определения", "Missing definition"),
                lang.text("Ссылок", "References"),
                self.note.uses.len()
            );
        }
        let warning = if self.note.duplicate_definition {
            lang.text("⚠ Повторное определение · ", "⚠ Duplicate definition · ")
        } else {
            ""
        };
        format!("{}. {warning}{label}  {}", index + 1, self.preview)
    }
    pub(crate) fn matches(&self, query: &str) -> bool {
        let (mode, rest) = filter_parts(query);
        match mode {
            "is:missing" if !self.note.missing_definition => return false,
            "is:duplicate" if !self.note.duplicate_definition => return false,
            "is:unused" if !self.note.uses.is_empty() => return false,
            _ => {}
        }
        rest.is_empty() || self.search.contains(rest)
    }
}

fn filter_parts(query: &str) -> (&str, &str) {
    let (word, rest) = query.split_once(char::is_whitespace).unwrap_or((query, ""));
    match word {
        "is:missing" | "is:duplicate" | "is:unused" => (word, rest.trim_start()),
        _ => ("", query),
    }
}

#[derive(Default)]
pub(crate) struct Entries {
    pub(crate) missing: usize,
    pub(crate) duplicates: usize,
    pub(crate) unused: usize,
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
        modifiers: Modifiers,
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
            Action::open(*row, range.clone(), false, modifiers)
        } else {
            Action::open(n.row, n.body.clone(), true, modifiers)
        })
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep cursor position, filter and navigation scope explicit"
    )]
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
    let data: Vec<Entry> = vault::footnote_index(text)
        .into_iter()
        .map(|note| {
            let label = note
                .label
                .as_ref()
                .map_or("Встроенная", |r| &text[r.clone()]);
            let body = &text[note.body.clone()];
            let search = if note.missing_definition {
                format!("[^{label}] нет определения missing definition").to_lowercase()
            } else if note.inline {
                format!("{label} inline {body}").to_lowercase()
            } else {
                format!("[^{label}] {body}").to_lowercase()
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
        missing: data.iter().filter(|e| e.note.missing_definition).count(),
        duplicates: data.iter().filter(|e| e.note.duplicate_definition).count(),
        unused: data.iter().filter(|e| e.note.uses.is_empty()).count(),
        data: Arc::new(data),
        filter: Default::default(),
    }
}

impl Desk {
    pub(crate) fn footnote_filters(
        &self,
        mut bar: Div,
        entries: &Entries,
        input: &Entity<InputState>,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let raw = input.read(cx).value();
        let lower = raw.trim().to_lowercase();
        let (active, _) = filter_parts(&lower);
        for (key, title, count) in [
            (
                "is:missing",
                lang.text("Без определения", "Missing"),
                entries.missing,
            ),
            (
                "is:duplicate",
                lang.text("Повторные", "Duplicates"),
                entries.duplicates,
            ),
            (
                "is:unused",
                lang.text("Без ссылок", "Unused"),
                entries.unused,
            ),
        ] {
            let on = active == key;
            if count == 0 && !on {
                continue;
            }
            let input = input.clone();
            let label = format!("{title} · {count}");
            let hover = self.chrome_hover();
            bar = bar.child(
                div()
                    .id(key)
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .cursor_pointer()
                    .text_xs()
                    .rounded_md()
                    .px_1()
                    .py_0p5()
                    .hover(move |d| d.bg(hover))
                    .when(on, |d| d.bg(self.selected()).text_color(self.accent()))
                    .child(label)
                    .on_click(cx.listener(move |_, _, w, cx| {
                        input.update(cx, |field, cx| {
                            if field.is_composing() {
                                return;
                            }
                            let raw = field.value();
                            let query = raw.trim();
                            let lower = query.to_lowercase();
                            let (mode, _) = filter_parts(&lower);
                            let rest = query[mode.len()..].trim_start();
                            let next = if mode == key {
                                rest.to_owned()
                            } else if rest.is_empty() {
                                key.to_owned()
                            } else {
                                format!("{key} {rest}")
                            };
                            if vault::WindowPanel::filter_valid(&next) {
                                field.replace_all(next, w, cx);
                            }
                        })
                    })),
            );
        }
        bar
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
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
                    let target = Action::open(row, range.clone(), body, event.modifiers());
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
                                .on_click(jump(n.row, n.body.clone(), true))
                                .map(|button| {
                                    menu::bind(button, n, None, lang, action.clone(), cx)
                                }),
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
                                .aria_label(format!(
                                    "{} {} {} {}",
                                    lang.text("Упоминание", "Reference"),
                                    j + 1,
                                    lang.text("на строке", "on line"),
                                    row + 1
                                ))
                                .child(format!(
                                    "↩ {} · {} {}",
                                    j + 1,
                                    lang.text("стр.", "line"),
                                    row + 1
                                ))
                                .on_click(jump(*row, range.clone(), false))
                                .map(|button| {
                                    menu::bind(button, n, Some(j), lang, action.clone(), cx)
                                }),
                        ),
                        (i, Some(j)),
                        scroll,
                        self,
                    ),
                );
            }
            if n.uses.is_empty() {
                item = item.child(
                    div()
                        .text_xs()
                        .child(lang.text("Нет упоминаний", "No references")),
                );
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
