use super::*;

pub(super) struct History {
    entry: vault::Snapshot,
    full: bool,
    saving: bool,
    saved: Option<String>,
    loaded: Option<vault::Result<Loaded>>,
}

struct Loaded {
    snapshot: Arc<vault::SnapshotPreview>,
    diff: Comparison,
    pages: Vec<Start>,
    diff_pages: Vec<Start>,
}
impl Loaded {
    fn new(snapshot: vault::SnapshotPreview, editor: &str) -> Self {
        let diff = compare(&snapshot.text, editor);
        let pages = page_starts(snapshot.text.split_inclusive('\n'), true);
        let diff_pages = page_starts(diff.lines.iter().map(|line| line.text.as_str()), false);
        Self {
            snapshot: Arc::new(snapshot),
            diff,
            pages,
            diff_pages,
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
        let owner = Arc::new(());
        let request = Arc::downgrade(&owner);
        let cancel = request.clone();
        self.review = Some(Review {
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
                full: false,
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
                    let (items, pending) =
                        v.history_state(&entry.path, vault::HistoryQuery::All, cancelled)?;
                    let latest = items.iter().find(|item| item.same_entry(&entry)).cloned();
                    list = Some((items, pending));
                    entry = latest.ok_or(
                        "Версия больше недоступна. Закройте просмотр и выберите другой снимок.",
                    )?;
                }
                let preview = v.preview_snapshot(&entry.path, &entry)?;
                if cancelled() {
                    return Err("Просмотр закрыт".into());
                }
                Ok(Loaded::new(preview, editor.as_ref()))
            })();
            (entry, loaded, list)
        });
        cx.spawn(async move |this, cx| {
            let (entry, loaded, list) = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(r) = &mut s.review
                    && request.ptr_eq(&Arc::downgrade(&r.request))
                    && let Some(h) = &mut r.history
                {
                    if let Some((items, pending)) = list {
                        s.sidebar.history_request = None;
                        s.sidebar.cleanup = None;
                        s.sidebar.interrupted = pending.then(|| entry.path.clone());
                        if let Some(index) = items.iter().position(|item| item.same_entry(&entry)) {
                            s.sidebar
                                .history_scroll
                                .scroll_to_item(index, ScrollStrategy::Nearest);
                        }
                        s.sidebar.history_stamp = Arc::new(());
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
        if h.saving {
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
                    data.diff_pages.len()
                };
                if n < count {
                    r.page = n
                }
            }
            Action::HistoryText(full) => {
                h.full = full;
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
                let snapshot = data.snapshot.clone();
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
                    .child(div().text_lg().flex_1().min_w_0().truncate().child(format!(
                        "{kind} · {} · {}",
                        h.entry.local_time(),
                        h.entry.path
                    )))
                    .when(!h.saving, |d| {
                        d.child(button(156100, "Обновить", Action::Refresh))
                    })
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
                            .when(full == h.full, |d| d.bg(self.panel_active()))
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
                    .font_family(crate::fonts::mono());
                let pages = if h.full {
                    let text = &data.snapshot.text;
                    if text.is_empty() {
                        rows = rows.child("Пустая версия")
                    }
                    rows = text_page(rows, text, &data.pages, r.page);
                    data.pages.len()
                } else {
                    panel = panel.child(format!(
                        "− {}  Снимок     + {}  Редактор при открытии сравнения",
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
                } else {
                    panel.child(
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
        let token = session.snapshot(
            &r.request,
            json!([
                "history",
                phase,
                r.page,
                h.full,
                h.saved,
                h.entry.path,
                r.notice
            ]),
            a,
        )?;
        let data = h.loaded.as_ref().and_then(|v| v.as_ref().ok());
        let pages = data.map_or(0, |v| {
            if h.full {
                v.pages.len()
            } else {
                v.diff_pages.len()
            }
        });
        if op.is_empty() {
            let mut out = json!({"panel":"history","phase":phase,"token":token,"path":h.entry.path,"draft":h.entry.draft,
                "modified":h.entry.local_time(),"mode":if h.full{"text"}else{"diff"},"page":r.page,"pages":pages,
                "status":r.notice,"savedPath":h.saved,"error":h.loaded.as_ref().and_then(|v|v.as_ref().err())});
            if let Some(data) = data {
                let offset = a["offset"].as_u64().unwrap_or(0) as usize;
                if h.full {
                    if offset != 0 || a.get("itemOffset").is_some() {
                        return Err("Use operation page for full text");
                    }
                    let text = &data.snapshot.text;
                    let from = data.pages[r.page].byte;
                    let to = data.pages.get(r.page + 1).map_or(text.len(), |s| s.byte);
                    out["text"] = json!(&text[from..to]);
                } else {
                    let diff = &data.diff;
                    let total = fragments(diff, &data.diff_pages, r.page).count();
                    if offset > total {
                        return Err("Offset exceeds comparison page length");
                    }
                    let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                    let rows=fragments(diff,&data.diff_pages,r.page).skip(offset).take(limit).map(|(line,from,to)|
                        json!({"left":line.left,"right":line.right,"text":&line.text[from..to],"continued":from>0,"more":to<line.text.len()}));
                    let (items, next) = crate::mcp_session::record_page(a, offset, total, rows)?;
                    out["items"] = json!(items);
                    out["total"] = json!(total);
                    out["nextOffset"] = json!(next);
                    out["added"] = json!(diff.added);
                    out["removed"] = json!(diff.removed);
                }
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
            "diff" | "text" if data.is_some() => Action::HistoryText(op == "text"),
            "page" if data.is_some() => Action::Page(
                a["page"]
                    .as_u64()
                    .filter(|n| *n < pages as u64)
                    .ok_or("Invalid preview page")? as usize,
            ),
            "copy" if phase == "preview" && a["path"] == h.entry.path => Action::RestoreHistory,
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
