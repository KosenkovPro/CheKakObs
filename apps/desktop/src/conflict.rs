mod history;
use super::*;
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
    base: String,
    local: String,
    disk: vault::Result<String>,
    disk_format: vault::Result<&'static str>,
    pub diff: Comparison,
}
pub(super) struct Review {
    pub id: EntityId,
    mode: Mode,
    history: Option<history::History>,
    pub data: Option<Snapshot>,
    request: Arc<()>,
    pub page: usize,
    pub preview: Option<String>,
    previous_page: usize,
    pub notice: String,
}
const PAGE: usize = 80;
impl Desk {
    pub(super) fn review_action(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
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
                            let pending = |line: &&vault::comparison::Line| {
                                line.block.is_some_and(|i| data.diff.pending(i))
                            };
                            if let Some(i) = data
                                .diff
                                .lines
                                .iter()
                                .enumerate()
                                .find(|(i, l)| *i >= (r.page + 1) * PAGE && pending(l))
                                .map(|(i, _)| i)
                                .or_else(|| data.diff.lines.iter().position(|l| pending(&l)))
                            {
                                r.page = i / PAGE;
                            }
                        }
                        return;
                    }
                    Action::Toggle(i) | Action::KeepLocal(i) => {
                        if matches!(r.mode, Mode::DiskLocal | Mode::ThreeWay)
                            && r.preview.is_none()
                            && let Some(data) = &mut r.data
                        {
                            if matches!(action, Action::KeepLocal(_)) {
                                data.diff.keep_local(i)
                            } else {
                                data.diff.toggle(i);
                            }
                        }
                        return;
                    }
                    Action::Preview => {
                        if matches!(r.mode, Mode::DiskLocal | Mode::ThreeWay)
                            && r.preview.is_none()
                            && let Some(data) = &r.data
                            && data.diff.chosen() > 0
                            && data.diff.remaining() == 0
                        {
                            r.preview = data.diff.preview(&data.local);
                            r.previous_page = r.page;
                            r.page = 0;
                        }
                        return;
                    }
                    Action::Back => {
                        r.preview = None;
                        r.page = r.previous_page;
                        return;
                    }
                    Action::Compare(mode) => (r.id, mode),
                    Action::Page(page) => {
                        r.page = page;
                        return;
                    }
                    _ => (r.id, r.mode),
                }
            }
        };
        let Some(tab) = self
            .tabs
            .iter()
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
        let local = tab.e.read(cx).value().to_string();
        let v = self.v.clone();
        let request = Arc::new(());
        self.review = Some(Review {
            id,
            mode,
            history: None,
            data: None,
            request: request.clone(),
            page: 0,
            preview: None,
            previous_page: 0,
            notice: String::new(),
        });
        self.view_focus.focus(w, cx);
        let task = cx.background_executor().spawn(async move {
            let (revision, disk) = v.review_source(&base.path);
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
                base: base.rev,
                local,
                disk: revision,
                disk_format,
                diff: changes,
            };
            (mode, data)
        });
        cx.spawn(async move |this, cx| {
            let (mode, data) = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(r) = &mut s.review
                    && Arc::ptr_eq(&r.request, &request)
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
        if tab.n.rev != data.base
            || tab.e.read(cx).value().as_ref() != data.local
            || self.v.review_revision(&tab.n.path) != data.disk
        {
            let refresh = if data.disk_format.is_err() {
                Action::Show(r.id)
            } else {
                Action::Refresh
            };
            self.review_action(refresh, w, cx);
            if let Some(review) = &mut self.review {
                review.notice =
                    "Версия изменилась. Сравнение обновлено. Проверьте изменения перед сохранением."
                        .into()
            }
            return None;
        }
        Some(index)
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
        let button = div()
            .id("review-conflict")
            .relative()
            .cursor_pointer()
            .rounded_md()
            .flex_none()
            .bg(rgb(0x883b56))
            .hover(|d| d.bg(rgb(0xa34b6a)))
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
                .bg(rgb(0x512236))
                .text_color(rgb(0xffedf3))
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
                    .when(t.e.entity_id() == r.id, |d| d.bg(self.selected()))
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
                    .child(div().text_lg().child("Сравнение версий"))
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
                        .when(r.mode == mode, |d| d.bg(self.selected()))
                        .child(button(155010 + i, label, Action::Compare(mode))),
                )
            }
            let diff = &data.diff;
            let disk = match &data.disk_format {
                Ok(label) => (*label).into(),
                Err(e) => format!("недоступен · {e}"),
            };
            if let Some(text) = &r.preview {
                let mut rows = div()
                    .id(("merge-preview", r.page))
                    .overflow_scroll()
                    .flex_1()
                    .min_h_0()
                    .font_family("Consolas");
                let start = r.page * PAGE;
                let mut lines = text.split_inclusive('\n').enumerate().skip(start);
                for (i, line) in lines.by_ref().take(PAGE) {
                    let label = line
                        .strip_suffix('\n')
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("{line}  ⟨нет перевода строки⟩"));
                    rows = rows.child(
                        div()
                            .whitespace_nowrap()
                            .child(format!("{:>5}  {label}", i + 1)),
                    );
                }
                if text.is_empty() {
                    rows = rows.child("Пустой файл");
                }
                panel=panel.child(format!("Предпросмотр копии · {} · блоков с диска {}",t.n.format_label(),diff.chosen()))
                    .child(rows)
                    .child(div().flex().gap_2()
                        .when(r.page>0,|d|d.child(button(155020,"←",Action::Page(r.page-1))))
                        .child(format!("Страница {}",r.page+1))
                        .when(lines.next().is_some(),|d|d.child(button(155021,"→",Action::Page(r.page+1)))))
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
                let start = r.page * PAGE;
                let mut rows = div()
                    .id(("comparison", r.page))
                    .overflow_scroll()
                    .flex_1()
                    .min_h_0()
                    .font_family("Consolas")
                    .when(diff.lines.is_empty(), |d| {
                        d.child("Текст совпадает. Проверьте формат файла и состояние записи.")
                    });
                let mut last = None;
                for line in diff.lines.iter().skip(start).take(PAGE) {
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
                    rows = rows.child(diff_row(line))
                }
                panel = panel.child(rows);
                if diff.lines.len() > PAGE {
                    panel = panel.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(r.page > 0, |d| {
                                d.child(button(155020, "←", Action::Page(r.page - 1)))
                            })
                            .child(format!(
                                "{} / {}",
                                r.page + 1,
                                diff.lines.len().div_ceil(PAGE)
                            ))
                            .when(start + PAGE < diff.lines.len(), |d| {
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
                } else if diff.chosen() > 0 {
                    panel=panel.child(format!("Блоков с диска — {}. Остальной текст из редактора. Обновление или смена сравнения сбросит выбор.",diff.chosen()))
                    .child(div().flex().child(button(155032,"Предпросмотр объединения",Action::Preview)));
                } else {
                    panel=panel.child("Копия сохранит содержимое редактора в новом файле. Исходный файл останется без изменений.")
                .child(div().flex().flex_wrap().gap_2()
                    .child(div().rounded_md().bg(self.selected()).child(self.btn(155030,"Сохранить обе версии".into(),Cmd::KeepBoth,cx)))
                    .child(button(155031,"Обновить сравнение",Action::Refresh)));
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

fn diff_row(line: &vault::comparison::Line) -> impl IntoElement {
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
            "{:>5} {:>5}  {prefix}  {}",
            number(line.left),
            number(line.right),
            line.text
        ))
}
