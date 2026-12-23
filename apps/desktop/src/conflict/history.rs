use super::*;

pub(super) struct History {
    entry: vault::Snapshot,
    full: bool,
    loaded: Option<vault::Result<Loaded>>,
}

struct Loaded {
    snapshot: vault::SnapshotPreview,
    diff: Comparison,
    pages: Vec<usize>,
}
impl Loaded {
    fn new(snapshot: vault::SnapshotPreview, editor: &str) -> Self {
        let diff = compare(&snapshot.text, editor);
        let mut pages = vec![0];
        for (i, (offset, _)) in snapshot.text.match_indices('\n').enumerate() {
            if (i + 1) % PAGE == 0 && offset + 1 < snapshot.text.len() {
                pages.push(offset + 1)
            }
        }
        Self {
            snapshot,
            diff,
            pages,
        }
    }
}

#[cfg(test)]
impl Review {
    pub(crate) fn history_text(&self) -> Option<&str> {
        Some(
            &self
                .history
                .as_ref()?
                .loaded
                .as_ref()?
                .as_ref()
                .unwrap()
                .snapshot
                .text,
        )
    }
}
impl Desk {
    pub(crate) fn inspect_snapshot(
        &mut self,
        mut entry: vault::Snapshot,
        refresh: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.tabs.get(self.active) else {
            return;
        };
        if t.n.path != entry.path || t.e.read(cx).is_composing() {
            self.status = "Проверьте активную заметку и завершите ввод перед сравнением".into();
            return;
        }
        let editor = t.e.read(cx).value();
        let request = Arc::new(());
        self.review = Some(Review {
            id: t.e.entity_id(),
            mode: Mode::BaseLocal,
            data: None,
            request: request.clone(),
            page: 0,
            preview: None,
            previous_page: 0,
            notice: String::new(),
            history: Some(History {
                entry: entry.clone(),
                full: false,
                loaded: None,
            }),
        });
        self.view_focus.focus(w, cx);
        let v = self.v.clone();
        let task = cx.background_executor().spawn(async move {
            let mut list = None;
            let loaded = (|| {
                if refresh {
                    let items = v.history(&entry.path)?;
                    let latest = items.iter().find(|item| item.same_entry(&entry)).cloned();
                    list = Some(items);
                    entry = latest.ok_or(
                        "Версия больше недоступна. Закройте просмотр и выберите другой снимок.",
                    )?;
                }
                v.preview_snapshot(&entry.path, &entry)
                    .map(|p| Loaded::new(p, editor.as_ref()))
            })();
            (entry, loaded, list)
        });
        cx.spawn(async move |this, cx| {
            let (entry, loaded, list) = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(r) = &mut s.review
                    && Arc::ptr_eq(&r.request, &request)
                    && let Some(h) = &mut r.history
                {
                    if let Some(items) = list {
                        if let Some(index) = items.iter().position(|item| item.same_entry(&entry)) {
                            s.sidebar
                                .history_scroll
                                .scroll_to_item(index, ScrollStrategy::Nearest);
                        }
                        s.history = Some(items);
                    }
                    h.entry = entry;
                    h.loaded = Some(loaded);
                    cx.notify()
                }
            });
        })
        .detach()
    }
    pub(super) fn history_action(
        &mut self,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = &mut self.review else { return };
        let Some(h) = &mut r.history else { return };
        if !self
            .tabs
            .get(self.active)
            .is_some_and(|t| t.e.entity_id() == r.id && t.n.path == h.entry.path)
        {
            self.review = None;
            self.focus_document(w, cx);
            return;
        }
        if matches!(action, Action::Refresh) {
            let entry = h.entry.clone();
            self.inspect_snapshot(entry, true, w, cx);
            return;
        }
        let Some(Ok(data)) = &h.loaded else { return };
        match action {
            Action::Page(n) => {
                let count = if h.full {
                    data.pages.len()
                } else {
                    data.diff.lines.len().div_ceil(PAGE)
                };
                if n < count {
                    r.page = n
                }
            }
            Action::HistoryText(full) => {
                h.full = full;
                r.page = 0
            }
            Action::RestoreHistory => {
                match Arc::make_mut(&mut self.v).restore_preview(&h.entry.path, &data.snapshot) {
                    Ok(path) => {
                        self.review = None;
                        self.refresh(cx);
                        self.navigate(path, w, cx);
                    }
                    Err(error) => r.notice = error,
                }
            }
            _ => {}
        }
    }
    pub(super) fn history_view(
        &self,
        r: &Review,
        h: &History,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let button = |id, label: &str, action| self.btn(id, label.into(), Cmd::Review(action), cx);
        let kind = if h.entry.draft {
            "Черновик"
        } else {
            "Версия"
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .size_full()
            .p_4()
            .gap_2()
            .bg(self.panel())
            .rounded_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_lg().flex_1().min_w_0().truncate().child(format!(
                        "{kind} · {} · {}",
                        h.entry.local_time(),
                        h.entry.path
                    )))
                    .child(button(156100, "Обновить", Action::Refresh))
                    .child(button(156101, "Закрыть  Esc", Action::Close)),
            )
            .when(!r.notice.is_empty(), |d| d.child(r.notice.clone()));
        match &h.loaded {
            None => panel = panel.child("Чтение версии…"),
            Some(Err(error)) => panel = panel.child(error.clone()),
            Some(Ok(data)) => {
                let diff = &data.diff;
                let mut tabs = div().flex().flex_wrap().gap_2();
                for (full, label) in [(false, "Изменения"), (true, "Полный текст")]
                {
                    tabs = tabs.child(
                        div()
                            .rounded_md()
                            .when(full == h.full, |d| d.bg(self.selected()))
                            .child(button(
                                156102 + usize::from(full),
                                label,
                                Action::HistoryText(full),
                            )),
                    );
                }
                panel = panel.child(tabs);
                let mut rows = div()
                    .id((
                        if h.full {
                            "history-text"
                        } else {
                            "history-diff"
                        },
                        r.page,
                    ))
                    .overflow_scroll()
                    .flex_1()
                    .min_h_0()
                    .font_family("Consolas");
                let pages = if h.full {
                    let text = &data.snapshot.text;
                    if text.is_empty() {
                        rows = rows.child("Пустая версия")
                    }
                    for (i, line) in text[data.pages[r.page]..]
                        .split_inclusive('\n')
                        .take(PAGE)
                        .enumerate()
                    {
                        let line = line
                            .strip_suffix('\n')
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("{line}  ⟨нет перевода строки⟩"));
                        rows = rows.child(
                            div()
                                .whitespace_nowrap()
                                .child(format!("{:>5}  {line}", r.page * PAGE + i + 1)),
                        )
                    }
                    data.pages.len()
                } else {
                    panel = panel.child(format!(
                        "− {}  Снимок     + {}  Редактор при открытии сравнения",
                        diff.removed, diff.added
                    ));
                    if diff.lines.is_empty() {
                        rows = rows.child("Текст совпадает")
                    }
                    for line in diff.lines.iter().skip(r.page * PAGE).take(PAGE) {
                        rows = rows.child(diff_row(line))
                    }
                    diff.lines.len().div_ceil(PAGE)
                };
                panel = panel.child(rows);
                if pages > 1 {
                    panel = panel.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(r.page > 0, |d| {
                                d.child(button(156104, "←", Action::Page(r.page - 1)))
                            })
                            .child(format!("{} / {pages}", r.page + 1))
                            .when(r.page + 1 < pages, |d| {
                                d.child(button(156105, "→", Action::Page(r.page + 1)))
                            }),
                    );
                }
                panel = panel.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(div().rounded_md().bg(self.selected()).child(button(
                            156106,
                            "Восстановить как копию",
                            Action::RestoreHistory,
                        )))
                        .child("Исходная заметка останется без изменений."),
                );
            }
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000080))
            .p_4()
            .child(panel)
    }
}
