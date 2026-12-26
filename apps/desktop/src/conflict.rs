mod history;
mod pages;
use super::*;
use pages::{Start, fragments, page_starts, text_page};
use vault::comparison::{Comparison, compare};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    DiskLocal,
    ThreeWay,
    BaseLocal,
    BaseDisk,
}
#[derive(Clone, Copy)]
pub(super) enum Action {
    Show(EntityId),
    HistoryText(bool),
    RestoreHistory,
    OpenRestored,
    Compare(Mode),
    Refresh,
    Close,
    Page(usize),
    Toggle(usize),
    KeepLocal(usize),
    NextConflict,
    Preview,
    Back,
    Merge,
}
pub(super) struct Snapshot {
    base: Arc<Note>,
    local: SharedString,
    pub(super) disk: vault::Result<String>,
    disk_format: vault::Result<&'static str>,
    pub diff: Comparison,
    pages: Vec<Start>,
}
pub(super) struct Review {
    pub id: EntityId,
    mode: Mode,
    history: Option<history::History>,
    pub data: Option<Snapshot>,
    pub(super) request: Arc<()>,
    pub page: usize,
    pub preview: Option<SharedString>,
    pub(super) saving: bool,
    written: bool,
    preparing: bool,
    previous_page: usize,
    preview_pages: Vec<Start>,
    pub notice: String,
}
const PAGE: usize = 80;

mod mcp;
mod merge;

impl Desk {
    pub(super) fn review_action(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if !matches!(action, Action::Close) && self.review.as_ref().is_some_and(|r| r.saving) {
            return;
        }
        if !matches!(action, Action::Close)
            && self.review.as_ref().is_some_and(|r| r.history.is_some())
        {
            self.history_action(action, w, cx);
            return;
        }
        let (id, mut mode) = match action {
            Action::Merge => {
                if self.review.as_ref().is_some_and(|r| r.preview.is_some()) {
                    self.save_conflict(true, w, cx)
                }
                return;
            }
            Action::Close => {
                self.review = None;
                self.focus_document(w, cx);
                return;
            }
            Action::Show(id) => (id, Mode::DiskLocal),
            _ => {
                let Some(r) = &mut self.review else { return };
                match action {
                    Action::NextConflict => {
                        if r.preview.is_none()
                            && let Some(data) = &r.data
                        {
                            let count = data.pages.len();
                            if let Some(page) = (1..=count)
                                .map(|step| (r.page + step) % count)
                                .find(|&page| {
                                    fragments(&data.diff, &data.pages, page).any(|(line, _, _)| {
                                        line.block.is_some_and(|i| data.diff.pending(i))
                                    })
                                })
                            {
                                r.page = page;
                            }
                        }
                        return;
                    }
                    Action::Toggle(i) | Action::KeepLocal(i) => {
                        if matches!(r.mode, Mode::DiskLocal | Mode::ThreeWay)
                            && r.preview.is_none()
                            && let Some(data) = &mut r.data
                        {
                            r.preparing = false;
                            r.request = Arc::new(());
                            if matches!(action, Action::KeepLocal(_)) {
                                data.diff.keep_local(i)
                            } else {
                                data.diff.toggle(i);
                            }
                        }
                        return;
                    }
                    Action::Preview => {
                        if !matches!(r.mode, Mode::DiskLocal | Mode::ThreeWay)
                            || r.preview.is_some()
                            || r.preparing
                        {
                            return;
                        }
                        let Some(data) = &r.data else { return };
                        if data.diff.chosen() == 0 || data.diff.remaining() > 0 {
                            return;
                        }
                        let plan = data.diff.preview_plan();
                        let local = data.local.clone();
                        r.preparing = true;
                        r.request = Arc::new(());
                        let token = Arc::downgrade(&r.request);
                        let cancel = token.clone();
                        let task = cx.background_executor().spawn(async move {
                            let cancelled = || cancel.strong_count() == 0;
                            let text = plan.render(&local, cancelled)?;
                            let pages =
                                pages::index_pages(text.split_inclusive('\n'), true, cancelled)?;
                            Some((text, pages))
                        });
                        cx.spawn(async move |this, cx| {
                            let result = task.await;
                            let _ = this.update(cx, |s, cx| {
                                let Some(r) = s.review.as_mut().filter(|r| {
                                    r.preparing && token.ptr_eq(&Arc::downgrade(&r.request))
                                }) else {
                                    return;
                                };
                                r.preparing = false;
                                r.request = Arc::new(());
                                cx.notify();
                                let Some((text, pages)) = result else {
                                    r.notice =
                                        "Не удалось собрать копию. Обновите сравнение.".into();
                                    return;
                                };
                                let Some(data) = &r.data else { return };
                                if !s.tabs.iter().any(|t| {
                                    t.e.entity_id() == r.id
                                        && t.n.rev == data.base.rev
                                        && !t.e.read(cx).is_composing()
                                        && t.e.read(cx).value().as_ref() == data.local.as_ref()
                                }) {
                                    r.notice =
                                        "Текст редактора изменился. Обновите сравнение.".into();
                                    return;
                                }
                                r.preview_pages = pages;
                                r.preview = Some(text.into());
                                r.previous_page = r.page;
                                r.page = 0;
                            });
                        })
                        .detach();
                        return;
                    }
                    Action::Back => {
                        if r.preparing || r.preview.is_some() {
                            r.request = Arc::new(());
                            r.preparing = false;
                            if r.preview.take().is_some() {
                                r.preview_pages.clear();
                                r.page = r.previous_page;
                            }
                        }
                        return;
                    }
                    Action::Compare(mode) => (r.id, mode),
                    Action::Page(page) => {
                        let count = if r.preview.is_some() {
                            r.preview_pages.len()
                        } else {
                            r.data.as_ref().map_or(0, |d| d.pages.len())
                        };
                        if page < count {
                            r.page = page;
                        }
                        return;
                    }
                    _ => (r.id, r.mode),
                }
            }
        };
        if self.pending_save.as_ref().is_some_and(|p| p.contains(id)) {
            self.finish_periodic(cx);
        }
        let Some(tab) = self
            .tabs
            .iter_mut()
            .find(|t| t.e.entity_id() == id && t.conflict.is_some())
        else {
            self.review = None;
            self.focus_document(w, cx);
            return;
        };
        if tab.e.read(cx).is_composing() {
            self.status = "Завершите ввод перед сравнением".into();
            return;
        }
        let base = tab.n.clone();
        let local = tab.e.read(cx).value();
        let mut notice = String::new();
        // Keep comparison and saving a separate copy available even if the
        // recovery directory is full. Merging still requires a verified draft.
        if (local.as_ref() != base.text || tab.draft.is_some())
            && let Err(e) = self.v.preserve_buffer(&base, &local, &mut tab.draft)
        {
            notice = format!(
                "Не удалось подтвердить черновик · {e}. Сохраните локальную версию отдельной копией."
            );
        }
        let v = self.v.clone();
        let owner = Arc::new(());
        let request = Arc::downgrade(&owner);
        let cancel = request.clone();
        self.review = Some(Review {
            id,
            mode,
            history: None,
            data: None,
            request: owner,
            page: 0,
            preview: None,
            preparing: false,
            saving: false,
            written: false,
            previous_page: 0,
            preview_pages: Vec::new(),
            notice,
        });
        self.view_focus.focus(w, cx);
        let task = cx.background_executor().spawn(async move {
            let cancelled = || cancel.strong_count() == 0;
            if cancelled() {
                return None;
            }
            let (revision, disk) = v.review_source(&base.path);
            if cancelled() {
                return None;
            }
            if disk.is_err() {
                mode = Mode::BaseLocal
            }
            let changes = match (&disk, mode) {
                (Ok(n), Mode::ThreeWay) => {
                    vault::comparison::three_way(&base.text, &n.text, &local)
                }
                (Ok(n), Mode::DiskLocal) => compare(&n.text, &local),
                (Ok(n), Mode::BaseDisk) => compare(&base.text, &n.text),
                _ => compare(&base.text, &local),
            };
            let disk_format = disk.map(|n| n.format_label());
            let data = Snapshot {
                base: Arc::new(base),
                local,
                disk: revision,
                disk_format,
                pages: pages::index_pages(
                    changes.lines.iter().map(|l| l.text.as_str()),
                    false,
                    cancelled,
                )?,
                diff: changes,
            };
            Some((mode, data))
        });
        cx.spawn(async move |this, cx| {
            let Some((mode, data)) = task.await else {
                return;
            };
            let _ = this.update(cx, |s, cx| {
                if let Some(r) = &mut s.review
                    && request.ptr_eq(&Arc::downgrade(&r.request))
                {
                    r.mode = mode;
                    r.data = Some(data);
                    cx.notify()
                }
            });
        })
        .detach()
    }
    pub(super) fn verify_review(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let r = self.review.as_ref()?;
        let data = r.data.as_ref()?;
        let index = self.tabs.iter().position(|t| t.e.entity_id() == r.id)?;
        let tab = &self.tabs[index];
        if tab.e.read(cx).is_composing() {
            return None;
        }
        if tab.n.rev != data.base.rev
            || tab.e.read(cx).value().as_ref() != data.local.as_ref()
            || tab.n.path != data.base.path
        {
            self.refresh_stale_review(w, cx);
            return None;
        }
        Some(index)
    }

    fn refresh_stale_review(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.review else { return };
        let refresh = if r
            .data
            .as_ref()
            .is_some_and(|data| data.disk_format.is_err())
        {
            Action::Show(r.id)
        } else {
            Action::Refresh
        };
        self.review_action(refresh, w, cx);
        if let Some(review) = &mut self.review {
            review.notice.insert_str(
                0,
                "Версия изменилась. Сравнение обновлено. Проверьте изменения перед сохранением. ",
            );
        }
    }

    pub(super) fn conflict_bar(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let issues = self
            .tabs
            .iter()
            .filter(|t| t.conflict.is_some())
            .collect::<Vec<_>>();
        let first = issues.first()?;
        let t = self
            .tabs
            .get(self.active)
            .filter(|t| t.conflict.is_some())
            .unwrap_or(first);
        let id = t.e.entity_id();
        let label = format!(
            "Не сохранено · {}   {}   ·   {}",
            issues.len(),
            t.n.path,
            t.conflict.as_ref()?
        );
        let light = self.appearance.light;
        let fill = rgb(if light { 0xffe6e8 } else { 0x512236 });
        let ink = rgb(if light { 0x782131 } else { 0xffedf3 });
        let action = rgb(if light { 0xffcbd0 } else { 0x883b56 });
        let hover = rgb(if light { 0xffb5bd } else { 0xa34b6a });
        let button = div()
            .id("review-conflict")
            .role(Role::Button)
            .aria_label("Сравнить версии")
            .relative()
            .cursor_pointer()
            .rounded_md()
            .flex_none()
            .bg(action)
            .hover(move |d| d.bg(hover))
            .px_3()
            .py_1()
            .child("Сравнить версии")
            .on_click(cx.listener(move |s, _, w, cx| s.review_action(Action::Show(id), w, cx)));
        #[cfg(test)]
        let button = button.child(
            canvas(
                |b, _, _| crate::smoke::CONFLICT_POINT.with(|p| p.set(Some(b.center()))),
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .bg(fill)
                .text_color(ink)
                .px_3()
                .py_1()
                .child(button)
                .child(div().min_w_0().flex_1().truncate().child(label))
                .into_any_element(),
        )
    }
    pub(super) fn review_view(&self, r: &Review, cx: &Context<Self>) -> impl IntoElement {
        if let Some(h) = &r.history {
            return self.history_view(r, h, cx).into_any_element();
        }
        let tab = self.tabs.iter().find(|t| t.e.entity_id() == r.id);
        let button = |id, label: &str, action| self.btn(id, label.into(), Cmd::Review(action), cx);
        let mut files = div()
            .id("review-files")
            .flex()
            .flex_none()
            .overflow_x_scroll()
            .gap_1();
        for (i, t) in self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.conflict.is_some())
        {
            files = files.child(
                div()
                    .flex_none()
                    .rounded_md()
                    .when(t.e.entity_id() == r.id, |d| d.bg(self.panel_active()))
                    .child(button(156000 + i, &t.n.path, Action::Show(t.e.entity_id()))),
            )
        }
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
                    .child(
                        div()
                            .text_lg()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child("Сравнение версий"),
                    )
                    .when(!r.saving, |d| {
                        d.child(button(155031, "Обновить сравнение", Action::Refresh))
                    })
                    .child(button(155000, "Закрыть  Esc", Action::Close)),
            )
            .child(files)
            .when(!r.notice.is_empty(), |d| d.child(r.notice.clone()));
        if let (Some(t), Some(data)) = (tab, r.data.as_ref()) {
            let mut modes = div().flex().flex_none().flex_wrap().gap_1();
            for (i, (mode, label)) in [
                (Mode::DiskLocal, "Диск → Редактор"),
                (Mode::BaseLocal, "Исходная → Редактор"),
                (Mode::BaseDisk, "Исходная → Диск"),
                (Mode::ThreeWay, "Объединить по исходной версии"),
            ]
            .into_iter()
            .enumerate()
            {
                if data.disk_format.is_err() && mode != Mode::BaseLocal {
                    continue;
                }
                modes = modes.child(
                    div()
                        .rounded_md()
                        .when(r.mode == mode, |d| d.bg(self.panel_active()))
                        .child(button(155010 + i, label, Action::Compare(mode))),
                )
            }
            let diff = &data.diff;
            let disk = match &data.disk_format {
                Ok(label) => (*label).into(),
                Err(e) => format!("недоступен · {e}"),
            };
            if r.saving {
                panel = panel
                    .child("Сохраняем копию… Если закрыть сравнение, копия сохранится отдельно.");
            } else if r.written {
                panel =
                    panel.child("Чтобы продолжить работу с текущей версией, обновите сравнение.");
            } else if let Some(text) = &r.preview {
                let mut rows = div()
                    .id(("merge-preview", r.page))
                    .overflow_scroll()
                    .flex_1()
                    .min_h_0()
                    .font_family(crate::fonts::mono());
                rows = text_page(rows, text, &r.preview_pages, r.page);
                if text.is_empty() {
                    rows = rows.child("Пустой файл");
                }
                panel=panel.child(format!("Предпросмотр копии · {} · блоков с диска {}",t.n.format_label(),diff.chosen()))
                    .child(rows)
                    .child(div().flex().gap_2()
                        .when(r.page>0,|d|d.child(button(155020,"←",Action::Page(r.page-1))))
                        .child(format!("{} / {}", r.page + 1, r.preview_pages.len()))
                        .when(r.page + 1 < r.preview_pages.len(),|d|d.child(button(155021,"→",Action::Page(r.page+1)))))
                    .child("Откроется новая копия. Полный текст редактора останется в черновиках исходной заметки. Файл на диске не изменится.")
                    .child(div().flex().flex_wrap().gap_2()
                        .child(button(155033,"К выбору блоков",Action::Back))
                        .child(div().rounded_md().bg(self.selected()).child(button(155034,"Сохранить объединённую копию",Action::Merge))));
            } else {
                panel = panel
                    .child(modes)
                    .child(format!(
                        "Редактор · {}     Диск · {disk}",
                        t.n.format_label()
                    ))
                    .child(format!(
                        "− {} строк слева      + {} строк справа",
                        diff.removed, diff.added
                    ));
                if r.mode == Mode::ThreeWay {
                    panel=panel.child("Независимые изменения выбраны автоматически. Проверьте блоки с диска и из редактора.");
                }
                let mut rows = div()
                    .id(("comparison", r.page))
                    .overflow_scroll()
                    .flex_1()
                    .min_h_0()
                    .font_family(crate::fonts::mono())
                    .when(diff.lines.is_empty(), |d| {
                        d.child("Текст совпадает. Проверьте формат файла и состояние записи.")
                    });
                let mut last = None;
                for (line, from, to) in fragments(diff, &data.pages, r.page) {
                    if matches!(r.mode, Mode::DiskLocal | Mode::ThreeWay)
                        && let Some(i) = line.block
                        && last != Some(i)
                    {
                        let disk = diff.from_disk(i);
                        let label = if disk {
                            "Взять из редактора"
                        } else {
                            "Взять с диска"
                        };
                        rows = rows.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .bg(self.panel())
                                .child(format!(
                                    "Блок {} · {}",
                                    i + 1,
                                    if diff.pending(i) {
                                        "Конфликт"
                                    } else if disk {
                                        "Диск"
                                    } else {
                                        "Редактор"
                                    }
                                ))
                                .when(diff.pending(i), |d| {
                                    d.child(div().rounded_md().bg(self.selected()).child(button(
                                        800000 + i,
                                        "Оставить из редактора",
                                        Action::KeepLocal(i),
                                    )))
                                })
                                .child(div().rounded_md().bg(self.selected()).child(button(
                                    500000 + i,
                                    label,
                                    Action::Toggle(i),
                                ))),
                        );
                        last = Some(i);
                    }
                    rows = rows.child(diff_fragment(line, from, to))
                }
                panel = panel.child(rows);
                if data.pages.len() > 1 {
                    panel = panel.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(r.page > 0, |d| {
                                d.child(button(155020, "←", Action::Page(r.page - 1)))
                            })
                            .child(format!("{} / {}", r.page + 1, data.pages.len()))
                            .when(r.page + 1 < data.pages.len(), |d| {
                                d.child(button(155021, "→", Action::Page(r.page + 1)))
                            }),
                    )
                }
                if diff.remaining() > 0 {
                    panel = panel.child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(format!(
                                "Нужно выбрать версию для блоков — {}",
                                diff.remaining()
                            ))
                            .child(button(155035, "К конфликту", Action::NextConflict)),
                    );
                } else if r.preparing {
                    panel = panel.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child("Готовим предпросмотр объединения…")
                            .child(button(155036, "Отменить", Action::Back)),
                    );
                } else if diff.chosen() > 0 {
                    panel=panel.child(format!("Блоков с диска — {}. Остальной текст из редактора. Обновление или смена сравнения сбросит выбор.",diff.chosen()))
                    .child(div().flex().child(button(155032,"Предпросмотр объединения",Action::Preview)));
                } else {
                    panel=panel.child("Копия сохранит содержимое редактора в новом файле. Исходный файл останется без изменений.")
                    .child(div().flex().child(div().rounded_md().bg(self.selected()).child(
                        self.btn(155030, "Сохранить обе версии".into(), Cmd::KeepBoth, cx)
                    )));
                }
            }
        } else {
            panel = panel.child("Чтение версий…")
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000080))
            .p_4()
            .child(panel)
            .into_any_element()
    }
}

fn diff_fragment(line: &vault::comparison::Line, from: usize, to: usize) -> impl IntoElement {
    let (prefix, color) = match (line.left, line.right) {
        (Some(_), None) => ("−", 0xe0526238),
        (None, Some(_)) => ("+", 0x35b87d36),
        _ => (" ", 0x00000000),
    };
    let number = |n: Option<usize>| n.map(|v| v.to_string()).unwrap_or_default();

    div()
        .bg(rgba(color))
        .px_2()
        .py_1()
        .whitespace_nowrap()
        .child(format!(
            "{:>5} {:>5}  {prefix}  {}{}{}",
            number(line.left),
            number(line.right),
            if from > 0 { "↳ " } else { "" },
            &line.text[from..to],
            if to < line.text.len() { " ↪" } else { "" }
        ))
}
