use super::*;
use std::path::PathBuf;
use vault::pair::{Pair, Phase, Progress};
mod agent;
mod changes;
mod webdav;
const LINK_ROWS: usize = 20;
struct Generation(u64);
impl Default for Generation {
    fn default() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}
fn merge_labels(m: &vault::pair::Merge, block: usize) -> [(&'static str, bool); 2] {
    [
        (
            if m.empty_side(block, false) {
                "Местная · без фрагмента"
            } else {
                "Местная"
            },
            false,
        ),
        (
            if m.empty_side(block, true) {
                "Вторая · без фрагмента"
            } else {
                "Вторая"
            },
            true,
        ),
    ]
}

struct PathSearch {
    input: Entity<InputState>,
    _subscription: Subscription,
}

struct PathQuery(Vec<String>);

impl PathQuery {
    fn new(raw: &str) -> Self {
        Self(
            raw.replace('\\', "/")
                .to_lowercase()
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
        )
    }

    fn empty(&self) -> bool {
        self.0.is_empty()
    }

    fn matches(&self, path: &str) -> bool {
        if self.empty() {
            return true;
        }
        let path = path.to_lowercase();
        self.0.iter().all(|word| path.contains(word))
    }

    fn batches<'a>(
        &self,
        history: &'a vault::pair::History,
    ) -> Vec<(usize, &'a vault::pair::Batch)> {
        history
            .batches
            .iter()
            .enumerate()
            .filter(|(_, batch)| {
                self.empty()
                    || batch
                        .interrupted_path
                        .as_deref()
                        .is_some_and(|s| self.matches(s))
                    || batch.entries.iter().any(|e| self.matches(&e.path))
            })
            .collect()
    }
}

impl Panel {
    fn path_query(&self, cx: &App) -> String {
        self.search
            .as_ref()
            .map(|s| s.input.read(cx).value().to_string())
            .unwrap_or_default()
    }

    pub(super) fn path_input(&self) -> Option<&Entity<InputState>> {
        if self.review
            || self.clearing
            || self.busy
            || self.detail.is_some()
            || (self.plan.is_none() && self.history_page.is_none())
        {
            return None;
        }
        self.search.as_ref().map(|s| &s.input)
    }

    fn visible_rows<'a>(
        &self,
        plan: &'a Pair,
        query: &PathQuery,
    ) -> Vec<(usize, &'a vault::pair::Row)> {
        plan.rows()
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                if self.review {
                    r.selected()
                } else {
                    if !query.matches(r.path())
                        && !r.kept().is_some_and(|path| query.matches(path))
                        && !r.movement().is_some_and(|hint| {
                            query.matches(&hint.old_path) || query.matches(&hint.new_path)
                        })
                    {
                        return false;
                    }
                    match self.filter {
                        1 => r.conflict(),
                        2 => r.attachment(),
                        3 => r.issue().is_some(),
                        4 => r.selected(),
                        5 => r.interrupted(),
                        6 => r.needs_recheck(),
                        7 => r.manual(),
                        8 => r.paused(),
                        9 => r.movement().is_some(),
                        _ => true,
                    }
                }
            })
            .collect()
    }
    fn pause_matches(&mut self, pause: bool, cx: &App) {
        if self.busy
            || self.review
            || self.detail.is_some()
            || self.history_page.is_some()
            || self.path_input().is_some_and(|f| f.read(cx).is_composing())
        {
            return;
        }
        let Some(plan) = &self.plan else { return };
        // Freeze the result set before changing membership in selected/paused filters.
        let query = PathQuery::new(&self.path_query(cx));
        let targets: Vec<_> = self
            .visible_rows(plan, &query)
            .into_iter()
            .filter(|(_, row)| if pause { row.selected() } else { row.paused() })
            .map(|(i, _)| i)
            .collect();
        let plan = self.plan.as_mut().unwrap();
        for &i in &targets {
            plan.set_paused(i, pause);
        }
        self.generation = Generation::default();
        self.offset = 0;
        self.message = if pause {
            format!(
                "Отложено · {}. Выбор сохраняется до применения или закрытия плана.",
                targets.len()
            )
        } else {
            format!(
                "Возвращено в план · {}. Проверьте направления и удаления.",
                targets.len()
            )
        };
    }

    fn add_retries(&mut self, filtered: bool, cx: &App) {
        if self.busy
            || self.review
            || self.detail.is_some()
            || self.history_page.is_some()
            || self.path_input().is_some_and(|f| f.read(cx).is_composing())
        {
            return;
        }
        let Some(plan) = &self.plan else { return };
        let added = if filtered {
            let query = PathQuery::new(&self.path_query(cx));
            let targets: Vec<_> = self
                .visible_rows(plan, &query)
                .into_iter()
                .filter(|(_, row)| row.retry_candidate())
                .filter_map(|(i, row)| Some((i, row.resume_from()?)))
                .collect();
            let plan = self.plan.as_mut().unwrap();
            for &(i, side) in &targets {
                plan.choose(i, Some(side));
            }
            targets.len()
        } else {
            self.plan.as_mut().unwrap().select_retries()
        };
        self.filter = 5;
        self.offset = 0;
        self.message =
            format!("Добавлено повторов · {added}. Ранее выбранные действия остались в плане.");
    }
    fn merge_action(&mut self, action: &str) {
        let Some(m) = &mut self.merge else { return };
        let focus = match action {
            "nextPending" => {
                let start = self.section.map(|i| i + 1).unwrap_or_else(|| {
                    m.lines()
                        .iter()
                        .skip(self.page * 80)
                        .find_map(|line| line.block)
                        .unwrap_or(0)
                });
                m.next_pending(start)
            }
            "autoMerge" => {
                m.choose_independent();
                m.next_pending(0)
            }
            "remainingLocal" | "remainingPeer" => {
                m.choose_remaining(action == "remainingPeer");
                None
            }
            "restorePlan" => {
                m.restore_plan();
                None
            }
            "undoChoice" | "redoChoice" => m.undo_choice(action == "redoChoice"),
            _ => return,
        };
        if let Some(block) = focus {
            self.section = Some(block);
            self.page = 0;
        }
        self.message.clear();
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
    remote: Option<webdav::Remote>,
    generation: Generation,
    search: Option<PathSearch>,
    choosing: bool,
    token: Arc<()>,
    history: Option<vault::pair::History>,
    history_page: Option<usize>,
    clearing: bool,
    log_warning: String,
    progress: Option<Arc<Progress>>,
    pub plan: Option<Pair>,
    // A failed refresh must never make the old plan actionable.
    retry_plan: Option<Pair>,
    monitor: Option<changes::Monitor>,
    absent_choices: usize,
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
    move_links: Option<vault::pair::MoveLinks>,
    pub detail: Option<(String, [Option<String>; 2])>,
    peer: Option<PathBuf>,
    offset: usize,
}
enum Pick {
    Side(Option<usize>),
    Pause(bool),
    Move,
    Both,
}
pub(super) struct Background {
    panel: Panel,
    selection: vault::pair::Selection,
}

impl Panel {
    fn can_minimize(&self, cx: &App) -> bool {
        !self.busy
            && !self.writing
            && !self.review
            && !self.choosing
            && !self.clearing
            && self.detail.is_none()
            && self.history_page.is_none()
            && self.plan.is_some()
            && self.monitor.is_some()
            && !self
                .path_input()
                .is_some_and(|field| field.read(cx).is_composing())
    }

    pub(super) fn background_label(&self, lang: vault::UiLanguage) -> &'static str {
        match self.changes() {
            0 => lang.text("Синхронизация · наблюдение", "Sync · watching"),
            1 => lang.text("Изменения здесь", "Local changes"),
            2 => lang.text("Изменения во второй папке", "Peer changes"),
            3 => lang.text("Изменения в обеих папках", "Both folders changed"),
            _ => lang.text("Сравните папки заново", "Compare folders again"),
        }
    }
}

impl Desk {
    pub(super) fn background_pair(&self) -> Option<&Panel> {
        self.pair_background
            .as_ref()
            .filter(|b| self.workspace.pairing && b.selection == self.workspace.pair_selection)
            .map(|b| &b.panel)
    }

    fn minimize_pair(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.pairing.as_ref().is_some_and(|p| p.can_minimize(cx)) {
            return;
        }
        let mut panel = self.pairing.take().unwrap();
        panel.generation = Generation::default();
        self.pair_background = Some(Box::new(Background {
            panel,
            selection: self.workspace.pair_selection.clone(),
        }));
        self.focus_document(w, cx);
        cx.notify();
    }

    pub(super) fn begin_pair(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.wait_for_recovery(cx) || !self.enabled(&Cmd::Pair) || !self.sync(w, cx) {
            return;
        }
        self.view_focus.focus(w, cx);
        if self.background_pair().is_some() {
            let mut panel = self.pair_background.take().unwrap().panel;
            panel.generation = Generation::default();
            self.pairing = Some(panel);
            cx.notify();
            return;
        }
        self.pair_background = None;
        let lang = self.appearance.language;
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(lang.text("Поиск по пути · Ctrl+F", "Search paths · Ctrl+F"))
                .validate(|value, _| {
                    value.chars().count() <= 512 && !value.chars().any(char::is_control)
                })
        });
        let subscription = cx.subscribe(
            &input,
            |s, field, event: &gpui_component::input::InputEvent, cx| {
                if matches!(event, gpui_component::input::InputEvent::Change)
                    && let Some(p) = &mut s.pairing
                    && p.search.as_ref().is_some_and(|q| q.input == field)
                {
                    p.offset = 0;
                    if p.history_page.is_some() {
                        p.history_page = Some(0);
                    }
                    cx.notify();
                }
            },
        );
        self.pairing = Some(Panel {
            search: Some(PathSearch {
                input,
                _subscription: subscription,
            }),
            ..Panel::default()
        });
        cx.notify();
    }
    pub(super) fn close_pair(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.pairing {
            if let Some(remote) = &mut p.remote {
                if p.writing || remote.composing(cx) {
                    return;
                }
                if remote.selected.take().is_some() {
                    if let Some(inv) = &mut remote.inventory {
                        inv.clear_move_links();
                    }
                    p.page = 0;
                    remote.reset_password(self.appearance.language, w, cx);
                    p.generation = Generation::default();
                    p.message.clear();
                    self.view_focus.focus(w, cx);
                    cx.notify();
                    return;
                }
                if let Some(job) = p.progress.take() {
                    job.stop();
                }
                p.remote = None;
                p.busy = false;
                p.offset = 0;
                p.generation = Generation::default();
                p.message.clear();
                self.view_focus.focus(w, cx);
                cx.notify();
                return;
            }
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
                p.move_links = None;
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
        let same_pair = p.peer.as_ref() == Some(&peer);
        let mut previous = if same_pair {
            p.plan.take().or_else(|| p.retry_plan.take())
        } else {
            None
        };
        *p = Panel {
            search: p.search.take(),
            busy: true,
            attachments,
            peer: Some(peer.clone()),
            filter: if same_pair { p.filter } else { 0 },
            ..Default::default()
        };
        let token = p.token.clone();
        let v = self.v.clone();
        let progress = Arc::new(Progress::default());
        p.progress = Some(progress.clone());
        Self::watch_pair(progress.clone(), cx);
        let task = cx.background_executor().spawn(async move {
            let monitor = changes::Pending::start(&v, &peer, attachments);
            let result = v.scan_pair(&peer, attachments, &progress).map(|mut plan| {
                let absent = previous.take().map_or(0, |old| plan.retain_choices(old));
                let history = plan.activity(&v);
                (plan, history, absent, monitor)
            });
            (result, previous)
        });
        cx.spawn(async move |this, cx| {
            let (result, previous) = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.pairing
                    && Arc::ptr_eq(&p.token, &token)
                {
                    p.busy = false;
                    p.progress = None;
                    p.retry_plan = previous;
                    match result {
                        Ok((plan, history, absent, monitor)) => {
                            p.monitor = monitor.map(|monitor| monitor.attach(&plan, cx));
                            p.absent_choices = absent;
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
            Pick::Move => {
                p.message = match plan.stage_move(i) {
                    Ok(()) if plan.rows()[i].attachment() => self.appearance.language.text(
                        "Проверьте перенос вложения. Перед удалением старого файла его копия сохранится в истории восстановления.",
                        "Review the attachment move. A recovery copy will be saved before removing the old file.",
                    ).into(),
                    Ok(()) => "Перенос добавлен в план. Проверьте копирование и отправку старой версии в корзину.".into(),
                    Err(e) => e,
                };
                p.generation = Generation::default();
            }
            Pick::Both => {
                if let Err(e) = plan.keep_both(i) {
                    p.message = e
                }
            }
            Pick::Side(source) => plan.choose(i, source),
            Pick::Pause(paused) => {
                if plan.set_paused(i, paused) {
                    p.generation = Generation::default();
                }
            }
        }
        cx.notify()
    }
    fn inspect_pair_move(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let Some(p) = &mut self.pairing else { return };
        if p.busy
            || p.detail.is_some()
            || p.history_page.is_some()
            || p.path_input()
                .is_some_and(|field| field.read(cx).is_composing())
        {
            return;
        }
        let Some(plan) = p.plan.take() else { return };
        p.busy = true;
        p.message.clear();
        p.generation = Generation::default();
        let token = p.token.clone();
        let progress = Arc::new(Progress::default());
        p.progress = Some(progress.clone());
        Self::watch_pair(progress.clone(), cx);
        let job = cx.background_executor().spawn(async move {
            let result = match index {
                Some(i) => plan.inspect_move(i, &progress),
                None => plan.inspect_plan_links(&progress),
            };
            (plan, result)
        });
        cx.spawn(async move |this, cx| {
            let (plan, result) = job.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = s.pairing.as_mut().filter(|p| Arc::ptr_eq(&p.token, &token)) else {
                    return;
                };
                p.busy = false;
                p.progress = None;
                match result {
                    Ok(report) => {
                        p.page = 0;
                        let title = if let Some(i) = index {
                            p.index = i;
                            plan.rows()[i].path().to_owned()
                        } else {
                            s.appearance
                                .language
                                .text("Ссылки после синхронизации", "Links after sync")
                                .to_owned()
                        };
                        p.detail = Some((title, [None, None]));
                        p.move_links = Some(report);
                    }
                    Err(e) => p.message = e,
                }
                p.plan = Some(plan);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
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
        if p.changes() != 0 {
            p.message = "Обновите сравнение перед применением".into();
            cx.notify();
            return;
        }
        if p.busy || !plan.can_apply() || p.detail.is_some() || p.history_page.is_some() {
            return;
        }
        if let Some(r) = plan.rows().iter().find(|r| {
            r.source() == Some(1)
                && r.deleting()
                && (self
                    .tabs
                    .iter()
                    .chain(self.linked_sources.values())
                    .any(|t| t.n.path == r.path())
                    || (r.attachment()
                        && (self.files_out.contains_key(r.path())
                            || self.file_openings.contains_key(r.path())
                            || self.media_out.contains_key(r.path())
                            || self.grid.file(r.path()).is_some()
                            || self.pdf.tabs.iter().any(|t| t.path == r.path())
                            || self
                                .web
                                .items
                                .iter()
                                .any(|t| t.video.as_deref() == Some(r.path()))
                            || self.zoom.as_deref() == Some(r.path())
                            || self.audio.current_path() == Some(r.path()))))
        }) {
            p.message = format!(
                "Перед удалением закройте файл и остановите воспроизведение · {}",
                r.path()
            );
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
                    p.monitor = None;
                    if result.is_err() && !status.committed {
                        p.retry_plan = Some(plan);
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
        if p.busy
            || p.history_page.is_none()
            || !p.path_query(cx).trim().is_empty()
            || p.search
                .as_ref()
                .is_some_and(|s| s.input.read(cx).is_composing())
        {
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
        let query = PathQuery::new(&p.path_query(cx));
        if let Some(input) = p.path_input() {
            let mut search = div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().min_w_0().flex_1().child(Input::new(input)));
            if !input.read(cx).value().is_empty() {
                search = search.child(button(750035, "Сбросить поиск", false).on_click(
                    cx.listener(|s, _, w, cx| {
                        if let Some(field) = s.pairing.as_ref().and_then(Panel::path_input)
                            && !field.read(cx).is_composing()
                        {
                            field.update(cx, |f, cx| f.set_value("", w, cx));
                            cx.notify();
                        }
                    }),
                ));
            }
            header = header.child(search);
        }
        if let Some(remote) = &p.remote {
            body = body.child(self.webdav_body(p, remote, cx));
            if let Some(report) = remote.move_report() {
                let pages = report.entries.len().div_ceil(LINK_ROWS).max(1);
                for (id, label, page) in [
                    (9_000_005, "‹", p.page.checked_sub(1)),
                    (9_000_006, "›", (p.page + 1 < pages).then_some(p.page + 1)),
                ] {
                    if let Some(page) = page {
                        actions = actions.child(button(id, label, false).on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some(p) = &mut s.pairing
                                    && !p.busy
                                    && p.remote.as_ref().and_then(|r| r.move_report()).is_some()
                                {
                                    p.page = page;
                                    cx.notify();
                                }
                            },
                        )));
                    }
                }
            } else if let Some(inv) = &remote.inventory
                && remote.selected.is_none()
            {
                for (id, label, offset) in [
                    (9_000_003, "‹", p.offset.checked_sub(60)),
                    (
                        9_000_004,
                        "›",
                        (p.offset + 60 < inv.files.len()).then_some(p.offset + 60),
                    ),
                ] {
                    if let Some(offset) = offset {
                        actions = actions.child(button(id, label, false).on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some(p) = &mut s.pairing
                                    && p.remote.is_some()
                                {
                                    p.offset = offset;
                                    cx.notify();
                                }
                            },
                        )));
                    }
                }
            }
        } else if p.busy && p.history_page.is_some() {
            body = body.child("Очищаем историю…");
        } else if let (Some(i), Some(history)) = (p.history_page, &p.history) {
            header=header.child("История синхронизации").child(div().text_sm().child("До 30 запусков и до 50 последних действий в каждом. Направления показаны относительно местной папки."));
            let batches = query.batches(history);
            if !query.empty() {
                header = header.child(format!(
                    "Найдено запусков · {} из {}. Итоги каждого запуска показаны целиком.",
                    batches.len(),
                    history.batches.len()
                ));
            }
            if let Some(&(_, batch)) = batches.get(i) {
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
                if let Some(path) = &batch.interrupted_path
                    && query.matches(path)
                {
                    body = body.child(format!("Проверьте незавершённое действие · {path}"));
                }
                if batch.done > batch.entries.len() {
                    body = body.child(format!(
                        "Последние {} завершённых действий",
                        batch.entries.len()
                    ));
                }
                for entry in batch
                    .entries
                    .iter()
                    .rev()
                    .filter(|e| query.matches(&e.path))
                {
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
                    actions = actions.child(format!("{} / {}", i + 1, batches.len()));
                    for (id, label, next) in [
                        (750030, "Новее", i.saturating_sub(1)),
                        (750031, "Старее", i + 1),
                    ] {
                        if next != i && next < batches.len() {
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
                if query.empty() {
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
                }
            } else {
                body = body.child(if query.empty() {
                    "Для этой пары пока нет записей"
                } else {
                    "В сохранённой истории совпадений нет"
                });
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
            let pages = if let Some(report) = &p.move_links {
                report.entries.len().div_ceil(LINK_ROWS).max(1)
            } else if let Some(result) = &p.result {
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
            if let Some(report) = &p.move_links {
                let lang = self.appearance.language;
                if report.planned_moves != [0, 0] {
                    header = header
                        .child(format!(
                            "{} {} · {} {}",
                            lang.text("Переносов в местной папке", "Moves in local folder"),
                            report.planned_moves[0],
                            lang.text("во второй", "in peer"),
                            report.planned_moves[1]
                        ))
                        .child(lang.text(
                            "Учтены выбранные версии и слияния. Ссылки не изменятся автоматически.",
                            "Includes selected versions and merges. No automatic link edits.",
                        ));
                } else if let Some(hint) =
                    p.plan.as_ref().and_then(|v| v.rows()[p.index].movement())
                {
                    header = header.child(format!("{} → {}", hint.old_path, hint.new_path)).child(lang.text(
                        "Ссылки в принимающей папке. Оценка одного переноса без остальных действий плана. Автозамены нет.",
                        "Links in the receiving folder. Only this move is projected. Links are not updated automatically.",
                    ));
                }
                header = header.child(format!(
                    "{} {} · {} {} · {} {} · {} {} · {} {}",
                    lang.text("Проверено", "Scanned"),
                    report.scanned,
                    lang.text("Правок", "Edits"),
                    report.changes,
                    lang.text("Предупреждений", "Warnings"),
                    report.warnings,
                    lang.text("Пропущено", "Skipped"),
                    report.skipped,
                    lang.text("Не показано", "Omitted"),
                    report.omitted
                ));
                if report.entries.is_empty() {
                    body = body.child(lang.text(
                        "В проверенных заметках правок не найдено",
                        "No edits found in scanned notes",
                    ));
                }
                for entry in report
                    .entries
                    .iter()
                    .skip(p.page * LINK_ROWS)
                    .take(LINK_ROWS)
                {
                    let mut line = div()
                        .flex()
                        .flex_col()
                        .py_2()
                        .gap_1()
                        .border_b_1()
                        .border_color(self.selected())
                        .child(format!(
                            "{} · {} · {} {} · {} {}",
                            if entry.side == 0 {
                                lang.text("Местная", "Local")
                            } else {
                                lang.text("Вторая", "Peer")
                            },
                            entry.path,
                            lang.text("правок", "edits"),
                            entry.changes,
                            lang.text("предупреждений", "warnings"),
                            entry.warnings
                        ));
                    if entry.truncated {
                        line = line.child(div().text_sm().child(lang.text(
                            "Примеры сокращены. Счётчики учитывают все найденные ссылки.",
                            "Examples shortened. Counts include all matches.",
                        )));
                    }
                    for example in &entry.examples {
                        line = line.child(div().text_sm().child(example.clone()));
                    }
                    for warning in &entry.notices {
                        line = line.child(
                            div()
                                .text_sm()
                                .text_color(self.accent())
                                .child(warning.clone()),
                        );
                    }
                    body = body.child(line);
                }
            } else if let Some(result) = &p.result {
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
                if let Some(m) = &p.merge {
                    if m.remaining() > 0 {
                        header = header.child(format!(
                            "Без явного выбора · {}. Для них оставлен местный текст.",
                            m.remaining()
                        ));
                    }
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
                header = header.child(format!(
                    "Нажмите на строку, чтобы выбрать её версию фрагмента. Без выбора · {} (остаётся местная версия). Из второй · {}",
                    merge.remaining(), merge.chosen_count()
                ));
                if merge.has_ancestor() {
                    let available = merge.auto_count();
                    header = header.child(format!(
                        "Найдена общая версия в истории. Независимых правок без выбора · {available}. Пересечения требуют ручного выбора."
                    ));
                }
                if merge.restored() {
                    header = header.child(if merge.differs_from_plan() {
                        "Выбор отличается от плана. Проверьте результат и добавьте его в план для замены."
                    } else {
                        "Восстановлен выбор фрагментов из текущего плана."
                    });
                }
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
                        if merge.has_ancestor() {
                            nav = nav.child(match merge.suggested_peer(block) {
                                Some(true) => "Изменено во второй папке",
                                Some(false) => "Изменено в местной папке",
                                None => "Обе версии изменены",
                            });
                        }
                        for (label, peer) in merge_labels(merge, block) {
                            nav = nav.child(
                                button(
                                    750005 + peer as usize,
                                    label,
                                    merge.reviewed(block) && merge.chosen(block) == peer,
                                )
                                .on_click(cx.listener(
                                    move |s, _, _, cx| {
                                        if let Some(p) = &mut s.pairing
                                            && let Some(m) = &mut p.merge
                                        {
                                            m.choose(block, Some(peer));
                                            p.message.clear();
                                            cx.notify();
                                        }
                                    },
                                )),
                            );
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
                    if let Some(block) = p.section.filter(|&b| merge.reviewed(b)) {
                        nav = nav.child(button(750009, "Сбросить выбор", false).on_click(
                            cx.listener(move |s, _, _, cx| {
                                if let Some(p) = &mut s.pairing
                                    && let Some(m) = &mut p.merge
                                {
                                    m.choose(block, None);
                                    p.message.clear();
                                    cx.notify();
                                }
                            }),
                        ));
                    }
                    let pending = merge.remaining() > 0;
                    for (id, label, action, available) in [
                        (
                            750016,
                            "Выбрать независимые правки",
                            "autoMerge",
                            merge.auto_count() > 0,
                        ),
                        (750010, "К неразобранному", "nextPending", pending),
                        (750011, "Остальные из местной", "remainingLocal", pending),
                        (750012, "Остальные из второй", "remainingPeer", pending),
                        (750013, "Отменить выбор", "undoChoice", merge.can_undo()),
                        (750014, "Повторить выбор", "redoChoice", merge.can_redo()),
                        (
                            750015,
                            "Вернуть выбор из плана",
                            "restorePlan",
                            merge.differs_from_plan(),
                        ),
                    ] {
                        if available {
                            nav = nav.child(button(id, label, false).on_click(cx.listener(
                                move |s, _, _, cx| {
                                    if let Some(p) = &mut s.pairing {
                                        p.merge_action(action);
                                        cx.notify();
                                    }
                                },
                            )));
                        }
                    }
                    header = header.child(nav);
                }
                let mut previous = None;
                for (n, line) in merge
                    .section_lines(p.section)
                    .iter()
                    .enumerate()
                    .skip(p.page * 80)
                    .take(80)
                {
                    let peer = line.left.is_some() && line.right.is_none();
                    let index = line.block;
                    if p.section.is_none()
                        && index != previous
                        && let Some(block) = index
                    {
                        let mut choices = div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .py_1()
                            .text_sm()
                            .child(format!("Фрагмент {}", block + 1));
                        for (label, side) in merge_labels(merge, block) {
                            let selected = merge.reviewed(block) && merge.chosen(block) == side;
                            choices = choices.child(
                                button(800000 + 2 * block + side as usize, label, selected)
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if let Some(p) = &mut s.pairing
                                            && let Some(m) = &mut p.merge
                                        {
                                            m.choose(block, Some(side));
                                            p.message.clear();
                                            cx.notify();
                                        }
                                    })),
                            );
                        }
                        body = body.child(choices);
                    }
                    previous = index;
                    let chosen =
                        index.is_some_and(|b| merge.reviewed(b) && merge.chosen(b) == peer);
                    let side = if index.is_none() {
                        "  "
                    } else if peer {
                        "Вторая"
                    } else {
                        "Местная"
                    };
                    let number = if peer { line.left } else { line.right };
                    let mark = if index.is_some_and(|b| !merge.reviewed(b)) {
                        "?"
                    } else if chosen {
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
                                    m.choose(block, Some(peer));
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
                    let label = if p
                        .prepared
                        .as_ref()
                        .is_some_and(|m| m.as_ref().is_ok_and(|m| m.restored()))
                    {
                        "Продолжить выбор фрагментов…"
                    } else {
                        "Выбрать фрагменты…"
                    };
                    actions = actions.child(button(750003, label, false).on_click(cx.listener(
                        |s, _, _, cx| {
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
                        },
                    )));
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
                let retained = plan.rows().iter().filter(|r| r.retained()).count();
                let recheck = plan.rows().iter().filter(|r| r.needs_recheck()).count();
                if retained + recheck + p.absent_choices > 0 {
                    header = header.child(format!(
                        "Сохранён выбор · {retained}. Перепроверить · {recheck} (пропущены). Вне нового списка · {}",
                        p.absent_choices
                    ));
                }
                header = header.child(format!(
                    "Совпадают {}  ·  Выбрано {selected}  ·  К удалению {deleted}  ·  Пропуск {}",
                    plan.equal(),
                    plan.rows().len() - selected
                ));
                let rows = p.visible_rows(plan, &query);
                let moves = plan
                    .rows()
                    .iter()
                    .filter(|r| r.movement().is_some())
                    .count()
                    / 2;
                if moves > 0 {
                    header = header.child(format!("Возможные переносы · {moves}. Содержимое совпадает. Ссылки не переписываются."));
                }
                if plan.has_planned_moves() {
                    let generation = p.generation.0;
                    let label = self
                        .appearance
                        .language
                        .text("Проверить ссылки по плану", "Check plan links");
                    actions = actions.child(button(750021, label, false).on_click(cx.listener(
                        move |s, _, _, cx| {
                            if s.pairing
                                .as_ref()
                                .is_some_and(|p| p.generation.0 == generation)
                            {
                                s.inspect_pair_move(None, cx)
                            }
                        },
                    )));
                }
                if plan.move_blocked() {
                    header = header.child(div().text_color(rgb(0xd46a56)).child(
                        "Перенос приостановлен. Верните в план новую копию или отложите удаление старой."
                    ));
                }
                let paused = plan.rows().iter().filter(|r| r.paused()).count();
                if paused > 0 {
                    header = header.child(format!(
                        "Отложено · {paused}. Эти действия не выполнятся. После применения плана их нужно выбрать заново."
                    ));
                }
                let interrupted = plan.rows().iter().filter(|r| r.interrupted()).count();
                let retries = plan.rows().iter().filter(|r| r.retry_candidate()).count();
                if interrupted + plan.reconciled() + plan.deferred() > 0 {
                    header=header.child(div().text_sm().child(format!(
                        "После прерывания · совпали {} · расходятся или недоступны {interrupted} · вне текущего сравнения {}",
                        plan.reconciled(),plan.deferred())));
                    if !p.review && retries > 0 {
                        let matching = rows.iter().filter(|(_, row)| row.retry_candidate()).count();
                        let mut controls = div().flex().flex_wrap().gap_2().items_center();
                        for (id, label, filtered) in [
                            (500011, "Повторить найденные", true),
                            (500010, "Добавить все повторы в план", false),
                        ] {
                            if filtered && (matching == 0 || matching == retries) {
                                continue;
                            }
                            controls = controls.child(button(id, label, false).on_click(
                                cx.listener(move |s, _, _, cx| {
                                    if let Some(panel) = &mut s.pairing {
                                        panel.add_retries(filtered, cx);
                                        cx.notify();
                                    }
                                }),
                            ));
                        }
                        header = header.child(controls.child(div().text_sm().child(format!(
                            "Доступно повторов · {retries}, в выдаче · {matching}. Проверьте направления перед записью."
                        ))));
                    }
                }
                if plan.excluded_files() > 0
                    || plan.excluded_folders() > 0
                    || !plan.disabled_media().is_empty()
                {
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
                        "Исключено путей {} · правил папок {} · правил файлов {}{suffix}",
                        plan.excluded(),
                        plan.excluded_folders(),
                        plan.excluded_files()
                    ));
                }
                let transfer = plan.rows().iter().map(|r| r.transfer_bytes()).sum::<u64>();
                let count = plan
                    .rows()
                    .iter()
                    .filter(|r| r.attachment() && r.selected() && !r.deleting())
                    .count();
                header = header.child(format!(
                    "Копирование · {:.2} МиБ · вложений {count}",
                    transfer as f64 / 1048576.
                ));
                let archived = plan
                    .rows()
                    .iter()
                    .filter(|r| r.attachment() && r.deleting())
                    .count();
                if archived > 0 {
                    header = header.child(format!(
                        "Удаление вложений · {archived}. Копии сохранятся в истории восстановления соответствующей папки."
                    ));
                }
                header=header.child(if p.review{
                    "Проверьте направления. Предыдущие вложения сохраняются в профиле. Совпадающие версии станут основой следующего сравнения."
                }else if p.attachments{
                    "Для ранее синхронизированных файлов удаление выбирается вручную. Вложения сохраняются в истории восстановления, заметки — в корзине."
                }else{
                    "Выберите версию для обеих папок. Выбор отсутствующей заметки отправит вторую копию в корзину. При обновлении сохраняется ручной выбор для неизменённых файлов."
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
                        "Перепроверить",
                        "Ручной выбор",
                        "Отложено",
                        "Переносы",
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        if (n == 9 && moves == 0 && p.filter != 9)
                            || (n == 8 && paused == 0 && p.filter != 8)
                            || (n == 2 && !p.attachments)
                            || (n == 5 && interrupted == 0)
                            || (n == 6 && recheck == 0 && p.filter != 6)
                        {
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
                    for (id, label, pause) in [
                        (500012, "Отложить найденные", true),
                        (500013, "Вернуть найденные в план", false),
                    ] {
                        let count = rows
                            .iter()
                            .filter(|(_, r)| if pause { r.selected() } else { r.paused() })
                            .count();
                        if count == 0 {
                            continue;
                        }
                        let generation = p.generation.0;
                        let filter = p.filter;
                        let raw = p.path_query(cx);
                        tabs = tabs.child(
                            button(id, label, false)
                                .child(format!(" · {count}"))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if let Some(panel) = &mut s.pairing
                                        && panel.generation.0 == generation
                                        && panel.filter == filter
                                        && panel.path_query(cx) == raw
                                    {
                                        panel.pause_matches(pause, cx);
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                    header = header.child(tabs);
                }
                if !p.review && (!query.empty() || p.filter != 0) {
                    let hidden = selected - rows.iter().filter(|(_, r)| r.selected()).count();
                    let hidden_deletions =
                        deleted - rows.iter().filter(|(_, r)| r.deleting()).count();
                    let found = rows.len();
                    let label = match self.appearance.language {
                        vault::UiLanguage::Ru => format!(
                            "Найдено · {found}. Вне выдачи выбрано {hidden}, из них к удалению {hidden_deletions}. Перед записью будут показаны все действия."
                        ),
                        _ => format!(
                            "Matches · {found}. Selected outside filter · {hidden}, including {hidden_deletions} deletions. Review all actions before writing."
                        ),
                    };
                    header = header.child(
                        div()
                            .when(hidden_deletions > 0, |row| row.text_color(self.accent()))
                            .child(label),
                    );
                }
                if rows.is_empty() {
                    body = body.child(if !p.review && (p.filter != 0 || !query.empty()) {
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
                    if let Some(hint) = r.movement() {
                        let status = if r.staged_move() && r.selected() {
                            if r.attachment() {
                                self.appearance.language.text(
                                    "Удалить после архивации и проверки копий",
                                    "Remove after archiving and verifying copies",
                                )
                            } else {
                                self.appearance.language.text(
                                    "В корзину после проверки новой копии",
                                    "Trash after verifying the new copy",
                                )
                            }
                        } else {
                            "Возможный перенос"
                        };
                        let folder = if hint.source == 0 {
                            "во второй папке"
                        } else {
                            "в местной папке"
                        };
                        line = line.child(div().text_sm().child(format!(
                            "{status} {folder} · {} → {}",
                            hint.old_path, hint.new_path
                        )));
                    }
                    if r.needs_recheck() {
                        line = line.child(div().text_sm().text_color(self.accent()).child(
                            "Прежний выбор не перенесён. Перепроверьте версии перед выбором.",
                        ));
                    } else if r.retained() {
                        line = line.child(div().text_sm().child("Выбор сохранён при обновлении"));
                    }
                    if let Some((blocks, pending)) = r.staged_counts() {
                        line = line.child(div().text_sm().child(format!(
                            "Фрагментов в плане · {blocks}. Без явного выбора · {pending}"
                        )));
                    }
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
                    if r.movement().is_some() {
                        let generation = p.generation.0;
                        let label = self
                            .appearance
                            .language
                            .text("Проверить ссылки", "Check links");
                        tools = tools.child(button(4_000_000 + i, label, false).on_click(
                            cx.listener(move |s, _, _, cx| {
                                if s.pairing
                                    .as_ref()
                                    .is_some_and(|p| p.generation.0 == generation)
                                {
                                    s.inspect_pair_move(Some(i), cx)
                                }
                            }),
                        ));
                    }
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
                        if r.movement().is_some() {
                            let generation = p.generation.0;
                            tools = tools.child(
                                button(3_000_000 + i, "Запланировать перенос", false).on_click(
                                    cx.listener(move |s, _, _, cx| {
                                        if s.pairing
                                            .as_ref()
                                            .is_some_and(|p| p.generation.0 == generation)
                                        {
                                            s.pick_pair(i, Pick::Move, cx)
                                        }
                                    }),
                                ),
                            );
                        }
                        if r.selected() || r.paused() {
                            let pause = !r.paused();
                            let label = if pause {
                                "Отложить"
                            } else {
                                "Вернуть в план"
                            };
                            let generation = p.generation.0;
                            tools = tools.child(button(2_000_000 + i, label, false).on_click(
                                cx.listener(move |s, _, _, cx| {
                                    if s.pairing
                                        .as_ref()
                                        .is_some_and(|p| p.generation.0 == generation)
                                    {
                                        s.pick_pair(i, Pick::Pause(pause), cx)
                                    }
                                }),
                            ));
                        }
                        let base = 10 + i * 6;
                        tools = tools.child(
                            button(base, "Сравнить", false)
                                .on_click(cx.listener(move |s, _, _, cx| s.compare_pair(i, cx))),
                        );
                        for (j, (label, source)) in [
                            ("Пропустить", None),
                            (
                                if r.sizes()[0].is_none() {
                                    "Удалить во второй"
                                } else {
                                    "Местная"
                                },
                                Some(0),
                            ),
                            (
                                if r.sizes()[1].is_none() {
                                    "Удалить в местной"
                                } else {
                                    "Вторая"
                                },
                                Some(1),
                            ),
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
                                    !r.paused()
                                        && r.source() == source
                                        && r.kept().is_none()
                                        && r.merged().is_none(),
                                )
                                .on_click(cx.listener(
                                    move |s, _, _, cx| s.pick_pair(i, Pick::Side(source), cx),
                                )),
                            )
                        }
                        if r.conflict() && r.sizes().iter().all(Option::is_some) {
                            tools = tools.child(
                                button(base + 4, "Обе", !r.paused() && r.kept().is_some())
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.pick_pair(i, Pick::Both, cx)
                                    })),
                            )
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
                            .child(if r.paused() {
                                format!("Отложено · {}", r.action())
                            } else {
                                r.action().to_owned()
                            }),
                    );
                    line = line.child(tools);
                    if r.paused()
                        && let Some(copy) = r.kept()
                    {
                        line = line.child(format!("Отложенная копия · {copy}"));
                    } else if let Some(copy) = r.kept() {
                        line=line.child(format!("Местная останется основной. Вторая сохранится в обеих папках как {copy}"))
                    }
                    body = body.child(line);
                }
                if p.review
                    && p.changes() != 0
                    && let Some(peer) = p.peer.clone()
                {
                    actions =
                        actions.child(button(1, "Обновить", true).on_click(
                            cx.listener(move |s, _, _, cx| s.scan_pair(peer.clone(), cx)),
                        ));
                }
                if plan.can_apply() && p.changes() == 0 {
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
                if cfg!(windows) {
                    actions = actions.child(
                        button(9_000_007, "Git", false)
                            .on_click(cx.listener(|s, _, w, cx| s.open_git(w, cx))),
                    );
                }
                actions = actions.child(
                    button(9_000_009, "CheKak Sync", false)
                        .on_click(cx.listener(|s, _, w, cx| s.open_hosted(w, cx))),
                );
                actions = actions.child(
                    button(9_000_008, "S3", false)
                        .on_click(cx.listener(|s, _, w, cx| s.open_s3(w, cx))),
                );
                actions = actions.child(
                    button(9_000_002, "WebDAV", false)
                        .on_click(cx.listener(|s, _, w, cx| s.open_webdav(w, cx))),
                );
                body=body.child(if p.attachments{"Сравниваются заметки Markdown, изображения, PDF, аудио и видео с учётом исключений. Canvas, Bases, настройки и скрытые файлы исключены. Перед записью вы увидите список изменений."}else{"Выберите вторую папку. Сравниваются заметки Markdown. Исключения можно задать в настройках синхронизации. Для изображений, PDF, аудио и видео включите «Вложения»."})
            }
        }
        if p.can_minimize(cx) {
            let label = self.appearance.language.text("Свернуть", "Minimize");
            actions = actions.child(
                button(9_000_001, label, false)
                    .on_click(cx.listener(|s, _, w, cx| s.minimize_pair(w, cx))),
            );
        }
        if !p.writing && !(p.busy && p.history_page.is_some()) {
            actions = actions.child(
                button(
                    5,
                    if p.remote.is_some()
                        || p.review
                        || p.detail.is_some()
                        || p.history_page.is_some()
                    {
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
                    .child(div().text_xl().child(if p.remote.as_ref().is_some_and(|r| r.branch.is_some()) {
                        self.appearance.language.text("Синхронизация · Git", "Sync · Git")
                    } else if p.remote.as_ref().is_some_and(|r|r.hosted) {
                        self.appearance.language.text("Синхронизация · CheKak Sync", "Sync · CheKak Sync")
                    } else if p.remote.as_ref().is_some_and(|r|r.is_s3()) {
                        self.appearance.language.text("Синхронизация · S3", "Sync · S3")
                    } else if p.remote.is_some() {
                        self.appearance.language.text("Синхронизация · WebDAV", "Sync · WebDAV")
                    } else {
                        self.appearance.language.text("Синхронизация · Две локальные папки", "Sync · Two local folders")
                    }))
                    .when(p.plan.is_some() && !p.busy && p.history_page.is_none(), |d| {
                        let stale = p.changes() != 0;
                        let mut label = p.change_label().to_owned();
                        if stale {
                            label.push_str(". Обновите сравнение. Выбор для неизменённых файлов сохранится.");
                        }
                        d.child(div().flex_none().text_sm().when(stale, |d| d.text_color(self.accent()))
                            .child(label))
                    })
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
