use super::*;
mod quick;
pub(crate) mod agent;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) fn quick_label(path: &str, alias: Option<&str>, recent: bool) -> String {
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let title = name.strip_suffix(".md").unwrap_or(name);
    let mut details = vec![];
    if let Some(alias) = alias {
        details.push(format!("Псевдоним · {alias}"));
    }
    if recent {
        details.push("Недавнее".into());
    }
    if !dir.is_empty() {
        details.push(dir.to_owned());
    }
    format!("{title}   {}", details.join("  ·  "))
}

pub(super) enum Mode {
    GoTo(go_to::Target),
    Property(properties::Edit),
    Destination {
        input: Entity<InputState>,
        source: String,
    },
    NewNote,
    NewFolder,
    NewCanvas,
    Base {
        folder: String,
        target: Option<Box<bases::InsertTarget>>,
    },
    Web,
    Palette,
    OpenTabs(bool),
    Slash(super::slash::Target),
    Quick,
    Compose(vault::ComposeRequest),
    Links {
        from: String,
        beside: bool,
        detached: bool,
        paths: Vec<String>,
        link: String,
    },
    Templates {
        list: Arc<journal::TemplateList>,
    },
}
// The quick switcher is a snapshot of the owner's ordering and module settings.
// Refresh it only when these inputs change, not on every editor notification.
pub(super) struct QuickContext {
    catalog: std::sync::Weak<Vault>,
    aliases: Option<std::sync::Weak<vault::quick::AliasWatch>>,
    epoch: Arc<()>,
    recent: Vec<String>,
    canvas: bool,
    bases: bool,
    attachments: bool,
    existing_only: bool,
    excluded: String,
}

impl QuickContext {
    pub(super) fn capture(d: &Desk, query: &str) -> Self {
        Self {
            catalog: Arc::downgrade(&d.v),
            aliases: (!query.trim().is_empty()).then(|| Arc::downgrade(&d.quick_alias_epoch)),
            epoch: d.window_epoch.clone(),
            recent: d.recent_documents.clone(),
            canvas: d.workspace.canvas,
            bases: d.workspace.bases,
            attachments: d.workspace.quick_attachments,
            existing_only: d.workspace.quick_existing_only,
            excluded: d.workspace.search.excluded.clone(),
        }
    }

    pub(super) fn current(&self, d: &Desk) -> bool {
        Arc::ptr_eq(&self.epoch, &d.window_epoch)
            && self.catalog.ptr_eq(&Arc::downgrade(&d.v))
            && self
                .aliases
                .as_ref()
                .is_none_or(|a| a.ptr_eq(&Arc::downgrade(&d.quick_alias_epoch)))
            && self.canvas == d.workspace.canvas
            && self.bases == d.workspace.bases
            && self.attachments == d.workspace.quick_attachments
            && self.existing_only == d.workspace.quick_existing_only
            && self.excluded == d.workspace.search.excluded
            && self.recent == d.recent_documents
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum QuickTarget {
    Current,
    Tab,
    Right,
}

impl QuickTarget {
    pub(super) fn from_keys(new_tab: bool, alt: bool) -> Self {
        match (new_tab, alt) {
            (true, true) => Self::Right,
            (true, false) => Self::Tab,
            _ => Self::Current,
        }
    }
}

pub(super) struct Picker {
    enter: Option<sidebar::Enter<(sidebar::Origin, QuickTarget)>>,
    intent: Arc<()>,
    pub input: Entity<InputState>,
    _subscription: Subscription,
    previous: Option<FocusHandle>,
    pub(super) tab_origin: Option<AnyWindowHandle>,
    pub(super) mode: Mode,
    pub(super) parent_folder: Option<String>,
    query: String,
    pub(super) error: String,
    pub(super) pending: bool,
    pub(super) review: Option<vault::Composition>,
    pub(super) composition_editor: Option<EntityId>,
    pub(super) composition_page: usize,
    pub(super) composition_diff: Option<(usize, usize)>,
    pub(super) template: Option<Arc<journal::TemplateReview>>,
    pub(super) cancel: Arc<AtomicBool>,
    scroll: ScrollHandle,
    pub index: usize,
    pub rows: Vec<(String, Cmd)>,
    recent: std::collections::HashSet<String>,
    context: Option<QuickContext>,
    restoring: Option<String>,
    blank_slot: Option<tabs::QuickTab>,
    offset: usize,
}
impl Picker {
    pub(super) fn highlight(&mut self, index: usize) {
        self.index = index;
        self.scroll.scroll_to_item(index);
    }
}
impl Drop for Picker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed)
    }
}
impl Desk {
    pub(super) fn start_picker(&mut self, mode: Mode, w: &mut Window, cx: &mut Context<Self>) {
        self.start_picker_in(mode, None, w, cx)
    }
    pub(super) fn start_picker_in(
        &mut self,
        mode: Mode,
        parent_folder: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_picker_at(mode, parent_folder, None, w, cx)
    }
    pub(crate) fn resume_quick_tab(
        &mut self,
        slot: Option<tabs::QuickTab>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = slot else { return };
        let Some(i) = self
            .empty_index()
            .filter(|i| !self.main_links[0].links.contains_key(i))
        else {
            return;
        };
        self.main_links[0].quick_tabs.insert(i, slot.clone());
        let saved = slot.borrow().clone();
        if saved == vault::QuickTab::default()
            || !saved.valid()
            || self.empty_index().is_none()
            || self.selected_link(false).is_some()
            || !self.enabled(&Cmd::Quick)
            || self.picker.is_some()
            || self.jump_busy(cx)
            || self.rename.is_some()
            || self.mark_edit.is_some()
            || self.deleting.is_some()
        {
            return;
        }
        self.start_picker_at(Mode::Quick, None, Some(saved), w, cx);
    }
    fn start_picker_at(
        &mut self,
        mode: Mode,
        parent_folder: Option<String>,
        resume: Option<vault::QuickTab>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_property_input(cx) {
            return;
        }
        let previous = self
            .picker
            .take()
            .map(|p| p.previous.clone())
            .unwrap_or_else(|| w.focused(cx));
        let blank_slot = if matches!(mode, Mode::Quick) {
            self.empty_index()
                .filter(|i| !self.main_links[0].links.contains_key(i))
                .map(|i| self.main_links[0].quick_tabs.entry(i).or_default().clone())
        } else {
            None
        };
        let resume = resume.or_else(|| {
            let saved = blank_slot.as_ref()?.borrow();
            (saved.valid() && *saved != vault::QuickTab::default()).then(|| saved.clone())
        });
        let initial = match &mode {
            Mode::Quick => resume.as_ref().map(|q| q.query.clone()).unwrap_or_default(),
            Mode::Base { folder, .. } => folder.clone(),
            Mode::Web => self
                .web
                .active
                .map(|i| self.web.items[i].url.clone())
                .unwrap_or_default(),
            Mode::Property(edit) => edit.value.clone(),
            _ => String::new(),
        };
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(match &mode {
                    Mode::Base { .. } if parent_folder.is_some() => "Название базы",
                    Mode::NewFolder if parent_folder.is_some() => "Имя папки",
                    Mode::NewCanvas if parent_folder.is_some() => "Название холста",
                    Mode::Property(edit)
                        if edit.extra.is_some() || edit.op == vault::properties::Action::Rename =>
                    {
                        "Имя свойства"
                    }
                    Mode::Property(_) => "Значение свойства",
                    Mode::GoTo(_) => "Строка или строка:столбец · 42, 42:5, +10, -3",
                    Mode::Web => "https://…",
                    Mode::Base { .. } => "Название базы или путь в существующей папке",
                    Mode::NewCanvas => "Название холста или путь в существующей папке",
                    Mode::Destination { .. } => "Название папки, путь или / для корня",
                    Mode::NewNote => "Название заметки",
                    Mode::NewFolder => "Имя папки или путь внутри хранилища",
                    Mode::Compose(_) => "Заметка или путь для нового файла",
                    Mode::Quick => "Введите название, путь или псевдоним",
                    Mode::Links { .. } => "Уточните путь к заметке",
                    Mode::Slash(_) => "Введите команду",
                    Mode::OpenTabs(_) => "Название, путь, группа или фильтр is:pinned",
                    Mode::Palette => "Найти команду или сочетание клавиш",
                    Mode::Templates { .. } => "Найти шаблон по названию или пути",
                })
                .default_value(initial.clone())
        });
        let subscription = cx.observe(&input, |s, q, cx| {
            let value = q.read(cx).value();
            if s.picker
                .as_ref()
                .is_some_and(|p| p.input == q && p.query != value.as_ref())
            {
                s.filter_picker(value.to_string(), 0, cx)
            }
        });
        self.picker = Some(Picker {
            enter: None,
            intent: Arc::new(()),
            input: input.clone(),
            previous,
            tab_origin: None,
            parent_folder,
            mode,
            query: String::new(),
            error: String::new(),
            pending: false,
            review: None,
            composition_editor: None,
            composition_page: 0,
            composition_diff: None,
            template: None,
            _subscription: subscription,
            cancel: Arc::default(),
            scroll: ScrollHandle::new(),
            index: 0,
            rows: vec![],
            recent: Default::default(),
            context: None,
            restoring: None,
            blank_slot,
            offset: 0,
        });
        input.update(cx, |q, cx| q.focus(w, cx));
        if let Some(saved) = resume {
            // Detached tabs use 100 rows, the main switcher uses 200.
            let absolute = saved.offset + saved.selected;
            self.filter_picker_at(
                initial,
                absolute / 200 * 200,
                Some(absolute % 200),
                saved.path,
                cx,
            )
        } else {
            self.filter_picker(initial, 0, cx)
        }
    }
    pub(super) fn back_to_destinations(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &self.picker
            && matches!(p.mode, Mode::Compose(_))
        {
            self.filter_picker(p.query.clone(), p.offset, cx);
        }
    }

    pub(super) fn sync_quick_picker(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &self.picker
            && p.context
                .as_ref()
                .is_some_and(|snapshot| !snapshot.current(self))
            && !p.input.read(cx).is_composing()
        {
            self.filter_picker(p.input.read(cx).value().to_string(), p.offset, cx);
        }
    }

    pub(super) fn filter_picker(&mut self, query: String, offset: usize, cx: &mut Context<Self>) {
        self.filter_picker_at(query, offset, None, None, cx)
    }
    fn filter_picker_at(
        &mut self,
        query: String,
        offset: usize,
        selected: Option<usize>,
        saved_path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let mode = &self.picker.as_ref().unwrap().mode;
        let quick = matches!(
            mode,
            Mode::Quick | Mode::Compose(_) | Mode::Destination { .. }
        );
        let commands = match mode {
            Mode::GoTo(target) => target.rows(&query),
            Mode::Web
            | Mode::Destination { .. }
            | Mode::Quick
            | Mode::Compose(_)
            | Mode::NewCanvas
            | Mode::Base { .. }
            | Mode::NewNote
            | Mode::NewFolder
            | Mode::Property(_) => {
                vec![]
            }
            Mode::OpenTabs(recent) => self.open_tab_rows(&query, *recent),
            Mode::Palette => self.commands(&query),
            Mode::Slash(_) => hotkeys::ranked(&self.workspace, &query, |c| self.enabled(c)),
            Mode::Links {
                paths,
                link,
                beside,
                detached,
                ..
            } => {
                let filter = query.to_lowercase();
                paths
                    .iter()
                    .filter(|p| p.to_lowercase().contains(&filter))
                    .map(|p| {
                        (
                            p.clone(),
                            if *detached {
                                Cmd::FollowWindow(p.clone(), link.clone())
                            } else if *beside {
                                Cmd::FollowBeside(p.clone(), link.clone())
                            } else {
                                Cmd::Follow(p.clone(), link.clone())
                            },
                        )
                    })
                    .collect()
            }
            Mode::Templates { list } => list.rows(&query),
        };
        let context = matches!(mode, Mode::Quick).then(|| QuickContext::capture(self, &query));
        let current_note = if query.trim().is_empty() {
            self.visible_note().map(|t| t.n.path.clone())
        } else {
            None
        };
        let p = self.picker.as_mut().unwrap();
        let mut restore = if p.context.is_some() && p.query == query && p.offset == offset {
            p.rows
                .get(p.index)
                .and_then(|(_, command)| match command {
                    Cmd::Open(path) => Some(path.clone()),
                    _ => None,
                })
                .or_else(|| p.restoring.take())
        } else {
            saved_path
        };
        p.restoring = restore.clone();
        let anchor = restore.clone();
        let refreshing = restore.is_some() || selected.is_some();
        p.cancel_enter();
        p.context = context;
        p.offset = offset;
        p.review = None;
        p.composition_diff = None;
        p.template = None;
        if let Some(slot) = &p.blank_slot {
            let mut state = slot.borrow_mut();
            if state.query != query || state.offset / 200 != offset / 200 {
                *state = vault::QuickTab {
                    query: query.clone(),
                    offset,
                    ..Default::default()
                };
            }
        }
        if p.query != query
            && let Mode::Property(edit) = &mut p.mode
        {
            edit.suggest_type(self.workspace.property_type(&query), cx);
        }
        p.query = query.clone();
        p.error.clear();
        p.index = 0;
        p.scroll = ScrollHandle::new();
        p.rows = commands;
        if let Mode::GoTo(target) = &p.mode
            && p.rows.is_empty()
        {
            p.error = target.hint(&query);
        }
        // A synchronous refilter can also reuse the same row for a different path.
        if matches!(
            p.mode,
            Mode::Links { .. } | Mode::OpenTabs(_) | Mode::GoTo(_)
        ) {
            p.cancel = Arc::default();
        }
        p.pending = quick;
        cx.notify();
        if !quick {
            return;
        }
        p.cancel.store(true, Ordering::Relaxed);
        p.cancel = Arc::default();
        let cancel = p.cancel.clone();
        let v = self.v.clone();
        let source = if let Mode::Compose(r) = &p.mode {
            Some(r.from.clone())
        } else {
            None
        };
        let destination = match &p.mode {
            Mode::Destination { source, .. } => Some(source.clone()),
            _ => None,
        };
        let boards = self.workspace.canvas && source.is_none();
        let bases = self.workspace.bases && source.is_none();
        let excluded =
            vault::Exclusions::parse(&self.workspace.search.excluded).unwrap_or_default();
        let index = self.quick_snapshot(&query, cx);
        let attachments = self.workspace.quick_attachments;
        let mut recent = self.recent_documents.clone();
        if query.trim().is_empty() {
            let active = self
                .pdf
                .active
                .as_ref()
                .map(|t| &t.path)
                .or_else(|| self.board.as_ref().map(|t| &t.path))
                .or_else(|| self.base.as_ref().map(|t| &t.path))
                .or(current_note.as_ref());
            recent.retain(|p| Some(p) != active);
        }
        let token = cancel.clone();
        let (tx, rx) = async_channel::bounded(2);
        let task = cx.background_executor().spawn(async move {
            let cancelled = || token.load(Ordering::Relaxed);
            if let Some(from) = destination {
                let hits = vault::quick::destinations(&v, &from, &query, offset, 201, cancelled);
                let _ = tx.send((hits, true, offset)).await;
                return;
            }
            if let Some(from) = source {
                let hits = v
                    .quick_except(
                        &query,
                        offset,
                        201,
                        (false, false),
                        &excluded,
                        Some(&from),
                        cancelled,
                    )
                    .into_iter()
                    .map(|path| vault::quick::Hit {
                        path,
                        alias: None,
                        recent: false,
                    })
                    .collect::<Vec<_>>();
                let _ = tx.send((hits, true, offset)).await;
                return;
            }
            let request = vault::quick::Request {
                query: &query,
                offset,
                limit: 201,
                recent: &recent,
                canvas: boards,
                bases,
                attachments,
                excluded: &excluded,
            };
            let (page, hits) =
                index().switcher_page(&v, &request, anchor.as_deref(), cancelled, |items| {
                    // A selected alias may only appear in the final ranked results.
                    if !refreshing {
                        let _ = tx.try_send((items, false, offset));
                    }
                });
            let _ = tx.send((hits, true, page)).await;
        });
        cx.spawn(async move |this, cx| {
            while let Ok((hits, done, offset)) = rx.recv().await {
                let _ = this.update(cx, |s, cx| {
                    let Some(p) = s
                        .picker
                        .as_mut()
                        .filter(|p| Arc::ptr_eq(&cancel, &p.cancel))
                    else {
                        return;
                    };
                    // A queued key must wait for aliases and final ranking.
                    if !done && p.enter.is_some() {
                        return;
                    }
                    if done && matches!(p.mode, Mode::Quick) && offset > 0 && hits.is_empty() {
                        let query = p.query.clone();
                        s.filter_picker(query, 0, cx);
                        return;
                    }
                    p.offset = offset;
                    if done {
                        p.restoring = None;
                    }
                    let previous = if refreshing {
                        restore.take()
                    } else if p.index > 0 {
                        p.rows.get(p.index).and_then(|r| match &r.1 {
                            Cmd::Open(path) => Some(path.clone()),
                            _ => None,
                        })
                    } else {
                        None
                    };
                    p.rows.clear();
                    p.recent.clear();
                    p.index = 0;
                    let count = hits.len().min(200);
                    let more = hits.len() > 200;
                    if offset > 0 {
                        p.rows
                            .push(("← Предыдущие результаты".into(), Cmd::Page(offset - 200)));
                        p.index = usize::from(!hits.is_empty());
                    }
                    for hit in hits.into_iter().take(200) {
                        let path = hit.path;
                        if matches!(p.mode, Mode::Destination { .. }) {
                            let label = if path.is_empty() {
                                "/  Корень хранилища".to_owned()
                            } else {
                                path.clone()
                            };
                            p.rows.push((label, Cmd::MoveDestination(path)));
                            continue;
                        }
                        let recent = hit.recent && p.query.trim().is_empty();
                        if recent {
                            p.recent.insert(path.clone());
                        }
                        let label = quick_label(&path, hit.alias.as_deref(), recent);
                        p.rows.push((label, Cmd::Open(path)));
                    }
                    if more {
                        p.rows
                            .push(("Следующие результаты →".into(), Cmd::Page(offset + 200)))
                    }
                    if let Some(i) = selected
                        && previous.is_none()
                        && count > 0
                    {
                        p.index = i.min(count - 1) + usize::from(offset > 0);
                        p.scroll.scroll_to_item(p.index);
                    } else if let Some(path) = previous {
                        if let Some(i) = p
                            .rows
                            .iter()
                            .position(|r| matches!(&r.1,Cmd::Open(p) if *p==path))
                        {
                            p.index = i;
                            p.scroll.scroll_to_item(i);
                        } else if done && refreshing {
                            p.cancel_enter();
                            p.error =
                                "Выбранный файл исчез из результатов. Выберите другой файл.".into();
                        }
                    }
                    p.pending = false;
                    if done {
                        p.remember_blank_choice();
                        p.finish_enter(cx);
                    }
                    cx.notify()
                });
            }
            task.await;
        })
        .detach()
    }
    pub(super) fn forget_documents(&mut self, path: Option<&str>, cx: &mut Context<Self>) {
        if self
            .picker
            .as_ref()
            .and_then(|p| p.context.as_ref())
            .is_some_and(|snapshot| !snapshot.current(self))
        {
            self.sync_quick_picker(cx);
            return;
        }
        if let Err(message) = self.remove_recent(path, cx) {
            if let Some(p) = &mut self.picker {
                p.error = message.clone();
            }
            self.status = message;
            cx.notify();
        }
    }

    pub(super) fn remove_recent(
        &mut self,
        path: Option<&str>,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let mut next = self.layouts.clone();
        next.recent = self
            .recent_documents
            .iter()
            .filter(|p| path.is_some_and(|s| s != *p))
            .cloned()
            .collect();
        self.commit_layouts(next)?;
        self.recent_documents.clone_from(&self.layouts.recent);
        self.status = "Список недавних документов обновлён".into();
        self.sync_quick_picker(cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn visit_document(&mut self, path: &str) {
        self.recent_documents.retain(|p| p != path);
        self.recent_documents.insert(0, path.to_owned());
        self.recent_documents.truncate(50);
    }
    pub(super) fn dismiss_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.picker.take() {
            if let Some(focus) = &p.previous {
                focus.focus(w, cx)
            } else {
                self.focus_document(w, cx)
            }
            cx.notify()
        }
    }
    pub(super) fn choose(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.choose_with_tab(i, QuickTarget::Current, w, cx)
    }
    fn choose_with_tab(
        &mut self,
        i: usize,
        target: QuickTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = &self.picker else { return };
        if p.pending
            || p.input.read(cx).is_composing()
            || p.input.read(cx).value().as_ref() != p.query
        {
            return;
        }
        let Some((_, cmd)) = p.rows.get(i).cloned() else {
            return;
        };
        if matches!(p.mode, Mode::GoTo(_)) {
            return self.choose_line_jump(w, cx);
        }
        if matches!(cmd, Cmd::TabHit(_)) && self.jump_busy(cx) {
            if let Some(p) = &mut self.picker {
                p.error = "Завершите ввод или текущую операцию перед переходом".into();
            }
            cx.notify();
            return;
        }
        if let Cmd::TabHit(hit) = &cmd
            && !self.tab_still_open(hit)
        {
            self.filter_picker(p.query.clone(), 0, cx);
            if let Some(p) = &mut self.picker {
                p.error = "Список вкладок изменился. Выберите вкладку ещё раз".into();
            }
            return;
        }
        if let Mode::Links {
            from, link, paths, ..
        } = &p.mode
        {
            let current = self.v.link_targets(from, link);
            if current != *paths {
                let query = p.query.clone();
                let p = self.picker.as_mut().unwrap();
                if let Mode::Links { paths, .. } = &mut p.mode {
                    *paths = current;
                }
                self.filter_picker(query, 0, cx);
                if let Some(p) = &mut self.picker {
                    p.error = "Список заметок изменился. Уточните выбор".into();
                }
                return;
            }
        }
        if matches!(p.mode, Mode::Quick) {
            if !self.workspace.quick_switcher {
                return;
            }
            if !p
                .context
                .as_ref()
                .is_some_and(|snapshot| snapshot.current(self))
            {
                self.sync_quick_picker(cx);
                return;
            }
            if target != QuickTarget::Current
                && let Cmd::Open(path) = &cmd
                && !self.v.contains_note(path)
            {
                self.dismiss_picker(w, cx);
                if let Err(message) = self.open_quick_file(path, true, w, cx) {
                    self.status = message;
                    cx.notify();
                }
                return;
            }
            if target != QuickTarget::Current
                && let Cmd::Open(path) = &cmd
                && self.v.contains_note(path)
            {
                let result = if target == QuickTarget::Right {
                    self.note_to_right(path, w, cx)
                } else {
                    self.new_note_tab(path.clone(), w, cx)
                };
                if let Err(message) = result {
                    if let Some(p) = &mut self.picker {
                        p.error = message;
                    }
                    cx.notify();
                }
                return;
            }
        }
        if matches!(cmd, Cmd::InsertTemplate(..)) {
            if let Err(message) = self.journal_action(cmd, w, cx)
                && let Some(p) = &mut self.picker
            {
                p.error = message;
                cx.notify();
            }
            return;
        }
        if let Cmd::Page(offset) = cmd {
            self.filter_picker(p.query.clone(), offset, cx);
            return;
        }
        if let Mode::Destination { input, .. } = &p.mode {
            if let Cmd::MoveDestination(path) = cmd {
                let input = input.clone();
                self.choose_destination(input, path, w, cx)
            }
            return;
        }
        if matches!(p.mode, Mode::Compose(_)) {
            if let Cmd::Open(path) = cmd {
                self.prepare_composition(path, vault::PlacementMode::Append, cx)
            }
            return;
        }
        if matches!(p.mode, Mode::Quick)
            && let Cmd::Open(path) = &cmd
            && (self.files_out.contains_key(path)
                || self.media_out.contains_key(path)
                || self.video_window(path).is_some()
                || matches!(self.v.local_media(path), Some(vault::LocalMedia::Audio)))
        {
            match self.open_quick_file(path, false, w, cx) {
                Ok(()) => self.dismiss_picker(w, cx),
                Err(message) => {
                    if let Some(p) = &mut self.picker {
                        p.error = message;
                    }
                    cx.notify();
                }
            }
            return;
        }
        if matches!(p.mode, Mode::Palette | Mode::Slash(_)) {
            if !self.enabled(&cmd) || matches!(&p.mode, Mode::Slash(t) if !self.slash_valid(t,cx)) {
                self.picker.as_mut().unwrap().error =
                    "Команда недоступна или текст изменился. Нажмите Esc".into();
                cx.notify();
                return;
            }
            self.remember_command(&cmd);
        }
        self.dismiss_picker(w, cx);
        self.action(cmd, w, cx)
    }
    pub(super) fn create_from_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let origin = self.note_origin();
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        if p.input.read(cx).is_composing() {
            return;
        }
        if matches!(p.mode, Mode::Quick)
            && (!self.workspace.quick_switcher || self.workspace.quick_existing_only)
        {
            p.error = "В быстром переходе разрешено только открытие существующих файлов".into();
            cx.notify();
            return;
        }
        let mut path = p.input.read(cx).value().trim().replace('\\', "/");
        let contextual = p.parent_folder.is_some();
        if let Some(parent) = &p.parent_folder {
            if self.move_progress.is_some() || (!parent.is_empty() && !self.v.all_folder_paths().contains(parent)) {
                p.error = "Папка недоступна. Выберите её заново".into();
                cx.notify();
                return;
            }
            if path.is_empty() || path.contains('/') || matches!(path.as_str(), "." | "..") {
                p.error = "Введите имя без пути к папке".into();
                cx.notify();
                return;
            }
            path.insert_str(0, parent);
        }
        if matches!(p.mode, Mode::Base { .. }) {
            if let Err(e) = self.finish_base_picker(path, w, cx)
                && let Some(p) = &mut self.picker
            {
                p.error = e;
                cx.notify();
            }
            return;
        }
        let canvas = matches!(p.mode, Mode::NewCanvas);
        let folder = matches!(p.mode, Mode::NewFolder);
        let result = if path.is_empty() || path.ends_with('/') {
            Err("Введите название".into())
        } else if canvas {
            if self.workspace.canvas {
                let folder = if contextual { "" } else { &self.workspace.canvas_folder };
                self.v.new_canvas_path(&path, folder).and_then(|resolved| {
                    path = resolved;
                    Arc::make_mut(&mut self.v).create_canvas(&path)
                })
            } else {
                Err("Canvas выключен".into())
            }
        } else if folder {
            Arc::make_mut(&mut self.v).create_folder(&path)
        } else {
            let rule = if contextual { "/" } else { &self.workspace.new_note_folder };
            self.v.new_note_path(&path, rule, origin.as_deref()).and_then(|resolved| {
                path = resolved;
                Arc::make_mut(&mut self.v).create(&path, "")
            })
        };
        if let Err(e) = result {
            p.error = e;
            cx.notify();
            return;
        }
        self.dismiss_picker(w, cx);
        for (i, _) in path.match_indices('/') {
            self.collapsed.remove(&path[..=i]);
        }
        self.offset = 0;
        let target = contextual.then(|| {
            if folder {
                format!("{path}/")
            } else {
                path.clone()
            }
        });
        if contextual {
            self.selection = Default::default();
        }
        if folder {
            self.status = format!("Папка создана · {path}");
            if contextual {
                self.selection.revealed_folder = target.clone();
                self.tree_cursor = target.clone();
                self.tree_focus.focus(w, cx);
            }
            // Keep an active search and its results when creating a folder
            // from the command palette.
            if self.workspace.files_enabled {
                self.left = true;
                self.bookmarks = false;
            }
        } else if canvas {
            self.action(Cmd::Open(path), w, cx)
        } else {
            self.edit_note(path, w, cx)
        }
        self.refresh_at(self.v.clone(), target, cx)
    }
    pub(super) fn refresh_palette_pins(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.picker else { return };
        let rows = match &p.mode {
            Mode::Palette => self.commands(&p.query),
            Mode::Slash(_) => hotkeys::ranked(&self.workspace, &p.query, |c| self.enabled(c)),
            _ => return,
        };
        let p = self.picker.as_mut().unwrap();
        p.index = p
            .rows
            .get(p.index)
            .and_then(|(_, selected)| hotkeys::row_index(&rows, selected))
            .unwrap_or_else(|| p.index.min(rows.len().saturating_sub(1)));
        p.rows = rows;
        p.error.clear();
        if !p.rows.is_empty() {
            p.scroll.scroll_to_item(p.index);
        }
        cx.notify();
    }

    fn tab_filter_buttons(&self, p: &Picker, cx: &Context<Self>) -> Div {
        let selected = self.selected();
        let accent = self.accent();
        let mut bar = div().flex().flex_wrap().gap_1().text_xs();
        for (i, (title, active, query)) in
            tab_search::TabQuery::parse(&p.query).controls().enumerate()
        {
            let request = p.cancel.clone();
            bar = bar.child(
                div()
                    .id(("tab-filter", i))
                    .role(Role::Button)
                    .aria_label(if active {
                        format!("Снять фильтр · {title}")
                    } else {
                        title.to_owned()
                    })
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .when(active, |d| d.bg(selected).text_color(accent))
                    .hover(move |d| d.bg(selected))
                    .child(title)
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let Some(p) = s.picker.as_mut() else { return };
                        if !Arc::ptr_eq(&request, &p.cancel)
                            || !matches!(p.mode, Mode::OpenTabs(_))
                            || p.input.read(cx).is_composing()
                            || p.input.read(cx).value().as_ref() != p.query
                        {
                            return;
                        }
                        p.cancel_enter();
                        p.input.update(cx, |field, cx| {
                            field.set_value(query.clone(), w, cx);
                            field.focus(w, cx);
                        });
                        s.filter_picker(query.clone(), 0, cx);
                    })),
            );
        }
        bar
    }

    fn pin_picker_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        if !matches!(p.mode, Mode::OpenTabs(_))
            || p.input.read(cx).is_composing()
            || p.input.read(cx).value().as_ref() != p.query
            || cx.has_active_drag()
        {
            return;
        }
        let Some((_, Cmd::TabHit(hit))) = p.rows.get(index).cloned() else {
            return;
        };
        let Some(pinned) = hit.pinned else { return };
        p.cancel_enter();
        let query = p.query.clone();
        let changed = !self.jump_busy(cx) && self.set_tab_hit_pin(&hit, !pinned, cx);
        self.filter_picker(query, 0, cx);
        if let Some(p) = self.picker.as_mut() {
            if !changed {
                p.error = "Вкладка изменилась или занята. Проверьте обновлённый список".into();
            }
            p.index = p
                .rows
                .iter()
                .position(|(_, cmd)| matches!(cmd,Cmd::TabHit(h) if h.same(&hit)))
                .unwrap_or_else(|| index.min(p.rows.len().saturating_sub(1)));
            if !p.rows.is_empty() {
                p.scroll.scroll_to_item(p.index);
            }
        }
        cx.notify();
    }

    pub(super) fn picker_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.slash_special_key(e, w, cx) {
            return;
        }
        let p = self.picker.as_mut().unwrap();
        if p.input.read(cx).is_composing()
            || matches!(&p.mode,Mode::Property(edit) if edit.extra.as_ref().is_some_and(|q|q.read(cx).is_composing()))
        {
            return;
        }
        let key = e.keystroke.key.as_str();
        if !e.is_held || key != "enter" {
            p.cancel_enter();
        }
        match key {
            "escape" => {
                let origin = p.tab_origin;
                self.dismiss_picker(w, cx);
                if let Some(h) = origin
                    && (self.has_window(h)
                        || self.files_out.values().any(|link| link.window == h)
                        || self.media_out.values().any(|slot| slot.window == Some(h))
                        || self.web.items.iter().any(|page| page.host == Some(h)))
                {
                    let _ = h.update(cx, |_, child, _| child.activate_window());
                }
            }
            "enter" if matches!(p.mode, Mode::OpenTabs(_)) && hotkeys::pin_key(&e.keystroke) => {
                if !e.is_held {
                    let index = p.index;
                    self.pin_picker_tab(index, cx);
                }
            }
            "enter" if p.template.is_some() => {
                if !e.is_held {
                    self.confirm_template(w, cx);
                }
            }
            "enter" if matches!(p.mode, Mode::Web) => {
                if !e.is_held {
                    match vault::web::address(&p.input.read(cx).value()) {
                        Ok(url) => {
                            self.dismiss_picker(w, cx);
                            self.open_web(&url, w, cx)
                        }
                        Err(e) => {
                            p.error = e;
                            cx.notify()
                        }
                    }
                }
            }
            "backspace" if p.review.is_some() => self.back_to_destinations(cx),
            "enter" if matches!(p.mode, Mode::Compose(_)) => {
                if !e.is_held {
                    if p.review.is_some() {
                        self.confirm_composition(w, cx)
                    } else if e.keystroke.modifiers.control || e.keystroke.modifiers.platform {
                        let path = p.input.read(cx).value().trim().replace('\\', "/");
                        self.prepare_composition(path, vault::PlacementMode::New, cx)
                    } else if !p.pending && p.input.read(cx).value().as_ref() == p.query {
                        let i = p.index;
                        if let Some((_, Cmd::Open(path))) = p.rows.get(i)
                            && e.keystroke.modifiers.shift
                        {
                            let target = path.clone();
                            self.prepare_composition(target, vault::PlacementMode::Prepend, cx)
                        } else {
                            self.choose(i, w, cx)
                        }
                    }
                }
            }
            "enter" if matches!(p.mode, Mode::Property(_)) => {
                if !e.is_held {
                    self.apply_property(w, cx)
                }
            }
            "enter"
                if matches!(
                    p.mode,
                    Mode::NewNote | Mode::NewFolder | Mode::NewCanvas | Mode::Base { .. }
                ) || (matches!(p.mode, Mode::Quick) && e.keystroke.modifiers.shift) =>
            {
                if !e.is_held {
                    self.create_from_picker(w, cx)
                }
            }
            "enter"
                if matches!(p.mode, Mode::Palette | Mode::Slash(_))
                    && hotkeys::pin_key(&e.keystroke) =>
            {
                if !e.is_held
                    && p.input.read(cx).value().as_ref() == p.query
                    && let Some((_, cmd)) = p.rows.get(p.index).cloned()
                    && let Err(error) = self.toggle_palette_pin(&cmd, cx)
                    && let Some(p) = &mut self.picker
                {
                    p.error = error;
                    cx.notify();
                }
            }
            "enter" if matches!(p.mode, Mode::Quick) => {
                if !e.is_held {
                    let m = e.keystroke.modifiers;
                    self.quick_enter(
                        QuickTarget::from_keys(m.control || m.platform, m.alt),
                        w,
                        cx,
                    )
                }
            }
            "pageup" | "pagedown"
                if matches!(p.mode, Mode::Palette | Mode::Slash(_)) && !p.rows.is_empty() =>
            {
                p.index = if key == "pageup" {
                    p.index.saturating_sub(8)
                } else {
                    (p.index + 8).min(p.rows.len() - 1)
                };
                p.scroll.scroll_to_item(p.index);
                cx.notify();
            }
            "pageup" | "pagedown" if matches!(p.mode, Mode::Quick) => {
                let whole = e.keystroke.modifiers.control || e.keystroke.modifiers.platform;
                if !whole || !e.is_held {
                    self.quick_page(key == "pagedown", whole, cx);
                }
            }
            "up" | "down" if !p.rows.is_empty() => {
                let n = p.rows.len();
                p.select_row((p.index + if key == "up" { n - 1 } else { 1 }) % n);
                cx.notify()
            }
            "enter" => {
                let i = p.index;
                if !e.is_held {
                    let separate = e.keystroke.modifiers.control || e.keystroke.modifiers.platform;
                    self.choose_with_tab(i, QuickTarget::from_keys(separate, false), w, cx)
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        w.prevent_default()
    }
    pub(super) fn picker_view(&self, p: &Picker, cx: &Context<Self>) -> impl IntoElement {
        let selected = self.selected();
        let accent = self.accent();
        let mut list = div()
            .id("picker-list")
            .min_h_0()
            .max_h(px(350.))
            .overflow_y_scroll()
            .track_scroll(&p.scroll);
        let clear_request = p.cancel.clone();
        for (i, (label, cmd)) in p.rows.iter().enumerate() {
            let input = p.input.entity_id();
            let request = p.cancel.clone();
            let remove_request = request.clone();
            let pin_request = request.clone();
            let pinned = if let Cmd::TabHit(hit) = cmd {
                hit.pinned
            } else {
                None
            };
            let page = if let Cmd::Page(offset) = cmd {
                Some(*offset)
            } else {
                None
            };
            let expected = if let Cmd::Open(path) | Cmd::MoveDestination(path) = cmd {
                Some(path.clone())
            } else {
                None
            };
            let quick = matches!(p.mode, Mode::Quick);
            let recent = quick
                && p.query.trim().is_empty()
                && expected.as_ref().is_some_and(|v| p.recent.contains(v));
            let destination = matches!(p.mode, Mode::Destination { .. });
            let icon = if let Cmd::TabHit(hit) = cmd {
                hit.icon
            } else if destination {
                Icon::Folder
            } else if recent {
                Icon::Clock
            } else if let Some(path) = &expected {
                if self.v.is_board(path) {
                    Icon::Canvas
                } else if self.v.is_base(path) {
                    Icon::Table
                } else {
                    Icon::File
                }
            } else {
                Icon::File
            };
            let remove = expected.clone();
            let palette_row =
                matches!(p.mode, Mode::Palette | Mode::Slash(_)).then(|| label.clone());
            let layout = matches!(cmd, Cmd::LoadLayout(_));
            let (title, details) = if let Cmd::TabHit(hit) = cmd {
                (hit.title.as_str(), hit.details.as_str())
            } else if layout && !label.ends_with('»') {
                label.rsplit_once("   ").unwrap_or((label, ""))
            } else if destination || layout {
                (label.as_str(), "")
            } else {
                label.split_once("   ").unwrap_or((label, ""))
            };
            list = list.child(
                div()
                    .id(("choice", i))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(i == p.index, |d| d.bg(selected))
                    .hover(move |d| d.bg(selected))
                    .when(((quick||destination) && expected.is_some()) || matches!(cmd,Cmd::TabHit(_)), |d| {
                        d.child(self.glyph(icon, 16.))
                    })
                    .child(div().flex_1().min_w_0().truncate().child(title.to_owned()))
                    .child(
                        div()
                            .max_w(relative(0.52))
                            .truncate()
                            .text_xs()
                            .text_color(accent)
                            .child(details.to_owned()),
                    )
                    .when_some(pinned,|d,pinned|{
                        let title=if pinned{"Открепить вкладку"}else{"Закрепить вкладку"};
                        d.child(div().id(("pin-open-tab",i)).role(Role::Button).aria_label(title)
                            .size(px(22.)).flex_none().flex().items_center().justify_center().rounded_sm()
                            .opacity(if pinned{1.}else{0.52}).hover(|d|d.opacity(1.).bg(rgba(0x98989a44)))
                            .child(self.glyph(Icon::PinView,14.))
                            .tooltip(move|w,cx|gpui_component::tooltip::Tooltip::new(title).build(w,cx))
                            .on_mouse_down(MouseButton::Left,|_,w,_|w.prevent_default())
                            .on_click(cx.listener(move|s,_,_,cx|{
                                cx.stop_propagation();
                                if s.picker.as_ref().is_some_and(|p|Arc::ptr_eq(&pin_request,&p.cancel)){
                                    s.pin_picker_tab(i,cx)
                                }
                            })))
                    })
                    .when(recent, |d| {
                        d.child(
                            div()
                                .id(("forget-document", i))
                                .size(px(21.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_sm()
                                .hover(|d| d.bg(rgba(0x98989a44)))
                                .child(self.glyph(Icon::Close, 13.))
                                .tooltip(|w, cx| {
                                    gpui_component::tooltip::Tooltip::new("Убрать из недавних")
                                        .build(w, cx)
                                })
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(p)=s.picker.as_mut()
                                        && Arc::ptr_eq(&remove_request,&p.cancel)
                                        && remove.as_ref().is_some_and(|path|p.recent.contains(path))
                                        && p.input.read(cx).value().trim().is_empty()
                                        && !p.input.read(cx).is_composing()
                                    {
                                        p.cancel_enter();
                                        s.forget_documents(remove.as_deref(), cx)
                                    }
                                })),
                        )
                    })
                    .on_click(cx.listener(move |s, event:&ClickEvent, w, cx| {
                        let Some(p)=s.picker.as_mut().filter(|p|p.input.entity_id()==input && Arc::ptr_eq(&request,&p.cancel)) else{return};
                        if let Some(shown)=&palette_row
                            && !p.rows.get(i).is_some_and(|(current,_)|current==shown)
                        {
                            return;
                        }
                        p.cancel_enter();
                        if let Some(offset)=page {
                            if !matches!(p.rows.get(i),Some((_,Cmd::Page(actual))) if *actual==offset){return;}
                        }
                        if let Some(path) = &expected {
                            let Some(i) = s.picker.as_ref().and_then(|p| {
                                p.rows.iter().position(
                                    |(_, cmd)| matches!(cmd,Cmd::Open(actual)|Cmd::MoveDestination(actual) if actual==path),
                                )
                            }) else {
                                return;
                            };
                            let m=event.modifiers();
                            s.choose_with_tab(i,QuickTarget::from_keys(m.control || m.platform,m.alt),w,cx)
                        } else {
                            s.choose(i, w, cx)
                        }
                    })),
            );
        }
        if let Some(review) = &p.template {
            list = self
                .template_preview(review)
                .track_focus(&p.input.read(cx).focus_handle(cx));
        }
        if p.rows.is_empty()
            && p.template.is_none()
            && !matches!(
                p.mode,
                Mode::Web
                    | Mode::GoTo(_)
                    | Mode::Base { .. }
                    | Mode::NewCanvas
                    | Mode::NewNote
                    | Mode::NewFolder
                    | Mode::Property(_)
            )
        {
            list = list.child(div().p_3().child(if p.pending {
                "Поиск…"
            } else {
                "Ничего не найдено"
            }))
        }
        if let Mode::Compose(r) = &p.mode {
            if let Some(plan) = &p.review {
                list = self
                    .composition_review(plan, p, cx)
                    .track_focus(&p.input.read(cx).focus_handle(cx))
            } else {
                list = list.child(
                    div()
                        .id("new-composition")
                        .cursor_pointer()
                        .p_2()
                        .text_color(accent)
                        .child(format!("＋ Создать новую заметку · {}", p.query))
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Some(p) = &s.picker {
                                let path = p.input.read(cx).value().trim().replace('\\', "/");
                                s.prepare_composition(path, vault::PlacementMode::New, cx)
                            }
                        })),
                );
            }
            list = list.child(
                div()
                    .text_xs()
                    .text_color(accent)
                    .p_2()
                    .child(format!("Из · {}", r.from)),
            );
        }
        if let Mode::Slash(target) = &p.mode {
            let backdrop = div().absolute().inset_0().occlude().on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    cx.stop_propagation();
                    s.dismiss_picker(w, cx)
                }),
            );
            return self.slash_popup(target, &p.input, &p.error, list, backdrop);
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(65.))
            .pb_4()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x08071066))
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, w, cx| {
                            cx.stop_propagation();
                            if s.guard_property_input(cx) {
                                s.dismiss_picker(w, cx)
                            } else {
                                w.prevent_default();
                            }
                        }),
                    ),
            )
            .child(
                div()
                    .id("picker")
                    .occlude()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .w(px(620.))
                    .max_w(relative(0.93))
                    .max_h_full()
                    .bg(self.panel())
                    .border_1()
                    .border_color(selected)
                    .shadow_lg()
                    .rounded_lg()
                    .p_3()
                    .child(div().flex().items_center().justify_between().child(div().text_xs().text_color(accent).child(match &p.mode {
                        Mode::Property(edit)=>edit.heading.as_str(),
                            Mode::GoTo(_)=>"ПЕРЕЙТИ К СТРОКЕ",
                            Mode::Web=>"ОТКРЫТЬ ВЕБ-СТРАНИЦУ",
                            Mode::Base{target:Some(_),..}=>"ВСТАВИТЬ НОВУЮ БАЗУ",
                            Mode::Base{..}=>"СОЗДАТЬ БАЗУ",
                            Mode::NewCanvas=>"СОЗДАТЬ ХОЛСТ",
                            Mode::Destination{..}=>"ПАПКА НАЗНАЧЕНИЯ",
                            Mode::NewNote=>"СОЗДАТЬ ЗАМЕТКУ",
                            Mode::NewFolder=>"СОЗДАТЬ ПАПКУ",
                            Mode::Compose(_) if p.review.is_some()=>"ПРОВЕРКА ИЗМЕНЕНИЙ",
                            Mode::Compose(r) if r.selection.is_some()=>"ИЗВЛЕЧЬ ВЫДЕЛЕНИЕ",
                            Mode::Compose(_)=>"ОБЪЕДИНИТЬ ЗАМЕТКИ",
                            Mode::OpenTabs(true) => "НЕДАВНИЕ ВКЛАДКИ",
                            Mode::OpenTabs(false) => "ОТКРЫТЫЕ ВКЛАДКИ",
                            Mode::Quick => "БЫСТРЫЙ ПЕРЕХОД",
                            Mode::Links { .. } => "НЕСКОЛЬКО ЗАМЕТОК С ЭТИМ ИМЕНЕМ",
                        Mode::Palette | Mode::Slash(_) => "ПАЛИТРА КОМАНД",
                        Mode::Templates { .. } if p.template.is_some() => "ПРОВЕРКА СВОЙСТВ ШАБЛОНА",
                        Mode::Templates { .. } => "ВСТАВИТЬ ШАБЛОН",
                    }.to_owned())).when(matches!(p.mode,Mode::Quick) && !self.recent_documents.is_empty(),|d|d.child(
                        div().id("clear-recent-documents").cursor_pointer().text_xs().text_color(accent).rounded_md().px_2().py_1()
                        .hover(move|d|d.bg(selected)).child("Очистить недавние")
                        .on_click(cx.listener(move|s,_,_,cx|{
                            if let Some(p)=s.picker.as_mut().filter(|p|Arc::ptr_eq(&clear_request,&p.cancel) && !p.input.read(cx).is_composing()){
                                p.cancel_enter();
                                s.forget_documents(None,cx);
                            }
                        })))))
                    .when(matches!(p.mode,Mode::Quick) && (p.offset>0 || p.rows.iter().any(|(_,cmd)| matches!(cmd,Cmd::Page(_)))),|d|{
                        d.child(div().flex().justify_between().text_xs().text_color(accent)
                            .child(format!("Страница {}",p.offset/200+1))
                            .child(hotkeys::display_chord("Ctrl+PgUp / Ctrl+PgDn  Сменить страницу")))
                    })
                    .when(matches!(p.mode,Mode::NewCanvas) && p.parent_folder.is_none() && !self.workspace.canvas_folder.is_empty(),|d|
                        d.child(div().text_sm().child(format!("По умолчанию · {}/   ·   ./Имя для корня",self.workspace.canvas_folder))))
                    .when((matches!(p.mode,Mode::NewNote) || (matches!(p.mode, Mode::Quick) && !self.workspace.quick_existing_only)) && p.parent_folder.is_none() && self.workspace.new_note_folder != "/", |d| {
                        d.child(div().text_sm().child(self.new_note_hint(self.note_origin().as_deref())))
                    })
                    .when_some(p.parent_folder.clone(),|d,parent|d.child(div().text_sm().child(format!("Папка · {}",if parent.is_empty(){"/"}else{&parent}))))
                    .when(p.review.is_none() && p.template.is_none() && !matches!(&p.mode,Mode::Property(edit) if edit.confirm || edit.op.is_move() || matches!(edit.op,vault::properties::Action::Convert(_))),|d|d.child(Input::new(&p.input)))
                    .when(matches!(p.mode,Mode::OpenTabs(_)),|d|d.child(self.tab_filter_buttons(p,cx)))
                    .when_some(if let Mode::Property(edit)=&p.mode{Some(edit)}else{None},|d,edit| d.child(self.property_form(edit,&p.query,cx)))
                    .when(!p.error.is_empty(),|d|d.child(div().text_color(rgb(0xdf647b)).child(p.error.clone())))
                    .when(matches!(p.mode,Mode::NewNote|Mode::NewFolder|Mode::NewCanvas|Mode::Base{..}),|d|d.child(div().id("create-folder").p_2().bg(selected).rounded_md().cursor_pointer()
                        .child(if matches!(p.mode,Mode::Base{target:Some(_),..}){"Создать и вставить"}else if matches!(p.mode,Mode::Base{..}){"Создать базу"}else if matches!(p.mode,Mode::NewCanvas){"Создать холст"}else if matches!(p.mode,Mode::NewNote){"Создать заметку"}else{"Создать папку"}).on_click(cx.listener(|s,_,w,cx|s.create_from_picker(w,cx)))))
                    .child(list)
                    .when_some(p.template.clone(),|d,review| {
                        let back = review.clone();
                        d.child(div().flex().gap_2()
                        .child(div().id("template-confirm").cursor_pointer().bg(selected).p_2().rounded_md()
                            .child("Вставить шаблон").on_click(cx.listener(move |s,_,w,cx| {
                                if s.picker.as_ref().and_then(|p| p.template.as_ref()).is_some_and(|r| Arc::ptr_eq(r, &review)) {
                                    s.confirm_template(w,cx);
                                }
                            })))
                        .child(div().id("template-back").cursor_pointer().p_2().rounded_md()
                            .child("К списку").on_click(cx.listener(move |s,_,w,cx|{
                                if let Some(p)=&s.picker && p.template.as_ref().is_some_and(|r| Arc::ptr_eq(r, &back)) {
                                    let input=p.input.clone();
                                    s.filter_picker(p.query.clone(),0,cx);
                                    input.update(cx,|q,cx| q.focus(w,cx));
                                }
                            }))))
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(accent)
                            .pt_2()
                            .border_t_1()
                            .border_color(selected)
                            .child(hotkeys::display_chord(match &p.mode{
                                Mode::Property(edit) if edit.confirm=>"Esc  Отмена",
                                Mode::Property(_)=>"Enter  Применить      Esc  Отмена",
                                Mode::Destination{..}=>"↑ ↓  Выбор      Enter  Подставить путь      Esc  Назад",
                                Mode::GoTo(_)=>"Enter  Перейти      Esc  Отмена      Столбец в UTF-16",
                                Mode::Web=>"Enter  Открыть в новой вкладке      Esc  Отмена",
                                Mode::NewNote|Mode::NewFolder|Mode::NewCanvas|Mode::Base{..}=>"Enter  Создать      Esc  Отмена",
                                Mode::Compose(_) if p.review.is_some()=>"Enter  Подтвердить      Backspace  К списку      Esc  Отмена",
                                Mode::Compose(_)=>"Enter  В конец    Shift+Enter  В начало    Ctrl+Enter  Новый файл    Esc  Отмена",
                                Mode::OpenTabs(_) if cfg!(target_os="macos")=>"↑ ↓  Выбор    Enter  Перейти    ⌘Enter  Закрепить / открепить",
                                Mode::OpenTabs(_)=>"↑ ↓  Выбор    Enter  Перейти    Ctrl+Enter  Закрепить / открепить",
                                Mode::Quick if p.rows.get(p.index).is_some_and(|(_,cmd)| matches!(cmd, Cmd::Open(path) if self.v.contains_note(path))) => {
                                    if self.workspace.quick_existing_only {
                                        "Enter  Открыть    Ctrl+Enter  Вкладка    Ctrl+Alt+Enter  Справа    Esc  Закрыть"
                                    } else {
                                        "Enter  Открыть    Ctrl+Enter  Вкладка    Ctrl+Alt+Enter  Справа    Shift+Enter  Создать"
                                    }
                                }
                                Mode::Quick if matches!(p.rows.get(p.index),Some((_,Cmd::Page(_))))=>"↑ ↓  Выбор    Enter  Сменить страницу    Esc  Закрыть",
                                Mode::Quick if p.rows.is_empty() && self.workspace.quick_existing_only=>"Esc  Закрыть",
                                Mode::Quick if p.rows.is_empty()=>"Shift+Enter  Создать заметку    Esc  Закрыть",
                                Mode::Quick if self.workspace.quick_existing_only=>"Enter  Открыть файл    Ctrl+Enter  Отдельное окно    Esc  Закрыть",
                                Mode::Quick=>"Enter  Открыть файл    Ctrl+Enter  Отдельное окно    Shift+Enter  Создать",
                                Mode::Templates{..} if p.template.is_some()=>"Enter  Подтвердить      Esc  Отмена",
                                Mode::Templates{..}=>"↑ ↓  Выбор      Enter  Вставить      Esc  Отмена",
                                Mode::Links{..}=>"↑ ↓  Выбор      Enter  Открыть      Esc  Отмена",
                                Mode::Palette | Mode::Slash(_)=>"Enter  Выполнить    Ctrl+Enter  Закрепить / открепить    Esc  Закрыть",
                            })),
                    ),
            )
    }
}

impl Desk {
    pub(crate) fn template_preview(&self, review: &journal::TemplateReview) -> Stateful<Div> {
        let selected = self.selected();
        let accent = self.accent();
        let mut list = div()
            .id("template-review")
            .min_h_0()
            .max_h(px(350.))
            .overflow_y_scroll()
            .child(
                div()
                    .text_xs()
                    .text_color(accent)
                    .child(format!("{} → {}", review.plan.path, review.list.target)),
            )
            .child(div().mt_2().text_sm().child("Свойства после вставки"))
            .child(
                div()
                    .font_family(crate::fonts::mono())
                    .text_sm()
                    .rounded_md()
                    .bg(selected)
                    .p_2()
                    .child(review.plan.preview.clone().unwrap_or_default()),
            );
        if review.plan.body.is_empty() {
            list = list.child(div().mt_2().child("Текст заметки и выделение сохранятся"));
        } else {
            list = list
                .child(
                    div()
                        .mt_2()
                        .text_sm()
                        .child(if review.list.selection.0.is_empty() {
                            "Текст для вставки в позицию курсора"
                        } else {
                            "Этот текст заменит выделение"
                        }),
                )
                .child(
                    div()
                        .text_sm()
                        .rounded_md()
                        .bg(selected)
                        .p_2()
                        .child(review.plan.body.clone()),
                );
        }
        list
    }
}
