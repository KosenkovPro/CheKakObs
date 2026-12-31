use super::*;
mod blocks;
mod clipboard;
pub(crate) use clipboard::CopyText;

pub(crate) struct Cursor {
    pub(crate) mode: HistoryPage,
    pub(crate) page: usize,
    pub(crate) scroll: ScrollHandle,
    selected: Option<usize>,
    parked: [Option<(usize, ScrollHandle)>; 4],
}

impl Cursor {
    pub(crate) fn new() -> Self {
        Self {
            mode: HistoryPage::Diff,
            page: 0,
            scroll: ScrollHandle::new(),
            selected: None,
            parked: Default::default(),
        }
    }

    pub(crate) fn switch(&mut self, mode: HistoryPage) {
        if self.mode == mode {
            return;
        }
        self.parked[self.mode as usize] = Some((self.page, self.scroll.clone()));
        (self.page, self.scroll) = self.parked[mode as usize]
            .take()
            .unwrap_or_else(|| (0, ScrollHandle::new()));
        self.mode = mode;
    }

    pub(crate) fn set_page(&mut self, page: usize, data: &Loaded) -> bool {
        if page >= data.page_count(self.mode) {
            return false;
        }
        if page != self.page {
            self.page = page;
            self.scroll = ScrollHandle::new();
            if self.mode == HistoryPage::Diff {
                self.selected = None;
            }
        }
        true
    }

    pub(crate) fn jump(&mut self, data: &Loaded, forward: bool) -> bool {
        let n = data.anchors.len();
        if self.mode != HistoryPage::Diff || n == 0 {
            return false;
        }
        let index = match (self.selected, forward) {
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
            (None, true) => data.anchors.partition_point(|a| a.page < self.page) % n,
            (None, false) => (data.anchors.partition_point(|a| a.page <= self.page) + n - 1) % n,
        };
        self.select_block(data, index)
    }

    pub(crate) fn select_block(&mut self, data: &Loaded, index: usize) -> bool {
        let Some(anchor) = data.anchors.get(index) else {
            return false;
        };
        self.switch(HistoryPage::Diff);
        self.page = anchor.page;
        self.selected = Some(index);
        self.scroll = ScrollHandle::new();
        self.scroll.scroll_to_top_of_item(anchor.fragment);
        true
    }

    pub(crate) fn position(&self, data: &Loaded, lang: vault::UiLanguage) -> Option<String> {
        (self.mode == HistoryPage::Diff && !data.anchors.is_empty()).then(|| {
            let at = self
                .selected
                .map_or_else(|| "–".to_owned(), |i| (i + 1).to_string());
            format!(
                "{} {at} / {}",
                lang.text("Изменение", "Change"),
                data.anchors.len()
            )
        })
    }

    pub(crate) fn highlight(&self, block: Option<usize>) -> bool {
        self.mode == HistoryPage::Diff && block.is_some() && self.selected == block
    }
}

pub(super) struct History {
    entry: vault::Snapshot,
    other: Option<vault::Snapshot>,
    cursor: Cursor,
    saving: bool,
    saved: Option<String>,
    loaded: Option<vault::Result<Loaded>>,
}

pub(crate) struct Loaded {
    snapshot: Arc<vault::SnapshotPreview>,
    other: Option<Arc<vault::SnapshotPreview>>,
    editor: Option<SharedString>,
    other_pages: Vec<Start>,
    diff: Comparison,
    pages: Vec<Start>,
    diff_pages: Vec<Start>,
    anchors: Vec<pages::Anchor>,
    blocks: Vec<blocks::Entry>,
}
impl Loaded {
    pub(crate) fn new(
        snapshot: vault::SnapshotPreview,
        other: Option<vault::SnapshotPreview>,
        editor: SharedString,
        cancelled: impl Fn() -> bool,
    ) -> Option<Self> {
        let right = other.as_ref().map_or(editor.as_ref(), |v| v.text.as_str());
        let diff = compare(&snapshot.text, right);
        if cancelled() {
            return None;
        }
        let other_pages = match &other {
            Some(v) => pages::index_pages(v.text.split_inclusive('\n'), true, &cancelled)?,
            None => Vec::new(),
        };
        let pages = pages::index_pages(snapshot.text.split_inclusive('\n'), true, &cancelled)?;
        let diff_pages = pages::index_pages(
            diff.lines.iter().map(|line| line.text.as_str()),
            false,
            &cancelled,
        )?;
        let anchors = pages::block_anchors(&diff, &diff_pages, &cancelled)?;
        let blocks = blocks::index(&diff, anchors.len(), cancelled)?;
        Some(Self {
            anchors,
            blocks,
            snapshot: Arc::new(snapshot),
            editor: other.is_none().then_some(editor),
            other: other.map(Arc::new),
            other_pages,
            diff,
            pages,
            diff_pages,
        })
    }

    fn text(&self, mode: HistoryPage) -> Option<(&str, &[Start])> {
        match mode {
            HistoryPage::Left => Some((&self.snapshot.text, &self.pages)),
            HistoryPage::Right => Some((&self.other.as_ref()?.text, &self.other_pages)),
            HistoryPage::Diff | HistoryPage::Blocks => None,
        }
    }

    pub(crate) fn page_count(&self, mode: HistoryPage) -> usize {
        if mode == HistoryPage::Blocks {
            return self.blocks.len().div_ceil(blocks::SIZE).max(1);
        }
        self.text(mode)
            .map_or(self.diff_pages.len(), |(_, pages)| pages.len())
    }

    pub(crate) fn copy_source(&self, mode: HistoryPage) -> Option<Arc<vault::SnapshotPreview>> {
        match mode {
            HistoryPage::Blocks => None,
            HistoryPage::Diff if self.other.is_some() => None,
            HistoryPage::Right => self.other.clone(),
            _ => Some(self.snapshot.clone()),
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
                .ok()?
                .snapshot
                .text,
        )
    }
}
impl Desk {
    pub(crate) fn inspect_snapshot(
        &mut self,
        mut entry: vault::Snapshot,
        mut other: Option<vault::Snapshot>,
        refresh: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if other
            .as_ref()
            .is_some_and(|s| s.path != entry.path || s.same_entry(&entry))
        {
            return;
        }
        if !refresh {
            let available = self.history_entries();
            if !self.history_matches(&entry.path)
                || !available.is_some_and(|items| {
                    let contains =
                        |snapshot: &vault::Snapshot| items.iter().any(|e| e.same_entry(snapshot));
                    contains(&entry) && other.as_ref().is_none_or(contains)
                })
            {
                self.status = "Список версий изменился. Выберите снимок заново".into();
                return;
            }
        }
        if !refresh && self.selected_link(false).is_some() {
            let Some(owner) = self
                .visible_note()
                .filter(|t| t.n.path == entry.path)
                .map(|t| t.e.entity_id())
            else {
                return;
            };
            if !self.focus_sidebar_note(RightTab::History, owner, w, cx) {
                return;
            }
        }
        let Some(t) = self.tabs.get(self.active) else {
            return;
        };
        if t.n.path != entry.path || t.e.read(cx).is_composing() {
            self.status = "Проверьте активную заметку и завершите ввод перед сравнением".into();
            return;
        }
        if self.sidebar.cleanup.is_some() {
            // Returning from a preview requires a fresh review of the deletion list.
            self.sidebar.history_stamp = Arc::new(());
        }
        let panel = Arc::downgrade(&self.sidebar.history_stamp);
        let editor = t.e.read(cx).value();
        let owner = Arc::new(());
        let request = Arc::downgrade(&owner);
        let cancel = request.clone();
        self.review = Some(Review {
            choices: Default::default(),
            alternate: None,
            picker: None,
            id: t.e.entity_id(),
            mode: Mode::BaseLocal,
            data: None,
            request: owner,
            page: 0,
            selected_block: None,
            comparison_scroll: ScrollHandle::new(),
            preview: None,
            preparing: false,
            saving: false,
            written: false,
            previous_page: 0,
            preview_pages: Vec::new(),
            notice: String::new(),
            draft_at_open: None,
            history: Some(History {
                entry: entry.clone(),
                other: other.clone(),
                cursor: Cursor::new(),
                saving: false,
                saved: None,
                loaded: None,
            }),
        });
        self.view_focus.focus(w, cx);
        let v = self.v.clone();
        let task = cx.background_executor().spawn(async move {
            let mut list = None;
            let loaded = (|| {
                let cancelled = || cancel.strong_count() == 0;
                if cancelled() {
                    return Err("Просмотр закрыт".into());
                }
                if refresh {
                    let (items, pending, dates) = sidebar::HistoryDates::load(
                        &v,
                        &entry.path,
                        vault::HistoryQuery::All,
                        cancelled,
                    )?;
                    let latest = items.iter().find(|item| item.same_entry(&entry)).cloned();
                    let second = other
                        .as_ref()
                        .map(|s| items.iter().find(|item| item.same_entry(s)).cloned());
                    list = Some((items, pending, dates));
                    if let Some(second) = second {
                        other = Some(
                            second
                                .ok_or("Вторая версия больше недоступна. Выберите другую пару.")?,
                        );
                    }
                    entry = latest.ok_or(
                        "Версия больше недоступна. Закройте просмотр и выберите другой снимок.",
                    )?;
                }
                let preview = v.preview_snapshot(&entry.path, &entry)?;
                if cancelled() {
                    return Err("Просмотр закрыт".into());
                }
                let right = other
                    .as_ref()
                    .map(|s| v.preview_snapshot(&entry.path, s))
                    .transpose()?;
                if cancelled() {
                    return Err("Просмотр закрыт".into());
                }
                Loaded::new(preview, right, editor, cancelled)
                    .ok_or_else(|| "Просмотр закрыт".to_owned())
            })();
            (entry, other, loaded, list)
        });
        cx.spawn(async move |this, cx| {
            let (entry, other, loaded, list) = task.await;
            let _ = this.update(cx, |s, cx| {
                let same_panel = panel.ptr_eq(&Arc::downgrade(&s.sidebar.history_stamp))
                    && s.history_matches(&entry.path);
                if let Some(r) = &mut s.review
                    && request.ptr_eq(&Arc::downgrade(&r.request))
                    && let Some(h) = &mut r.history
                {
                    if let Some((items, pending, dates)) = list.filter(|_| same_panel) {
                        s.sidebar.history_dates = dates;
                        s.sidebar.history_request = None;
                        s.sidebar.cleanup = None;
                        s.sidebar.interrupted = pending.then(|| entry.path.clone());
                        if let Some(index) = items.iter().position(|item| item.same_entry(&entry)) {
                            s.sidebar
                                .history_scroll
                                .scroll_to_item(index, ScrollStrategy::Nearest);
                        }
                        s.sidebar.history_stamp = Arc::new(());
                        s.sidebar.history_base = None;
                        s.history = Some(items);
                    }
                    h.entry = entry;
                    h.other = other;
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
        if h.saving {
            return;
        }
        if matches!(action, Action::Refresh) {
            let entry = h.entry.clone();
            let other = h.other.clone();
            self.inspect_snapshot(entry, other, true, w, cx);
            return;
        }
        let Some(Ok(data)) = &h.loaded else { return };
        match action {
            Action::Page(n) => {
                h.cursor.set_page(n, data);
            }
            Action::HistoryBlock(index) => {
                h.cursor.select_block(data, index);
            }
            Action::NextBlock | Action::PreviousBlock => {
                h.cursor.jump(data, matches!(action, Action::NextBlock));
            }
            Action::HistoryText(mode) if mode != HistoryPage::Right || data.other.is_some() => {
                h.cursor.switch(mode);
            }
            Action::OpenRestored => {
                if let Some(path) = h.saved.clone()
                    && self.v.contains_note(&path)
                {
                    self.review = None;
                    self.navigate(path, w, cx);
                }
            }
            Action::CopyText(target) => {
                let lang = self.appearance.language;
                r.notice = match data.copy_text(&h.cursor, target, cx) {
                    Ok(()) => lang.text("Текст скопирован", "Text copied"),
                    Err(_) => lang.text("Обновите сравнение", "Refresh comparison"),
                }
                .into();
                cx.notify();
            }
            Action::RestoreHistory if h.saved.is_none() => {
                let Some(snapshot) = data.copy_source(h.cursor.mode) else {
                    return;
                };
                let source = h.entry.path.clone();
                let request = Arc::downgrade(&r.request);
                let job = self
                    .start_recovery(move |v| v.restore_preview_prepared(&source, &snapshot), cx);
                let Some(review) = self.review.as_mut() else {
                    return;
                };
                let job = match job {
                    Ok(job) => job,
                    Err(error) => {
                        review.notice = error;
                        return;
                    }
                };
                review.history.as_mut().unwrap().saving = true;
                review.notice.clear();
                let window = w.window_handle();
                cx.spawn(async move |this, cx| {
                    let Some(result) = job.await else { return };
                    let _ = window.update(cx, |_, w, cx| {
                        let _ = this.update(cx, |d, cx| {
                            let Some(r) = d
                                .review
                                .as_mut()
                                .filter(|r| request.ptr_eq(&Arc::downgrade(&r.request)))
                            else {
                                return;
                            };
                            let Some(h) = &mut r.history else { return };
                            h.saving = false;
                            cx.notify();
                            match result {
                                Err(error) => r.notice = error,
                                Ok((path, note)) => {
                                    let active = d.tabs.get(d.active).is_some_and(|t| {
                                        t.e.entity_id() == r.id && t.n.path == h.entry.path
                                    });
                                    if active && note.is_some() && d.view_focus.is_focused(w) {
                                        d.review = None;
                                        d.navigate_prepared(path, false, note, w, cx);
                                    } else {
                                        h.saved = Some(path.clone());
                                        r.notice = format!("Создана копия · {path}");
                                    }
                                }
                            }
                        });
                    });
                })
                .detach();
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
        let lang = self.appearance.language;
        let button = |id, label: &str, action| self.btn(id, label.into(), Cmd::Review(action), cx);
        let kind = h.entry.version_label(lang);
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
                    .child(div().text_lg().flex_1().min_w_0().truncate().child(
                        if h.other.is_some() {
                            format!(
                                "{} · {}",
                                lang.text("Сравнение версий", "Compare versions"),
                                h.entry.path
                            )
                        } else {
                            format!("{kind} · {} · {}", h.entry.local_time(), h.entry.path)
                        },
                    ))
                    .when(!h.saving, |d| {
                        d.child(button(
                            156100,
                            lang.text("Обновить", "Refresh"),
                            Action::Refresh,
                        ))
                    })
                    .child(button(
                        156101,
                        lang.text("Закрыть  Esc", "Close  Esc"),
                        Action::Close,
                    )),
            )
            .when_some(h.other.as_ref(), |d, other| {
                let label = |s: &vault::Snapshot| {
                    format!(
                        "{} · {} · {} {}",
                        s.version_label(lang),
                        s.local_time(),
                        s.bytes,
                        lang.text("Б", "B")
                    )
                };
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_3()
                        .text_sm()
                        .child(format!("{}   {}", lang.text("А", "A"), label(&h.entry)))
                        .child(format!("{}   {}", lang.text("Б", "B"), label(other))),
                )
            })
            .when(!r.notice.is_empty(), |d| d.child(r.notice.clone()));
        match &h.loaded {
            None => panel = panel.child(lang.text("Чтение версии…", "Reading version…")),
            Some(Err(error)) => panel = panel.child(error.clone()),
            Some(Ok(data)) => {
                let diff = &data.diff;
                let mut tabs = div().flex().flex_wrap().gap_2();
                let paired = h.other.is_some();
                for (index, (mode, label)) in [
                    (HistoryPage::Diff, lang.text("Изменения", "Changes")),
                    (
                        HistoryPage::Left,
                        if paired {
                            lang.text("Текст А", "Text A")
                        } else {
                            lang.text("Полный текст", "Full text")
                        },
                    ),
                    (HistoryPage::Right, lang.text("Текст Б", "Text B")),
                    (
                        HistoryPage::Blocks,
                        lang.text("Список изменений", "Change list"),
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    if mode == HistoryPage::Right && !paired {
                        continue;
                    }
                    tabs = tabs.child(
                        div()
                            .rounded_md()
                            .when(mode == h.cursor.mode, |d| d.bg(self.panel_active()))
                            .child(button(
                                if index >= 2 {
                                    156106 + index
                                } else {
                                    156102 + index
                                },
                                label,
                                Action::HistoryText(mode),
                            )),
                    );
                }
                if let Some(position) = h.cursor.position(data, lang) {
                    tabs = tabs
                        .child(position)
                        .child(button(
                            156120,
                            lang.text("↑ Назад", "↑ Previous"),
                            Action::PreviousBlock,
                        ))
                        .child(button(
                            156121,
                            lang.text("↓ Далее", "↓ Next"),
                            Action::NextBlock,
                        ));
                }
                if !h.saving {
                    for (i, (target, _)) in data.choices(&h.cursor).into_iter().enumerate() {
                        tabs = tabs.child(button(
                            156130 + i,
                            target.label(lang),
                            Action::CopyText(target),
                        ));
                    }
                }
                panel = panel.child(tabs);
                let mut rows = div()
                    .id((
                        match h.cursor.mode {
                            HistoryPage::Diff => "history-diff",
                            HistoryPage::Blocks => "history-blocks",
                            HistoryPage::Left => "history-text",
                            HistoryPage::Right => "history-other",
                        },
                        h.cursor.page,
                    ))
                    .track_scroll(&h.cursor.scroll)
                    .overflow_scroll()
                    .flex_1()
                    .min_h_0()
                    .font_family(crate::fonts::mono());
                let pages = if h.cursor.mode == HistoryPage::Blocks {
                    if data.blocks.is_empty() {
                        rows = rows.child(lang.text("Текст совпадает", "Identical text"));
                    }
                    for (i, label) in data.block_labels(&h.cursor) {
                        rows = rows.child(div().child(button(
                            156200 + i % blocks::SIZE,
                            &label,
                            Action::HistoryBlock(i),
                        )));
                    }
                    data.page_count(h.cursor.mode)
                } else if let Some((text, starts)) = data.text(h.cursor.mode) {
                    if text.is_empty() {
                        rows = rows.child(lang.text("Пустая версия", "Empty version"))
                    }
                    rows = text_page(rows, text, starts, h.cursor.page);
                    starts.len()
                } else {
                    let (left, right) = if paired {
                        (
                            lang.text("Только в А", "Only in A"),
                            lang.text("Только в Б", "Only in B"),
                        )
                    } else {
                        (
                            lang.text("Снимок", "Snapshot"),
                            lang.text(
                                "Редактор при открытии сравнения",
                                "Editor when comparison opened",
                            ),
                        )
                    };
                    panel = panel.child(format!(
                        "− {}  {left}     + {}  {right}",
                        diff.removed, diff.added
                    ));
                    if diff.lines.is_empty() {
                        rows = rows.child(lang.text("Текст совпадает", "Identical text"))
                    }
                    for (line, from, to) in fragments(diff, &data.diff_pages, h.cursor.page) {
                        rows = rows.child(
                            diff_fragment(line, from, to)
                                .when(h.cursor.highlight(line.block), |d| {
                                    d.border_l_2().border_color(self.accent())
                                }),
                        );
                    }
                    data.diff_pages.len()
                };
                panel = panel.child(rows);
                if pages > 1 {
                    panel = panel.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(h.cursor.page > 0, |d| {
                                d.child(button(156104, "←", Action::Page(h.cursor.page - 1)))
                            })
                            .child(format!("{} / {pages}", h.cursor.page + 1))
                            .when(h.cursor.page + 1 < pages, |d| {
                                d.child(button(156105, "→", Action::Page(h.cursor.page + 1)))
                            }),
                    );
                }
                panel = if h.saving {
                    panel.child(lang.text(
                        "Сохраняем копию… Сравнение можно закрыть.",
                        "Saving a copy… You can close the comparison.",
                    ))
                } else if let Some(path) = &h.saved {
                    panel.when(self.v.contains_note(path), |d| {
                        d.child(button(
                            156107,
                            lang.text("Открыть копию", "Open copy"),
                            Action::OpenRestored,
                        ))
                    })
                } else if h.cursor.mode == HistoryPage::Blocks {
                    panel
                } else if paired && h.cursor.mode == HistoryPage::Diff {
                    panel.child(lang.text(
                        "Откройте текст А или Б, чтобы восстановить выбранную версию как копию.",
                        "Open text A or B to restore that version as a copy.",
                    ))
                } else {
                    panel.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(div().rounded_md().bg(self.selected()).child(button(
                                156106,
                                match (paired, h.cursor.mode) {
                                    (true, HistoryPage::Left) => {
                                        lang.text("Создать копию А", "Create copy of A")
                                    }
                                    (true, HistoryPage::Right) => {
                                        lang.text("Создать копию Б", "Create copy of B")
                                    }
                                    _ => lang.text("Восстановить как копию", "Restore as copy"),
                                },
                                Action::RestoreHistory,
                            )))
                            .child(lang.text(
                                "Исходная заметка останется без изменений.",
                                "The original note will remain unchanged.",
                            )),
                    )
                };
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

impl Desk {
    pub(crate) fn mcp_history_preview(
        &mut self,
        session: &mut recovery_panel::RecoverySession,
        op: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use serde_json::json;
        let r = self.review.as_ref().ok_or("Comparison closed")?;
        let h = r.history.as_ref().ok_or("Finish conflict review first")?;
        if !self
            .tabs
            .get(self.active)
            .is_some_and(|t| t.e.entity_id() == r.id && t.n.path == h.entry.path)
        {
            return Err("Snapshot owner changed");
        }
        let phase = if h.saving {
            "writing"
        } else if h.saved.is_some() {
            "saved"
        } else {
            match h.loaded {
                None => "loading",
                Some(Ok(_)) => "preview",
                Some(Err(_)) => "error",
            }
        };
        let mode = match h.cursor.mode {
            HistoryPage::Diff => "diff",
            HistoryPage::Blocks => "blocks",
            HistoryPage::Left => "text",
            HistoryPage::Right => "rightText",
        };
        let token = session.snapshot(
            &r.request,
            json!([
                "history",
                phase,
                h.cursor.page,
                h.cursor.selected,
                mode,
                h.saved,
                h.entry.path,
                r.notice
            ]),
            a,
        )?;
        let data = h.loaded.as_ref().and_then(|v| v.as_ref().ok());
        let pages = data.map_or(0, |v| v.page_count(h.cursor.mode));
        let copy_from = match (phase, h.other.is_some(), h.cursor.mode) {
            ("preview", _, HistoryPage::Blocks) => None,
            ("preview", true, HistoryPage::Diff) => None,
            ("preview", true, HistoryPage::Right) => Some("right"),
            ("preview", _, _) => Some("left"),
            _ => None,
        };
        if op.is_empty() {
            let mut out = json!({"panel":"history","fromExpiry":self.sidebar.cleanup.is_some(),"phase":phase,"token":token,"path":h.entry.path,"draft":h.entry.draft,"interrupted":h.entry.interrupted(),
                "modified":h.entry.local_time(),"bytes":h.entry.bytes,"mode":mode,"page":h.cursor.page,"pages":pages,
                "other":h.other.as_ref().map(|s| json!({"modified":s.local_time(),"draft":s.draft,"interrupted":s.interrupted(),"bytes":s.bytes})),
                "copyFrom":copy_from,
                "status":r.notice,"savedPath":h.saved,"error":h.loaded.as_ref().and_then(|v|v.as_ref().err())});
            if let Some(data) = data {
                let scroll = &h.cursor.scroll;
                out["scrollY"] = json!(-f32::from(scroll.offset().y));
                out["maxScrollY"] = json!(f32::from(scroll.max_offset().y));
                out["scrollX"] = json!(-f32::from(scroll.offset().x));
                out["maxScrollX"] = json!(f32::from(scroll.max_offset().x));
                data.describe_page(&h.cursor, a, &mut out)?;
            }
            return Ok(out);
        }
        if h.saving {
            return Err("Wait for the copy to finish");
        }
        let action = match op {
            "scroll" if data.is_some() => {
                let scroll = &h.cursor.scroll;
                let mut offset = scroll.offset();
                let pixels = px(a["pixels"].as_u64().ok_or("Expected pixels")? as f32);
                match a.get("axis").and_then(|v| v.as_str()).unwrap_or("y") {
                    "x" => offset.x = -pixels.min(scroll.max_offset().x),
                    "y" => offset.y = -pixels.min(scroll.max_offset().y),
                    _ => return Err("Expected x or y axis"),
                }
                scroll.set_offset(offset);
                cx.notify();
                return Ok(json!({"dispatched":true}));
            }
            "close" | "back" => Action::Close,
            "refresh" => Action::Refresh,
            "open"
                if h.saved
                    .as_ref()
                    .is_some_and(|path| self.v.contains_note(path)) =>
            {
                Action::OpenRestored
            }
            "nextBlock" | "previousBlock"
                if h.cursor.mode == HistoryPage::Diff
                    && data.is_some_and(|d| !d.anchors.is_empty()) =>
            {
                if op == "nextBlock" {
                    Action::NextBlock
                } else {
                    Action::PreviousBlock
                }
            }
            "blocks" if data.is_some() => Action::HistoryText(HistoryPage::Blocks),
            "selectBlock" => Action::HistoryBlock(data.ok_or("Preview unavailable")?.block_arg(a)?),
            "diff" if data.is_some() => Action::HistoryText(HistoryPage::Diff),
            "text" if data.is_some() => Action::HistoryText(HistoryPage::Left),
            "rightText" if data.is_some() && h.other.is_some() => {
                Action::HistoryText(HistoryPage::Right)
            }
            "page" if data.is_some() => Action::Page(
                a["page"]
                    .as_u64()
                    .filter(|n| *n < pages as u64)
                    .ok_or("Invalid preview page")? as usize,
            ),
            "copyText" if a["path"] == h.entry.path => {
                let loaded = data.ok_or("History preview unavailable")?;
                let target = loaded.clipboard_target(&h.cursor, a)?;
                loaded.copy_text(&h.cursor, target, cx)?;
                return Ok(json!({"copied":true}));
            }
            "copy" if copy_from.is_some() && a["path"] == h.entry.path => Action::RestoreHistory,
            _ => return Err("Action unavailable in history review"),
        };
        self.review_action(action, w, cx);
        if op == "copy"
            && !self
                .review
                .as_ref()
                .and_then(|r| r.history.as_ref())
                .is_some_and(|h| h.saving)
        {
            return Err("Copy did not start");
        }
        Ok(json!({"dispatched":true}))
    }
}

impl Loaded {
    pub(crate) fn describe_page(
        &self,
        cursor: &Cursor,
        a: &serde_json::Value,
        out: &mut serde_json::Value,
    ) -> Result<(), &'static str> {
        use serde_json::json;
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if out["phase"] != "writing" {
            out["clipboardChoices"] = json!(
                self.choices(cursor)
                    .into_iter()
                    .map(|(target, text)| target.describe(text.len()))
                    .collect::<Vec<_>>()
            );
        }
        let page = cursor.page;
        if cursor.mode == HistoryPage::Blocks {
            return self.describe_blocks(cursor, a, out);
        }
        if let Some((text, starts)) = self.text(cursor.mode) {
            if offset != 0 || a.get("itemOffset").is_some() {
                return Err("Use operation page for full text");
            }
            let from = starts[page].byte;
            let to = starts.get(page + 1).map_or(text.len(), |s| s.byte);
            out["text"] = json!(&text[from..to]);
        } else {
            out["blockCount"] = json!(self.anchors.len());
            out["selectedBlock"] = json!(cursor.selected.map(|i| i + 1));
            out["selectedOffset"] = json!(cursor.selected.map(|i| self.anchors[i].fragment));
            let diff = &self.diff;
            let total = fragments(diff, &self.diff_pages, page).count();
            if offset > total {
                return Err("Offset exceeds comparison page length");
            }
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let rows=fragments(diff,&self.diff_pages,page).skip(offset).take(limit).map(|(line,from,to)|
                        json!({"block":line.block.map(|i|i+1),"left":line.left,"right":line.right,"text":&line.text[from..to],"continued":from>0,"more":to<line.text.len()}));
            let (items, next) = crate::mcp_session::record_page(a, offset, total, rows)?;
            out["items"] = json!(items);
            out["total"] = json!(total);
            out["nextOffset"] = json!(next);
            out["added"] = json!(diff.added);
            out["removed"] = json!(diff.removed);
        }

        Ok(())
    }
    pub(crate) fn window_lines(
        &self,
        mode: HistoryPage,
        page: usize,
    ) -> Vec<(i8, String, Option<usize>)> {
        if let Some((text, starts)) = self.text(mode) {
            let from = starts[page].byte;
            let to = starts.get(page + 1).map_or(text.len(), |s| s.byte);
            return vec![(0, text[from..to].to_string(), None)];
        }
        fragments(&self.diff, &self.diff_pages, page)
            .map(|(line, from, to)| {
                let (sign, prefix) = if line.left.is_none() {
                    (1, "+ ")
                } else if line.right.is_none() {
                    (-1, "− ")
                } else {
                    (0, "  ")
                };
                (
                    sign,
                    format!("{prefix}{}", &line.text[from..to]),
                    line.block,
                )
            })
            .collect()
    }
}
