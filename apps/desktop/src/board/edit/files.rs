use super::*;

pub(super) const PAGE: usize = 4;
#[derive(Default)]
pub(super) struct Choices {
    pub(super) scope: CardFiles,
    pub(super) rows: Vec<String>,
    pub(super) offset: usize,
    selected: usize,
    pub(super) fragments: Option<bool>,
    original: Option<vault::board::CanvasFragmentIndex>,
    revision: Option<String>,
    details: Vec<vault::board::CanvasFragment>,
    filter: Option<SharedString>,
    _watcher: Option<Subscription>,
    request: Option<(CardFiles, SharedString)>,
    generation: Arc<()>,
    loading: bool,
}

impl Edit {
    pub(super) fn choices_current(&self, cx: &App) -> bool {
        let c = &self.choices;
        self.kind == NewCard::File
            && !c.loading
            && (c.fragments.is_none() || c.revision.is_some())
            && !self.composing(cx)
            && c.request.as_ref().is_some_and(|(scope, query)| {
                *scope == c.scope
                    && self
                        .input
                        .as_ref()
                        .is_some_and(|f| f.read(cx).value() == *query)
            })
            && (c.fragments.is_none()
                || self
                    .fragment
                    .as_ref()
                    .is_some_and(|f| c.filter.as_ref().is_some_and(|q| f.read(cx).value() == *q)))
    }
}

impl Choices {
    pub(super) fn navigate(&mut self, key: &str) {
        if self.rows.is_empty() {
            return;
        }
        let step = if key.starts_with("page") { PAGE } else { 1 };
        self.selected = if key.ends_with("up") {
            self.selected.saturating_sub(step)
        } else {
            (self.selected + step).min(self.rows.len() - 1)
        };
        self.offset = self.selected / PAGE * PAGE;
    }

    pub(super) fn visible(&self, index: usize) -> bool {
        index >= self.offset && index < self.offset + PAGE && index < self.rows.len()
    }

    pub(super) fn choice(&self, index: usize, label: bool) -> Option<&str> {
        if !self.visible(index) {
            return None;
        }
        let value = self.rows.get(index)?;
        Some(if label {
            self.details
                .get(index)
                .map_or(value.as_str(), |d| d.label.as_str())
        } else {
            value
        })
    }

    pub(super) fn generation(&self) -> std::sync::Weak<()> {
        Arc::downgrade(&self.generation)
    }

    pub(super) fn snapshot(&self, ready: bool) -> serde_json::Value {
        use serde_json::json;
        let scope = match self.scope {
            CardFiles::All => "all",
            CardFiles::Notes => "notes",
            CardFiles::Media => "media",
        };
        let mode = match self.fragments {
            None => "files",
            Some(true) => "blocks",
            Some(false) => "headingsOrViews",
        };
        let end = (self.offset + PAGE).min(self.rows.len());
        let items = (self.offset..end)
            .filter(|_| ready)
            .map(|i| {
                let value = &self.rows[i];
                let details = self.details.get(i);
                let label = details.map_or(value.as_str(), |d| d.label.as_str());
                let lines = details.and_then(|d| d.lines.as_ref());
                let short = |s: &str| s.chars().take(256).collect::<String>();
                let shown = short(label);
                let ranges = details.and_then(|d|d.mark.as_ref())
                    .filter(|r| r.start < shown.len())
                    .map(|r| [r.start,r.end.min(shown.len())]).into_iter().collect::<Vec<_>>();
                json!({"index":i,"label":shown,"value":short(value),
                "firstLine":lines.map(|r|r.start+1),"lastLine":lines.map(|r|r.end),"labelRanges":ranges,
                "truncated":label.chars().nth(256).is_some() || value.chars().nth(256).is_some(),
                "digest":crate::mcp_session::digest_hex(&json!([label,value]).to_string())})
            })
            .collect::<Vec<_>>();
        json!({"scope":scope,"mode":mode,"sourceRevision":self.revision,"loading":self.loading,
            "ready":ready,"total":self.rows.len(),"offset":self.offset,"items":items,
            "selected":(ready && self.visible(self.selected)).then_some(self.selected),
            "hasPrevious":ready && self.offset>0,"hasNext":ready && end<self.rows.len()})
    }

    fn filter_fragments(&mut self, query: SharedString) {
        if self.filter.as_ref() == Some(&query) {
            return;
        }
        let Some(index) = &self.original else { return };
        self.details = index.filter(&query);
        self.rows = self.details.iter().map(|d| d.subpath.clone()).collect();
        self.filter = Some(query);
        self.offset = 0;
        self.selected = 0;
        self.generation = Arc::new(());
    }

    fn initial_fragments(&mut self, query: SharedString) {
        self.filter_fragments(SharedString::default());
        if let Some(i) = self.rows.iter().position(|part| part == query.as_str()) {
            self.selected = i;
            self.offset = i / PAGE * PAGE;
            self.filter = Some(query);
        } else if query.starts_with('#') {
            // Switching between headings and blocks must not hide the new list.
            self.filter = Some(query);
        } else {
            self.filter_fragments(query);
        }
    }

    pub(super) fn page(&mut self, next: bool) {
        if next {
            if self.offset + PAGE < self.rows.len() {
                self.offset += PAGE;
            }
        } else {
            self.offset = self.offset.saturating_sub(PAGE);
        }
        self.selected = self.offset;
    }
}

impl Desk {
    pub(super) fn card_fragments(&mut self, blocks: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.board.as_mut().and_then(|v| v.edit.as_mut()) else {
            return;
        };
        let (Some(input), Some(fragment)) = (&edit.input, &edit.fragment) else {
            return;
        };
        let path = input.read(cx).value();
        let initial = fragment.read(cx).value();
        let scope = edit.choices.scope;
        let watcher = cx.observe(fragment, |s, field, cx| {
            let Some(edit) = s.board.as_mut().and_then(|v| v.edit.as_mut()) else {
                return;
            };
            if edit.fragment.as_ref() != Some(&field)
                || edit.choices.fragments.is_none()
                || edit.choices.loading
                || edit.choices.revision.is_none()
                || edit.composing(cx)
            {
                return;
            }
            edit.choices.filter_fragments(field.read(cx).value());
            cx.notify();
        });
        edit.choices = Choices {
            scope,
            request: Some((scope, path.clone())),
            fragments: Some(blocks),
            loading: true,
            _watcher: Some(watcher),
            ..Default::default()
        };
        edit.error = None;
        let id = Arc::downgrade(&edit.choices.generation);
        fragment.update(cx, |field, cx| field.focus(w, cx));
        let v = self.v.clone();
        let task = cx
            .background_executor()
            .spawn(async move { v.canvas_fragment_index(&path, blocks) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(edit) = s.board.as_mut().and_then(|v| v.edit.as_mut()) else {
                    return;
                };
                if !id.ptr_eq(&Arc::downgrade(&edit.choices.generation)) {
                    return;
                }
                edit.choices.loading = false;
                match result {
                    Ok((revision, rows)) => {
                        edit.choices.revision = Some(revision);
                        edit.choices.original = Some(rows);
                        let query = edit
                            .fragment
                            .as_ref()
                            .map(|f| f.read(cx).value())
                            .unwrap_or_default();
                        if query == initial {
                            edit.choices.initial_fragments(initial.clone());
                        } else {
                            edit.choices.filter_fragments(query);
                        }
                    }
                    Err(e) => edit.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn refresh_card_files(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.board.as_mut() else {
            return;
        };
        let Some(edit) = view.edit.as_mut() else {
            return;
        };
        if edit.kind != NewCard::File {
            edit.choices = Choices::default();
            return;
        }
        let Some(input) = &edit.input else { return };
        if edit.pending || edit.plan.is_some() || input.read(cx).is_composing() {
            return;
        }
        let choices = &mut edit.choices;
        let scope = choices.scope;
        let query = input.read(cx).value();
        if choices
            .request
            .as_ref()
            .is_some_and(|(s, q)| *s == scope && q == &query)
        {
            return;
        }
        *choices = Choices {
            scope,
            request: Some((scope, query.clone())),
            loading: true,
            ..Default::default()
        };
        let generation = Arc::downgrade(&choices.generation);
        let token = generation.clone();
        let board = view.path.clone();
        let vault = self.v.clone();
        let task = cx.background_executor().spawn(async move {
            vault::quick::card_files(&vault, &board, scope, &query, || token.strong_count() == 0)
        });
        cx.spawn(async move |this, cx| {
            let rows = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(edit) = s.board.as_mut().and_then(|v| v.edit.as_mut()) else {
                    return;
                };
                if generation.ptr_eq(&Arc::downgrade(&edit.choices.generation)) {
                    edit.choices.rows = rows;
                    edit.choices.loading = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn select_card_file(
        &mut self,
        i: usize,
        generation: &std::sync::Weak<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = self.board.as_mut().and_then(|v| v.edit.as_mut()) else {
            return false;
        };
        let choices = &edit.choices;
        if !generation.ptr_eq(&Arc::downgrade(&choices.generation))
            || !edit.choices_current(cx)
            || edit.pending
            || edit.plan.is_some()
            || edit.kind != NewCard::File
            || !choices.visible(i)
        {
            return false;
        }
        let Some(input) = &edit.input else {
            return false;
        };
        let Some(path) = choices.rows.get(i) else {
            return false;
        };
        edit.error = None;
        let input = if choices.fragments.is_some() {
            let Some(fragment) = &edit.fragment else {
                return false;
            };
            if fragment.read(cx).is_composing() {
                return false;
            }
            let Some(revision) = &choices.revision else {
                return false;
            };
            edit.picked_fragment = Some((input.read(cx).value(), path.clone(), revision.clone()));
            fragment
        } else {
            input
        };
        input.update(cx, |field, cx| {
            field.set_value(path.clone(), w, cx);
            field.focus(w, cx);
        });
        self.refresh_card_files(cx);
        cx.notify();
        true
    }

    pub(super) fn card_file_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = self.board.as_mut().and_then(|v| v.edit.as_mut()) else {
            return false;
        };
        if edit.kind != NewCard::File
            || edit.pending
            || edit.plan.is_some()
            || e.keystroke.modifiers != gpui::Modifiers::default()
            || !(if edit.choices.fragments.is_some() {
                edit.fragment.as_ref()
            } else {
                edit.input.as_ref()
            })
            .is_some_and(|input| {
                input.read(cx).focus_handle(cx).is_focused(w) && !input.read(cx).is_composing()
            })
        {
            return false;
        }
        let rows = &mut edit.choices;
        let key = e.keystroke.key.as_str();
        if !matches!(key, "up" | "down" | "pageup" | "pagedown" | "enter") {
            return false;
        }
        w.prevent_default();
        cx.stop_propagation();
        if rows.rows.is_empty() {
            return true;
        }
        if key == "enter" {
            if !e.is_held {
                let i = rows.selected;
                let generation = Arc::downgrade(&rows.generation);
                self.select_card_file(i, &generation, w, cx);
            }
        } else {
            rows.navigate(key);
            cx.notify();
        }
        true
    }

    pub(super) fn card_file_choices(&self, edit: &Edit, cx: &Context<Self>) -> Div {
        let choices = &edit.choices;
        let mut list = div().flex().flex_col().gap_1().min_w_0();
        let lang = self.appearance.language;
        if choices.loading {
            return list.child(lang.text("Поиск…", "Searching…"));
        }
        if choices.rows.is_empty() {
            return list.child(if choices.fragments.is_some() {
                lang.text(
                    "Нет подходящих фрагментов. Можно ввести ссылку вручную.",
                    "No matching fragments. You can enter the link manually.",
                )
            } else {
                lang.text(
                    "Нет совпадений. Измените запрос или выберите другой фильтр.",
                    "No matches. Change the query or filter.",
                )
            });
        }
        for (i, path) in choices
            .rows
            .iter()
            .enumerate()
            .skip(choices.offset)
            .take(PAGE)
        {
            let generation = Arc::downgrade(&choices.generation);
            let detail = choices.details.get(i);
            let name = detail.map_or(path.as_str(), |d| d.label.as_str());
            let lines = detail.and_then(|d| d.lines.as_ref()).map(|r| {
                let prefix = lang.text("Стр.", "Ln");
                if r.start + 1 == r.end {
                    format!("{prefix} {}", r.end)
                } else {
                    format!("{prefix} {}–{}", r.start + 1, r.end)
                }
            });
            let title = lines
                .as_ref()
                .map_or_else(|| name.to_owned(), |range| format!("{name} · {range}"));
            let marks = detail
                .and_then(|d| d.mark.as_ref())
                .map_or(&[][..], std::slice::from_ref);
            let (label, _) = crate::picker::QuickLabel::paint_fields(
                name,
                "",
                marks,
                &[],
                self.appearance.light,
            );
            let tint = self.selected();
            list = list.child(
                div()
                    .id(("card-file", i))
                    .role(Role::Button)
                    .aria_label(title.clone())
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(title.clone()).build(w, cx)
                    })
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |d| d.bg(tint))
                    .when(choices.selected == i, |d| d.bg(tint))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .when_some(lines, |row, lines| {
                        row.child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(self.muted_text())
                                .child(lines),
                        )
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.select_card_file(i, &generation, w, cx);
                    })),
            );
        }
        list
    }
}
