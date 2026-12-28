use super::*;
use std::collections::BTreeSet;

pub(super) const PAGE: usize = 10;

pub(super) fn label(value: vault::SpellingLanguages, lang: vault::UiLanguage) -> &'static str {
    match value {
        vault::SpellingLanguages::Both => lang.text("Оба", "Both"),
        vault::SpellingLanguages::Ru => lang.text("Русский", "Russian"),
        vault::SpellingLanguages::En => lang.text("Английский", "English"),
    }
}

pub(super) struct Panel {
    pub(super) open: bool,
    pub(super) row: Option<usize>,
    pub(super) generation: Option<u64>,
    pub(super) input: Entity<InputState>,
    pub(super) offset: usize,
    words: Option<Arc<BTreeSet<String>>>,
    query: String,
    matches: Vec<String>,
    message: String,
    removed: Option<(String, u64)>,
}

impl Panel {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Preferences>) -> Self {
        let input = cx.new(|cx| InputState::new(w, cx));
        cx.subscribe(
            &input,
            |s, _, ev: &gpui_component::input::InputEvent, cx| {
                if matches!(ev, gpui_component::input::InputEvent::Change) {
                    s.dictionary.offset = 0;
                    s.dictionary.message.clear();
                    cx.notify();
                }
            },
        )
        .detach();
        Self {
            open: false,
            row: None,
            generation: None,
            input,
            offset: 0,
            words: None,
            query: String::new(),
            matches: vec![],
            message: String::new(),
            removed: None,
        }
    }

    pub(super) fn count(&self) -> usize {
        self.matches.len()
    }

    pub(super) fn page(&mut self, next: bool) {
        if next && self.offset + PAGE < self.count() {
            self.offset += PAGE;
        }
        if !next {
            self.offset = self.offset.saturating_sub(PAGE);
        }
    }

    pub(super) fn render(
        &mut self,
        desk: &Desk,
        lang: vault::UiLanguage,
        border: Rgba,
        accent: Rgba,
        cx: &Context<Preferences>,
    ) -> Div {
        let generation = desk.spelling_generation.get();
        let reload = self.generation != Some(generation);
        if reload {
            if self
                .removed
                .as_ref()
                .is_some_and(|(_, version)| *version != generation)
            {
                self.removed = None;
            }
            self.generation = Some(generation);
            self.words = match desk.v.spelling_dictionary() {
                Ok(words) => Some(Arc::new(words)),
                Err(err) => {
                    self.message = err;
                    None
                }
            };
        }
        let query = self.input.read(cx).value().trim().to_lowercase();
        if reload || self.query != query {
            self.query = query.clone();
            self.matches = self
                .words
                .iter()
                .flat_map(|words| words.iter())
                .filter(|w| w.contains(&query))
                .cloned()
                .collect();
            self.offset = self
                .offset
                .min(self.matches.len().saturating_sub(1) / PAGE * PAGE);
        }
        let name = lang.text("Найти или добавить слово", "Find or add a word");
        let control = |id: usize, text: String, aria: String| {
            div()
                .id(("dictionary-button", id))
                .tab_index(0)
                .role(Role::Button)
                .aria_label(aria)
                .flex_none()
                .cursor_pointer()
                .rounded_md()
                .py_1()
                .px_2()
                .text_color(accent)
                .focus_visible(|d| d.underline())
                .hover(move |d| d.bg(border))
                .child(text)
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_1()
            .py_2()
            .text_sm()
            .border_b_1()
            .border_color(border);
        let mut tools = div().flex().items_center().gap_1().child(
            div()
                .min_w_0()
                .flex_1()
                .child(Input::new(&self.input).aria_label(name)),
        );
        if let Some(words) = self.words.clone()
            && !query.is_empty()
            && !words.contains(&query)
            && !self.input.read(cx).is_composing()
        {
            let add = lang.text("Добавить", "Add");
            tools = tools.child(
                control(PAGE, add.into(), format!("{add} · {query}")).on_click(
                    cx.listener(move |s, _, w, cx| s.edit_word(&words, &query, Edit::Add, w, cx)),
                ),
            );
        }
        let refresh = lang.text("Обновить", "Refresh");
        tools = tools.child(
            control(PAGE + 1, "↻".into(), refresh.into()).on_click(cx.listener(|s, _, _, cx| {
                s.dictionary.generation = None;
                s.dictionary.message.clear();
                cx.notify();
            })),
        );
        panel = panel.child(div().text_xs().child(name)).child(tools);
        if !self.message.is_empty() {
            panel = panel.child(self.message.clone());
        }
        let Some(words) = self.words.as_ref() else {
            return panel;
        };
        if let Some((word, _)) = &self.removed
            && !words.contains(word)
        {
            let word = word.clone();
            let shown = words.clone();
            let undo = lang.text("Отменить", "Undo");
            panel = panel.child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .child(format!("{} · {word}", lang.text("Удалено", "Removed"))),
                    )
                    .child(
                        control(PAGE + 4, undo.into(), format!("{undo} · {word}")).on_click(
                            cx.listener(move |s, _, w, cx| {
                                s.edit_word(&shown, &word, Edit::Restore, w, cx)
                            }),
                        ),
                    ),
            );
        }
        let count = self.matches.len();
        if count == 0 {
            return panel.child(if words.is_empty() {
                lang.text("Словарь пуст", "Dictionary is empty")
            } else {
                lang.text("Совпадений нет", "No matches")
            });
        }
        let end = (self.offset + PAGE).min(count);
        for (i, word) in self.matches[self.offset..end].iter().enumerate() {
            let words = words.clone();
            let word = word.clone();
            let remove = lang.text("Удалить", "Remove");
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().child(word.clone()))
                    .child(
                        control(i, remove.into(), format!("{remove} · {word}")).on_click(
                            cx.listener(move |s, _, w, cx| {
                                s.edit_word(&words, &word, Edit::Remove, w, cx)
                            }),
                        ),
                    ),
            );
        }
        let mut footer = div()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .child(format!("{}–{} / {}", self.offset + 1, end, count));
        for next in [false, true] {
            if if next { end < count } else { self.offset > 0 } {
                let (arrow, label) = if next {
                    ("→", lang.text("Следующая страница", "Next page"))
                } else {
                    ("←", lang.text("Предыдущая страница", "Previous page"))
                };
                footer = footer.child(
                    control(PAGE + 2 + usize::from(next), arrow.into(), label.into()).on_click(
                        cx.listener(move |s, _, _, cx| {
                            s.dictionary.page(next);
                            cx.notify();
                        }),
                    ),
                );
            }
        }
        panel.child(footer)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Edit {
    Add,
    Remove,
    Restore,
}

impl Preferences {
    fn edit_word(
        &mut self,
        shown: &Arc<BTreeSet<String>>,
        word: &str,
        edit: Edit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(desk) = self.desk.upgrade() else {
            return;
        };
        let panel = &mut self.dictionary;
        let input = panel.input.read(cx);
        if !panel.open
            || input.is_composing()
            || !panel.words.as_ref().is_some_and(|s| Arc::ptr_eq(s, shown))
            || panel.generation != Some(desk.read(cx).spelling_generation.get())
            || (edit == Edit::Add && input.value().trim().to_lowercase() != word)
            || (edit == Edit::Restore && !panel.removed.as_ref().is_some_and(|(w, _)| w == word))
            || !Arc::ptr_eq(&self.vault_session, &desk.read(cx).vault_session)
        {
            return;
        }
        let result = desk.update(cx, |d, cx| {
            d.v.edit_spelling_dictionary(shown, word, edit != Edit::Remove)?;
            crate::spelling::learned(d, cx);
            cx.notify();
            Ok::<_, String>(())
        });
        panel.generation = None;
        panel.message = match result {
            Ok(()) => {
                panel.removed = (edit == Edit::Remove)
                    .then(|| (word.to_owned(), desk.read(cx).spelling_generation.get()));
                if edit == Edit::Add {
                    panel.input.update(cx, |f, cx| f.set_value("", w, cx));
                }
                String::new()
            }
            Err(err) => err,
        };
        cx.notify();
    }
}
