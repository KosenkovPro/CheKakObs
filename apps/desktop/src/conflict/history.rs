use super::*;

pub(super) struct History {
    entry: vault::Snapshot,
    other: Option<vault::Snapshot>,
    mode: HistoryPage,
    saving: bool,
    saved: Option<String>,
    loaded: Option<vault::Result<Loaded>>,
}

pub(crate) struct Loaded {
    snapshot: Arc<vault::SnapshotPreview>,
    other: Option<Arc<vault::SnapshotPreview>>,
    other_pages: Vec<Start>,
    diff: Comparison,
    pages: Vec<Start>,
    diff_pages: Vec<Start>,
}
impl Loaded {
    pub(crate) fn new(
        snapshot: vault::SnapshotPreview,
        other: Option<vault::SnapshotPreview>,
        editor: &str,
        cancelled: impl Fn() -> bool,
    ) -> Option<Self> {
        let right = other.as_ref().map_or(editor, |v| v.text.as_str());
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
            cancelled,
        )?;
        Some(Self {
            snapshot: Arc::new(snapshot),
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
            HistoryPage::Diff => None,
        }
    }

    pub(crate) fn page_count(&self, mode: HistoryPage) -> usize {
        self.text(mode)
            .map_or(self.diff_pages.len(), |(_, pages)| pages.len())
    }

    pub(crate) fn copy_source(&self, mode: HistoryPage) -> Option<Arc<vault::SnapshotPreview>> {
        match mode {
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
            preview: None,
            preparing: false,
            saving: false,
            written: false,
            previous_page: 0,
            preview_pages: Vec::new(),
            notice: String::new(),
            history: Some(History {
                entry: entry.clone(),
                other: other.clone(),
                mode: HistoryPage::Diff,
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
                Loaded::new(preview, right, editor.as_ref(), cancelled)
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
                let count = data.page_count(h.mode);
                if n < count {
                    r.page = n
                }
            }
            Action::HistoryText(mode) if mode != HistoryPage::Right || data.other.is_some() => {
                h.mode = mode;
                r.page = 0
            }
            Action::OpenRestored => {
                if let Some(path) = h.saved.clone()
                    && self.v.contains_note(&path)
                {
                    self.review = None;
                    self.navigate(path, w, cx);
                }
            }
            Action::RestoreHistory if h.saved.is_none() => {
                let Some(snapshot) = data.copy_source(h.mode) else {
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
                    .child(div().text_lg().flex_1().min_w_0().truncate().child(
                        if h.other.is_some() {
                            format!("Сравнение версий · {}", h.entry.path)
                        } else {
                            format!("{kind} · {} · {}", h.entry.local_time(), h.entry.path)
                        },
                    ))
                    .when(!h.saving, |d| {
                        d.child(button(156100, "Обновить", Action::Refresh))
                    })
                    .child(button(156101, "Закрыть  Esc", Action::Close)),
            )
            .when_some(h.other.as_ref(), |d, other| {
                let label = |s: &vault::Snapshot| {
                    format!(
                        "{} · {} · {} Б",
                        if s.draft {
                            "Черновик"
                        } else {
                            "Версия"
                        },
                        s.local_time(),
                        s.bytes
                    )
                };
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_3()
                        .text_sm()
                        .child(format!("А   {}", label(&h.entry)))
                        .child(format!("Б   {}", label(other))),
                )
            })
            .when(!r.notice.is_empty(), |d| d.child(r.notice.clone()));
        match &h.loaded {
            None => panel = panel.child("Чтение версии…"),
            Some(Err(error)) => panel = panel.child(error.clone()),
            Some(Ok(data)) => {
                let diff = &data.diff;
                let mut tabs = div().flex().flex_wrap().gap_2();
                let paired = h.other.is_some();
                for (index, (mode, label)) in [
                    (HistoryPage::Diff, "Изменения"),
                    (
                        HistoryPage::Left,
                        if paired {
                            "Текст А"
                        } else {
                            "Полный текст"
                        },
                    ),
                    (HistoryPage::Right, "Текст Б"),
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
                            .when(mode == h.mode, |d| d.bg(self.panel_active()))
                            .child(button(
                                if index == 2 { 156108 } else { 156102 + index },
                                label,
                                Action::HistoryText(mode),
                            )),
                    );
                }
                panel = panel.child(tabs);
                let mut rows = div()
                    .id((
                        match h.mode {
                            HistoryPage::Diff => "history-diff",
                            HistoryPage::Left => "history-text",
                            HistoryPage::Right => "history-other",
                        },
                        r.page,
                    ))
                    .overflow_scroll()
                    .flex_1()
                    .min_h_0()
                    .font_family(crate::fonts::mono());
                let pages = if let Some((text, starts)) = data.text(h.mode) {
                    if text.is_empty() {
                        rows = rows.child("Пустая версия")
                    }
                    rows = text_page(rows, text, starts, r.page);
                    starts.len()
                } else {
                    let (left, right) = if paired {
                        ("Только в А", "Только в Б")
                    } else {
                        ("Снимок", "Редактор при открытии сравнения")
                    };
                    panel = panel.child(format!(
                        "− {}  {left}     + {}  {right}",
                        diff.removed, diff.added
                    ));
                    if diff.lines.is_empty() {
                        rows = rows.child("Текст совпадает")
                    }
                    for (line, from, to) in fragments(diff, &data.diff_pages, r.page) {
                        rows = rows.child(diff_fragment(line, from, to));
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
                            .when(r.page > 0, |d| {
                                d.child(button(156104, "←", Action::Page(r.page - 1)))
                            })
                            .child(format!("{} / {pages}", r.page + 1))
                            .when(r.page + 1 < pages, |d| {
                                d.child(button(156105, "→", Action::Page(r.page + 1)))
                            }),
                    );
                }
                panel = if h.saving {
                    panel.child("Сохраняем копию… Сравнение можно закрыть.")
                } else if let Some(path) = &h.saved {
                    panel.when(self.v.contains_note(path), |d| {
                        d.child(button(156107, "Открыть копию", Action::OpenRestored))
                    })
                } else if paired && h.mode == HistoryPage::Diff {
                    panel.child(
                        "Откройте текст А или Б, чтобы восстановить выбранную версию как копию.",
                    )
                } else {
                    panel.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(div().rounded_md().bg(self.selected()).child(button(
                                156106,
                                match (paired, h.mode) {
                                    (true, HistoryPage::Left) => "Создать копию А",
                                    (true, HistoryPage::Right) => "Создать копию Б",
                                    _ => "Восстановить как копию",
                                },
                                Action::RestoreHistory,
                            )))
                            .child("Исходная заметка останется без изменений."),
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
        let mode = match h.mode {
            HistoryPage::Diff => "diff",
            HistoryPage::Left => "text",
            HistoryPage::Right => "rightText",
        };
        let token = session.snapshot(
            &r.request,
            json!([
                "history",
                phase,
                r.page,
                mode,
                h.saved,
                h.entry.path,
                r.notice
            ]),
            a,
        )?;
        let data = h.loaded.as_ref().and_then(|v| v.as_ref().ok());
        let pages = data.map_or(0, |v| v.page_count(h.mode));
        let copy_from = match (phase, h.other.is_some(), h.mode) {
            ("preview", true, HistoryPage::Diff) => None,
            ("preview", true, HistoryPage::Right) => Some("right"),
            ("preview", _, _) => Some("left"),
            _ => None,
        };
        if op.is_empty() {
            let mut out = json!({"panel":"history","fromExpiry":self.sidebar.cleanup.is_some(),"phase":phase,"token":token,"path":h.entry.path,"draft":h.entry.draft,
                "modified":h.entry.local_time(),"bytes":h.entry.bytes,"mode":mode,"page":r.page,"pages":pages,
                "other":h.other.as_ref().map(|s| json!({"modified":s.local_time(),"draft":s.draft,"bytes":s.bytes})),
                "copyFrom":copy_from,
                "status":r.notice,"savedPath":h.saved,"error":h.loaded.as_ref().and_then(|v|v.as_ref().err())});
            if let Some(data) = data {
                data.describe_page(h.mode, r.page, a, &mut out)?;
            }
            return Ok(out);
        }
        if h.saving {
            return Err("Wait for the copy to finish");
        }
        let action = match op {
            "close" | "back" => Action::Close,
            "refresh" => Action::Refresh,
            "open"
                if h.saved
                    .as_ref()
                    .is_some_and(|path| self.v.contains_note(path)) =>
            {
                Action::OpenRestored
            }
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
        mode: HistoryPage,
        page: usize,
        a: &serde_json::Value,
        out: &mut serde_json::Value,
    ) -> Result<(), &'static str> {
        use serde_json::json;
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if let Some((text, starts)) = self.text(mode) {
            if offset != 0 || a.get("itemOffset").is_some() {
                return Err("Use operation page for full text");
            }
            let from = starts[page].byte;
            let to = starts.get(page + 1).map_or(text.len(), |s| s.byte);
            out["text"] = json!(&text[from..to]);
        } else {
            let diff = &self.diff;
            let total = fragments(diff, &self.diff_pages, page).count();
            if offset > total {
                return Err("Offset exceeds comparison page length");
            }
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let rows=fragments(diff,&self.diff_pages,page).skip(offset).take(limit).map(|(line,from,to)|
                        json!({"left":line.left,"right":line.right,"text":&line.text[from..to],"continued":from>0,"more":to<line.text.len()}));
            let (items, next) = crate::mcp_session::record_page(a, offset, total, rows)?;
            out["items"] = json!(items);
            out["total"] = json!(total);
            out["nextOffset"] = json!(next);
            out["added"] = json!(diff.added);
            out["removed"] = json!(diff.removed);
        }

        Ok(())
    }
    pub(crate) fn window_lines(&self, mode: HistoryPage, page: usize) -> Vec<(i8, String)> {
        if let Some((text, starts)) = self.text(mode) {
            let from = starts[page].byte;
            let to = starts.get(page + 1).map_or(text.len(), |s| s.byte);
            return vec![(0, text[from..to].to_string())];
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
                (sign, format!("{prefix}{}", &line.text[from..to]))
            })
            .collect()
    }
}
