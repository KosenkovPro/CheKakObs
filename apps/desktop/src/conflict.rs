mod history;
pub(crate) use history::{CopyText, Cursor as HistoryCursor, Loaded as HistoryPreview};
mod pages;
use super::*;
use pages::{Start, fragments, text_page};
use vault::comparison::{BlockChoice, Comparison, compare};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Mode {
    DiskLocal,
    ThreeWay,
    BaseLocal,
    BaseDisk,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HistoryPage {
    Diff,
    Blocks,
    Left,
    Right,
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Show(EntityId),
    Switch(EntityId),
    PickAlternate,
    CompareCasePath,
    CancelAlternate,
    HistoryText(HistoryPage),
    HistoryBlock(usize),
    CopyText(CopyText),
    RestoreHistory,
    OpenRestored,
    Compare(Mode),
    Refresh,
    Close,
    Page(usize),
    Toggle(usize),
    Choose(usize, BlockChoice),
    NextConflict,
    PreviousConflict,
    NextBlock,
    PreviousBlock,
    ResetBlock(usize),
    ResetChoices,
    ReplayChoice(bool),
    Preview,
    PreviewLinks,
    Back,
    Merge,
}
pub(super) struct Snapshot {
    base: Arc<Note>,
    local: SharedString,
    pub(super) disk: vault::Result<String>,
    disk_format: vault::Result<&'static str>,
    original_absent: bool,
    copy_in_root: bool,
    candidates: Vec<(String, String)>,
    candidate_start: usize,
    more_candidates: bool,
    exact_alternate: bool,
    searching: Option<Arc<()>>,
    reconnect_choice: Option<usize>,
    reconnect_generation: u64,
    reviewed_layouts: Option<Box<vault::Layouts>>,
    layout_impact: crate::rename::LayoutImpact,
    update_layouts: bool,
    links: Option<(std::sync::Weak<Vault>, vault::RecoveryLinks)>,
    pub diff: Comparison,
    identity: Option<[u8; 32]>,
    decisions: std::collections::BTreeMap<usize, BlockChoice>,
    trail: choices::Trail,
    pages: Vec<Start>,
    anchors: Vec<pages::Anchor>,
}
impl Snapshot {
    fn disk_state(&self) -> &'static str {
        match (&self.disk, &self.disk_format) {
            (Ok(_), Ok(_)) => "readable",
            (Ok(_), Err(_)) => "unsupported",
            (Err(_), _) if self.original_absent => "missing",
            _ => "unavailable",
        }
    }

    fn copy_allowed(&self, alternate: bool) -> bool {
        if alternate {
            self.disk_format.is_ok()
        } else {
            self.disk.is_ok() || self.original_absent
        }
    }
}

pub(super) struct Review {
    choices: choices::Choices,
    pub id: EntityId,
    mode: Mode,
    history: Option<history::History>,
    alternate: Option<String>,
    picker: Option<alternate::Picker>,
    pub data: Option<Snapshot>,
    pub(super) request: Arc<()>,
    pub page: usize,
    selected_block: Option<usize>,
    comparison_scroll: ScrollHandle,
    pub preview: Option<SharedString>,
    pub(super) saving: bool,
    written: bool,
    preparing: bool,
    previous_page: usize,
    preview_pages: Vec<Start>,
    pub notice: String,
    draft_at_open: Option<bool>,
}
const PAGE: usize = 80;

mod choices;
mod chooser;
mod mcp;
pub(crate) use chooser::ConflictTarget;
mod alternate;
mod merge;
mod reconnect;

impl Snapshot {
    fn writable_preview(&self, v: &Arc<Vault>) -> bool {
        self.links.as_ref().is_none_or(|(index, report)| {
            index.ptr_eq(&Arc::downgrade(v))
                && (!report.changes.is_empty() || self.diff.chosen() > 0)
        })
    }
}

impl Desk {
    pub(super) fn review_action(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(action, Action::CompareCasePath) {
            let Some(review) = self.review.as_ref() else {
                return;
            };
            let Some(data) = &review.data else { return };
            if review.alternate.is_some()
                || review.picker.is_some()
                || review.written
                || review.preparing
                || review.preview.is_some()
                || data.disk.is_ok()
                || data.original_absent
            {
                return;
            }
            if let Some(path) = self.v.case_replacement_hint(&data.base.path) {
                self.review_with_alternate(Action::Show(review.id), Some(path), w, cx);
            }
            return;
        }
        self.review_with_alternate(action, None, w, cx);
    }

    fn review_with_alternate(
        &mut self,
        action: Action,
        selected: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let switching = if let Action::Switch(id) = action {
            let Some(r) = self.review.as_ref() else {
                return;
            };
            if r.id == id
                || !self
                    .tabs
                    .iter()
                    .any(|t| t.e.entity_id() == id && !t.opening && t.conflict.is_some())
                || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
                || r.picker
                    .as_ref()
                    .is_some_and(|p| p.input.read(cx).is_composing())
            {
                return;
            }
            r.last_comparison(id)
                .filter(|(_, path)| path.as_ref().is_none_or(|p| self.v.contains_note(p)))
        } else {
            None
        };
        let alternate = match action {
            Action::Switch(_) => switching.as_ref().and_then(|(_, path)| path.clone()),
            Action::Show(_) => selected,
            _ => self.review.as_ref().and_then(|r| r.alternate.clone()),
        };
        let (id, mut mode) = match action {
            Action::PickAlternate => {
                self.pick_alternate(w, cx);
                return;
            }
            Action::CancelAlternate => {
                if let Some(r) = &mut self.review {
                    r.picker = None;
                }
                self.view_focus.focus(w, cx);
                return;
            }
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
            Action::Switch(id) => (id, switching.map_or(Mode::DiskLocal, |(mode, _)| mode)),
            Action::Show(id) => (
                id,
                if alternate.is_some() {
                    Mode::ThreeWay
                } else {
                    Mode::DiskLocal
                },
            ),
            _ => {
                let Some(r) = &mut self.review else { return };
                match action {
                    Action::NextConflict
                    | Action::PreviousConflict
                    | Action::NextBlock
                    | Action::PreviousBlock => {
                        r.jump_block(
                            matches!(action, Action::NextConflict | Action::NextBlock),
                            matches!(action, Action::NextConflict | Action::PreviousConflict),
                        );
                        return;
                    }
                    Action::ResetChoices | Action::ReplayChoice(_) => {
                        r.replay_choices(action);
                        return;
                    }
                    Action::Toggle(i) | Action::Choose(i, _) | Action::ResetBlock(i) => {
                        if matches!(r.mode, Mode::DiskLocal | Mode::ThreeWay)
                            && r.preview.is_none()
                            && !r.written
                            && r.picker.is_none()
                            && let Some(data) = &mut r.data
                        {
                            let visible = fragments(&data.diff, &data.pages, r.page)
                                .any(|(line, _, _)| line.block == Some(i));
                            if visible && data.edit_choice(i, action) {
                                r.selected_block = Some(i);
                                r.preparing = false;
                                r.request = Arc::new(());
                            }
                        }
                        return;
                    }
                    Action::Preview | Action::PreviewLinks => {
                        let adjust = matches!(action, Action::PreviewLinks);
                        if !matches!(r.mode, Mode::DiskLocal | Mode::ThreeWay)
                            || r.preview.is_some()
                            || r.preparing
                        {
                            return;
                        }
                        let Some(data) = &r.data else { return };
                        if data.diff.remaining() > 0
                            || data.disk_format.is_err()
                            || (!adjust && data.diff.chosen() == 0)
                            || (adjust && r.alternate.is_none())
                        {
                            return;
                        }
                        let correction = r
                            .alternate
                            .as_ref()
                            .filter(|_| adjust)
                            .map(|path| (self.v.clone(), data.base.clone(), path.clone()));
                        let plan = data.diff.preview_plan();
                        let local = data.local.clone();
                        r.preparing = true;
                        r.request = Arc::new(());
                        let token = Arc::downgrade(&r.request);
                        let cancel = token.clone();
                        let task = cx.background_executor().spawn(async move {
                            let cancelled = || cancel.strong_count() == 0;
                            let (text, links) = if let Some((v, base, path)) = correction {
                                let (text, report) =
                                    v.preview_moved_links(&base, &path, &local, &plan, cancelled)?;
                                (text, Some((Arc::downgrade(&v), report)))
                            } else {
                                (plan.render(&local, cancelled)?, None)
                            };
                            let pages =
                                pages::index_pages(text.split_inclusive('\n'), true, cancelled)?;
                            Some((text, pages, links))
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
                                let Some((text, pages, links)) = result else {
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
                                if let Some(data) = &mut r.data {
                                    data.links = links;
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
                                if let Some(data) = &mut r.data {
                                    data.links = None;
                                }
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
                            if r.preview.is_none() && r.page != page {
                                r.selected_block = None;
                                r.comparison_scroll = ScrollHandle::new();
                            }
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
        // An unchanged editor can be the last surviving copy when a source
        // was removed, moved or replaced while only linked views remained.
        let needs_draft = local.as_ref() != base.text
            || tab.draft.is_some()
            || self.v.changed(&base.path, &base.rev);
        let draft_at_open = needs_draft.then(|| {
            match self.v.preserve_buffer(&base, &local, &mut tab.draft) {
                Ok(()) => true,
                Err(e) => {
                    let lang = self.appearance.language;
                    notice = format!("{} · {e}", lang.text(
                        "Не удалось подтвердить черновик. Сохраните локальную версию отдельной копией",
                        "Could not verify the draft. Save the local version as a separate copy",
                    ));
                    false
                }
            }
        });
        let v = self.v.clone();
        let owner = Arc::new(());
        let request = Arc::downgrade(&owner);
        let cancel = request.clone();
        let choices = self
            .review
            .as_mut()
            .map(Review::take_choices)
            .unwrap_or_default();
        self.review = Some(Review {
            choices,
            id,
            mode,
            history: None,
            alternate: alternate.clone(),
            picker: None,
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
            notice,
            draft_at_open,
        });
        self.view_focus.focus(w, cx);
        let task = cx.background_executor().spawn(async move {
            let cancelled = || cancel.strong_count() == 0;
            if cancelled() {
                return None;
            }
            let original = alternate.is_none();
            let (revision, disk) = match alternate {
                Some(path) if v.contains_note(&path) => v.review_source(&path),
                Some(_) => (
                    Err("Файл перемещён".into()),
                    Err("Выбранный файл недоступен".into()),
                ),
                None => v.review_source(&base.path),
            };
            if cancelled() {
                return None;
            }
            let original_absent =
                original && revision.is_err() && v.review_is_current(&base.path, None, &revision);
            let copy_in_root = original_absent && v.missing_copy_folder(&base.path);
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
            let exact_alternate = disk.as_ref().is_ok_and(|n| v.reconnect_match(&base, n));
            let disk_format = disk.map(|n| n.format_label());
            let identity = revision
                .as_ref()
                .ok()
                .filter(|_| matches!(mode, Mode::DiskLocal | Mode::ThreeWay))
                .map(|rev| changes.selection_identity(&base.rev, rev, &local));
            let pages = pages::index_pages(
                changes.lines.iter().map(|l| l.text.as_str()),
                false,
                cancelled,
            )?;
            let anchors = if matches!(mode, Mode::DiskLocal | Mode::ThreeWay) {
                pages::block_anchors(&changes, &pages, cancelled)?
            } else {
                Vec::new()
            };
            let data = Snapshot {
                decisions: Default::default(),
                trail: Default::default(),
                identity,
                candidates: Vec::new(),
                candidate_start: 0,
                more_candidates: false,
                exact_alternate,
                searching: None,
                reconnect_choice: None,
                reconnect_generation: 0,
                reviewed_layouts: None,
                layout_impact: Default::default(),
                update_layouts: false,
                links: None,
                base: Arc::new(base),
                local,
                original_absent,
                copy_in_root,
                disk: revision,
                disk_format,
                pages,
                anchors,
                diff: changes,
            };
            Some((mode, data))
        });
        cx.spawn(async move |this, cx| {
            let Some((mode, mut data)) = task.await else {
                return;
            };
            let _ = this.update(cx, |s, cx| {
                if let Some(r) = &mut s.review
                    && request.ptr_eq(&Arc::downgrade(&r.request))
                {
                    r.mode = mode;
                    r.restore_choices(&mut data, s.appearance.language);
                    r.data = Some(data);
                    s.search_reconnect(cx);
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
        let refresh = if r.alternate.is_some()
            && self
                .tabs
                .iter()
                .any(|t| t.e.entity_id() == r.id && self.v.contains_note(&t.n.path))
            || r.data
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
        let mut issues: Vec<_> = self.tabs.iter().filter(|t| t.conflict.is_some()).collect();
        let writers = issues.len();
        issues.extend(
            self.linked_sources
                .values()
                .filter(|t| t.conflict.is_some()),
        );
        issues[writers..].sort_unstable_by(|a, b| a.n.path.cmp(&b.n.path));
        let first = *issues.first()?;
        let current = if let Some(link) = self.selected_link(false) {
            self.link_source(link.source)
        } else {
            self.tabs.get(self.active)
        };
        let t = current.filter(|t| t.conflict.is_some()).unwrap_or(first);
        let target = self.conflict_target(t);
        let lang = self.appearance.language;
        let compare = target.label(lang);
        let desk = cx.weak_entity();
        let chooser = self.conflict_chooser(issues.iter().copied(), move |target, w, cx| {
            let _ = desk.update(cx, |s, cx| s.inspect_conflict(target, w, cx));
        });
        let label = format!(
            "{} · {}   {}   ·   {}",
            lang.text("Конфликты", "Conflicts"),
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
            .aria_label(compare)
            .relative()
            .cursor_pointer()
            .rounded_md()
            .flex_none()
            .bg(action)
            .hover(move |d| d.bg(hover))
            .px_3()
            .py_1()
            .child(compare)
            .on_click(cx.listener(move |s, _, w, cx| {
                s.inspect_conflict(&target, w, cx);
            }));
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
                .children(chooser)
                .child(
                    div()
                        .id("conflict-details")
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .tooltip({
                            let text = label.clone();
                            move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(text.clone()).build(w, cx)
                            }
                        })
                        .child(label),
                )
                .into_any_element(),
        )
    }
    pub(super) fn review_view(&self, r: &Review, cx: &Context<Self>) -> impl IntoElement {
        if let Some(h) = &r.history {
            return self.history_view(r, h, cx).into_any_element();
        }
        let tab = self.tabs.iter().find(|t| t.e.entity_id() == r.id);
        let lang = self.appearance.language;
        let choices = r.choice_count(None);
        let close = if choices == 0 {
            lang.text("Закрыть  Esc", "Close  Esc")
        } else {
            lang.text(
                "Закрыть и сбросить весь выбор  Esc",
                "Close and clear all choices  Esc",
            )
        };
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
            let count = r.choice_count(Some(t.e.entity_id()));
            let label = if count > 0 {
                format!("{} · {} {count}", t.n.path, lang.text("выбрано", "chosen"))
            } else {
                t.n.path.clone()
            };
            files = files.child(
                div()
                    .flex_none()
                    .rounded_md()
                    .when(t.e.entity_id() == r.id, |d| d.bg(self.panel_active()))
                    .child(button(156000 + i, &label, Action::Switch(t.e.entity_id()))),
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
                            .child(lang.text("Сравнение версий", "Compare versions")),
                    )
                    .when(!r.saving, |d| {
                        d.child(button(
                            155031,
                            lang.text("Обновить сравнение", "Refresh comparison"),
                            Action::Refresh,
                        ))
                    })
                    .child(button(155000, close, Action::Close)),
            )
            .child(files)
            .when_some(r.draft_at_open, |d, verified| {
                let message = if verified {
                    lang.text(
                        "При открытии сравнения черновик совпадал с текстом редактора",
                        "Draft matched the editor when comparison opened",
                    )
                } else {
                    lang.text(
                        "При открытии сравнения черновик не подтверждён",
                        "Draft was not verified when comparison opened",
                    )
                };
                d.child(div().flex_none().text_xs().child(message))
            })
            .when(!r.notice.is_empty(), |d| d.child(r.notice.clone()));
        if let Some(path) = &r.alternate {
            panel = panel.child(format!("{} · {path}", lang.text("Версия с диска", "Disk version")))
                .child(lang.text("Копия появится рядом с выбранным файлом в формате исходной заметки.", "The copy will be saved next to the selected file in the original note’s format."));
        }
        if let Some(picker) = &r.picker {
            panel = panel.child(self.alternate_choices(picker, cx));
        } else if let (Some(t), Some(data)) = (tab, r.data.as_ref()) {
            let mut modes = div().flex().flex_none().flex_wrap().gap_1();
            for (i, (mode, label)) in [
                (
                    Mode::DiskLocal,
                    lang.text("Диск → Редактор", "Disk → Editor"),
                ),
                (
                    Mode::BaseLocal,
                    lang.text("Исходная → Редактор", "Base → Editor"),
                ),
                (Mode::BaseDisk, lang.text("Исходная → Диск", "Base → Disk")),
                (
                    Mode::ThreeWay,
                    lang.text("Объединить по исходной версии", "Three-way merge"),
                ),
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
            for (redo, label) in [
                (false, lang.text("Отменить выбор", "Undo choice")),
                (true, lang.text("Повторить выбор", "Redo choice")),
            ] {
                if r.can_replay(redo) {
                    modes = modes.child(button(
                        155050 + usize::from(redo),
                        label,
                        Action::ReplayChoice(redo),
                    ));
                }
            }
            if !r.preparing && !data.decisions.is_empty() {
                modes = modes.child(button(
                    155049,
                    self.appearance
                        .language
                        .text("Сбросить выбор блоков", "Reset block choices"),
                    Action::ResetChoices,
                ));
            }
            let diff = &data.diff;
            let disk = match &data.disk_format {
                Ok(label) => (*label).into(),
                Err(_) if data.original_absent => {
                    lang.text("файл отсутствует", "file missing").into()
                }
                Err(e) if data.disk.is_ok() => format!(
                    "{} · {e}",
                    lang.text("неподдерживаемый формат", "unsupported format")
                ),
                Err(e) => format!(
                    "{} · {e}",
                    lang.text("нет доступа к содержимому", "content unavailable")
                ),
            };
            if r.saving {
                panel = panel.child(lang.text(
                    "Сохраняем копию… Если закрыть сравнение, копия сохранится отдельно.",
                    "Saving a copy… Closing this comparison will let the save finish separately.",
                ));
            } else if r.written {
                panel = panel.child(lang.text(
                    "Чтобы продолжить работу с текущей версией, обновите сравнение.",
                    "Refresh the comparison to continue with the current version.",
                ));
            } else if let Some(text) = &r.preview {
                if let Some((index, report)) = &data.links {
                    let current = index.ptr_eq(&Arc::downgrade(&self.v));
                    let mut details = div().id("moved-links").max_h(px(100.)).overflow_scroll();
                    for warning in report.warnings.iter().take(24) {
                        details = details
                            .child(format!("{} · {warning}", lang.text("Проверить", "Review")));
                    }
                    for change in report.changes.iter().take(24) {
                        details = details.child(change.clone());
                    }
                    panel = panel.child(format!("{} · {}    {} · {}",
                        lang.text("Изменено ссылок", "Updated links"), report.changes.len(),
                        lang.text("Предупреждений", "Warnings"), report.warnings.len()))
                        .when(current && !data.writable_preview(&self.v), |d| d.child(lang.text("Ссылок для пересчёта нет. Вернитесь к выбору блоков и нажмите «Сохранить обе версии».", "No links need updating. Return to block selection and choose Keep both versions.")))
                        .when(!current, |d| d.child(lang.text("Дерево изменилось. Вернитесь к выбору блоков и повторите предпросмотр.", "The file tree changed. Return to block selection and preview again.")))
                        .when(report.changes.len() > 24 || report.warnings.len() > 24,
                            |d| d.child(lang.text("Показаны первые 24 записи каждой группы. Проверьте текст копии.", "Showing the first 24 entries per group. Review the copy.")))
                        .child(details);
                }
                let mut rows = div()
                    .id(("merge-preview", r.page))
                    .overflow_scroll()
                    .flex_1()
                    .min_h_0()
                    .map(crate::fonts::code_style);
                rows = text_page(rows, text, &r.preview_pages, r.page);
                if text.is_empty() {
                    rows = rows.child(lang.text("Пустой файл", "Empty file"));
                }
                panel=panel.child(format!("{} · {} · {} {}",
                    lang.text("Предпросмотр копии", "Copy preview"), t.n.format_label(),
                    lang.text("Блоков с диска", "Disk blocks"), diff.chosen()))
                    .child(rows)
                    .child(div().flex().gap_2()
                        .when(r.page>0,|d|d.child(button(155020,"←",Action::Page(r.page-1))))
                        .child(format!("{} / {}", r.page + 1, r.preview_pages.len()))
                        .when(r.page + 1 < r.preview_pages.len(),|d|d.child(button(155021,"→",Action::Page(r.page+1)))))
                    .child(lang.text("Откроется новая копия. Полный текст редактора останется в черновиках исходной заметки. Файл на диске не изменится.", "A new copy will open. The original note’s drafts will keep the full editor text. The file on disk will stay unchanged."))
                    .child(div().flex().flex_wrap().gap_2()
                        .child(button(155033,lang.text("К выбору блоков", "Back to block selection"),Action::Back))
                        .when(data.writable_preview(&self.v), |d| d.child(div().rounded_md().bg(self.selected()).child(button(155034,lang.text("Сохранить объединённую копию", "Save merged copy"),Action::Merge)))));
            } else {
                panel = panel
                    .child(modes)
                    .child(format!(
                        "{} · {}     {} · {disk}",
                        lang.text("Редактор", "Editor"),
                        t.n.format_label(),
                        lang.text("Диск", "Disk")
                    ))
                    .child(format!(
                        "− {} {}      + {} {}",
                        diff.removed,
                        lang.text("строк слева", "lines on the left"),
                        diff.added,
                        lang.text("строк справа", "lines on the right")
                    ));
                if r.alternate.is_some() {
                    panel = panel.child(
                        div()
                            .flex()
                            .when(!self.v.contains_note(&data.base.path), |d| {
                                d.child(button(
                                    155041,
                                    lang.text("Другой файл", "Another file"),
                                    Action::PickAlternate,
                                ))
                            })
                            .child(button(
                                155042,
                                lang.text("К исходному пути", "Original path"),
                                Action::Show(r.id),
                            )),
                    );
                } else if data.original_absent && !self.v.contains_note(&data.base.path) {
                    panel = panel.child(button(
                        155040,
                        lang.text(
                            "Найти перемещённую заметку по имени или пути…",
                            "Find a moved note by name or path…",
                        ),
                        Action::PickAlternate,
                    ));
                }
                if r.alternate.is_some() && data.disk.is_err() {
                    panel = panel.child(lang.text(
                        "Выберите доступную заметку или вернитесь к исходному пути.",
                        "Choose an available note or return to the original path.",
                    ));
                } else if data.disk.is_err()
                    && !data.original_absent
                    && let Some(path) = self.v.case_replacement_hint(&data.base.path)
                {
                    panel = panel.child(path).child(button(
                        155043,
                        lang.text(
                            "Сравнить с файлом в другом регистре",
                            "Compare with differently cased path",
                        ),
                        Action::CompareCasePath,
                    ));
                } else if data.disk.is_err() && !data.original_absent {
                    panel = panel.child(lang.text(
                        "Не удалось подтвердить, что файл отсутствует. Проверьте доступ и обновите сравнение.",
                        "Could not confirm the file is missing. Check access and refresh the comparison.",
                    ));
                } else if data.searching.is_some() {
                    panel = panel.child(lang.text(
                        "Ищем файлы с исходным содержимым…",
                        "Looking for files matching the original contents…",
                    ));
                } else if !data.candidates.is_empty() {
                    panel = panel.child(self.reconnect_choices(r, data, cx));
                } else if data.disk.is_err() && !self.v.contains_note(&data.base.path) {
                    panel = panel.child(lang.text(
                        "Побайтных совпадений среди доступных заметок не найдено.",
                        "No byte-for-byte matches found among the available notes.",
                    ));
                }
                if r.mode == Mode::ThreeWay {
                    panel=panel.child(lang.text("Независимые изменения выбраны автоматически. Проверьте блоки с диска и из редактора.", "Independent changes were selected automatically. Review the disk and editor blocks."));
                }
                let mut rows = div()
                    .id(("comparison", r.page))
                    .track_scroll(&r.comparison_scroll)
                    .overflow_scroll()
                    .flex_1()
                    .min_h_0()
                    .map(crate::fonts::code_style)
                    .when(diff.lines.is_empty(), |d| {
                        d.child(lang.text(
                            "Текст совпадает. Проверьте формат файла и состояние записи.",
                            "The text matches. Check the file format and save status.",
                        ))
                    });
                let mut last = None;
                for (line, from, to) in fragments(diff, &data.pages, r.page) {
                    if matches!(r.mode, Mode::DiskLocal | Mode::ThreeWay)
                        && let Some(i) = line.block
                        && last != Some(i)
                    {
                        let choice = diff.choice(i);
                        let disk = choice == Some(BlockChoice::Disk);
                        let combined = matches!(
                            choice,
                            Some(
                                BlockChoice::DiskThenLocal
                                    | BlockChoice::LocalThenDisk
                                    | BlockChoice::Inline
                            )
                        );
                        let label = if disk {
                            lang.text("Взять из редактора", "Use editor")
                        } else {
                            lang.text("Взять с диска", "Use disk")
                        };
                        let selected = r.selected_block == Some(i);
                        let status = if diff.pending(i) {
                            lang.text("Конфликт", "Unresolved")
                        } else if choice == Some(BlockChoice::Inline) {
                            lang.text("Правки объединены построчно", "Edits merged line by line")
                        } else if choice == Some(BlockChoice::DiskThenLocal) {
                            lang.text("Диск → редактор", "Disk → editor")
                        } else if choice == Some(BlockChoice::LocalThenDisk) {
                            lang.text("Редактор → диск", "Editor → disk")
                        } else if disk {
                            lang.text("Диск", "Disk")
                        } else {
                            lang.text("Редактор", "Editor")
                        };
                        let controls = div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .px_1()
                            .py_1()
                            .bg(self.panel())
                            .when(selected, |d| {
                                d.bg(self.selected())
                                    .border_l_2()
                                    .border_color(self.accent())
                            })
                            .child(format!(
                                "{} {} · {status}",
                                lang.text("Блок", "Block"),
                                i + 1
                            ))
                            .when(diff.pending(i) || combined, |d| {
                                d.child(div().rounded_md().bg(self.selected()).child(button(
                                    800000 + i,
                                    lang.text("Оставить из редактора", "Keep editor"),
                                    Action::Choose(i, BlockChoice::Local),
                                )))
                            })
                            .child(div().rounded_md().bg(self.selected()).child(button(
                                500000 + i,
                                label,
                                if combined {
                                    Action::Choose(i, BlockChoice::Disk)
                                } else {
                                    Action::Toggle(i)
                                },
                            )))
                            .when(diff.can_merge_line(i), |d| {
                                d.child(button(
                                    430000000 + i,
                                    lang.text("Объединить построчно", "Merge line by line"),
                                    Action::Choose(i, BlockChoice::Inline),
                                ))
                            })
                            .when(diff.can_combine(i), |d| {
                                d.child(button(
                                    210000000 + i,
                                    lang.text("Обе · сначала редактор", "Both · editor first"),
                                    Action::Choose(i, BlockChoice::LocalThenDisk),
                                ))
                                .child(button(
                                    320000000 + i,
                                    lang.text("Обе · сначала диск", "Both · disk first"),
                                    Action::Choose(i, BlockChoice::DiskThenLocal),
                                ))
                            })
                            .when(data.decisions.contains_key(&i), |d| {
                                d.child(button(
                                    1100000 + i,
                                    lang.text("Сбросить выбор", "Reset choice"),
                                    Action::ResetBlock(i),
                                ))
                            });
                        // Keep one child per header for keyboard navigation and page anchors.
                        let mut header = div().child(controls);
                        if let Some(text) = diff.inline_preview(i) {
                            header = header.child(self.inline_proposal(
                                i,
                                text,
                                choice,
                                "conflict-proposal",
                            ));
                        }
                        rows = rows.child(header);
                        last = Some(i);
                    }
                    rows = rows.child(diff_fragment(line, from, to))
                }
                panel = panel.child(rows);
                if !data.anchors.is_empty() && !r.preparing {
                    let position = r
                        .selected_block
                        .map_or_else(|| "–".to_owned(), |i| (i + 1).to_string());
                    panel = panel.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(format!(
                                "{} {position} / {}",
                                lang.text("Блок", "Block"),
                                data.anchors.len()
                            ))
                            .child(button(
                                155047,
                                lang.text("↑ Блок", "↑ Block"),
                                Action::PreviousBlock,
                            ))
                            .child(button(
                                155048,
                                lang.text("↓ Блок", "↓ Block"),
                                Action::NextBlock,
                            )),
                    );
                }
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
                if r.alternate.is_some()
                    && data.disk_format.is_ok()
                    && !r.preparing
                    && diff.remaining() == 0
                    && matches!(r.mode, Mode::ThreeWay | Mode::DiskLocal)
                {
                    panel = panel.child(div().flex().flex_wrap().gap_2()
                        .child(button(155044, lang.text("Предпросмотр с пересчётом ссылок", "Preview with updated links"), Action::PreviewLinks))
                        .child(lang.text("От исходной папки для общих и локальных строк. Строки с диска останутся как есть.", "Shared and local lines use the original folder as the base for links. Lines from disk stay unchanged.")));
                }
                if diff.remaining() > 0 {
                    panel = panel.child(
                        div()
                            .flex()
                            .gap_2()
                            .flex_wrap()
                            .items_center()
                            .child(format!(
                                "{} · {}",
                                lang.text("Осталось решить", "Unresolved"),
                                diff.remaining()
                            ))
                            .child(button(
                                155061,
                                lang.text("↑ Конфликт", "↑ Conflict"),
                                Action::PreviousConflict,
                            ))
                            .child(button(
                                155035,
                                lang.text("↓ Конфликт", "↓ Conflict"),
                                Action::NextConflict,
                            )),
                    );
                } else if r.preparing {
                    panel = panel.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(lang.text(
                                "Готовим предпросмотр объединения…",
                                "Preparing merge preview…",
                            ))
                            .child(button(
                                155036,
                                lang.text("Отменить", "Cancel"),
                                Action::Back,
                            )),
                    );
                } else if diff.chosen() > 0 {
                    panel=panel.child(format!("{} · {}. {}",
                        lang.text("Блоков с диска", "Disk blocks"), diff.chosen(),
                        lang.text("Остальной текст из редактора. Обновление или смена сравнения сбросит выбор.",
                                  "The remaining text comes from the editor. Refreshing or switching comparisons clears your choices.")))
                    .child(div().flex().child(button(155032,lang.text("Предпросмотр объединения", "Preview merge"),Action::Preview)));
                } else if data.copy_allowed(r.alternate.is_some()) {
                    let (hint, label) = if data.copy_in_root {
                        (lang.text(
                            "Исходная папка отсутствует. Копия появится в корне хранилища под свободным именем. Проверьте относительные ссылки.",
                            "The original folder is missing. A new copy will be saved in the vault root under an unused name. Check relative links.",
                        ), lang.text("Сохранить копию в корне", "Save copy in vault root"))
                    } else if data.original_absent {
                        (lang.text(
                            "Исходный файл отсутствует. Текст редактора сохранится под свободным именем в той же папке.",
                            "The original file is missing. The editor text will be saved under an unused name in the same folder.",
                        ), lang.text("Сохранить копию", "Save a copy"))
                    } else {
                        (lang.text(
                            "Копия сохранит содержимое редактора в новом файле. Исходный файл останется без изменений.",
                            "A new file will contain the editor text. The original file will remain unchanged.",
                        ), lang.text("Сохранить обе версии", "Keep both versions"))
                    };
                    panel = panel.child(hint).child(div().flex().child(
                        div().rounded_md().bg(self.selected()).child(self.btn(
                            155030,
                            label.into(),
                            Cmd::KeepBoth,
                            cx,
                        )),
                    ));
                }
            }
        } else {
            panel = panel.child(lang.text("Чтение версий…", "Reading versions…"))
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

impl Desk {
    pub(super) fn inline_proposal(
        &self,
        block: usize,
        text: &str,
        choice: Option<BlockChoice>,
        scope: &'static str,
    ) -> Div {
        let lang = self.appearance.language;
        let picked = choice == Some(BlockChoice::Inline);
        let title = if picked {
            lang.text(
                "Выбрано построчное объединение",
                "Line-by-line merge selected",
            )
        } else {
            lang.text(
                "Вариант построчного объединения",
                "Line-by-line merge suggestion",
            )
        };
        let ending = if text.ends_with('\n') {
            ""
        } else {
            lang.text(" · без перевода строки в конце", " · no final newline")
        };
        div()
            .px_2()
            .py_1()
            .border_l_2()
            .border_color(self.accent())
            .when(picked, |d| d.bg(self.selected()))
            .child(div().text_xs().child(format!("{title}{ending}")))
            .child(
                div()
                    .id((scope, block))
                    .max_h(px(144.))
                    .overflow_scroll()
                    .map(crate::fonts::code_style)
                    .whitespace_nowrap()
                    .child(text.strip_suffix('\n').unwrap_or(text).to_owned()),
            )
    }
}

fn diff_fragment(line: &vault::comparison::Line, from: usize, to: usize) -> Div {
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
