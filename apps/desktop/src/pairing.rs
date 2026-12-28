use super::*;
use std::path::PathBuf;
use vault::pair::{Pair, Phase, Progress};
mod agent;
struct Generation(u64);
impl Default for Generation {
    fn default() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}
impl Panel {
    fn visible_rows<'a>(&self, plan: &'a Pair) -> Vec<(usize, &'a vault::pair::Row)> {
        plan.rows()
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                if self.review {
                    r.selected()
                } else {
                    match self.filter {
                        1 => r.conflict(),
                        2 => r.attachment(),
                        3 => r.issue().is_some(),
                        4 => r.selected(),
                        5 => r.interrupted(),
                        _ => true,
                    }
                }
            })
            .collect()
    }
    fn stage(&mut self) {
        if let (Some(plan), Some(merge)) = (&mut self.plan, &self.merge) {
            match plan.stage_merge(self.index, merge) {
                Ok(()) => {
                    self.merge = None;
                    self.section = None;
                    self.result = None;
                    self.detail = None;
                    self.message = "Результат добавлен в план".into();
                    self.page = 0;
                }
                Err(e) => self.message = e,
            }
        }
    }
    fn preview(&mut self) {
        if let Some(m) = &self.merge {
            match m.preview() {
                Ok(text) => {
                    self.merge_page = self.page;
                    self.result = Some(text);
                    self.page = 0;
                    self.message.clear();
                }
                Err(e) => self.message = e,
            }
        }
    }
}
#[derive(Default)]
pub(super) struct Panel {
    generation: Generation,
    choosing: bool,
    token: Arc<()>,
    history: Option<vault::pair::History>,
    history_page: Option<usize>,
    clearing: bool,
    log_warning: String,
    progress: Option<Arc<Progress>>,
    pub plan: Option<Pair>,
    pub busy: bool,
    writing: bool,
    attachments: bool,
    filter: usize,
    page: usize,
    pub message: String,
    pub review: bool,
    index: usize,
    merge: Option<vault::pair::Merge>,
    prepared: Option<vault::Result<vault::pair::Merge>>,
    section: Option<usize>,
    merge_page: usize,
    result: Option<String>,
    pub detail: Option<(String, [Option<String>; 2])>,
    peer: Option<PathBuf>,
    offset: usize,
}
enum Pick {
    Side(Option<usize>),
    Both,
}
impl Desk {
    pub(super) fn begin_pair(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.wait_for_recovery(cx) || !self.enabled(&Cmd::Pair) || !self.sync(w, cx) {
            return;
        }
        self.view_focus.focus(w, cx);
        self.pairing = Some(Panel::default());
        cx.notify();
    }
    pub(super) fn close_pair(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.pairing {
            if p.writing || (p.busy && p.history_page.is_some()) {
                return;
            }
            if p.clearing {
                p.clearing = false;
            } else if p.history_page.take().is_some() {
                cx.notify();
                return;
            } else if p.result.take().is_some() {
                if p.merge.is_none() {
                    p.detail = None;
                }
                p.page = p.merge_page;
            } else if let Some(merge) = p.merge.take() {
                p.prepared = Some(Ok(merge));
                p.merge_page = p.page;
                p.page = 0;
            } else if p.detail.take().is_some() {
                p.prepared = None;
                p.section = None;
            } else if !std::mem::take(&mut p.review) {
                if let Some(progress) = &p.progress {
                    progress.stop();
                }
                self.pairing = None;
                self.focus_document(w, cx);
                cx.notify();
                return;
            }
            p.message.clear();
            cx.notify();
            return;
        }
        self.pairing = None;
        self.focus_document(w, cx);
        cx.notify()
    }
    fn watch_pair(progress: Arc<Progress>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut last = progress.status();
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(120))
                    .await;
                let active = this.update(cx, |s, cx| {
                    if !s
                        .pairing
                        .as_ref()
                        .and_then(|p| p.progress.as_ref())
                        .is_some_and(|job| Arc::ptr_eq(job, &progress))
                    {
                        return false;
                    }
                    let now = progress.status();
                    if now != last {
                        last = now;
                        cx.notify();
                    }
                    true
                });
                if !matches!(active, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }
    fn prompt_pair(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.pairing else { return };
        if p.busy || p.review || p.detail.is_some() || p.history_page.is_some() {
            return;
        }
        p.busy = true;
        p.choosing = true;
        let token = p.token.clone();
        let dialog = rfd::AsyncFileDialog::new().pick_folder();
        cx.spawn(async move |this, cx| {
            let choice = dialog.await;
            let _ = this.update(cx, |desk, cx| {
                let Some(p) = desk
                    .pairing
                    .as_mut()
                    .filter(|p| Arc::ptr_eq(&p.token, &token))
                else {
                    return;
                };
                p.choosing = false;
                p.busy = false;
                if let Some(file) = choice {
                    desk.scan_pair(file.path().to_owned(), cx)
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn scan_pair(&mut self, peer: PathBuf, cx: &mut Context<Self>) {
        let Some(p) = &mut self.pairing else { return };
        if p.busy {
            return;
        }
        let attachments = p.attachments;
        *p = Panel {
            busy: true,
            attachments,
            peer: Some(peer.clone()),
            ..Default::default()
        };
        let token = p.token.clone();
        let v = self.v.clone();
        let progress = Arc::new(Progress::default());
        p.progress = Some(progress.clone());
        Self::watch_pair(progress.clone(), cx);
        let task = cx.background_executor().spawn(async move {
            v.scan_pair(&peer, attachments, &progress).map(|plan| {
                let history = plan.activity(&v);
                (plan, history)
            })
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.pairing
                    && Arc::ptr_eq(&p.token, &token)
                {
                    p.busy = false;
                    p.progress = None;
                    match result {
                        Ok((plan, history)) => {
                            p.plan = Some(plan);
                            match history {
                                Ok(history) => p.history = Some(history),
                                Err(e) => p.log_warning = format!("История недоступна · {e}"),
                            }
                        }
                        Err(e) => p.message = e,
                    }
                    cx.notify()
                }
            });
        })
        .detach();
        cx.notify()
    }
    fn pick_pair(&mut self, i: usize, what: Pick, cx: &mut Context<Self>) {
        let Some(p) = &mut self.pairing else { return };
        let Some(plan) = &mut p.plan else { return };
        if p.review || p.busy || p.detail.is_some() || p.history_page.is_some() {
            return;
        }
        p.message.clear();
        match what {
            Pick::Both => {
                if let Err(e) = plan.keep_both(i) {
                    p.message = e
                }
            }
            Pick::Side(source) => plan.choose(i, source),
        }
        cx.notify()
    }
    pub(super) fn compare_pair(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(p) = &mut self.pairing else { return };
        if p.busy || p.review || p.detail.is_some() || p.history_page.is_some() {
            return;
        }
        let Some(plan) = p.plan.take() else { return };
        let token = p.token.clone();
        p.busy = true;
        p.message.clear();
        p.prepared = None;
        p.section = None;
        p.merge_page = 0;
        let job = cx.background_executor().spawn(async move {
            let comparison = plan.compare(i).map(|values| {
                let row = &plan.rows()[i];
                let prepared = (!row.attachment() && values.iter().all(Option::is_some))
                    .then(|| plan.merge(i, &values));
                (row.path().to_owned(), values, prepared)
            });
            (plan, comparison)
        });
        cx.spawn(async move |this, cx| {
            let (plan, result) = job.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = s.pairing.as_mut().filter(|p| Arc::ptr_eq(&p.token, &token)) else {
                    return;
                };
                p.busy = false;
                p.plan = Some(plan);
                match result {
                    Ok((path, values, prepared)) => {
                        p.page = 0;
                        p.index = i;
                        p.detail = Some((path, values));
                        p.prepared = prepared;
                    }
                    Err(e) => p.message = e,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn confirm_pair(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.sync(w, cx) {
            return;
        }
        let Some(p) = &mut self.pairing else { return };
        let Some(plan) = &p.plan else { return };
        if p.busy || !plan.can_apply() || p.detail.is_some() || p.history_page.is_some() {
            return;
        }
        if let Some(r) = plan.rows().iter().find(|r| {
            r.source() == Some(1)
                && r.deleting()
                && self
                    .tabs
                    .iter()
                    .chain(self.linked_sources.values())
                    .any(|t| t.n.path == r.path())
        }) {
            p.message = format!("Перед удалением закройте вкладку · {}", r.path());
            cx.notify();
            return;
        }
        if !p.review {
            p.generation = Generation::default();
            p.review = true;
            p.offset = 0;
            p.message.clear();
            cx.notify();
            return;
        }
        let Some(plan) = p.plan.take() else { return };
        p.busy = true;
        p.generation = Generation::default();
        p.writing = true;
        p.review = false;
        p.message.clear();
        let token = p.token.clone();
        let progress = Arc::new(Progress::default());
        p.progress = Some(progress.clone());
        Self::watch_pair(progress.clone(), cx);
        let local = self.v.clone();
        let task = cx.background_executor().spawn(async move {
            let (result, history) = plan.apply_recorded(&local, &progress);
            (result, progress.status(), plan, history)
        });
        cx.spawn(async move |this, cx| {
            let (result,status,plan,history) = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.pairing
                    && Arc::ptr_eq(&p.token, &token)
                {
                    p.busy = false;
                    p.writing = false;
                    p.progress=None;
                    match history {
                        Ok(history)=>{p.history=Some(history);p.log_warning.clear();},
                        Err(e)=>p.log_warning=format!("Не удалось записать историю · {e}"),
                    }
                    if status.stopped && !status.committed {
                        p.plan=Some(plan);
                        p.review=true;
                        p.message="Остановлено до записи. Проверьте план или вернитесь к выбору.".into();
                        cx.notify();
                        return;
                    }
                    p.message = match result {
                        Err(_) if status.stopped=>format!("Остановлено · выполнено {} из {}. Нажмите «Обновить», чтобы проверить оставшиеся действия.",status.done,status.total),
                        Err(e) if !status.committed=>format!("{e}. Запись файлов не началась. Обновите сравнение."),
                        Ok(n) => format!(
                            "Готово · обработано {n}. Для повторного сравнения нажмите «Обновить»."
                        ),
                        Err(e) => {
                            format!("{e}. Часть действий могла завершиться. Нажмите «Обновить».")
                        }
                    };
                    s.status = p.message.clone();
                    s.v = Arc::new((*s.v).clone());
                    s.refresh_visible_graphs(cx);

                    s.refresh(cx);
                    cx.notify()
                }
            });
        })
        .detach();
        cx.notify()
    }
    fn clear_pair_history(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.pairing else {
            return;
        };
        if p.busy || p.history_page.is_none() {
            return;
        }
        if !p.clearing {
            p.generation = Generation::default();
            p.clearing = true;
            cx.notify();
            return;
        }
        let Some(mut history) = p.history.take() else {
            return;
        };
        let token = p.token.clone();
        p.clearing = false;
        p.busy = true;
        let local = self.v.clone();
        let task = cx.background_executor().spawn(async move {
            let result = history.clear(&local);
            (result, history)
        });
        cx.spawn(async move |this, cx| {
            let (result, history) = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.pairing
                    && Arc::ptr_eq(&p.token, &token)
                {
                    p.busy = false;
                    p.history = Some(history);
                    p.history_page = Some(0);
                    match result {
                        Ok(()) => p.log_warning.clear(),
                        Err(error) => p.log_warning = format!("История не очищена · {error}"),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn pair_view(&self, p: &Panel, cx: &Context<Self>) -> impl IntoElement {
        let button = |id: usize, label: &'static str, selected: bool| {
            div()
                .id(("pair-control", id))
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .bg(if selected {
                    self.accent()
                } else {
                    self.selected()
                })
                .when(selected, |d| d.text_color(rgb(0xffffff)))
                .hover(|b| b.bg(self.accent()).text_color(rgb(0xffffff)))
                .child(label)
        };
        let mut actions = div().flex().flex_wrap().gap_2().items_center();
        let mut body = div()
            .id((
                if p.history_page.is_some() {
                    "pair-activity"
                } else if p.result.is_some() {
                    "pair-merged"
                } else if p.merge.is_some() {
                    "pair-blocks"
                } else if p.detail.is_some() {
                    "pair-detail"
                } else if p.review {
                    "pair-review"
                } else {
                    "pair-changes"
                },
                if let Some(i) = p.history_page {
                    i
                } else if p.detail.is_some() {
                    p.page + p.section.map_or(0, |i| (i + 1) * 2048)
                } else {
                    p.offset
                },
            ))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut header = div().flex().flex_col().gap_1();
        if let Some(peer) = &p.peer {
            header = header.child(div().text_sm().child(format!(
                "Местная · {}    ⇄    Вторая · {}",
                self.v.name().unwrap_or_default(),
                peer.display()
            )));
        }
        if p.busy && p.history_page.is_some() {
            body = body.child("Очищаем историю…");
        } else if let (Some(i), Some(history)) = (p.history_page, &p.history) {
            header=header.child("История синхронизации").child(div().text_sm().child("Последние 30 запусков для этой пары. Направления показаны относительно текущей местной папки."));
            if let Some(batch) = history.batches.get(i) {
                header = header.child(div().flex().flex_wrap().gap_2().items_center().child(
                    format!(
                        "{} · {} · выполнено {} из {} · {:.2} МиБ",
                        batch.time(),
                        batch.outcome(),
                        batch.done,
                        batch.planned,
                        batch.bytes as f64 / 1048576.
                    ),
                ));
                if let Some(path) = &batch.interrupted_path {
                    body = body.child(format!("Проверьте незавершённое действие · {path}"));
                }
                if batch.done > batch.entries.len() {
                    body = body.child(format!(
                        "Последние {} завершённых действий",
                        batch.entries.len()
                    ));
                }
                for entry in batch.entries.iter().rev() {
                    body = body.child(
                        div()
                            .py_2()
                            .border_b_1()
                            .border_color(self.selected())
                            .child(entry.path.clone())
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(self.accent())
                                    .child(history.label(entry)),
                            ),
                    );
                }
                if batch.entries.is_empty() {
                    body = body.child("Нет завершённых файловых действий");
                }
                if p.clearing {
                    header = header.child(
                        "Очистить историю этой пары? Файлы и журнал восстановления сохранятся.",
                    );
                } else {
                    actions = actions.child(format!("{} / {}", i + 1, history.batches.len()));
                    for (id, label, next) in [
                        (750030, "Новее", i.saturating_sub(1)),
                        (750031, "Старее", i + 1),
                    ] {
                        if next != i && next < history.batches.len() {
                            actions = actions.child(button(id, label, false).on_click(
                                cx.listener(move |s, _, _, cx| {
                                    if let Some(p) = &mut s.pairing {
                                        p.history_page = Some(next);
                                        cx.notify();
                                    }
                                }),
                            ));
                        }
                    }
                }
                actions = actions.child(
                    button(
                        750032,
                        if p.clearing {
                            "Подтвердить очистку"
                        } else {
                            "Очистить историю…"
                        },
                        false,
                    )
                    .on_click(cx.listener(|s, _, _, cx| s.clear_pair_history(cx))),
                );
            } else {
                body = body.child("Для этой пары пока нет записей");
            }
        } else if p.busy {
            if let Some(job) = &p.progress {
                let status = job.status();
                let phase = match status.phase {
                    Phase::Opening => "Открываем папки…",
                    Phase::Comparing if p.writing => "Повторно проверяем версии",
                    Phase::Comparing => "Сравниваем пути",
                    Phase::Preparing => "Подготавливаем журнал",
                    Phase::Writing => "Применяем изменения",
                    Phase::Finishing => "Сохраняем журнал…",
                };
                body = body.child(div().text_lg().child(phase));
                if status.total > 0 && status.phase != Phase::Preparing {
                    let ratio = status.done as f32 / status.total as f32;
                    body = body
                        .child(
                            div()
                                .my_3()
                                .w_full()
                                .h(px(6.))
                                .rounded_md()
                                .overflow_hidden()
                                .bg(self.selected())
                                .child(div().h_full().w(relative(ratio)).bg(self.accent())),
                        )
                        .child(format!(
                            "{} из {} · {:.0} %",
                            status.done,
                            status.total,
                            ratio * 100.
                        ));
                }
                if !status.path.is_empty() {
                    body = body.child(div().mt_2().text_sm().child(status.path));
                }
                if status.phase != Phase::Finishing {
                    if job.stopping() {
                        body =
                            body.child(div().mt_3().child("Останавливаем после текущей операции…"));
                    } else {
                        actions = actions.child(button(750020, "Остановить", false).on_click(
                            cx.listener(|s, _, _, cx| {
                                if let Some(job) =
                                    s.pairing.as_ref().and_then(|p| p.progress.as_ref())
                                {
                                    job.stop();
                                    cx.notify();
                                }
                            }),
                        ));
                        if p.writing {
                            body=body.child(div().mt_3().text_sm().child("Остановка дождётся завершения текущего действия. Уже записанные изменения сохранятся."));
                        }
                    }
                }
            } else {
                body = body.child(if p.choosing {
                    "Выберите вторую папку…"
                } else {
                    "Сравниваем версии…"
                })
            }
        } else if let Some((path, copies)) = &p.detail {
            header = header.child(path.clone());
            const CHUNK: usize = 16384;
            let pages = if let Some(result) = &p.result {
                result.len().div_ceil(CHUNK).max(1)
            } else if let Some(merge) = &p.merge {
                merge.section_lines(p.section).len().div_ceil(80).max(1)
            } else {
                copies
                    .iter()
                    .flatten()
                    .map(|s| s.len().div_ceil(CHUNK))
                    .max()
                    .unwrap_or(1)
                    .max(1)
            };
            if pages > 1 {
                header = header.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(button(6, "‹", false).on_click(cx.listener(|s, _, _, cx| {
                            if let Some(p) = &mut s.pairing {
                                p.page = p.page.saturating_sub(1);
                                cx.notify()
                            }
                        })))
                        .child(format!("Страница {} из {pages}", p.page + 1))
                        .child(
                            button(7, "›", false).on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(p) = &mut s.pairing {
                                    p.page = (p.page + 1).min(pages - 1);
                                    cx.notify()
                                }
                            })),
                        ),
                );
            }
            if let Some(result) = &p.result {
                header = header.child(
                    "Итоговый текст для обеих папок. Добавление в план ещё не меняет файлы.",
                );
                let start = result.floor_char_boundary(p.page * CHUNK);
                let end = result.floor_char_boundary((p.page + 1) * CHUNK);
                body = body.child(if result.is_empty() {
                    "Пустой файл".to_owned()
                } else {
                    result[start..end].to_owned()
                });
                if p.merge.is_some() {
                    actions = actions.child(button(750001, "В план", true).on_click(cx.listener(
                        |s, _, _, cx| {
                            if let Some(p) = &mut s.pairing {
                                p.stage();
                                cx.notify();
                            }
                        },
                    )));
                }
            } else if let Some(merge) = &p.merge {
                header=header.child(format!("Основа — местная версия. Нажмите на изменённую строку для выбора всего фрагмента. Из второй взято фрагментов · {}",merge.chosen_count()));
                let count = merge.sections();
                if count > 0 {
                    let mut nav = div().flex().flex_wrap().items_center().gap_2().text_sm();
                    if let Some(block) = p.section {
                        let origin = merge.section_start(block) / 80;
                        nav = nav
                            .child(button(750004, "Все отличия", false).on_click(cx.listener(
                                move |s, _, _, cx| {
                                    if let Some(p) = &mut s.pairing {
                                        p.section = None;
                                        p.page = origin;
                                        cx.notify();
                                    }
                                },
                            )))
                            .child(format!("Фрагмент {} из {count}", block + 1));
                        for (id, label, peer) in
                            [(750005, "Местная", false), (750006, "Вторая", true)]
                        {
                            nav =
                                nav.child(button(id, label, merge.chosen(block) == peer).on_click(
                                    cx.listener(move |s, _, _, cx| {
                                        if let Some(p) = &mut s.pairing
                                            && let Some(m) = &mut p.merge
                                        {
                                            if m.chosen(block) != peer {
                                                m.toggle(block);
                                            }
                                            p.message.clear();
                                            cx.notify();
                                        }
                                    }),
                                ));
                        }
                    } else {
                        nav = nav.child(format!("Фрагментов · {count}"));
                    }
                    let current = merge
                        .lines()
                        .iter()
                        .skip(p.page * 80)
                        .find_map(|line| line.block);
                    for (id, label, block) in [
                        (
                            750007,
                            "‹ Предыдущий",
                            p.section.map_or(count - 1, |i| (i + count - 1) % count),
                        ),
                        (
                            750008,
                            if p.section.is_some() {
                                "Следующий ›"
                            } else {
                                "К фрагменту ›"
                            },
                            p.section.map_or(current.unwrap_or(0), |i| (i + 1) % count),
                        ),
                    ] {
                        if p.section == Some(block) || (p.section.is_none() && id == 750007) {
                            continue;
                        }
                        nav = nav.child(button(id, label, false).on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some(p) = &mut s.pairing {
                                    p.section = Some(block);
                                    p.page = 0;
                                    p.message.clear();
                                    cx.notify();
                                }
                            },
                        )));
                    }
                    header = header.child(nav);
                }
                for (n, line) in merge
                    .section_lines(p.section)
                    .iter()
                    .enumerate()
                    .skip(p.page * 80)
                    .take(80)
                {
                    let peer = line.left.is_some() && line.right.is_none();
                    let index = line.block;
                    let chosen = index.is_some_and(|b| merge.chosen(b) == peer);
                    let side = if index.is_none() {
                        "  "
                    } else if peer {
                        "Вторая"
                    } else {
                        "Местная"
                    };
                    let number = if peer { line.left } else { line.right };
                    let mark = if chosen {
                        "●"
                    } else if index.is_some() {
                        "○"
                    } else {
                        " "
                    };
                    let row = div()
                        .id(("merge-line", n))
                        .flex()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .when(chosen, |d| d.bg(self.selected()))
                        .child(div().w(px(144.)).flex_none().text_sm().child(format!(
                            "{mark} {side} {}",
                            number.map(|v| v.to_string()).unwrap_or_default()
                        )))
                        .child(div().flex_1().min_w_0().child(line.text.clone()));
                    body = body.child(if let Some(block) = index {
                        row.cursor_pointer()
                            .hover(|d| d.bg(self.selected()))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(p) = &mut s.pairing
                                    && let Some(m) = &mut p.merge
                                {
                                    m.toggle(block);
                                    p.message.clear();
                                    cx.notify();
                                }
                            }))
                    } else {
                        row
                    });
                }
                actions = actions.child(button(750002, "Проверить результат", true).on_click(
                    cx.listener(|s, _, _, cx| {
                        if let Some(p) = &mut s.pairing {
                            p.preview();
                            cx.notify();
                        }
                    }),
                ));
            } else {
                if copies.iter().all(Option::is_some)
                    && p.plan
                        .as_ref()
                        .is_some_and(|plan| !plan.rows()[p.index].attachment())
                {
                    actions = actions.child(button(750003, "Выбрать фрагменты…", false).on_click(
                        cx.listener(|s, _, _, cx| {
                            if let Some(p) = &mut s.pairing {
                                match p.prepared.take() {
                                    Some(Ok(m)) => {
                                        p.merge = Some(m);
                                        p.page = p.merge_page;
                                        p.message.clear();
                                    }
                                    Some(Err(error)) => {
                                        p.message = error.clone();
                                        p.prepared = Some(Err(error));
                                    }
                                    None => p.message = "Обновите сравнение".into(),
                                }
                                cx.notify();
                            }
                        }),
                    ));
                }
                let mut columns = div().flex().gap_3();
                for (i, text) in copies.iter().enumerate() {
                    let preview = match text {
                        Some(t) if t.is_empty() => "Пустой файл".into(),
                        Some(t) if p.page * CHUNK >= t.len() => "Конец файла".into(),
                        Some(t) => t[t.floor_char_boundary(p.page * CHUNK)
                            ..t.floor_char_boundary((p.page + 1) * CHUNK)]
                            .to_owned(),
                        None => "Файл отсутствует".into(),
                    };
                    columns = columns.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .p_3()
                            .rounded_md()
                            .bg(self.selected())
                            .child(div().text_lg().child(if i == 0 {
                                "Местная"
                            } else {
                                "Вторая"
                            }))
                            .child(div().child(preview)),
                    )
                }
                body = body.child(columns);
            }
        } else {
            if !p.review {
                if p.history.is_some() {
                    actions = actions.child(button(750033, "История", false).on_click(
                        cx.listener(|s, _, _, cx| {
                            if let Some(p) = &mut s.pairing
                                && !p.busy
                            {
                                p.history_page = Some(0);
                                cx.notify();
                            }
                        }),
                    ));
                }
                let label = match (p.attachments, p.peer.is_some()) {
                    (false, false) => "☐ Вложения",
                    (true, false) => "☑ Вложения",
                    (false, true) => "Добавить вложения и пересчитать",
                    (true, true) => "Только заметки и пересчитать",
                };
                actions = actions.child(button(8, label, p.attachments).on_click(cx.listener(
                    |s, _, _, cx| {
                        if let Some(panel) = &mut s.pairing
                            && !panel.busy
                            && !panel.review
                        {
                            panel.attachments = !panel.attachments;
                            if let Some(peer) = panel.peer.clone() {
                                s.scan_pair(peer, cx)
                            }
                            cx.notify()
                        }
                    },
                )));
                actions = actions.child(
                    button(0, "Выбрать папку…", p.peer.is_none())
                        .on_click(cx.listener(|s, _, _, cx| s.prompt_pair(cx))),
                );
                if let Some(peer) = p.peer.clone() {
                    actions =
                        actions.child(button(1, "Обновить", false).on_click(
                            cx.listener(move |s, _, _, cx| s.scan_pair(peer.clone(), cx)),
                        ))
                }
            }
            if let Some(plan) = &p.plan {
                let selected = plan.rows().iter().filter(|r| r.selected()).count();
                let deleted = plan.rows().iter().filter(|r| r.deleting()).count();
                header = header.child(format!(
                    "Совпадают {}  ·  Выбрано {selected}  ·  В корзину {deleted}  ·  Пропуск {}",
                    plan.equal(),
                    plan.rows().len() - selected
                ));
                let interrupted = plan.rows().iter().filter(|r| r.interrupted()).count();
                let retries = plan
                    .rows()
                    .iter()
                    .filter(|r| r.resume_from().is_some() && !r.selected())
                    .count();
                if interrupted + plan.reconciled() + plan.deferred() > 0 {
                    header=header.child(div().text_sm().child(format!(
                        "После прерывания · совпали {} · расходятся или недоступны {interrupted} · вне текущего сравнения {}",
                        plan.reconciled(),plan.deferred())));
                    if !p.review && retries > 0 {
                        header=header.child(div().flex().flex_wrap().gap_2().items_center()
                            .child(button(500010,"Добавить повторы в план",false).on_click(cx.listener(|s,_,_,cx|{
                                if let Some(panel)=&mut s.pairing && !panel.busy && !panel.review && let Some(plan)=&mut panel.plan {
                                    let added=plan.select_retries();
                                    panel.filter=5;
                                    panel.offset=0;
                                    panel.message=format!("Добавлено повторов · {added}. Ранее выбранные действия остались в плане.");
                                    cx.notify();
                                }
                            })))
                            .child(div().text_sm().child(format!("Можно повторить копирование · {retries}. Проверьте направления перед записью."))));
                    }
                }
                if plan.excluded_folders() > 0 || !plan.disabled_media().is_empty() {
                    let kinds = plan
                        .disabled_media()
                        .iter()
                        .map(|kind| match kind {
                            vault::pair::MediaKind::Image => "изображения",
                            vault::pair::MediaKind::Pdf => "PDF",
                            vault::pair::MediaKind::Audio => "аудио",
                            vault::pair::MediaKind::Video => "видео",
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    let suffix = if kinds.is_empty() {
                        String::new()
                    } else {
                        format!(" · отключены {kinds}")
                    };
                    header = header.child(format!(
                        "Исключено путей {} · правил папок {}{suffix}",
                        plan.excluded(),
                        plan.excluded_folders()
                    ));
                }
                let transfer = plan.rows().iter().map(|r| r.transfer_bytes()).sum::<u64>();
                let count = plan
                    .rows()
                    .iter()
                    .filter(|r| r.attachment() && r.selected())
                    .count();
                header = header.child(format!(
                    "Копирование · {:.2} МиБ · вложений {count}",
                    transfer as f64 / 1048576.
                ));
                header=header.child(if p.review{
                    "Проверьте направления. Предыдущие вложения сохраняются в профиле. Совпадающие версии станут основой следующего сравнения."
                }else if p.attachments{
                    "Для вложений доступны копирование и замена. Удаление передаётся только для заметок. Пересчёт сбросит выбор."
                }else{
                    "Выберите версию для обеих папок. Выбор отсутствующей заметки отправит вторую копию в корзину. Пересчёт сбросит выбор."
                });
                if !p.review {
                    let mut tabs = div().flex().flex_wrap().gap_1();
                    for (n, title) in [
                        "Все",
                        "Конфликты",
                        "Вложения",
                        "Недоступные",
                        "Выбрано",
                        "Прерванные",
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        if (n == 2 && !p.attachments) || (n == 5 && interrupted == 0) {
                            continue;
                        }
                        tabs = tabs.child(button(500000 + n, title, p.filter == n).on_click(
                            cx.listener(move |s, _, _, cx| {
                                if let Some(panel) = &mut s.pairing {
                                    panel.filter = n;
                                    panel.offset = 0;
                                    cx.notify()
                                }
                            }),
                        ));
                    }
                    header = header.child(tabs);
                }
                let rows = p.visible_rows(plan);
                if rows.is_empty() {
                    body = body.child(if !p.review && p.filter != 0 {
                        "По этому фильтру файлов нет"
                    } else if plan.can_apply() {
                        "Подтвердите совпадающие версии для следующих сравнений."
                    } else {
                        "Изменений нет"
                    })
                }
                let offset = p.offset.min(rows.len().saturating_sub(1) / 60 * 60);
                if rows.len() > 60 {
                    header = header.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(button(2, "‹", false).on_click(cx.listener(
                                move |s, _, _, cx| {
                                    if let Some(p) = &mut s.pairing {
                                        p.offset = offset.saturating_sub(60)
                                    }
                                    cx.notify()
                                },
                            )))
                            .child(format!(
                                "{}–{} из {}",
                                offset + 1,
                                (offset + 60).min(rows.len()),
                                rows.len()
                            ))
                            .child(button(3, "›", false).on_click(cx.listener({
                                let len = rows.len();
                                move |s, _, _, cx| {
                                    if let Some(p) = &mut s.pairing
                                        && offset + 60 < len
                                    {
                                        p.offset = offset + 60
                                    }
                                    cx.notify()
                                }
                            }))),
                    )
                }

                for (i, r) in rows.into_iter().skip(offset).take(60) {
                    let sizes = r
                        .sizes()
                        .map(|n| n.map_or_else(|| "нет".into(), |v| format!("{v} Б")));
                    let mut line = div()
                        .py_2()
                        .border_b_1()
                        .border_color(self.selected())
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().child(format!(
                            "{}{}",
                            if r.conflict() && r.attachment() {
                                "Конфликт вложений · "
                            } else if r.attachment() {
                                "Вложение · "
                            } else if r.conflict() {
                                "Конфликт · "
                            } else {
                                ""
                            },
                            r.path()
                        )));
                    if r.interrupted() {
                        let description = match r.resume_from() {
                            Some(0) => "Можно повторить · местная → вторая",
                            Some(_) => "Можно повторить · вторая → местная",
                            None if r.issue().is_some() => "Прервано · файл недоступен",
                            None => "Прервано · проверьте версии вручную",
                        };
                        line = line.child(div().text_sm().child(description));
                    }
                    let mut tools = div().flex().flex_wrap().gap_1().items_center().text_sm();
                    if r.merged().is_some() {
                        tools =
                            tools.child(button(10 + i * 6 + 5, "Итоговый текст", false).on_click(
                                cx.listener(move |s, _, _, cx| {
                                    if let Some(p) = &mut s.pairing
                                        && !p.busy
                                        && let Some(row) =
                                            p.plan.as_ref().and_then(|v| v.rows().get(i))
                                        && let Some(text) = row.merged()
                                    {
                                        p.index = i;
                                        p.page = 0;
                                        p.detail = Some((row.path().to_owned(), [None, None]));
                                        p.result = Some(text.to_owned());
                                        cx.notify();
                                    }
                                }),
                            ));
                    }
                    if !p.review && r.issue().is_none() {
                        let base = 10 + i * 6;
                        tools = tools.child(
                            button(base, "Сравнить", false)
                                .on_click(cx.listener(move |s, _, _, cx| s.compare_pair(i, cx))),
                        );
                        for (j, (label, source)) in [
                            ("Пропустить", None),
                            ("Местная", Some(0)),
                            ("Вторая", Some(1)),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            if source.is_some_and(|i| !r.available(i)) {
                                continue;
                            }
                            tools = tools.child(
                                button(
                                    base + 1 + j,
                                    label,
                                    r.source() == source
                                        && r.kept().is_none()
                                        && r.merged().is_none(),
                                )
                                .on_click(cx.listener(
                                    move |s, _, _, cx| s.pick_pair(i, Pick::Side(source), cx),
                                )),
                            )
                        }
                        if r.conflict() && r.sizes().iter().all(Option::is_some) {
                            tools =
                                tools.child(button(base + 4, "Обе", r.kept().is_some()).on_click(
                                    cx.listener(move |s, _, _, cx| s.pick_pair(i, Pick::Both, cx)),
                                ))
                        }
                    }
                    if r.issue().is_none() {
                        tools = tools.child(format!("{} / {}", sizes[0], sizes[1]))
                    }
                    tools = tools.child(
                        div()
                            .text_color(if r.deleting() {
                                rgb(0xd46a56)
                            } else {
                                self.accent()
                            })
                            .child(r.action().to_owned()),
                    );
                    line = line.child(tools);
                    if let Some(copy) = r.kept() {
                        line=line.child(format!("Местная останется основной. Вторая сохранится в обеих папках как {copy}"))
                    }
                    body = body.child(line);
                }
                if plan.can_apply() {
                    actions = actions.child(
                        button(
                            4,
                            if p.review {
                                "Применить"
                            } else {
                                "Проверить изменения"
                            },
                            true,
                        )
                        .on_click(cx.listener(|s, _, w, cx| s.confirm_pair(w, cx))),
                    )
                }
            } else if p.peer.is_none() {
                body=body.child(if p.attachments{"Сравниваются заметки Markdown, изображения, PDF, аудио и видео с учётом исключений. Canvas, Bases, настройки и скрытые файлы исключены. Перед записью вы увидите список изменений."}else{"Выберите вторую папку. Сравниваются заметки Markdown. Исключения можно задать в настройках синхронизации. Для изображений, PDF, аудио и видео включите «Вложения»."})
            }
        }
        if !p.writing && !(p.busy && p.history_page.is_some()) {
            actions = actions.child(
                button(
                    5,
                    if p.review || p.detail.is_some() || p.history_page.is_some() {
                        "Назад"
                    } else {
                        "Закрыть"
                    },
                    false,
                )
                .on_click(cx.listener(|s, _, w, cx| s.close_pair(w, cx))),
            )
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000077))
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .child(
                div()
                    .w_full()
                    .h_full()
                    .max_w(px(890.))
                    .max_h(px(720.))
                    .bg(self.panel())
                    .rounded_lg()
                    .shadow_lg()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_xl().child("Синхронизация · Две папки"))
                    .child(header)
                    .child(body)
                    .when(!p.log_warning.is_empty(), |d| {
                        d.child(p.log_warning.clone())
                    })
                    .when(!p.message.is_empty() && p.history_page.is_none(), |d| {
                        d.child(p.message.clone())
                    })
                    .child(actions),
            )
    }
}
