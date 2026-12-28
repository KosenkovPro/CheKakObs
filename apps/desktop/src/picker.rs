use super::*;
mod quick;
mod tab_controls;
pub(super) use quick::scope_bar;
pub(crate) mod agent;
use std::sync::atomic::{AtomicBool, Ordering};

mod result;
pub(super) use result::{QuickLabel, literal_ranges, match_ranges};

pub(super) enum Mode {
    GoTo(go_to::Target),
    Property(properties::Edit),
    PropertyList(Box<popout::fields::Sheet>),
    Destination {
        input: Entity<InputState>,
        source: String,
    },
    NewNote,
    GraphSources(graph::missing::Sources),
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
            aliases: vault::quick::SwitcherQuery::parse(query).uses_aliases().then(|| Arc::downgrade(&d.quick_alias_epoch)),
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
    Down,
    Window,
}

impl Desk {
    pub(crate) fn quick_note_actions(
        &self,
        detached: bool,
        mut bind: impl FnMut(QuickTarget, gpui::Stateful<Div>) -> gpui::Stateful<Div>,
    ) -> Div {
        let lang = self.appearance.language;
        let mut row = div().flex().flex_wrap().gap_1().text_xs().text_color(self.accent());
        for (target, id, key, title) in [
            (QuickTarget::Window, "quick-window", "Alt+Enter", lang.text("Отдельное окно", "New window")),
            (QuickTarget::Right, "quick-right", "Ctrl+Alt+Enter", if detached {
                lang.text("Справа в главном окне", "Split right in main window")
            } else { lang.text("Справа", "Split right") }),
            (QuickTarget::Down, "quick-down", "Ctrl+Alt+Shift+Enter", if detached {
                lang.text("Снизу в главном окне", "Split below in main window")
            } else { lang.text("Снизу", "Split below") }),
        ] {
            let button = div().id(id).role(Role::Button).aria_label(title)
                .px_2().py_1().rounded_sm().cursor_pointer()
                .hover(|r| r.bg(rgba(0x98989a33)))
                .child(format!("{}  {title}", hotkeys::display_chord(key)))
                .on_mouse_down(MouseButton::Left, |_, w, cx| {
                    w.prevent_default();
                    cx.stop_propagation();
                });
            row = row.child(bind(target, button));
        }
        row
    }
}

impl QuickTarget {
    pub(super) fn from_modifiers(m: Modifiers) -> Self {
        match (m.control || m.platform, m.alt, m.shift) {
            (true, true, true) => Self::Down,
            (true, true, false) => Self::Right,
            (true, false, _) => Self::Tab,
            (false, true, _) => Self::Window,
            (false, false, _) => Self::Current,
        }
    }

    pub(super) fn create_chord(m: Modifiers) -> bool {
        m.shift && Self::from_modifiers(m) != Self::Down
    }

    pub(super) fn split_error(self, language: vault::UiLanguage) -> Option<String> {
        matches!(self, Self::Right | Self::Down).then(|| language.text(
            "Для открытия в группе выберите заметку. Для файла используйте Alt+Enter.",
            "Select a note to open in a group. Use Alt+Enter for a file.",
        ).replace("Alt+Enter", &hotkeys::display_chord("Alt+Enter")))
    }
}

pub(super) struct Picker {
    filter_focus: FocusHandle,
    enter: Option<sidebar::Enter<(sidebar::Origin, QuickTarget)>>,
    intent: Arc<()>,
    pub input: Entity<InputState>,
    _subscription: Subscription,
    previous: Option<FocusHandle>,
    palette_link: Option<(u64, EntityId)>,
    pub(super) tab_origin: Option<AnyWindowHandle>,
    tab_types: std::collections::BTreeSet<&'static str>,
    pub(super) mode: Mode,
    pub(super) graph_plan: Option<vault::graph::MissingPlan>,
    pub(super) parent_folder: Option<String>,
    query: String,
    pub(super) error: String,
    pub(super) pending: bool,
    pub(super) review: Option<vault::Composition>,
    pub(super) composition_editor: Option<EntityId>,
    pub(super) composition_generation: u64,
    pub(super) composition_page: usize,
    pub(super) composition_diff: Option<(usize, usize)>,
    pub(super) composition_changes: Option<composer::Changes>,
    pub(super) template: Option<Arc<journal::TemplateReview>>,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) tab_generation: u64,
    scroll: ScrollHandle,
    pub index: usize,
    pub rows: Vec<(String, Cmd)>,
    recent: std::collections::HashSet<String>,
    quick_hits: std::collections::HashMap<String, vault::quick::Hit>,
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
    pub(super) fn suggest_linked_note(&mut self, mut path: String, w: &mut Window, cx: &mut Context<Self>) {
        if !path.contains('/') && self.workspace.new_note_folder != "/" {
            path = format!("./{path}");
        }
        self.start_picker(Mode::NewNote, w, cx);
        if let Some(p) = self.picker.as_ref().filter(|p| matches!(p.mode, Mode::NewNote)) {
            p.input.update(cx, |input, cx| input.set_value(path, w, cx));
        }
    }

    pub(crate) fn quick_tree_query(&self,folder:&str)->Option<String>{
        if !self.enabled(&Cmd::Quick) || !folder.ends_with('/') || !self.v.all_folder_paths().contains(folder) {
            return None;
        }
        let query=vault::quick::SwitcherQuery::default().with_folder(folder)?;
        (query.len()<=4096).then_some(query)
    }

    pub(crate) fn quick_tree_folder(&mut self,folder:&str,w:&mut Window,cx:&mut Context<Self>)->bool{
        if self.mcp_dialog_open() || self.jump_busy(cx) || cx.has_active_drag()
            || self.q.read(cx).is_composing()
            || self.tabs.get(self.active).is_some_and(|t|t.e.read(cx).is_composing()) {
            return false;
        }
        let Some(query)=self.quick_tree_query(folder) else{return false};
        let end=query.len();
        self.start_picker_at(Mode::Quick,None,Some(vault::QuickTab{query,..Default::default()}),w,cx);
        let Some(p)=self.picker.as_ref().filter(|p|matches!(p.mode,Mode::Quick)) else{return false};
        p.input.update(cx,|field,cx|field.set_selected_range(end..end,cx));
        true
    }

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
        let lang = self.appearance.language;
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(match &mode {
                    Mode::Base { .. } if parent_folder.is_some() => lang.text("Название базы", "Base name"),
                    Mode::NewFolder if parent_folder.is_some() => lang.text("Имя папки", "Folder name"),
                    Mode::NewCanvas if parent_folder.is_some() => lang.text("Название холста", "Canvas name"),
                    Mode::Property(edit)
                        if edit.extra.is_some() || edit.op == vault::properties::Action::Rename =>
                    {
                        lang.text("Имя свойства", "Property name")
                    }
                    Mode::PropertyList(_) => "",
                    Mode::Property(_) => lang.text("Значение свойства", "Property value"),
                    Mode::GoTo(target) => target.placeholder(lang),
                    Mode::Web => "https://…",
                    Mode::Base { .. } => lang.text("Название базы или путь в существующей папке", "Base name or path in an existing folder"),
                    Mode::NewCanvas => lang.text("Название холста или путь в существующей папке", "Canvas name or path in an existing folder"),
                    Mode::Destination { .. } => lang.text("Название папки, путь или / для корня", "Folder name, path or / for vault root"),
                    Mode::NewNote => lang.text("Название заметки", "Note name"),
                    Mode::NewFolder => lang.text("Имя папки или путь внутри хранилища", "Folder name or path in this vault"),
                    Mode::Compose(_) => lang.text("Заметка или путь для нового файла", "Note or path for the new file"),
                    Mode::Quick => lang.text("Введите название, путь или псевдоним", "Type a name, path or alias"),
                    Mode::GraphSources(_) => lang.text("Путь документа или ID карточки", "Document path or card ID"),
                    Mode::Links { .. } => lang.text("Уточните путь к заметке", "Specify the note path"),
                    Mode::Slash(_) => lang.text("Введите команду", "Type a command"),
                    Mode::OpenTabs(_) => lang.text("Название, путь, folder:Папка, type:pdf, group:2, window:1", "Name, path, folder:Notes, type:pdf, group:2, window:1"),
                    Mode::Palette => lang.text("Найти команду или сочетание клавиш", "Find a command or hotkey"),
                    Mode::Templates { .. } => lang.text("Найти шаблон по названию или пути", "Find a template by name or path"),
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
            filter_focus: cx.focus_handle(),
            enter: None,
            intent: Arc::new(()),
            input: input.clone(),
            previous,
            palette_link: self.selected_link(false).map(|l| (l.visit_id, l.source)),
            tab_origin: None,
            tab_types: Default::default(),
            graph_plan: None,
            parent_folder,
            mode,
            query: String::new(),
            error: String::new(),
            pending: false,
            review: None,
            composition_editor: None,
            composition_generation: 0,
            composition_page: 0,
            composition_diff: None,
            composition_changes: None,
            template: None,
            _subscription: subscription,
            cancel: Arc::default(),
            tab_generation: 0,
            scroll: ScrollHandle::new(),
            index: 0,
            rows: vec![],
            recent: Default::default(),
            quick_hits: Default::default(),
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

    fn palette_commands(&self, query: &str, cx: &App) -> Vec<(String, Cmd)> {
        let mut rows = self.commands(query);
        rows.retain(|(_, cmd)| match cmd {
            Cmd::LocalLinkHistory(undo) => self.visible_note().is_some_and(|t|
                self.paired_step(t, *undo, cx).is_some()),
            _ => true,
        });
        rows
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
        let mut tab_types = Default::default();
        let commands = match mode {
            Mode::GoTo(target) => target.rows(&query, self.appearance.language),
            Mode::Web
            | Mode::Destination { .. }
            | Mode::Quick
            | Mode::Compose(_)
            | Mode::NewCanvas
            | Mode::Base { .. }
            | Mode::NewNote
            | Mode::NewFolder
            | Mode::PropertyList(_)
            | Mode::Property(_) => {
                vec![]
            }
            Mode::GraphSources(sources) => {
                graph::missing::filtered(sources, &query)
                    .map(|source| {
                        let label = format!("{} → {}", graph::missing::label(source),source.target());
                        (label, Cmd::Open(source.source().to_owned()))
                    }).collect()
            }
            Mode::OpenTabs(recent) => self.open_tab_rows(&query, *recent, &mut tab_types),
            Mode::Palette => self.palette_commands(&query, cx),
            Mode::Slash(_) => hotkeys::ranked(&self.workspace, self.appearance.language, &query, |c| !matches!(c, Cmd::LocalLinkHistory(_)) && self.enabled(c)),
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
        p.tab_types = tab_types;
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
        p.composition_changes = None;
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
            edit.suggest_type(self.sidebar.catalog.new_type(&self.v, &self.workspace, &query), cx);
        }
        p.query = query.clone();
        p.error.clear();
        p.index = 0;
        p.scroll = ScrollHandle::new();
        p.rows = commands;
        if matches!(p.mode, Mode::OpenTabs(_)) {
            p.tab_generation = p.tab_generation.wrapping_add(1);
        }
        p.quick_hits.clear();
        if let Mode::GoTo(target) = &p.mode
            && !target.pending()
            && p.rows.is_empty()
        {
            p.error = target.hint(&query, self.appearance.language);
        }
        // A synchronous refilter can also reuse the same row for a different path.
        if matches!(
            p.mode,
            Mode::GraphSources(_) | Mode::Links { .. } | Mode::OpenTabs(_) | Mode::GoTo(_)
        ) {
            p.cancel = Arc::default();
        }
        p.pending = quick || matches!(&p.mode, Mode::GoTo(target) if target.pending());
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
                        matched: None,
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
                    p.quick_hits.clear();
                    p.index = 0;
                    let count = hits.len().min(200);
                    let more = hits.len() > 200;
                    if offset > 0 {
                        p.rows
                            .push(("← Предыдущие результаты".into(), Cmd::Page(offset - 200)));
                        p.index = usize::from(!hits.is_empty());
                    }
                    for hit in hits.into_iter().take(200) {
                        let path = hit.path.clone();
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
                        let label = QuickLabel::new(&path, hit.alias.as_deref(), hit.matched.as_ref(), recent, s.appearance.language).label();
                        if matches!(p.mode, Mode::Quick) {
                            p.quick_hits.insert(path.clone(), hit);
                        }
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
        if let Mode::GraphSources(sources) = &p.mode {
            let Cmd::Open(path) = cmd else {return};
            let Some(source) = graph::missing::filtered(sources,&p.query).nth(i)
                .filter(|s|s.source()==path).cloned() else {return};
            if let Err(message) = self.review_graph_note(&source,w,cx)
                && let Some(p) = &mut self.picker {
                p.error = message.into();
            }
            cx.notify();
            return;
        }
        if let Mode::GoTo(jump) = &p.mode {
            if let Cmd::Page(offset) = cmd {
                if jump.turn(offset) {
                    self.filter_picker(p.query.clone(), 0, cx);
                }
                return;
            }
            return self.choose_line_jump(i, w, cx);
        }
        if matches!(cmd, Cmd::TabHit(_)) && self.jump_busy(cx) {
            if let Some(p) = &mut self.picker {
                p.error = self.appearance.language.text("Завершите ввод или текущую операцию перед переходом", "Finish current input or operation before switching tabs").into();
            }
            cx.notify();
            return;
        }
        if let Cmd::TabHit(hit) = &cmd
            && !self.tab_still_open(hit)
        {
            self.filter_picker(p.query.clone(), 0, cx);
            if let Some(p) = &mut self.picker {
                p.error = self.appearance.language.text("Список вкладок изменился. Выберите вкладку ещё раз","Tabs changed. Select a tab again").into();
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
                if let Some(message) = target.split_error(self.appearance.language) {
                    if let Some(p) = &mut self.picker {
                        p.error = message;
                    }
                    cx.notify();
                    return;
                }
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
                let result = match target {
                    QuickTarget::Right => self.note_to_right(path, w, cx),
                    QuickTarget::Down => self.note_in_split(path, true, w, cx),
                    QuickTarget::Window => self.quick_note_window(path, w, cx),
                    _ => self.new_note_tab(path.clone(), w, cx),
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
            if matches!(p.mode, Mode::Palette)
                && p.palette_link != self.selected_link(false).map(|l| (l.visit_id, l.source))
            {
                self.picker.as_mut().unwrap().error = self.appearance.language.text(
                    "Связанная вкладка изменилась. Откройте палитру заново",
                    "Linked tab changed. Reopen the command palette",
                ).into();
                cx.notify();
                return;
            }
            if !self.enabled(&cmd) || matches!(&p.mode, Mode::Slash(t) if !self.slash_valid(t,cx)) {
                self.picker.as_mut().unwrap().error =
                    self.appearance.language.text("Команда недоступна или текст изменился. Нажмите Esc",
                        "Command unavailable or text changed. Press Esc").into();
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
        let stale_graph = self.picker.as_ref().and_then(|p|p.graph_plan.as_ref())
            .is_some_and(|plan| !self.graph_plan_current(plan,cx));
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        if p.input.read(cx).is_composing() {
            return;
        }
        if matches!(p.mode, Mode::Quick)
            && (!self.workspace.quick_switcher || self.workspace.quick_existing_only
                || vault::quick::SwitcherQuery::parse(&p.input.read(cx).value()).filtered())
        {
            p.error = self.appearance.language.text(
                "Для создания заметки уберите фильтры и разрешите создание в быстром переходе",
                "Clear filters and enable note creation in Quick Switcher to create a note",
            ).into();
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
                if let Some(plan) = &p.graph_plan {
                    if stale_graph || plan.destination() != path {
                        return Err("Изменился путь или исходный документ. Повторите переход из графа".into());
                    }
                    Arc::make_mut(&mut self.v).create_graph_note(plan)
                } else {
                    Arc::make_mut(&mut self.v).create(&path, "")
                }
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
            Mode::Palette => self.palette_commands(&p.query, cx),
            Mode::Slash(_) => hotkeys::ranked(&self.workspace, self.appearance.language, &p.query, |c| !matches!(c, Cmd::LocalLinkHistory(_)) && self.enabled(c)),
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

    pub(super) fn pin_picker_command(&mut self, index: usize, desired: bool, cx: &mut Context<Self>) -> Result<(), &'static str> {
        let p = self.picker.as_ref().ok_or("Picker closed")?;
        if !matches!(p.mode, Mode::Palette | Mode::Slash(_)) || p.pending
            || p.input.read(cx).is_composing() || p.input.read(cx).value().as_ref() != p.query
            || cx.has_active_drag() || self.recovery_in_progress() || self.move_progress.is_some()
        {
            return Err("Picker busy or changed");
        }
        let (_, cmd) = p.rows.get(index).cloned().ok_or("Unknown row")?;
        if self.command_pin_state(&cmd) != Some(!desired) {
            return Err("Pin state changed or unavailable");
        }
        if let Some(p) = self.picker.as_mut() { p.highlight(index); }
        self.toggle_palette_pin(&cmd, cx).map_err(|error| {
            if let Some(p) = self.picker.as_mut() {p.error = error;}
            cx.notify();
            "Could not save palette pin"
        })
    }

    pub(super) fn pin_picker_tab(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.picker.as_mut() else {
            return false;
        };
        if !matches!(p.mode, Mode::OpenTabs(_))
            || p.input.read(cx).is_composing()
            || p.input.read(cx).value().as_ref() != p.query
            || cx.has_active_drag()
        {
            return false;
        }
        let Some((_, Cmd::TabHit(hit))) = p.rows.get(index).cloned() else {
            return false;
        };
        let Some(pinned) = hit.pinned else { return false };
        p.cancel_enter();
        let query = p.query.clone();
        let changed = !self.jump_busy(cx) && self.set_tab_hit_pin(&hit, !pinned, cx);
        self.filter_picker(query, 0, cx);
        if let Some(p) = self.picker.as_mut() {
            if !changed {
                p.error = self.appearance.language.text("Вкладка изменилась или занята. Проверьте обновлённый список", "Tab changed or busy. Check the refreshed list").into();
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
        changed
    }

    pub(super) fn picker_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.property_completion_key(e,w,cx) || self.property_list_key(e, w, cx) {
            return;
        }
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
        if key=="enter" && p.filter_focus.contains_focused(w,cx) {
            p.cancel_enter();
            return;
        }
        if !e.is_held || key != "enter" {
            p.cancel_enter();
        }
        match key {
            "f5" if matches!(p.mode,Mode::OpenTabs(_)) && !e.keystroke.modifiers.modified() => {
                if !e.is_held { self.refresh_tab_picker(w,cx); }
            }
            "escape" => {
                self.cancel_picker_from_origin(w,cx);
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
                ) || (matches!(p.mode, Mode::Quick) && QuickTarget::create_chord(e.keystroke.modifiers)) =>
            {
                if !e.is_held {
                    self.create_from_picker(w, cx)
                }
            }
            "enter"
                if matches!(p.mode, Mode::Palette | Mode::Slash(_))
                    && hotkeys::pin_key(&e.keystroke) =>
            {
                let index = p.index;
                if !e.is_held
                    && let Some((_, cmd)) = p.rows.get(index).cloned()
                    && let Some(state) = self.command_pin_state(&cmd)
                {
                    let _ = self.pin_picker_command(index, !state, cx);
                }
            }
            "enter" if matches!(p.mode, Mode::Quick) => {
                if !e.is_held {
                    let m = e.keystroke.modifiers;
                    self.quick_enter(
                        QuickTarget::from_modifiers(m),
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
            "pageup" | "pagedown" if p.review.is_some() => {
                let file = e.keystroke.modifiers.control || e.keystroke.modifiers.platform;
                if !file || !e.is_held {
                    self.turn_composition_page(key == "pagedown", file, cx);
                }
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
                    self.choose_with_tab(i, if separate { QuickTarget::Tab } else { QuickTarget::Current }, w, cx)
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        w.prevent_default()
    }
    pub(super) fn picker_view(&self, p: &Picker, cx: &Context<Self>) -> impl IntoElement {
        let lang = self.appearance.language;
        if let Mode::PropertyList(sheet) = &p.mode {
            return self.property_list_view(sheet, cx);
        }
        let selected = self.selected();
        let accent = self.accent();
        let existing_only = self.workspace.quick_existing_only
            || matches!(p.mode, Mode::Quick) && vault::quick::SwitcherQuery::parse(&p.query).filtered();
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
            let result = expected.as_ref().and_then(|path| p.quick_hits.get(path));
            let block = match (&p.mode,cmd) {
                (Mode::GoTo(target), Cmd::GoToBlock) => target.block_parts(i,self),
                _ => None,
            };
            let (title, details) = if let Some(parts) = block {
                parts
            } else if palette_row.is_some() {
                hotkeys::command_parts(self, cmd, label, true, &p.query, if matches!(p.mode,Mode::Slash(_)){Default::default()}else{self.command_view()})
            } else if let Cmd::TabHit(hit)=cmd {
                let (title,details)=hit.styled(self.appearance.light);
                (title.into_any_element(),details.into_any_element())
            } else if let Some(hit) = result {
                let (title, details) = QuickLabel::new(&hit.path, hit.alias.as_deref(), hit.matched.as_ref(), recent, lang)
                    .styled(self.appearance.light);
                (title.into_any_element(), details.into_any_element())
            } else {
                let (title, details) = if layout && !label.ends_with('»') {
                    label.rsplit_once("   ").unwrap_or((label, ""))
                } else if destination || layout {
                    (label.as_str(), "")
                } else {
                    label.split_once("   ").unwrap_or((label, ""))
                };
                (title.to_owned().into_any_element(), details.to_owned().into_any_element())
            };
            list = list.child(
                div()
                    .id(("choice", i))
                    .when_some(result.map(QuickLabel::hint).or_else(||match cmd{
                        Cmd::TabHit(hit)=>Some(format!("{}\n{}",hit.title,hit.details)),
                        _=>None,
                    }), |d, hint| {
                        d.tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx))
                    })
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
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(
                        div()
                            .max_w(relative(0.52))
                            .truncate()
                            .text_xs()
                            .text_color(accent)
                            .child(details),
                    )
                    .when_some(palette_row.as_ref().and_then(|_|self.command_pin_state(cmd)), |d, state| {
                        let shown = cmd.clone();
                        let guard = request.clone();
                        d.child(self.palette_pin_button(i,state).on_click(cx.listener(move|s,_,_,cx|{
                            cx.stop_propagation();
                            if s.picker.as_ref().is_some_and(|p|Arc::ptr_eq(&guard,&p.cancel)
                                && hotkeys::row_index(&p.rows,&shown)==Some(i)) {
                                let _ = s.pin_picker_command(i,!state,cx);
                            }
                        })))
                    })
                    .when_some(pinned,|d,pinned|{
                        let title=if pinned{lang.text("Открепить вкладку", "Unpin tab")}else{lang.text("Закрепить вкладку", "Pin tab")};
                        d.child(div().id(("pin-open-tab",i)).role(Role::Button).aria_label(title)
                            .size(px(22.)).flex_none().flex().items_center().justify_center().rounded_sm()
                            .opacity(if pinned{1.}else{0.52}).hover(|d|d.opacity(1.).bg(rgba(0x98989a44)))
                            .child(self.glyph(Icon::PinView,14.))
                            .tooltip(move|w,cx|gpui_component::tooltip::Tooltip::new(title).build(w,cx))
                            .on_mouse_down(MouseButton::Left,|_,w,_|w.prevent_default())
                            .on_click(cx.listener(move|s,_,_,cx|{
                                cx.stop_propagation();
                                if s.picker.as_ref().is_some_and(|p|Arc::ptr_eq(&pin_request,&p.cancel)){
                                    s.pin_picker_tab(i,cx);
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
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(lang.text("Убрать из недавних", "Remove from recent files"))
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
                            s.choose_with_tab(i,QuickTarget::from_modifiers(m),w,cx)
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
        if let Mode::GoTo(target) = &p.mode
            && target.pending()
        {
            list = list.child(div().p_3().child(target.hint(&p.query, lang)));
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
                lang.text("Поиск…", "Searching…")
            } else if matches!(p.mode, Mode::Palette | Mode::Slash(_)) {
                lang.text("Нет подходящих команд", "No matching commands")
            } else {
                lang.text("Ничего не найдено", "No results found")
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
            return self.slash_popup(target, &p.input, &p.error, list, backdrop, p.rows.is_empty());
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
                        Mode::PropertyList(_) => "",
                        Mode::Property(edit)=>edit.heading.as_str(),
                            Mode::GoTo(target)=>target.title(lang),
                            Mode::Web=>lang.text("ОТКРЫТЬ ВЕБ-СТРАНИЦУ", "OPEN WEB PAGE"),
                            Mode::Base{target:Some(_),..}=>lang.text("ВСТАВИТЬ НОВУЮ БАЗУ", "INSERT NEW BASE"),
                            Mode::Base{..}=>lang.text("СОЗДАТЬ БАЗУ", "CREATE BASE"),
                            Mode::NewCanvas=>lang.text("СОЗДАТЬ ХОЛСТ", "CREATE CANVAS"),
                            Mode::Destination{..}=>lang.text("ПАПКА НАЗНАЧЕНИЯ", "DESTINATION FOLDER"),
                            Mode::NewNote=>lang.text("СОЗДАТЬ ЗАМЕТКУ", "CREATE NOTE"),
                            Mode::NewFolder=>lang.text("СОЗДАТЬ ПАПКУ", "CREATE FOLDER"),
                            Mode::Compose(_) if p.review.is_some()=>lang.text("ПРОВЕРКА ИЗМЕНЕНИЙ", "REVIEW CHANGES"),
                            Mode::Compose(r) if r.selection.is_some()=>lang.text("ИЗВЛЕЧЬ ВЫДЕЛЕНИЕ", "EXTRACT SELECTION"),
                            Mode::Compose(_)=>lang.text("ОБЪЕДИНИТЬ ЗАМЕТКИ", "MERGE NOTES"),
                            Mode::OpenTabs(true) => lang.text("НЕДАВНИЕ ВКЛАДКИ", "RECENT TABS"),
                            Mode::OpenTabs(false) => lang.text("ОТКРЫТЫЕ ВКЛАДКИ", "OPEN TABS"),
                            Mode::Quick => lang.text("БЫСТРЫЙ ПЕРЕХОД", "QUICK SWITCHER"),
                            Mode::GraphSources(_) => lang.text("ВЫБЕРИТЕ ИСТОЧНИК ССЫЛКИ", "CHOOSE LINK SOURCE"),
                            Mode::Links { .. } => lang.text("НЕСКОЛЬКО ЗАМЕТОК С ЭТИМ ИМЕНЕМ", "MULTIPLE NOTES WITH THIS NAME"),
                        Mode::Palette | Mode::Slash(_) => lang.text("ПАЛИТРА КОМАНД", "COMMAND PALETTE"),
                        Mode::Templates { .. } if p.template.is_some() => lang.text("ПРОВЕРКА СВОЙСТВ ШАБЛОНА", "REVIEW TEMPLATE PROPERTIES"),
                        Mode::Templates { .. } => lang.text("ВСТАВИТЬ ШАБЛОН", "INSERT TEMPLATE"),
                    }.to_owned())).when(matches!(p.mode,Mode::Quick) && !self.recent_documents.is_empty(),|d|d.child(
                        div().id("clear-recent-documents").cursor_pointer().text_xs().text_color(accent).rounded_md().px_2().py_1()
                        .hover(move|d|d.bg(selected)).child(lang.text("Очистить недавние", "Clear recent files"))
                        .on_click(cx.listener(move|s,_,_,cx|{
                            if let Some(p)=s.picker.as_mut().filter(|p|Arc::ptr_eq(&clear_request,&p.cancel) && !p.input.read(cx).is_composing()){
                                p.cancel_enter();
                                s.forget_documents(None,cx);
                            }
                        })))))
                    .when(matches!(p.mode,Mode::Quick) && (p.offset>0 || p.rows.iter().any(|(_,cmd)| matches!(cmd,Cmd::Page(_)))),|d|{
                        d.child(div().flex().justify_between().text_xs().text_color(accent)
                            .child(format!("Страница {}",p.offset/200+1))
                            .child(hotkeys::display_chord(lang.text("Ctrl+PgUp / Ctrl+PgDn  Сменить страницу", "Ctrl+PgUp / Ctrl+PgDn  Change page"))))
                    })
                    .when(matches!(p.mode,Mode::NewCanvas) && p.parent_folder.is_none() && !self.workspace.canvas_folder.is_empty(),|d|
                        d.child(div().text_sm().child(format!("По умолчанию · {}/   ·   ./Имя для корня",self.workspace.canvas_folder))))
                    .when_some(p.graph_plan.as_ref(),|d,plan|d.child(div().text_sm()
                        .child(format!("{} → {}",graph::missing::label(plan.link()),plan.destination()))))
                    .when(p.graph_plan.is_none() && (matches!(p.mode,Mode::NewNote) || (matches!(p.mode, Mode::Quick) && !existing_only)) && p.parent_folder.is_none() && self.workspace.new_note_folder != "/", |d| {
                        d.child(div().text_sm().child(self.new_note_hint(self.note_origin().as_deref())))
                    })
                    .when_some(p.parent_folder.clone(),|d,parent|d.child(div().text_sm().child(format!("Папка · {}",if parent.is_empty(){"/"}else{&parent}))))
                    .when(p.review.is_none() && p.template.is_none() && !matches!(&p.mode,Mode::Property(edit) if edit.confirm || edit.op.is_move() || matches!(edit.op,vault::properties::Action::Convert(_))),|d|d.child(Input::new(&p.input)))
                    .when(matches!(p.mode,Mode::OpenTabs(_)),|d|d.child(self.tab_filter_buttons(p,cx)))
                    .when(matches!(p.mode, Mode::Palette), |body| {
                        let owner = cx.weak_entity();
                        let input = p.input.clone();
                        let shown = p.query.clone();
                        body.child(hotkeys::filter_bar(self, &p.query, &p.filter_focus, move |query, w, cx| {
                            let _ = owner.update(cx, |s, cx| {
                                let Some(p) = s.picker.as_mut() else { return };
                                if p.input != input || p.query != shown || !matches!(p.mode, Mode::Palette)
                                    || input.read(cx).is_composing() || input.read(cx).value().as_ref() != shown { return; }
                                p.cancel_enter();
                                input.update(cx, |field, cx| {
                                    field.set_value(query.clone(), w, cx);
                                    field.focus(w, cx);
                                });
                                s.filter_picker(query, 0, cx);
                            });
                        }))
                    })
                    .when(matches!(p.mode,Mode::Quick), |d| {
                        let path = match p.rows.get(p.index) {
                            Some((_, Cmd::Open(path))) => Some(path.as_str()),
                            _ => None,
                        };
                        let request = p.cancel.clone();
                        let owner = cx.weak_entity();
                        d.child(scope_bar(self, &p.query, path, &p.filter_focus, move |query, w, cx| {
                            let _ = owner.update(cx, |s, cx| {
                                let Some(p) = s.picker.as_mut() else { return };
                                if !Arc::ptr_eq(&request, &p.cancel) || p.input.read(cx).is_composing()
                                    || p.input.read(cx).value().as_ref() != p.query { return; }
                                p.cancel_enter();
                                p.input.update(cx, |field, cx| {
                                    field.set_value(query.clone(), w, cx);
                                    field.focus(w, cx);
                                });
                                s.filter_picker(query, 0, cx);
                            });
                        }))
                    })
                    .when_some(if let Mode::Property(edit)=&p.mode{Some(edit)}else{None},|d,edit| d.child(self.property_form(edit,&p.query,cx)))
                    .when(!p.error.is_empty(),|d|d.child(div().text_color(rgb(0xdf647b)).child(p.error.clone())))
                    .when(matches!(p.mode,Mode::NewNote|Mode::NewFolder|Mode::NewCanvas|Mode::Base{..}),|d|d.child(div().id("create-folder").p_2().bg(selected).rounded_md().cursor_pointer()
                        .child(if matches!(p.mode,Mode::Base{target:Some(_),..}){lang.text("Создать и вставить", "Create and insert")}else if matches!(p.mode,Mode::Base{..}){lang.text("Создать базу", "Create base")}else if matches!(p.mode,Mode::NewCanvas){lang.text("Создать холст", "Create canvas")}else if matches!(p.mode,Mode::NewNote){lang.text("Создать заметку", "Create note")}else{lang.text("Создать папку", "Create folder")}).on_click(cx.listener(|s,_,w,cx|s.create_from_picker(w,cx)))))
                    .child(list)
                    .when_some(p.template.clone(),|d,review| {
                        let back = review.clone();
                        d.child(div().flex().gap_2()
                        .child(div().id("template-confirm").cursor_pointer().bg(selected).p_2().rounded_md()
                            .child(lang.text("Вставить шаблон", "Insert template")).on_click(cx.listener(move |s,_,w,cx| {
                                if s.picker.as_ref().and_then(|p| p.template.as_ref()).is_some_and(|r| Arc::ptr_eq(r, &review)) {
                                    s.confirm_template(w,cx);
                                }
                            })))
                        .child(div().id("template-back").cursor_pointer().p_2().rounded_md()
                            .child(lang.text("К списку", "Back to list")).on_click(cx.listener(move |s,_,w,cx|{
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
                            .when(matches!(p.mode,Mode::Quick) && !p.pending, |footer| {
                                let Some((_,Cmd::Open(path))) = p.rows.get(p.index) else {return footer};
                                if !self.v.contains_note(path) {return footer;}
                                footer.child(self.quick_note_actions(false, |target,button| {
                                    let path = path.clone();
                                    let request = p.cancel.clone();
                                    button.on_click(cx.listener(move|s,_,w,cx|{
                                        cx.stop_propagation();
                                        let Some(p) = s.picker.as_mut() else { return };
                                        if !Arc::ptr_eq(&request,&p.cancel) || p.pending
                                            || p.input.read(cx).is_composing()
                                            || p.input.read(cx).value().as_ref() != p.query
                                            || !matches!(p.rows.get(p.index),Some((_,Cmd::Open(now))) if now==&path)
                                        {return;}
                                        let index = p.index;
                                        p.cancel_enter();
                                        s.choose_with_tab(index,target,w,cx);
                                    }))
                                }))
                            })
                            .child(hotkeys::display_chord(match &p.mode{
                                Mode::PropertyList(_) => "",
                                Mode::Property(edit) if edit.confirm=>lang.text("Esc  Отмена", "Esc  Cancel"),
                                Mode::Property(_)=>lang.text("Enter  Применить      Esc  Отмена", "Enter  Apply      Esc  Cancel"),
                                Mode::Destination{..}=>lang.text("↑ ↓  Выбор      Enter  Подставить путь      Esc  Назад", "↑ ↓  Select      Enter  Use path      Esc  Back"),
                                Mode::GoTo(target)=>target.footer(lang),
                                Mode::Web=>lang.text("Enter  Открыть в новой вкладке      Esc  Отмена", "Enter  Open in new tab      Esc  Cancel"),
                                Mode::NewNote|Mode::NewFolder|Mode::NewCanvas|Mode::Base{..}=>lang.text("Enter  Создать      Esc  Отмена", "Enter  Create      Esc  Cancel"),
                                Mode::Compose(_) if p.review.is_some()=>lang.text("PgUp/PgDn  Листать    Enter  Подтвердить    Backspace  К списку    Esc  Отмена", "PgUp/PgDn  Navigate    Enter  Confirm    Backspace  Back to list    Esc  Cancel"),
                                Mode::Compose(_)=>lang.text("Enter  В конец    Shift+Enter  В начало    Ctrl+Enter  Новый файл    Esc  Отмена", "Enter  Append    Shift+Enter  Prepend    Ctrl+Enter  New file    Esc  Cancel"),
                                Mode::OpenTabs(_) if cfg!(target_os="macos")=>lang.text("↑ ↓  Выбор    Enter  Перейти    ⌘Enter  Закрепить / открепить", "↑ ↓  Select    Enter  Go to    ⌘Enter  Pin or unpin"),
                                Mode::OpenTabs(_)=>lang.text("↑ ↓  Выбор    Enter  Перейти    Ctrl+Enter  Закрепить / открепить", "↑ ↓  Select    Enter  Go to    Ctrl+Enter  Pin or unpin"),
                                Mode::Quick if p.rows.get(p.index).is_some_and(|(_,cmd)| matches!(cmd, Cmd::Open(path) if self.v.contains_note(path))) => {
                                    if existing_only {
                                        lang.text("Enter  Открыть    Ctrl+Enter  Вкладка    Esc  Закрыть", "Enter  Open    Ctrl+Enter  New tab    Esc  Close")
                                    } else {
                                        lang.text("Enter  Открыть    Ctrl+Enter  Вкладка    Shift+Enter  Создать", "Enter  Open    Ctrl+Enter  New tab    Shift+Enter  Create")
                                    }
                                }
                                Mode::Quick if matches!(p.rows.get(p.index),Some((_,Cmd::Page(_))))=>lang.text("↑ ↓  Выбор    Enter  Сменить страницу    Esc  Закрыть", "↑ ↓  Select    Enter  Change page    Esc  Close"),
                                Mode::Quick if p.rows.is_empty() && existing_only=>lang.text("Esc  Закрыть", "Esc  Close"),
                                Mode::Quick if p.rows.is_empty()=>lang.text("Shift+Enter  Создать заметку    Esc  Закрыть", "Shift+Enter  Create note    Esc  Close"),
                                Mode::Quick if existing_only=>lang.text("Enter  Открыть файл    Ctrl+Enter  Отдельное окно    Esc  Закрыть", "Enter  Open file    Ctrl+Enter  New window    Esc  Close"),
                                Mode::Quick=>lang.text("Enter  Открыть файл    Ctrl+Enter  Отдельное окно    Shift+Enter  Создать", "Enter  Open file    Ctrl+Enter  New window    Shift+Enter  Create"),
                                Mode::Templates{..} if p.template.is_some()=>lang.text("Enter  Подтвердить      Esc  Отмена", "Enter  Confirm      Esc  Cancel"),
                                Mode::Templates{..}=>lang.text("↑ ↓  Выбор      Enter  Вставить      Esc  Отмена", "↑ ↓  Select      Enter  Insert      Esc  Cancel"),
                                Mode::GraphSources(_)=>lang.text("↑ ↓  Выбор      Enter  Проверить путь      Esc  Отмена", "↑ ↓  Select      Enter  Check path      Esc  Cancel"),
                                Mode::Links{..}=>lang.text("↑ ↓  Выбор      Enter  Открыть      Esc  Отмена", "↑ ↓  Select      Enter  Open      Esc  Cancel"),
                                Mode::Palette | Mode::Slash(_)=>lang.text("Enter  Выполнить    Ctrl+Enter  Закрепить / открепить    Esc  Закрыть", "Enter  Run    Ctrl+Enter  Pin or unpin    Esc  Close"),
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
                        .child(if review.list.selections.len()>1 {
                            let replaced=review.list.selections.iter().filter(|(r,_)| !r.is_empty()).count();
                            format!("Мест вставки · {} · Заменяемых выделений · {replaced}",review.list.selections.len())
                        } else if review.list.selections[0].0.is_empty() {
                            "Текст для вставки в позицию курсора".to_string()
                        } else {
                            "Этот текст заменит выделение".to_string()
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
