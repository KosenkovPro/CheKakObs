use super::*;
mod palette;
mod recovery;
mod updates;
mod editor;
pub(crate) use editor::EditorDisplay;

pub(super) fn theme(light: bool, cx: &mut App) {
    Theme::change(
        if light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        None,
        cx,
    );
    cx.refresh_windows()
}
#[derive(Clone)]
pub(super) enum Setting {
    Theme,
    Accent(&'static str),
    Font(i8),
    Mono,
    Ribbon,
    RibbonItem(ribbon::Edit),
    Status,
    Live,
    Numbers,
    IndentGuides,
    Whitespace,
    CursorMargin(Option<u8>),
    ScrollPastEnd,
    StrictLineBreaks,
    AutoClose,
    AutoSurround,
    Wrap,
    ScrollTogether,
    Retention,
    SetIndent(u8),
    SetWidth(u16),
    SetRetention(vault::Retention),
    SetLinkPath(vault::LinkPath),
    SetDestination(vault::Destination, String),
    SetReplacement(vault::Replacement),
    Hard,
    Readable,
    TextWidth(i16),
    InlineTitle,
    Header,
    Recovery,
    FilesView,
    VaultSearch,
    OutgoingLinks,
    BackLinks,
    DocumentBacklinks,
    QuickSwitcher,
    QuickExistingOnly,
    QuickAttachments,
    Workspaces,
    GraphView,
    Bases,
    Canvas,
    Words,
    Tags,
    Outline,
    Bookmarks,
    Palette,
    Slash,
    Composer,
    Slides,
    Pair,
    Publish,
    Recorder,
    Web,
    ExtractReplacement,
    PinCommand(hotkeys::Command),
    RaiseCommand(hotkeys::Command),
    LayoutPin(String, bool),
    ClearRecent,
    ForgetCommand(String),
    PaletteAction(Arc<str>, String, Box<Setting>),
    PagePreview,
    PreviewCtrl,
    Footnotes,
    Properties,
    RandomNote,
    UniqueNote,
    Daily,
    Templates,
    SaveJournal(usize),
    Exclusions,
    SaveWeb,
    SaveCanvasFolder,
    SavePairFolders,
    PairMedia(vault::pair::MediaKind),
    Links,
    LinkPath,
    Wikilinks,
    Store,
    Mcp,
    UpdateTask(updates::Task),
    InspectManifest,
    AddPackage,
    SetPackage([u8; 32], bool),
}
impl Desk {
    pub(super) fn settings_window(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(window) = self.preferences_window
            && window.update(cx, |_, w, _| w.activate_window()).is_ok()
        {
            return;
        }
        let display_id = w.display(cx).map(|d| d.id());
        if std::env::var_os("CK_SECOND").is_some()
            && (display_id.is_none() || display_id == cx.primary_display().map(|d| d.id()))
        {
            self.status = "Второй экран недоступен".into();
            return;
        }
        let desk = cx.weak_entity();
        let vault_session = self.vault_session.clone();
        let owner = w.window_handle();
        let journal = self.workspace.journal.clone();
        let excluded = self.workspace.search.excluded.clone();
        let canvas_folder = self.workspace.canvas_folder.clone();
        let new_note_folder = self.workspace.new_note_folder.clone();
        let attachment_folder = self.workspace.attachment_folder.clone();
        let web_folder = self.workspace.web_folder.clone();
        let web_domains = self.workspace.web_domains.clone();
        let pair_folders = self.workspace.pair_selection.excluded.clone();
        let options = WindowOptions {
            window_min_size: Some(size(px(520.), px(360.))),
            display_id,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                display_id,
                size(px(820.), px(590.)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("Настройки — CheKakObs".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let pending = cx.open_window(options, move |win, app| {
            let view = app.new(|cx| {
                // Tab can be consumed by Root's binding before raw key listeners run.
                // Reveal the resulting focus after action dispatch in this window only.
                let settings_id = win.window_handle().window_id();
                let view = cx.weak_entity();
                let tab_navigation = cx.intercept_keystrokes(move |event, window, cx| {
                    if window.window_handle().window_id() == settings_id
                        && event.keystroke.key == "tab"
                    {
                        let view = view.clone();
                        window.defer(cx, move |w, cx| {
                            let _ =
                                view.update(cx, |s: &mut Preferences, cx| s.reveal_focus(w, cx));
                        });
                    }
                });
                let query = cx.new(|cx| InputState::new(win, cx).placeholder("Поиск настроек"));
                cx.observe(&query, |_, _, cx| cx.notify()).detach();
                query.update(cx, |q, cx| q.focus(win, cx));
                let journal_base = journal_fields(&journal).map(str::to_owned);
                let fields = [
                    journal.format,
                    journal.folder,
                    journal.template,
                    journal.library,
                    journal.date,
                    journal.time,
                    journal.unique_format,
                    journal.unique_folder,
                    journal.unique_template,
                    journal.excluded,
                    journal.composer_template,
                    excluded,
                    web_folder,
                    web_domains,
                    String::new(),
                    pair_folders,
                    canvas_folder,
                    attachment_folder,
                    new_note_folder,
                ]
                .map(|value| {
                    let input = cx.new(|cx| InputState::new(win, cx).default_value(value));
                    cx.observe(&input, |_, _, cx| cx.notify()).detach();
                    input
                });
                cx.subscribe(
                    &fields[14],
                    |s: &mut Preferences, _, event: &gpui_component::input::InputEvent, cx| {
                        if matches!(event, gpui_component::input::InputEvent::Change) {
                            s.filter_recovery(cx);
                        }
                    },
                )
                .detach();
                Preferences {
                    recovery: Default::default(),
                    updates: Default::default(),
                    suggestions: None,
                    fields,
                    journal_base,
                    journal_locales: [
                        journal.daily_locale,
                        journal.template_locale,
                        journal.unique_locale,
                    ],
                    desk,
                    vault_session,
                    owner,
                    query,
                    page: 0,
                    _tab_navigation: tab_navigation,
                    page_focus: cx.focus_handle().tab_stop(true),
                    nav_scroll: ScrollHandle::new(),
                    body_scroll: ScrollHandle::new(),
                    row_focus: Vec::new(),
                    last_query: String::new(),
                    filter: 0,
                    capture: None,
                    transfer: None,
                    chord_filter: None,
                    capture_focus: cx.focus_handle(),
                    error: String::new(),
                }
            });
            app.new(|cx| Root::new(view, win, cx))
        });
        cx.spawn(async move |this, cx| {
            let result = pending.await;
            let _ = this.update(cx, |s, cx| {
                match result {
                    Ok(handle) => s.preferences_window = Some(handle.into()),
                    Err(e) => s.status = e.to_string(),
                }
                cx.notify()
            });
        })
        .detach();
    }
    pub(super) fn apply_exclusions(
        &mut self,
        raw: String,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        vault::Exclusions::parse(&raw)?;
        if self.workspace.search.excluded != raw {
            let mut next = self.workspace.clone();
            next.search.excluded = raw;
            self.v.save_workspace(&self.workspace, &next)?;
            self.workspace = next;
            if !self.term.is_empty() {
                self.offset = 0;
                self.refresh(cx)
            }
            self.build_graph(true, cx);
            cx.notify()
        }
        Ok(())
    }
    pub(super) fn edit_pin(&self, p: &mut vault::Workspace, key: &str, raise: bool) {
        let pins = &mut p.pinned_commands;
        if let Some(i) = pins.iter().position(|id| id == key) {
            if !raise {
                pins.remove(i);
            } else if let Some(j) = pins[..i].iter().rposition(|id| {
                hotkeys::COMMANDS.iter().any(|c| c.id == id)
                    || (p.workspaces && self.layouts.command_ids.values().any(|v| v == id))
            }) {
                pins.swap(i, j);
            }
        } else if !raise {
            pins.push(key.to_owned());
        }
    }

    pub(super) fn change_setting(
        &mut self,
        change: Setting,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        use Setting::*;
        let palette_only = matches!(&change, PinCommand(_) | RaiseCommand(_) | LayoutPin(..) | ClearRecent | ForgetCommand(_));
        let mut a = self.appearance.clone();
        let mut p = self.workspace.clone();
        match change {
            Theme => a.light = !a.light,
            Accent(id) => a.accent = id.into(),
            Font(d) => a.font = a.font.saturating_add_signed(d).clamp(10, 32),
            Mono => a.mono = !a.mono,
            Ribbon => a.ribbon = !a.ribbon,
            RibbonItem(edit) => return self.edit_ribbon(edit, cx),
            Status => a.status = !a.status,
            Live => p.live = !p.live,
            Numbers => p.numbers = !p.numbers,
            IndentGuides => p.indent_guides = p.show_indent_guides().then_some(false),
            Whitespace => p.show_whitespace = !p.show_whitespace,
            CursorMargin(lines) => p.cursor_margin = lines,
            ScrollPastEnd => p.scroll_past_end = p.allow_scroll_past_end().then_some(false),
            AutoClose => p.auto_close = !p.auto_close,
            AutoSurround => p.auto_surround = !p.auto_surround,
            Wrap => p.wrap = !p.wrap,
            StrictLineBreaks => p.strict_line_breaks = !p.strict_line_breaks,
            ScrollTogether => return self.change_sync_scroll(cx),
            Retention => p.retention = p.retention.next_period(),
            SetIndent(size) => p.indent = size,
            SetWidth(width) => p.line_width = (width != 760).then_some(width),
            SetRetention(period) => p.retention = period,
            SetLinkPath(path) => p.links.path = path,
            SetDestination(kind, path) => kind.set(&mut p, path),
            SetReplacement(value) => p.extract_replacement = value,
            Hard => p.hard_tabs = !p.hard_tabs,
            Readable => p.readable = !p.readable,
            InlineTitle => p.inline_title = p.show_title().then_some(false),
            TextWidth(delta) => {
                let width = if delta == 0 {
                    760
                } else {
                    p.readable_width()
                        .saturating_add_signed(delta)
                        .clamp(440, 1440)
                };
                p.line_width = (width != 760).then_some(width);
                p.readable = true;
            }
            Header => p.header = !p.header,
            Recovery => p.recovery_enabled = !p.recovery_enabled,
            FilesView => p.files_enabled = !p.files_enabled,
            VaultSearch if p.search_enabled && self.q.read(cx).is_composing() => {
                return Err("Завершите ввод в поиске".into());
            }
            VaultSearch => p.search_enabled = !p.search_enabled,
            OutgoingLinks => p.outgoing = !p.outgoing,
            BackLinks => p.backlinks = !p.backlinks,
            DocumentBacklinks => p.document_backlinks = !p.document_backlinks,
            QuickSwitcher => p.quick_switcher = !p.quick_switcher,
            QuickExistingOnly => p.quick_existing_only = !p.quick_existing_only,
            QuickAttachments => p.quick_attachments = !p.quick_attachments,
            Workspaces => p.workspaces = !p.workspaces,
            GraphView => p.graph = !p.graph,
            Bases => p.bases = !p.bases,
            Canvas => p.canvas = !p.canvas,
            Words => p.words = !p.words,
            Tags => p.tags = !p.tags,
            Palette => p.palette = !p.palette,
            Recorder if self.audio.busy() => return Err("Сначала завершите запись".into()),
            PairMedia(kind) => {
                if self.pairing.is_some() {
                    return Err("Сначала закройте синхронизацию".into());
                }
                if !p.pair_selection.disabled.remove(&kind) {
                    p.pair_selection.disabled.insert(kind);
                }
            }
            Pair if self.pairing.is_some() => return Err("Сначала закройте синхронизацию".into()),
            Pair => p.pairing = !p.pairing,
            Publish => p.publish = !p.publish,
            Recorder => p.recorder = !p.recorder,
            Web => p.web = !p.web,
            Slides => p.slides = !p.slides,
            Composer => p.composer = !p.composer,
            ExtractReplacement => {
                p.extract_replacement = match p.extract_replacement {
                    vault::Replacement::Link => vault::Replacement::Embed,
                    vault::Replacement::Embed => vault::Replacement::Empty,
                    vault::Replacement::Empty => vault::Replacement::Link,
                }
            }
            Slash => p.slash = !p.slash,
            PinCommand(c) => self.edit_pin(&mut p, c.id, false),
            RaiseCommand(c) => self.edit_pin(&mut p, c.id, true),
            LayoutPin(name, raise) => {
                let id = self.layout_command_id(&name)?;
                self.edit_pin(&mut p, &id, raise);
            }
            ClearRecent => p.recent_commands.clear(),
            ForgetCommand(key) => p.recent_commands.retain(|v| v != &key),
            PaletteAction(stamp, _, action) => {
                if stamp.as_ref() != self.palette_token(&self.palette_settings()) {
                    return Err("Палитра изменилась. Выберите команду ещё раз".into());
                }
                return self.change_setting(*action, w, cx);
            }
            PagePreview => p.page_preview = !p.page_preview,
            PreviewCtrl => p.preview_ctrl = !p.preview_ctrl,
            Footnotes => p.footnotes = !p.footnotes,
            Outline => p.outline = !p.outline,
            Bookmarks => p.bookmarks_enabled = !p.bookmarks_enabled,
            Properties => p.properties = !p.properties,
            RandomNote => p.journal.random = !p.journal.random,
            UniqueNote => p.journal.unique = !p.journal.unique,
            Daily => p.journal.daily = !p.journal.daily,
            Templates => p.journal.templates = !p.journal.templates,
            SaveCanvasFolder | SavePairFolders | SaveWeb | Exclusions | SaveJournal(_) => {
                return Err("Проверьте поля настроек".into());
            }
            LinkPath => p.links.path = p.links.path.next(),
            Wikilinks => p.links.markdown = !p.links.markdown,
            Links => self.v.set_auto_links(!self.v.auto_links()?)?,
            Mcp => {
                if let Some(root) = rfd::FileDialog::new()
                    .set_title("MCP · Выберите папку для чтения и копирования настроек")
                    .pick_folder()
                {
                    let config = crate::mcp_config::for_folder(&root)?;
                    cx.write_to_clipboard(ClipboardItem::new_string(config));
                    self.status = "Конфигурация MCP скопирована. Запуск выполняет клиент.".into();
                }
            }
            UpdateTask(_) => return Err("Откройте настройки обновлений".into()),
            InspectManifest => return extensions::inspect(),
            AddPackage => extensions::import(&mut p)?,
            SetPackage(key, remove) => extensions::change(&mut p, key, remove)?,
            Store => cx.open_url("https://chekak.store/"),
        }
        let refresh_live = a.light != self.appearance.light
            || p.live != self.workspace.live
            || p.page_preview != self.workspace.page_preview;
        if a != self.appearance {
            self.v.save_appearance(&self.appearance, &a)?;
            if a.light != self.appearance.light {
                theme(a.light, cx)
            }
            let recolor = self.appearance.accent != a.accent;
            self.appearance = a;
            if recolor {
                cx.refresh_windows()
            }
        }
        if palette_only {
            if p != self.workspace {
                self.v.save_workspace(&self.workspace, &p)?;
                self.workspace = p;
                self.refresh_palette_pins(cx);
                cx.notify();
            }
            return Ok(());
        }
        if p != self.workspace {
            let disable_canvas = self.workspace.canvas && !p.canvas;
            let disable_bases = self.workspace.bases && !p.bases;
            let disabled = |path: &str| {
                let ext = path.rsplit_once('.').map_or("", |(_, ext)| ext);
                (disable_canvas && ext.eq_ignore_ascii_case("canvas"))
                    || (disable_bases && ext.eq_ignore_ascii_case("base"))
            };
            if (disable_canvas && !self.guard_board_edit(cx))
                || (disable_bases && !self.guard_base_edit(cx))
                || !self.guard_file_windows(|_, path| disabled(path), cx)
            {
                return Err("Завершите или отмените правку перед отключением модуля".into());
            }
            self.v.save_workspace(&self.workspace, &p)?;
            if disable_canvas || disable_bases {
                self.file_openings.retain(|path, _| !disabled(path));
                let closed = self
                    .files_out
                    .keys()
                    .filter(|path| disabled(path))
                    .cloned()
                    .collect::<Vec<_>>();
                for path in closed {
                    self.dismiss_file_window(&path, cx);
                }
            }
            let old = EditorDisplay::from(&self.workspace);
            let display = EditorDisplay::from(&p);
            if old != display {
                for pane in self.split.iter().chain(self.grid.branches.iter().map(|(_, pane)| pane)) {
                    pane.mirror.update(cx, |e, cx| display.update(old, e, w, cx));
                }
            }
            for t in self.tabs.iter().chain(self.linked_sources.values()) {
                t.e.update(cx, |e, cx| {
                    if p.auto_close != self.workspace.auto_close {
                        e.set_auto_close(p.auto_close, w, cx);
                    }
                    if p.auto_surround != self.workspace.auto_surround {
                        e.set_selection_pair(p.auto_surround.then_some(formatting::selection_pair));
                    }
                    display.update(old, e, w, cx);
                })
            }
            if !p.bases {
                self.bases.clear();
                self.file_slots
                    .retain(|(p, _)| !p.to_ascii_lowercase().ends_with(".base"));
                if self.base.is_some() {
                    self.close_base(w, cx)
                }
            }
            if !p.canvas {
                self.boards.clear();
                self.canvas_cache = Default::default();
                self.file_slots
                    .retain(|(p, _)| !p.to_ascii_lowercase().ends_with(".canvas"));
                if self.board.is_some() {
                    self.close_board(w, cx)
                }
            }
            if !p.recovery_enabled && self.workspace.recovery_enabled {
                self.history = None;
                self.sidebar.cleanup = None;
                self.sidebar.interrupted = None;
                self.sidebar.history_request = None;
            }
            if !p.outgoing {
                self.sidebar.outgoing = false;
                self.sidebar.cache = None;
                self.sidebar.page = 0;
            }
            if p.document_backlinks != self.workspace.document_backlinks {
                for t in &mut self.tabs {
                    t.show_footer = p.document_backlinks;
                }
            }
            if !p.backlinks {
                self.linked_backlinks.clear();
                self.window_mentions.retain(|_, r| !r.is_mentions());
                self.backlinks = None;
                self.sidebar.plain = false;
            }
            if !p.backlinks && !p.outgoing {
                self.sidebar.pin = None;
            }
            if !p.workspaces && self.manager.is_some() {
                self.manage(Cmd::DismissLayouts, w, cx);
            }
            if !p.graph && self.workspace.graph {
                let active = self.graph.is_some();
                self.leave_graph();
                self.graph_tab = None;
                if active {
                    self.focus_document(w, cx);
                }
            }
            if !p.words && self.workspace.words {
                for t in &mut self.tabs {
                    t.counts = None;
                    t.window_selection = None;
                }
            }
            if !p.tags {
                self.tags = None;
            }
            if !p.bookmarks_enabled {
                self.mark_edit = None;
                self.mark_transfer = None;
                self.bookmarks = false;
            }
            if !p.outline {
                self.outline_panel = None;
            }
            if !p.footnotes {
                self.footnote_panel = false;
                self.footnote_list.take();
            }
            if self
                .picker
                .as_ref()
                .is_some_and(|picker| match picker.mode {
                    picker::Mode::Quick => !p.quick_switcher,
                    picker::Mode::Web => !p.web,
                    picker::Mode::Slash(_) => !p.slash,
                    picker::Mode::Palette => !p.palette,
                    _ => false,
                })
            {
                self.picker = None;
                self.focus_document(w, cx);
            }
            self.dismiss_hover(cx);
            if !p.slides {
                self.window_slides.clear();
                if self.slides.take().is_some() {
                    self.focus_document(w, cx)
                }
            }
            if !p.web {
                self.web = Default::default()
            }
            let removed_files = disable_canvas || disable_bases;
            if p.retention != self.workspace.retention && self.history.is_some() {
                self.load_history(true, cx);
            }
            let panels_changed = p.files_enabled != self.workspace.files_enabled
                || p.search_enabled != self.workspace.search_enabled;
            if !p.live && self.live_task_origin.take().is_some() {
                self.task_trail = Default::default();
            }
            let reflow = p.strict_line_breaks != self.workspace.strict_line_breaks;
            self.workspace = p;
            if reflow {
                self.reflow_readers(cx);
            }
            if !self.workspace.files_enabled && !self.workspace.search_enabled {
                self.bookmarks = self.workspace.bookmarks_enabled;
            }
            if panels_changed {
                if !self.workspace.files_enabled {
                    self.selection = Default::default();
                    self.tree_cache = None;
                }
                if !self.workspace.search_enabled {
                    let focused = self.q.read(cx).focus_handle(cx).is_focused(w);
                    self.park_main_search(w, cx);
                    if focused {
                        self.focus_document(w, cx);
                    }
                }
                self.refresh(cx);
            }
            if removed_files && self.split.is_some() {
                let files = self.group_file_slots(true);
                if let Some(pane) = &mut self.split {
                    pane.state.file_slots = files;
                }
                self.settle_groups(w, cx);
            }
        }
        if refresh_live {
            for editor in self
                .tabs
                .iter()
                .map(|t| &t.e)
                .chain(self.split.iter().map(|p| &p.mirror))
            {
                editor.update(cx, |_, cx| cx.notify());
            }
        }
        cx.notify();
        Ok(())
    }
}
struct Preferences {
    suggestions: Option<usize>,
    fields: [Entity<InputState>; 19],
    recovery: recovery::Browser,
    updates: updates::Panel,
    journal_base: [String; 11],
    journal_locales: [vault::DateLocale; 3],
    desk: WeakEntity<Desk>,
    vault_session: Arc<()>,
    owner: AnyWindowHandle,
    query: Entity<InputState>,
    page: usize,
    _tab_navigation: Subscription,
    page_focus: FocusHandle,
    nav_scroll: ScrollHandle,
    body_scroll: ScrollHandle,
    row_focus: Vec<(FocusHandle, Option<usize>)>,
    last_query: String,
    filter: usize,
    capture: Option<hotkeys::Binding>,
    transfer: Option<hotkeys::Transfer>,
    chord_filter: Option<String>,
    capture_focus: FocusHandle,
    error: String,
}
const PAGES: [&str; 18] = [
    "Общие",
    "Оформление",
    "Интерфейс",
    "Редактор",
    "Файлы и ссылки",
    "Сочетания клавиш",
    "Встроенные модули",
    "Ежедневные заметки",
    "Шаблоны",
    "Уникальная заметка",
    "Случайная заметка",
    "Палитра команд",
    "Компоновщик заметок",
    "Восстановление файлов",
    "Веб-просмотр",
    "Сторонние расширения",
    "Обновления",
    "Синхронизация",
];
impl Preferences {
    fn update_keys(
        &mut self,
        cmd: hotkeys::Binding,
        change: hotkeys::Change,
        cx: &mut Context<Self>,
    ) {
        if let Some(desk) = self.desk.upgrade() {
            self.transfer = None;
            if let hotkeys::Change::Add(key) = &change
                && let Some(plan) = desk.read(cx).shortcut_transfer(&cmd, key)
            {
                self.transfer = Some(plan);
                self.error.clear();
                cx.notify();
                return;
            }
            match desk.update(cx, |d, cx| d.bind_shortcut(cmd, change, cx)) {
                Ok(()) => {
                    self.error.clear();
                    self.capture = None;
                }
                Err(e) => self.error = e,
            }
            cx.notify()
        }
    }

    fn shortcuts(
        &self,
        layouts: &vault::Layouts,
        p: &vault::Workspace,
        q: &str,
        selected: Rgba,
        muted: Rgba,
        cx: &Context<Self>,
    ) -> (Div, usize) {
        use hotkeys::*;
        let mut list = div();
        let mut count = 0;
        if q.is_empty() {
            let mut filters = div().flex().flex_wrap().gap_1().mb_2();
            for (i, title) in ["Все", "Назначенные", "Пользовательские", "Свободные"]
                .into_iter()
                .enumerate()
            {
                filters = filters.child(
                    div()
                        .id(("key-filter", i))
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .when(self.filter == i, |d| d.bg(selected))
                        .hover(move |d| d.bg(selected))
                        .child(title)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.filter = i;
                            s.chord_filter = None;
                            s.capture = None;
                            s.error.clear();
                            cx.notify()
                        })),
                );
            }
            let label = match self.chord_filter.as_deref() {
                None => "По сочетанию…".to_owned(),
                Some("") => "Нажмите клавиши · Esc для отмены".to_owned(),
                Some(chord) => format!("{}  ×", display_chord(chord)),
            };
            filters = filters.child(div().id("key-search-chord").cursor_pointer().px_2().py_1()
                .rounded_md().when(self.chord_filter.is_some(), |d|d.bg(selected))
                .hover(move |d|d.bg(selected)).child(label)
                .on_click(cx.listener(|s,_,w,cx| {
                    s.capture = None;
                    s.transfer = None;
                    s.filter = 0;
                    s.error.clear();
                    s.chord_filter = if s.chord_filter.is_none() {Some(String::new())} else {None};
                    s.capture_focus.focus(w,cx);
                    cx.notify();
                })));
            list = list.child(filters).child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("Нажмите + для назначения. Нажмите на сочетание, чтобы убрать его."),
            );
        }
        for (i, (cmd, title, keys, custom)) in shortcut_rows(layouts, p).enumerate() {
            if q.is_empty() {
                if let Some(chord) = self.chord_filter.as_deref()
                    && !chord.is_empty() && !keys.contains(&chord) {
                    continue;
                }
                if match self.filter {
                    1 => keys.is_empty(),
                    2 => !custom,
                    3 => !keys.is_empty(),
                    _ => false,
                } {
                    continue;
                }
            } else if !matches!(&cmd, Binding::Command(c) if c.id.to_lowercase().contains(q)) && !format!("{} {} {} {}", PAGES[5], title, keys.join(" "), display_keys(&keys))
                .to_lowercase()
                .contains(q)
            {
                continue;
            }
            count += 1;
            let mut row = div().py_3().border_b_1().border_color(selected);
            let mut line = div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().min_w_0().flex_1().child(title));
            let capturing = self.capture.as_ref() == Some(&cmd);
            let add = cmd.clone();
            if custom {
                let reset = cmd.clone();
                line = line.child(
                    div()
                        .id(("key-reset", i))
                        .cursor_pointer()
                        .text_xs()
                        .text_color(muted)
                        .child("Сбросить")
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.capture = None;
                            s.update_keys(reset.clone(), Change::Reset, cx)
                        })),
                );
            }
            line = line.child(
                div()
                    .id(("key-add", i))
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(selected)
                    .cursor_pointer()
                    .child(if capturing { "Отмена" } else { "＋" })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.transfer = None;
                        if s.chord_filter.as_deref() == Some("") { s.chord_filter = None; }
                        s.capture = if s.capture.as_ref() == Some(&add) {
                            None
                        } else {
                            Some(add.clone())
                        };
                        s.error.clear();
                        s.capture_focus.focus(w, cx);
                        cx.notify()
                    })),
            );
            row = row.child(line);
            if custom && let Binding::Command(c) = &cmd {
                let defaults = if c.defaults.is_empty() { "нет".into() } else { display_keys(c.defaults) };
                row = row.child(div().text_xs().text_color(muted).child(format!("По умолчанию · {defaults}")));
            }
            if capturing {
                row = row.child(
                    div()
                        .text_color(muted)
                        .child("Нажмите сочетание клавиш или Esc для отмены"),
                );
                if let Some(plan) = self.transfer.as_ref().filter(|plan| plan.target == cmd) {
                    let expected = plan.clone();
                    row = row.child(div().flex().flex_wrap().items_center().gap_2().py_1()
                        .child(format!("{} уже назначено «{}»",display_chord(&plan.chord),plan.owner))
                        .child(div().id(("key-transfer", i)).cursor_pointer().rounded_md().bg(selected)
                            .px_2().py_1().child("Переназначить")
                            .on_click(cx.listener(move |s,_,_,cx| {
                                if s.transfer.as_ref()!=Some(&expected) || s.capture.as_ref()!=Some(&expected.target) {return;}
                                let Some(desk)=s.desk.upgrade() else {return;};
                                s.transfer=None;
                                match desk.update(cx,|d,cx| d.transfer_shortcut(&expected,cx)) {
                                    Ok(()) => {s.capture=None; s.error.clear();}
                                    Err(e) => s.error=e,
                                }
                                cx.notify();
                            }))));
                }
                if !self.error.is_empty() {
                    row = row.child(div().text_color(rgb(0xdf647b)).child(self.error.clone()))
                }
            }
            if !keys.is_empty() {
                let mut chips = div().flex().flex_wrap().gap_1().mt_1();
                for (j, key) in keys.into_iter().enumerate() {
                    let remove = cmd.clone();
                    let key = key.to_owned();
                    chips = chips.child(
                        div()
                            .id(SharedString::from(format!("binding-{i}-{j}")))
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(selected)
                            .cursor_pointer()
                            .child(format!("{}   ×", display_chord(&key)))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.capture = None;
                                s.update_keys(remove.clone(), Change::Remove(key.clone()), cx)
                            })),
                    );
                }
                row = row.child(chips)
            }
            list = list.child(row);
        }
        (list, count)
    }
    fn select_page(&mut self, page: usize, w: &mut Window, cx: &mut Context<Self>) {
        if page != 13 {
            self.recovery = Default::default();
        }
        self.page = page;
        self.suggestions = None;
        self.capture = None;
        self.filter = 0;
        self.chord_filter = None;
        self.transfer = None;
        self.query.update(cx, |q, cx| q.set_value("", w, cx));
        self.error.clear();
        self.nav_scroll.scroll_to_item(2 + page);
        self.body_scroll.set_offset(Point::default());
        self.page_focus.focus(w, cx);
        cx.notify();
    }
    fn reveal_focus(&self, w: &mut Window, cx: &App) {
        if self.page_focus.is_focused(w) {
            self.nav_scroll.scroll_to_item(2 + self.page);
        } else if self.query.read(cx).focus_handle(cx).is_focused(w) {
            self.nav_scroll.set_offset(Point::default());
        } else if let Some((_, Some(index))) = self
            .row_focus
            .iter()
            .find(|(handle, row)| row.is_some() && handle.contains_focused(w, cx))
        {
            self.body_scroll.scroll_to_item(*index);
        } else {
            return;
        }
        w.refresh();
    }
    fn apply(&mut self, change: Setting, cx: &mut Context<Self>) {
        if let Setting::UpdateTask(task) = change {
            self.update_task(task, cx);
            return;
        }
        if let Some(desk) = self.desk.upgrade() {
            if let Setting::SetDestination(kind, _) = &change {
                let index = match kind {
                    vault::Destination::Attachment => 17,
                    vault::Destination::Note => 18,
                    vault::Destination::Canvas => 16,
                    vault::Destination::Web => 12,
                };
                if self.fields[index].read(cx).is_composing() { return; }
                self.suggestions = None;
            }
            if let Setting::SaveCanvasFolder = change {
                if self.fields[16].read(cx).is_composing() {
                    return;
                }
                let folder = self.fields[16]
                    .read(cx)
                    .value()
                    .trim()
                    .replace('\\', "/")
                    .trim_end_matches('/')
                    .to_owned();
                self.error = desk
                    .update(cx, |s, cx| -> vault::Result<()> {
                        s.v.check_canvas_folder(&folder)?;
                        if folder != s.workspace.canvas_folder {
                            let mut next = s.workspace.clone();
                            next.canvas_folder = folder;
                            s.v.save_workspace(&s.workspace, &next)?;
                            s.workspace = next;
                            cx.notify();
                        }
                        Ok(())
                    })
                    .err()
                    .unwrap_or_default();
                if self.error.is_empty() {
                    self.suggestions = None;
                }
                cx.notify();
                return;
            }
            if let Setting::SavePairFolders = change {
                let excluded = self.fields[15].read(cx).value().trim().to_owned();
                self.error = desk
                    .update(cx, |s, cx| -> vault::Result<()> {
                        if s.pairing.is_some() {
                            return Err("Сначала закройте синхронизацию".into());
                        }
                        let mut next = s.workspace.clone();
                        next.pair_selection.excluded = excluded;
                        if next != s.workspace {
                            s.v.save_workspace(&s.workspace, &next)?;
                            s.workspace = next;
                            cx.notify();
                        }
                        Ok(())
                    })
                    .err()
                    .unwrap_or_default();
                cx.notify();
                return;
            }
            if let Setting::SaveWeb = change {
                let folder = self.fields[12]
                    .read(cx)
                    .value()
                    .trim()
                    .trim_end_matches('/')
                    .to_owned();
                let domains = self.fields[13].read(cx).value().trim().to_owned();
                self.error = desk
                    .update(cx, |s, cx| -> vault::Result<()> {
                        s.v.check_web_folder(&folder)?;
                        let filter = vault::web::Filter::parse(&domains)?;
                        let mut next = s.workspace.clone();
                        next.web_folder = folder;
                        next.web_domains = domains;
                        if next != s.workspace {
                            s.v.save_workspace(&s.workspace, &next)?;
                            s.workspace = next;
                            s.web.update_filter(filter);
                            cx.notify();
                        }
                        Ok(())
                    })
                    .err()
                    .unwrap_or_default();
                if self.error.is_empty() {
                    self.suggestions = None;
                }
                cx.notify();
                return;
            }
            if let Setting::Exclusions = change {
                let raw = self.fields[11].read(cx).value().to_string();
                self.error = desk
                    .update(cx, |s, cx| s.apply_exclusions(raw, cx))
                    .err()
                    .unwrap_or_default();
                cx.notify();
                return;
            }
            if let Setting::SaveJournal(page) = change {
                let current = desk.read(cx);
                if !Arc::ptr_eq(&self.vault_session, &current.vault_session) {
                    self.error = "Хранилище сменилось. Откройте настройки заново".into();
                    cx.notify();
                    return;
                }
                let values = journal_fields(&current.workspace.journal);
                if journal_range(page).any(|i| self.fields[i].read(cx).is_composing()) {
                    return;
                }
                if journal_range(page).any(|i| self.journal_base[i] != values[i]) {
                    self.error =
                        "Пути изменились. Выберите значение для каждого изменённого поля".into();
                    cx.notify();
                    return;
                }
                let journal = self.edited(&current.workspace.journal, page, cx);
                self.error = desk
                    .update(cx, |s, cx| {
                        match page {
                            12 => {
                                if !journal.composer_template.is_empty() {
                                    s.v.read(&journal.composer_template)?;
                                }
                            }
                            9 => s.v.validate_unique(&journal)?,
                            10 => {
                                journal.exclusion_count()?;
                            }
                            _ => s.v.validate_journal(&journal)?,
                        }
                        let mut next = s.workspace.clone();
                        next.journal = journal;
                        s.v.save_workspace(&s.workspace, &next)?;
                        s.workspace = next;
                        cx.notify();
                        Ok::<_, String>(())
                    })
                    .err()
                    .unwrap_or_default();
                if self.error.is_empty() {
                    let values = journal_fields(&desk.read(cx).workspace.journal);
                    for i in journal_range(page) {
                        self.journal_base[i] = values[i].to_owned();
                    }
                }
                cx.notify();
                return;
            }
            // Focus, input method and text layout belong to the editor window.
            self.error = self
                .owner
                .update(cx, |_, editor, cx| {
                    desk.update(cx, |s, cx| s.change_setting(change, editor, cx))
                })
                .unwrap_or_else(|_| Err("Окно редактора закрыто".into()))
                .err()
                .unwrap_or_default();
            cx.notify()
        }
    }
    fn button(
        &self,
        id: usize,
        label: String,
        action: Setting,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let colors = self
            .desk
            .upgrade()
            .map(|d| accent::palette(&d.read(cx).appearance))
            .unwrap_or(accent::PALETTES[0]);
        div()
            .id(id)
            .tab_index(0)
            .role(Role::Button)
            .aria_label(match action {
                Setting::RibbonItem(ribbon::Edit::Step(id, down)) => {
                    let title = hotkeys::COMMANDS
                        .iter()
                        .find(|c| c.id == id)
                        .map_or(id, |c| c.title);
                    format!(
                        "{} · {title}",
                        if down {
                            "Переместить ниже"
                        } else {
                            "Переместить выше"
                        }
                    )
                }
                Setting::RibbonItem(ribbon::Edit::Show(id, _)) => {
                    let title = hotkeys::COMMANDS
                        .iter()
                        .find(|c| c.id == id)
                        .map_or(id, |c| c.title);
                    format!("{label} · {title}")
                }
                Setting::PaletteAction(_,ref title,_) => title.clone(),
                Setting::SetIndent(n) => format!("Ширина табуляции · {label} · установить {n}"),
                Setting::CursorMargin(Some(n)) => format!("Строки вокруг курсора · {label} · установить {n}"),
                Setting::CursorMargin(None) => format!("Строки вокруг курсора · {label} · сбросить"),
                Setting::TextWidth(delta) => match delta.cmp(&0) {
                    std::cmp::Ordering::Less => "Уменьшить ширину текста".to_owned(),
                    std::cmp::Ordering::Greater => "Увеличить ширину текста".to_owned(),
                    std::cmp::Ordering::Equal => format!("Ширина текста {label} · сбросить"),
                },
                _ => label.clone(),
            })
            .focus_visible(move |d| d.bg(rgb(colors.hover)).underline())
            .flex_none()
            .px_3()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .bg(rgb(colors.button))
            .text_color(rgb(0xffffff))
            .hover(move |s| s.bg(rgb(colors.hover)))
            .child(label)
            .on_click(cx.listener(move |s, _, _, cx| s.apply(action.clone(), cx)))
    }
}
#[cfg(test)]
thread_local! {
    pub(super) static GENERAL_ROWS: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}
impl Render for Preferences {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use Setting::*;
        let Some(d) = self.desk.upgrade() else {
            return div();
        };
        let desk = d.read(cx);
        if let Some(hotkeys::Binding::Layout(name)) = &self.capture
            && (!desk.workspace.workspaces || !desk.layouts.named.contains_key(name))
        {
            self.capture = None;
        }
        let a = &desk.appearance;
        let p = &desk.workspace;
        let light = a.light;
        let panel = rgb(if light { 0xf0eef5 } else { 0x22212a });
        let bg = rgb(if light { 0xffffff } else { 0x19181f });
        let fg = rgb(if light { 0x292634 } else { 0xeeeaf6 });
        let muted = rgb(if light { 0x675f75 } else { 0xb4aebe });
        let selected = desk.selected();
        let colors = accent::palette(a);
        let focus_color = desk.accent();
        let compact = window.viewport_size().width < px(700.);
        let mut nav = div()
            .flex_none()
            .w(px(if compact { 180. } else { 227. }))
            .id("prefs-nav")
            .track_scroll(&self.nav_scroll)
            .overflow_y_scroll()
            .h_full()
            .p_3()
            .bg(panel)
            .child(
                div()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, _, cx| {
                            s.capture = None;
                            s.error.clear();
                            cx.notify()
                        }),
                    )
                    .child(Input::new(&self.query)),
            )
            .child(
                div()
                    .mt_4()
                    .mb_2()
                    .px_2()
                    .text_xs()
                    .text_color(muted)
                    .child("НАСТРОЙКИ"),
            );
        let q = self.query.read(cx).value().trim().to_lowercase();
        if q != self.last_query {
            self.chord_filter = None;
            self.capture = None;
            self.transfer = None;
            self.body_scroll.set_offset(Point::default());
            self.last_query.clone_from(&q);
        }
        let normalized = q.replace('ё', "е");
        for (i, title) in PAGES.iter().enumerate() {
            let item = div();
            #[cfg(all(test, windows))]
            let item = item.when(i == 6, |d| {
                d.on_children_prepainted(|children, _, _| {
                    super::smoke::module_clicks::nav(children[0].center());
                })
            });
            nav = nav.child(
                item.id(i)
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(i == self.page && q.is_empty(), |r| {
                        r.bg(selected)
                            .track_focus(&self.page_focus)
                            .focus_visible(move |d| d.text_color(focus_color).underline())
                    })
                    .hover(move |r| r.bg(selected))
                    .child(*title)
                    .on_click(cx.listener(move |s, _, w, cx| s.select_page(i, w, cx))),
            )
        }
        let vault = desk.v.name();
        let mut body = div()
            .id(("prefs", self.page))
            .track_scroll(&self.body_scroll)
            .min_w_0()
            .flex_1()
            .whitespace_normal()
            .h_full()
            .overflow_y_scroll()
            .map(|d| if compact { d.p_3() } else { d.p_6() })
            .child(div().text_xl().mb_2().child(if q.is_empty() {
                PAGES[self.page]
            } else {
                "Результаты поиска"
            }))
            .child(
                div().text_xs().text_color(muted).mb_3().child(
                    vault
                        .clone()
                        .unwrap_or_else(|| "Хранилище не открыто".into()),
                ),
            );
        #[cfg(all(test, windows))]
        super::smoke::module_clicks::observe_scroll(self.body_scroll.clone());
        if !self.error.is_empty() && self.capture.is_none() {
            body = body.child(div().text_color(rgb(0xdf647b)).child(self.error.clone()))
        }
        let on = |b| if b { "Вкл." } else { "Выкл." };
        let mut rows = vec![
            (
                0,
                "CheKakObs",
                format!("Версия {} · MIT · Rust + GPUI", env!("CARGO_PKG_VERSION")),
                "CheKakStore ↗".to_owned(),
                Some(Store),
            ),
            (0,"MCP · Только чтение","Скопировать JSON для доверенного клиента. Он получит доступ к заметкам выбранной папки при запуске сервера.".into(),"Выбрать папку…".into(),Some(Mcp)),
            (
                1,
                "Тема",
                "Для всех хранилищ".into(),
                if light {
                    "Светлая"
                } else {
                    "Тёмная"
                }
                .into(),
                Some(Theme),
            ),
            (
                1,
                "Размер текста",
                "Заметки в режимах правки и чтения".into(),
                format!("{} px", a.font),
                Some(Font(1)),
            ),
            (
                1,
                "Шрифт заметки",
                "Для всех хранилищ".into(),
                crate::fonts::label(a.mono).into(),
                Some(Mono),
            ),
            (
                2,
                "Лента",
                "Показывать панель действий слева".into(),
                on(a.ribbon).into(),
                Some(Ribbon),
            ),
            (
                2,
                "Строка состояния",
                "Режим и статистика заметки".into(),
                on(a.status).into(),
                Some(Status),
            ),
        ];
        if vault.is_some() {
            rows.extend([
                (
                    2,
                    "Заголовок вкладки",
                    "Путь к заметке и переход к папкам в дереве файлов".into(),
                    on(p.header).into(),
                    Some(Header),
                ),
                (
                    2,
                    "Заголовок в заметке",
                    "Показывать имя файла над текстом. Нажмите на заголовок, чтобы изменить имя.".into(),
                    on(p.show_title()).into(),
                    Some(InlineTitle),
                ),
                (
                    3,
                    "Читаемая ширина",
                    "Ограничивать ширину текста".into(),
                    on(p.readable).into(),
                    Some(Readable),
                ),
                (
                    3,
                    "Ширина текста",
                    "От 440 до 1440 пикселей. Нажмите на значение, чтобы вернуть 760. Изменение включает читаемую ширину.".into(),
                    format!("{} px",p.readable_width()),
                    Some(TextWidth(0)),
                ),
                (
                    3,
                    "Режим правки",
                    "Live Preview скрывает маркеры вне активных строк".into(),
                    if p.live {
                        "Live Preview"
                    } else {
                        "Исходник"
                    }
                    .into(),
                    Some(Live),
                ),
                (
                    3,
                    "Перенос строк",
                    "Переносить длинные строки по ширине окна".into(),
                    on(p.wrap).into(),
                    Some(Wrap),
                ),
                (
                    3,
                    "Строгие переносы строк",
                    "В режиме чтения объединять строки одного абзаца. Для явного переноса оставьте два пробела или обратную косую черту в конце строки.".into(),
                    on(p.strict_line_breaks).into(),
                    Some(StrictLineBreaks),
                ),
                (
                    3,
                    "Синхронная прокрутка",
                    "Прокручивать вместе видимые представления одной заметки в группах, связанных вкладках и отдельных окнах.".into(),
                    on(p.sync_scroll).into(),
                    Some(ScrollTogether),
                ),
                (
                    3,
                    "Номера строк",
                    "Показывать номера в редакторе".into(),
                    on(p.numbers).into(),
                    Some(Numbers),
                ),
                (
                    3,
                    "Показывать направляющие отступов",
                    "Вертикальные линии помогают различать уровни вложенности.".into(),
                    on(p.show_indent_guides()).into(),
                    Some(IndentGuides),
                ),
                (
                    3,
                    "Показывать пробелы и табуляцию",
                    "Отмечать пробелы точками, а табуляцию стрелками.".into(),
                    on(p.show_whitespace).into(),
                    Some(Whitespace),
                ),
                (
                    3,
                    "Строки вокруг курсора",
                    "Запас строк при прокрутке за курсором. Нажмите на значение для возврата к автоматическому отступу.".into(),
                    p.cursor_margin.map_or_else(||"Авто".into(), |n|n.to_string()),
                    Some(CursorMargin(None)),
                ),
                (
                    3,
                    "Прокрутка за последнюю строку",
                    "Оставлять свободное место под концом заметки в редакторе.".into(),
                    on(p.allow_scroll_past_end()).into(),
                    Some(ScrollPastEnd),
                ),
                (
                    3,
                    "Автозакрытие скобок и кавычек",
                    "При вводе открывающего символа добавлять закрывающий рядом с курсором.".into(),
                    on(p.auto_close).into(),
                    Some(AutoClose),
                ),
                (
                    3,
                    "Обрамлять выделенный текст",
                    "При вводе скобки, кавычки или обратного апострофа сохранять выделение внутри пары символов.".into(),
                    on(p.auto_surround).into(),
                    Some(AutoSurround),
                ),
                (
                    3,
                    "Ширина табуляции",
                    "От 1 до 8 пробелов. Нажмите на значение, чтобы вернуть 4.".into(),
                    p.indent.to_string(),
                    Some(SetIndent(4)),
                ),
                (
                    3,
                    "Символ табуляции",
                    "Использовать табуляцию вместо пробелов".into(),
                    on(p.hard_tabs).into(),
                    Some(Hard),
                ),
                (
                    13,
                    "Срок хранения версий",
                    "Для этого хранилища. Очистка запускается вручную из истории заметки. Последний снимок и черновики сохраняются.".into(),
                    p.retention.label().into(),
                    Some(Retention),
                ),
                (
                    4,
                    "Формат новых ссылок",
                    "Как указывать путь при вставке ссылки".into(),
                    p.links.path.label().into(),
                    Some(LinkPath),
                ),
                (
                    4,
                    "Использовать вики-ссылки",
                    "Если выключено, вставлять ссылки Markdown".into(),
                    on(!p.links.markdown).into(),
                    Some(Wikilinks),
                ),
                (
                    4,
                    "Обновлять внутренние ссылки",
                    "При переименовании и переносе Markdown".into(),
                    if desk.v.auto_links().unwrap_or(false) {
                        "Всегда"
                    } else {
                        "Спрашивать"
                    }
                    .into(),
                    Some(Links),
                ),
                (
                    4,
                    "Удаление файлов",
                    "Подтверждение и локальная корзина".into(),
                    String::new(),
                    None,
                ),
                (
                    6,
                    "Случайная заметка",
                    "Открывать заметку наугад".into(),
                    on(p.journal.random).into(),
                    Some(RandomNote),
                ),
                (
                    6,
                    "Уникальная заметка",
                    "Создавать заметку с отметкой времени".into(),
                    on(p.journal.unique).into(),
                    Some(UniqueNote),
                ),
                (
                    6,
                    "Ежедневные заметки",
                    "Открывать заметку за день".into(),
                    on(p.journal.daily).into(),
                    Some(Daily),
                ),
                (
                    6,
                    "Шаблоны",
                    "Вставлять шаблоны, дату и время".into(),
                    on(p.journal.templates).into(),
                    Some(Templates),
                ),
                (
                    6,
                    "Свойства",
                    "Показать свойства заметки справа".into(),
                    on(p.properties).into(),
                    Some(Properties),
                ),
                (
                    6,
                    "Теги",
                    "Дерево тегов и поиск по заметкам".into(),
                    on(p.tags).into(),
                    Some(Tags),
                ),
                (
                    6,
                    "Палитра команд",
                    "Поиск доступных команд и сочетаний клавиш".into(),
                    on(p.palette).into(),
                    Some(Palette),
                ),
                (
                    6,
                    "Диктофон",
                    "Записывать звук и добавлять WAV в активную заметку".into(),
                    on(p.recorder).into(),
                    Some(Recorder),
                ),
                (
                    6,
                    "Публикация",
                    "Собирать локальный сайт без отправки в сеть".into(),
                    on(p.publish).into(),
                    Some(Publish),
                ),
                (
                    6,
                    "Синхронизация",
                    "Сравнивать заметки и выбранные вложения в двух локальных папках".into(),
                    on(p.pairing).into(),
                    Some(Pair),
                ),
                (
                    6,
                    "Веб-просмотр",
                    "Открывать веб-ссылки во вкладках".into(),
                    on(p.web).into(),
                    Some(Web),
                ),
                (
                    6,
                    "Слайды",
                    "Показывать заметку как презентацию".into(),
                    on(p.slides).into(),
                    Some(Slides),
                ),
                (
                    6,
                    "Компоновщик заметок",
                    "Извлекать выделение и объединять файлы".into(),
                    on(p.composer).into(),
                    Some(Composer),
                ),
                (
                    6,
                    "После извлечения",
                    "Что оставить вместо выделенного текста".into(),
                    match p.extract_replacement {
                        vault::Replacement::Link => "Ссылка",
                        vault::Replacement::Embed => "Встраивание",
                        vault::Replacement::Empty => "Ничего",
                    }
                    .into(),
                    Some(ExtractReplacement),
                ),
                (
                    6,
                    "Слэш-команды",
                    "Введите / в начале строки или после пробела".into(),
                    on(p.slash).into(),
                    Some(Slash),
                ),
                (
                    6,
                    "Предпросмотр страницы",
                    "Показывать заметку при наведении на ссылку".into(),
                    on(p.page_preview).into(),
                    Some(PagePreview),
                ),
                (
                    6,
                    "Предпросмотр только с Ctrl",
                    "В редакторе Ctrl нужен всегда".into(),
                    on(p.preview_ctrl).into(),
                    Some(PreviewCtrl),
                ),
                (
                    6,
                    "Сноски",
                    "Список сносок активной заметки".into(),
                    on(p.footnotes).into(),
                    Some(Footnotes),
                ),
                (
                    6,
                    "Структура",
                    "Дерево заголовков текущей заметки".into(),
                    on(p.outline).into(),
                    Some(Outline),
                ),
                (
                    6,
                    "Восстановление файлов",
                    "Сохранять предыдущие версии заметок. При отключении старые снимки остаются, черновики и корзина работают.".into(),
                    on(p.recovery_enabled).into(),
                    Some(Recovery),
                ),
                (
                    6,
                    "Файловый менеджер",
                    "Дерево заметок, папок и вложений".into(),
                    on(p.files_enabled).into(),
                    Some(FilesView),
                ),
                (
                    6,
                    "Поиск",
                    "Поиск по хранилищу и блоки query".into(),
                    on(p.search_enabled).into(),
                    Some(VaultSearch),
                ),
                (
                    6,
                    "Исходящие ссылки",
                    "Ссылки из текущей заметки".into(),
                    on(p.outgoing).into(),
                    Some(OutgoingLinks),
                ),
                (
                    6,
                    "Обратные ссылки",
                    "Ссылки на заметку и упоминания без ссылки".into(),
                    on(p.backlinks).into(),
                    Some(BackLinks),
                ),
                (
                    6,
                    "Быстрый переход",
                    "Открывать заметки по имени, пути или псевдониму".into(),
                    on(p.quick_switcher).into(),
                    Some(QuickSwitcher),
                ),
                (
                    6,
                    "Только существующие файлы",
                    "Отключить создание заметок через Shift+Enter в быстром переходе".into(),
                    on(p.quick_existing_only).into(),
                    Some(QuickExistingOnly),
                ),
                (
                    6,
                    "Показывать вложения",
                    "Включать PDF, изображения, аудио и видео в быстрый переход и его недавние файлы".into(),
                    on(p.quick_attachments).into(),
                    Some(QuickAttachments),
                ),
                (
                    6,
                    "Рабочие пространства",
                    "Сохранять и открывать именованные раскладки".into(),
                    on(p.workspaces).into(),
                    Some(Workspaces),
                ),
                (
                    6,
                    "Граф",
                    "Показывать связи хранилища или текущей заметки".into(),
                    on(p.graph).into(),
                    Some(GraphView),
                ),
                (
                    6,
                    "Закладки",
                    "Файлы, папки, разделы, блоки и поисковые запросы".into(),
                    on(p.bookmarks_enabled).into(),
                    Some(Bookmarks),
                ),
                (
                    6,
                    "Базы (Bases)",
                    "Таблицы и фильтры из файлов .base".into(),
                    on(p.bases).into(),
                    Some(Bases),
                ),
                (
                    6,
                    "Холст (Canvas)",
                    "Просмотр карточек и связей в файлах .canvas".into(),
                    on(p.canvas).into(),
                    Some(Canvas),
                ),
                (
                    6,
                    "Счётчик слов",
                    "Слова и символы в строке состояния".into(),
                    on(p.words).into(),
                    Some(Words),
                ),
                (3,"Обратные ссылки в документе","Показывать ссылки и упоминания под заметками при открытии. Требуется модуль «Обратные ссылки».".into(),on(p.document_backlinks).into(),Some(DocumentBacklinks)),
            ]);
        }
        if vault.is_some() {
            rows.push((
                2,
                "Кнопки ленты",
                "Порядок и видимость для этого хранилища. Кнопки можно перетаскивать на самой ленте.".into(),
                "Сбросить".into(),
                Some(RibbonItem(ribbon::Edit::Reset)),
            ));
            for (position, item) in ribbon::items(p).into_iter().enumerate() {
                let cmd = item.command;
                let visible = !p.ribbon_hidden.contains(cmd.id);
                let state = if !desk.enabled(&cmd.action()) {
                    "Команда сейчас недоступна"
                } else if !a.ribbon {
                    "Лента отключена"
                } else if visible {
                    "Показано"
                } else {
                    "Скрыто"
                };
                rows.push((
                    2,
                    cmd.title,
                    format!("Лента · {} · {state}", position + 1),
                    if visible {
                        "Скрыть"
                    } else {
                        "Вернуть"
                    }
                    .into(),
                    Some(RibbonItem(ribbon::Edit::Show(cmd.id, !visible))),
                ));
            }
        }
        rows.push((
            1,
            "Цвет акцента",
            format!("Для всех хранилищ · {}", colors.name),
            colors.name.into(),
            Some(Accent(colors.id)),
        ));
        rows.push((
            15,
            "Манифест Obsidian",
            "Проверить поля manifest.json. Код плагина не загружается.".into(),
            "Проверить…".into(),
            Some(InspectManifest),
        ));
        if vault.is_some() {
            rows.push((
                15,
                "Пакеты команд CheKakObs",
                "Локальный JSON с командами для палитры. После импорта пакет выключен.".into(),
                "Импорт…".into(),
                Some(AddPackage),
            ));
            for item in &p.extensions {
                let package = &item.package;
                let desc = format!(
                    "{} · {} · {} · {}\n{}",
                    package.name,
                    package.version,
                    package.author,
                    package.id,
                    package
                        .commands
                        .iter()
                        .map(|c| format!("{} → {}", c.name, c.action.describe()))
                        .collect::<Vec<_>>()
                        .join("\n")
                );
                let key = item.key();
                rows.push((
                    15,
                    if item.enabled {
                        "Пакет включён"
                    } else {
                        "Пакет выключен"
                    },
                    desc,
                    if item.enabled {
                        "Выключить"
                    } else {
                        "Включить"
                    }
                    .into(),
                    Some(SetPackage(key, false)),
                ));
                rows.push((
                    15,
                    "Удалить пакет",
                    format!("{} · Только из настроек хранилища", package.name),
                    "Удалить…".into(),
                    Some(SetPackage(key, true)),
                ));
            }
        }
        if vault.is_some() {
            use vault::pair::MediaKind::*;
            for (kind, title, desc) in [
                (Image, "Изображения", "JPEG, PNG, GIF, SVG, WebP, AVIF, BMP"),
                (Pdf, "Документы PDF", "PDF"),
                (Audio, "Аудио", "MP3, OGG, WAV, M4A, FLAC"),
                (Video, "Видео", "MP4, WebM, 3GP, OGV, MOV, MKV"),
            ] {
                rows.push((
                    17,
                    title,
                    desc.into(),
                    on(!p.pair_selection.disabled.contains(&kind)).into(),
                    Some(PairMedia(kind)),
                ));
            }
        }
        let check = |task| (!self.updates.busy).then_some(UpdateTask(task));
        rows.push((
            16,
            "Стабильные выпуски",
            format!(
                "Версия {} · {}. Проверка вручную через GitHub. Файлы хранилища не отправляются.",
                crate::updates::CURRENT,
                crate::updates::TARGET
            ),
            "Проверить".into(),
            check(updates::Task::Check(false)),
        ));
        rows.push((
            16,
            "Предварительные выпуски",
            "Включить альфа- и бета-версии в эту проверку.".into(),
            "Проверить все".into(),
            check(updates::Task::Check(true)),
        ));
        let status = if self.updates.message.is_empty() {
            "Приложение не загружает и не устанавливает обновления автоматически.".to_owned()
        } else {
            self.updates.message.clone()
        };
        rows.push((
            16,
            "Выпуски на GitHub",
            status,
            "Открыть ↗".into(),
            check(updates::Task::Visit),
        ));
        if let Some(report) = &self.updates.report
            && let Some(release) = &report.latest
        {
            if let Some(platform) = &report.fallback {
                let channel = if platform.preview {
                    "предварительный"
                } else {
                    "стабильный"
                };
                rows.push((
                    16,
                    "Обновление для этой платформы",
                    format!("{} · {channel} · {}", platform.tag, crate::updates::TARGET),
                    "Открыть выпуск ↗".into(),
                    check(updates::Task::VisitPlatform),
                ));
            }
            if let Some(asset) = report.platform_update().and_then(|r| r.recommended()) {
                rows.push((
                    16,
                    "Пакет для этой сборки",
                    format!("{} · {:.1} МиБ", asset.name, asset.size as f64 / 1048576.0),
                    "Копировать имя".into(),
                    check(updates::Task::CopyName),
                ));
            }
            let files = report
                .fallback
                .iter()
                .chain(&report.latest)
                .flat_map(|r| {
                    r.assets
                        .iter()
                        .map(move |a| format!("{} · {} · {}", r.tag, a.platform_label(), a.name))
                })
                .collect::<Vec<_>>()
                .join("\n");
            let info = if files.is_empty() {
                format!("{} · Нет установочных файлов с SHA-256.", release.tag)
            } else {
                format!(
                    "Выберите скачанный файл с исходным именем. Сравнение с GitHub не подтверждает подпись издателя.\n{files}"
                )
            };
            rows.push((
                16,
                "Проверка SHA-256",
                info,
                "Выбрать файл…".into(),
                if files.is_empty() {
                    None
                } else {
                    check(updates::Task::Verify)
                },
            ));
        }
        let heading_count = 2 + usize::from(!self.error.is_empty() && self.capture.is_none());
        for (_, index) in &mut self.row_focus {
            *index = None;
        }
        self.row_focus
            .resize_with(rows.len(), || (cx.focus_handle(), None));
        let mut total = 0;
        for (i, (page, title, desc, value, action)) in rows.into_iter().enumerate() {
            if if q.is_empty() {
                self.page != page
            } else {
                !format!("{} {title} {desc} {value}", PAGES[page])
                    .to_lowercase()
                    .replace('ё', "е")
                    .contains(&normalized)
            } {
                continue;
            }
            self.row_focus[i].1 = Some(heading_count + total);
            total += 1;
            let mut row = div()
                .track_focus(&self.row_focus[i].0)
                .flex()
                .w_full()
                .map(|r| {
                    if compact {
                        r.flex_col()
                    } else {
                        r.items_center()
                    }
                })
                .gap_2()
                .py_3()
                .border_b_1()
                .border_color(selected)
                .child(
                    div()
                        .min_w_0()
                        .when(!compact, |d| d.flex_1())
                        .child(title)
                        .child(div().text_xs().text_color(muted).child(desc)),
                );
            if let Some(action) = action {
                let controls = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .justify_end();
                let editor_switch = matches!(action, Readable | Wrap | StrictLineBreaks | ScrollTogether | Numbers | IndentGuides | Whitespace | ScrollPastEnd | AutoClose | AutoSurround | Hard | InlineTitle | Header);
                let controls = if editor_switch || (page == 6 && !matches!(action, ExtractReplacement)) {
                    let checked = value == on(true);
                    let toggle = gpui_component::switch::Switch::new((if editor_switch {"editor-setting"} else {"module"}, i))
                        .accessibility_label(title)
                        .checked(checked)
                        .color(rgb(colors.button))
                        .on_change(cx.listener(move |s, _, _, cx| s.apply(action.clone(), cx)));
                    #[cfg(all(test, windows))]
                    let focus = self.row_focus[i].0.clone();
                    #[cfg(all(test, windows))]
                    let controls = controls.on_children_prepainted(move |children, w, _| {
                        if editor_switch { return; }
                        super::smoke::module_clicks::row(
                            title,
                            children[0],
                            checked,
                            w,
                            focus.clone(),
                        );
                    });
                    controls.child(toggle)
                } else if matches!(action, Accent(_)) {
                    controls
                        .flex_wrap()
                        .children(accent::PALETTES.into_iter().enumerate().map(|(index, p)| {
                            let active = colors.id == p.id;
                            div()
                                .id(("accent", index))
                                .tab_index(0)
                                .role(Role::Button)
                                .aria_label(format!(
                                    "Цвет акцента · {}{}",
                                    p.name,
                                    if active { " · выбран" } else { "" }
                                ))
                                .size(px(26.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .bg(rgb(p.button))
                                .text_color(rgb(0xffffff))
                                .hover(move |d| d.bg(rgb(p.hover)))
                                .focus_visible(move |d| d.border_2().border_color(fg))
                                .when(active, |d| d.child("✓"))
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(p.name).build(w, cx)
                                })
                                .on_click(cx.listener(move |s, _, _, cx| s.apply(Accent(p.id), cx)))
                        }))
                } else if let RibbonItem(ribbon::Edit::Show(id, _)) = action {
                    let edit = |down| RibbonItem(ribbon::Edit::Step(id, down));
                    controls
                        .child(self.button(3000 + i * 2, "↑".into(), edit(false), cx))
                        .child(self.button(3001 + i * 2, "↓".into(), edit(true), cx))
                        .child(self.button(100 + i, value, action, cx))
                } else if matches!(action, SetIndent(_)) {
                    controls
                        .child(self.button(4110, "−".into(), SetIndent(p.indent.saturating_sub(1).max(1)), cx))
                        .child(self.button(4111, value, SetIndent(4), cx))
                        .child(self.button(4112, "+".into(), SetIndent((p.indent+1).min(8)), cx))
                } else if matches!(action, CursorMargin(_)) {
                    let before = p.cursor_margin.map_or(0, |n| n.saturating_sub(1));
                    let after = p.cursor_margin.map_or(1, |n| n.saturating_add(1));
                    controls
                        .child(self.button(4120, "−".into(), CursorMargin(Some(before)), cx))
                        .child(self.button(4121, value, CursorMargin(None), cx))
                        .child(self.button(4122, "+".into(), CursorMargin(Some(after)), cx))
                } else if matches!(action, TextWidth(_)) {
                    controls
                        .child(self.button(4100, "−".into(), TextWidth(-40), cx))
                        .child(self.button(4101, value, TextWidth(0), cx))
                        .child(self.button(4102, "+".into(), TextWidth(40), cx))
                } else if matches!(action, Font(_)) {
                    controls
                        .child(self.button(99, "−".into(), Font(-1), cx))
                        .child(value)
                        .child(self.button(100 + i, "+".into(), action, cx))
                } else {
                    controls.child(self.button(100 + i, value, action, cx))
                };
                row = row.child(controls);
            }
            #[cfg(test)]
            if page == 0 && q.is_empty() {
                row = row.on_children_prepainted(move |children, w, _| {
                    let [label, controls] = children.as_slice() else {
                        panic!("Missing settings controls")
                    };
                    let viewport = w.viewport_size();
                    if compact != (viewport.width < px(700.)) {
                        return;
                    }
                    assert!(
                        controls.right() <= viewport.width && controls.bottom() <= viewport.height,
                        "{title} {controls:?} {viewport:?}"
                    );
                    assert!(controls.size.width > px(95.) && controls.size.height > px(20.));
                    if compact {
                        assert!(label.bottom() <= controls.top());
                    } else {
                        assert!(label.right() <= controls.left());
                    }
                    GENERAL_ROWS.set(GENERAL_ROWS.get() | (1 << (i + if compact { 2 } else { 0 })));
                });
            }
            body = body.child(row)
        }
        let all_commands = if q.is_empty() {
            self.page == 11
        } else {
            "палитра команд закреплённые недавние".contains(&q)
        };
        let mut catalog = if vault.is_some() && (all_commands || !q.is_empty()) {
            desk.palette_settings()
        } else {
            Vec::new()
        };
        let stamp: Arc<str> = if catalog.is_empty() { "".into() } else { desk.palette_token(&catalog).into() };
        if !all_commands {
            catalog.retain(|row| row.matches(&q));
        }
        if !catalog.is_empty() {
            total += 1;
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .py_2()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(format!("Недавние команды · {}", p.recent_commands.len())),
                    )
                    .child(self.button(4000, "Очистить".into(), PaletteAction(stamp.clone(), "Очистить все недавние команды".into(), Box::new(ClearRecent)), cx)),
            );
            body = body.child(
                div()
                    .py_3()
                    .text_color(muted)
                    .child("Закреплённые команды идут первыми в палитре. Раскладки доступны только в палитре, остальные команды также доступны при вводе /."),
            );
            for (i, row) in catalog.into_iter().enumerate() {
                let palette::Row {pin, title, toggle, raise, lower, forget, recent, ..} = row;
                let guarded = |label:&str, action: Setting| PaletteAction(stamp.clone(), format!("{label} · {title}"), Box::new(action));
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .py_2()
                        .border_b_1()
                        .border_color(selected)
                        .child(div().min_w_0().flex_1().child(title.clone()))
                        .when_some(forget, |d, action| {
                            d.child(self.button(100_002 + i * 4, format!("Недавняя №{} ×", recent.unwrap_or_default()+1), guarded("Убрать из недавних команд",action), cx))
                        })
                        .when_some(raise, |d, action| {
                            d.child(self.button(100_000 + i * 4, "↑".into(), guarded("Переместить выше",action), cx))
                        })
                        .when_some(lower, |d, action| {
                            d.child(self.button(100_003 + i * 4, "↓".into(), guarded("Переместить ниже",action), cx))
                        })
                        .child(
                            self.button(
                                100_001 + i * 4,
                                if pin.is_some() {
                                    "Открепить"
                                } else {
                                    "Закрепить"
                                }
                                .into(),
                                guarded(if pin.is_some() {"Открепить"} else {"Закрепить"}, toggle),
                                cx,
                            ),
                        ),
                );
            }
        }
        if vault.is_some()
            && (if q.is_empty() {
                self.page == 4
            } else {
                "файлы и ссылки исключения поиск граф быстрый переход регулярные выражения"
                    .contains(&q)
            })
        {
            total += 1;
            let changed =
                self.fields[11].read(cx).value().as_ref() != desk.workspace.search.excluded;
            body=body.child(div().flex().flex_col().gap_2().py_3()
                .child("Исключённые файлы и папки")
                .child(div().text_xs().text_color(muted).child("Скрыть в поиске и графе, понизить в быстром переходе. Разделитель — точка с запятой. Пример — Архив; Личное/План.md; /черновик[0-9]+/"))
                .child(Input::new(&self.fields[11]))
                .child(self.button(985,if changed{"Сохранить исключения"}else{"Сохранено"}.into(),Setting::Exclusions,cx)));
        }
        if vault.is_some()
            && (if q.is_empty() {
                self.page == 13
            } else {
                "восстановление файлов снимки история версий черновики корзина поиск копия"
                    .contains(&q)
            })
        {
            total += 1;
            body = body.child(self.recovery_view(desk, muted, cx));
        }
        if vault.is_some()
            && (if q.is_empty() {
                self.page == 14
            } else {
                "веб-просмотр веб-страницы фильтры блокировка домены папка копии markdown web viewer правила сайтов вырезки шаблоны clipper".contains(&q)
            })
        {
            total += 1;
            body = body.child(self.web_form(desk, muted, cx));
        }
        if vault.is_some()
            && (if q.is_empty() {
                self.page == 17
            } else {
                "синхронизация исключить папки вложения sync".contains(&q)
            })
        {
            total += 1;
            let changed = self.fields[15].read(cx).value().trim() != p.pair_selection.excluded;
            body=body.child(div().flex().flex_col().gap_2().pb_4()
                .child("Исключённые папки")
                .child(div().text_sm().text_color(muted).child("Укажите пути от корня через |, например Личное | Проекты/Архив. Исключения действуют в обе стороны вместе с правилами второй папки. Для сравнения разрешённых типов включите «Вложения» в окне синхронизации."))
                .child(Input::new(&self.fields[15]))
                .child(self.button(987,if changed{"Сохранить исключения"}else{"Сохранено"}.into(),Setting::SavePairFolders,cx)));
        }
        for (index, title, keywords, help, current) in [
            (18, "Папка новых заметок", "папка новых заметок создание new note folder",
             "Укажите / для корня, ./ для папки активного документа или выберите существующую папку. Без активного документа ./ означает корень. Явный путь имеет приоритет.", p.new_note_folder.as_str()),
            (17, "Папка новых вложений", "папка новых вложений изображений картинки диктофон записи attachment folder",
             "Для картинок из буфера и записей диктофона. Укажите / для корня, ./ для папки заметки или ./Вложения для создания подпапки рядом с заметкой. Можно выбрать существующую папку.", p.attachment_folder.as_str()),
        ] {
            if vault.is_none() || !(if q.is_empty() { self.page == 4 } else { keywords.contains(&q) }) {
                continue;
            }
            total += 1;
            let value = self.fields[index].read(cx).value().trim().replace('\\', "/");
            let path = match value.trim_end_matches('/') {
                "" => "/".to_owned(),
                "." => "./".to_owned(),
                value => value.to_owned(),
            };
            let changed = path != current;
            let form = div().flex().flex_col().gap_2().pb_4()
                .child(title)
                .when(changed, |d| d.child(div().text_sm().text_color(muted)
                    .child(format!("Сейчас используется · {}", current))))
                .child(div().text_sm().text_color(muted)
                    .child(help))
                .child(div().flex().gap_2().items_center()
                    .child(div().flex_1().min_w_0().child(Input::new(&self.fields[index]).aria_label(title)))
                    .child(div().id(("destination-folder", index)).px_2().py_1().rounded_md().cursor_pointer().bg(desk.selected())
                        .child(if self.suggestions == Some(index) {"Скрыть"} else {"Выбрать"})
                        .on_click(cx.listener(move |s,_,_,cx| {
                            s.suggestions=if s.suggestions==Some(index){None}else{Some(index)};
                            cx.notify();
                        }))));
            body = body.child(self.path_choices(form, index, desk, cx).child(
                self.button(972 + index, if changed { "Сохранить папку" } else { "Сохранено" }.into(),
                    Setting::SetDestination(if index == 17 { vault::Destination::Attachment } else { vault::Destination::Note }, path), cx),
            ));
        }
        if vault.is_some()
            && (if q.is_empty() {
                self.page == 6
            } else {
                "холст холсты canvas папка новых холстов".contains(&q)
            })
        {
            total += 1;
            let changed = self.fields[16]
                .read(cx)
                .value()
                .trim()
                .replace('\\', "/")
                .trim_end_matches('/')
                != p.canvas_folder;
            let form = div().flex().flex_col().gap_2().pb_4()
                .child("Папка новых холстов")
                .child(div().text_sm().text_color(muted).child("Очистите поле для создания в корне. Путь из палитры и выбор папки в проводнике имеют приоритет."))
                .child(div().flex().gap_2().items_center()
                    .child(div().flex_1().min_w_0().child(Input::new(&self.fields[16])))
                    .child(div().id("canvas-folder").px_2().py_1().rounded_md().cursor_pointer().bg(desk.selected())
                        .child(if self.suggestions == Some(16) {"Скрыть"} else {"Выбрать"})
                        .on_click(cx.listener(|s,_,_,cx| {
                            s.suggestions=if s.suggestions==Some(16){None}else{Some(16)};
                            cx.notify();
                        }))));
            body = body.child(
                self.path_choices(form, 16, desk, cx).child(
                    self.button(
                        988,
                        if changed {
                            "Сохранить папку"
                        } else {
                            "Сохранено"
                        }
                        .into(),
                        Setting::SaveCanvasFolder,
                        cx,
                    ),
                ),
            );
        }
        for (page, keywords) in [
            (7, "формат даты папка шаблон ежедневной заметки"),
            (8, "папка шаблонов формат даты времени"),
            (9, "уникальная папка формат имени шаблон zettelkasten"),
            (10, "исключения пути папки случайная"),
            (12, "шаблон извлечение компоновщик"),
        ] {
            if vault.is_some()
                && if q.is_empty() {
                    self.page == page
                } else {
                    format!("{} {keywords}", PAGES[page])
                        .to_lowercase()
                        .contains(&q)
                }
            {
                total += 1;
                body = body.child(self.journal_form(desk, page, muted, cx));
            }
        }
        if vault.is_some() && (self.page == 5 || !q.is_empty()) {
            let (list, count) = self.shortcuts(&desk.layouts, p, &q, selected, muted, cx);
            total += count;
            body = body.child(list);
        }
        if total == 0 {
            body = body.child(if q.is_empty() && vault.is_some() {
                "Нет команд для этого фильтра"
            } else if q.is_empty() {
                "Откройте хранилище для настройки этого раздела"
            } else {
                "Ничего не найдено"
            })
        }
        div()
            .flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .font_family(crate::fonts::UI)
            .text_sm()
            .child(nav)
            .child(body)
            .track_focus(&self.capture_focus)
            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if s.chord_filter.as_deref() == Some("") && s.capture_focus.is_focused(w) {
                    cx.stop_propagation();
                    w.prevent_default();
                    if !e.is_held {
                        s.error.clear();
                        if e.keystroke.key=="escape" {
                            s.chord_filter=None;
                        } else if let Some(key)=hotkeys::chord(&e.keystroke) {
                            s.chord_filter=Some(key);
                        } else {
                            s.error="Нажмите сочетание с Ctrl или Alt либо F1–F12".into();
                        }
                        cx.notify();
                    }
                    return;
                }
                if let Some(cmd) = s.capture.clone()
                    && s.capture_focus.is_focused(w)
                {
                    cx.stop_propagation();
                    w.prevent_default();
                    if e.is_held {
                        return;
                    }
                    s.transfer = None;
                    if e.keystroke.key == "escape" {
                        s.capture = None;
                        s.error.clear();
                    } else if let Some(key) = hotkeys::chord(&e.keystroke) {
                        s.update_keys(cmd, hotkeys::Change::Add(key), cx);
                    } else {
                        s.error =
                            "Используйте Ctrl или Alt с буквой, цифрой либо клавиши F1–F12".into();
                    }
                    cx.notify();
                    return;
                }
                let key = &e.keystroke;
                if key.key == "f"
                    && (key.modifiers.control || key.modifiers.platform)
                    && !key.modifiers.alt
                    && !key.modifiers.shift
                    && !s.query.read(cx).is_composing()
                {
                    cx.stop_propagation();
                    w.prevent_default();
                    s.nav_scroll.set_offset(Point::default());
                    s.query.update(cx, |q, cx| {
                        q.focus(w, cx);
                        q.select_all(w, cx);
                    });
                    cx.notify();
                    return;
                }
                if s.page_focus.is_focused(w)
                    && !key.modifiers.modified()
                    && matches!(key.key.as_str(), "up" | "down" | "home" | "end")
                {
                    let page = match key.key.as_str() {
                        "up" => s.page.saturating_sub(1),
                        "down" => (s.page + 1).min(PAGES.len() - 1),
                        "home" => 0,
                        "end" => PAGES.len() - 1,
                        _ => return,
                    };
                    cx.stop_propagation();
                    w.prevent_default();
                    s.select_page(page, w, cx);
                    return;
                }
                if e.keystroke.key == "escape"
                    || (e.keystroke.modifiers.control && e.keystroke.key == "w")
                {
                    cx.stop_propagation();
                    w.remove_window()
                }
            }))
    }
}

fn journal_fields(j: &vault::Journal) -> [&str; 11] {
    [
        &j.format,
        &j.folder,
        &j.template,
        &j.library,
        &j.date,
        &j.time,
        &j.unique_format,
        &j.unique_folder,
        &j.unique_template,
        &j.excluded,
        &j.composer_template,
    ]
}

fn journal_range(page: usize) -> std::ops::Range<usize> {
    match page {
        12 => 10..11,
        7 => 0..3,
        8 => 3..6,
        9 => 6..9,
        _ => 9..10,
    }
}

impl Preferences {
    fn edited(&self, old: &vault::Journal, page: usize, cx: &App) -> vault::Journal {
        let mut j = old.clone();
        let value = |i: usize| self.fields[i].read(cx).value().trim().to_string();
        if page == 12 {
            j.composer_template = value(10);
            if !j.composer_template.is_empty()
                && !j.composer_template.to_ascii_lowercase().ends_with(".md")
            {
                j.composer_template.push_str(".md")
            }
        } else if page == 9 {
            j.unique_locale = self.journal_locales[2];
            j.unique_format = value(6);
            j.unique_folder = value(7);
            j.unique_template = value(8);
            if !j.unique_template.is_empty()
                && !j.unique_template.to_ascii_lowercase().ends_with(".md")
            {
                j.unique_template.push_str(".md")
            }
        } else if page == 10 {
            j.excluded = value(9);
        } else if page == 7 {
            j.daily_locale = self.journal_locales[0];
            j.format = value(0);
            j.folder = value(1);
            j.template = value(2);
            if !j.template.is_empty() && !j.template.to_ascii_lowercase().ends_with(".md") {
                j.template.push_str(".md")
            }
        } else {
            j.template_locale = self.journal_locales[1];
            j.library = value(3);
            j.date = value(4);
            j.time = value(5);
        }
        j
    }
    fn path_choices(&self, mut form: Div, i: usize, desk: &Desk, cx: &Context<Self>) -> Div {
        if self.suggestions == Some(i) {
            let query = self.fields[i].read(cx).value();
            let paths = if matches!(i, 17 | 18) {
                let needle = if matches!(query.as_ref(), "/" | "./") { "" } else { query.as_ref() };
                let mut options = vec![
                    ("Корень хранилища".to_owned(), "/".to_owned()),
                    ("Рядом с заметкой".to_owned(), "./".to_owned()),
                ];
                if i == 17 {
                    options.push(("Подпапка «Вложения» рядом с заметкой".to_owned(), "./Вложения".to_owned()));
                }
                options.extend(desk.v.path_suggestions(needle, true).into_iter().map(|p| (p.clone(),p)));
                options
            } else if i == 9 {
                desk.v.random_exclusion_choices(query.as_ref())
            } else {
                desk.v
                    .path_suggestions(query.as_ref(), !matches!(i, 2 | 8 | 10))
                    .into_iter()
                    .map(|p| (p.clone(), p))
                    .collect()
            };
            let mut choices = div()
                .id(("suggestions", i))
                .max_h(px(124.))
                .overflow_y_scroll()
                .rounded_md()
                .bg(desk.panel());
            if paths.is_empty() {
                choices = choices.child(
                    div()
                        .p_2()
                        .child("Нет совпадений. Измените путь в поле выше."),
                )
            }
            let selected = desk.selected();
            for (n, (path, value)) in paths.into_iter().enumerate() {
                let original = query.clone();
                choices = choices.child(
                    div()
                        .id(("suggestion", n))
                        .cursor_pointer()
                        .p_2()
                        .hover(move |d| d.bg(selected))
                        .child(path.clone())
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if s.fields[i].read(cx).is_composing()
                                || s.fields[i].read(cx).value() != original
                            {
                                return;
                            }
                            s.fields[i]
                                .update(cx, |field, cx| field.set_value(value.clone(), w, cx));
                            s.suggestions = None;
                            s.error.clear();
                            cx.notify()
                        })),
                )
            }
            form = form.child(choices)
        }
        form
    }
    fn web_form(&self, desk: &Desk, muted: Rgba, cx: &Context<Self>) -> Div {
        let folder = self.fields[12].read(cx).value();
        let domains = self.fields[13].read(cx).value();
        let changed = folder.trim().trim_end_matches('/') != desk.workspace.web_folder
            || domains.trim() != desk.workspace.web_domains;
        let form=div().pb_4().flex().flex_col().gap_2()
            .child("Папка для копий веб-страниц")
            .child(div().text_xs().text_color(muted).child("Выберите папку хранилища или очистите поле для сохранения в корне. При совпадении имён добавится номер."))
            .child(div().flex().gap_2().items_center()
                .child(div().flex_1().min_w_0().child(Input::new(&self.fields[12])))
                .child(div().id("web-folder").px_2().py_1().rounded_md().cursor_pointer().bg(desk.selected())
                    .child(if self.suggestions==Some(12){"Скрыть"}else{"Выбрать"})
                    .on_click(cx.listener(|s,_,_,cx|{
                        s.suggestions=if s.suggestions==Some(12){None}else{Some(12)};
                        cx.notify();
                    }))));
        let mut form=self.path_choices(form,12,desk,cx)
            .child(div().mt_3().child("Дополнительные домены для блокировки"))
            .child(div().text_xs().text_color(muted).child("Через запятую, например ads.example.org, tracker.example.org. Блокируются ресурсы доменов и их поддоменов. Переход на сам сайт остаётся доступен."))
            .child(Input::new(&self.fields[13]))
            .child(div().text_xs().text_color(muted).child("Встроенный список остаётся включён. Новые правила действуют для следующих запросов. Чтобы применить их к загруженным ресурсам, обновите страницу."))
            .child(self.button(986,if changed{"Сохранить настройки"}else{"Сохранено"}.into(),Setting::SaveWeb,cx));
        form = form.child(div().mt_3().child(format!("Правила веб-вырезок · {}",desk.workspace.clip_rules.len())))
            .child(div().text_xs().text_color(muted).child("В предпросмотре вырезки можно запомнить папку и шаблон для точного адреса сайта. Протокол, поддомен и нестандартный порт учитываются отдельно."));
        for (i, (site, rule)) in desk.workspace.clip_rules.iter().enumerate() {
            let key = site.clone();
            let folder = if rule.folder.is_empty() {
                "/"
            } else {
                &rule.folder
            };
            let template = rule.template.as_deref().unwrap_or("Стандартная вырезка");
            let mut info = div().flex_1().min_w_0().child(site.clone()).child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(format!("{folder} · {template}")),
            );
            if let Err(message) = desk
                .v
                .check_indexed_clip_rule(&desk.workspace.journal, rule)
            {
                info = info.child(div().text_xs().child(message));
            }
            form = form.child(
                div().flex().gap_2().items_center().child(info).child(
                    div()
                        .id(("forget-clip-rule", i))
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(desk.selected())
                        .cursor_pointer()
                        .child("Забыть")
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(desk) = s.desk.upgrade() {
                                s.error = desk
                                    .update(cx, |d, cx| -> vault::Result<()> {
                                        let mut next = d.workspace.clone();
                                        if next.clip_rules.remove(&key).is_some() {
                                            d.v.save_workspace(&d.workspace, &next)?;
                                            d.workspace = next;
                                            cx.notify();
                                        }
                                        Ok(())
                                    })
                                    .err()
                                    .unwrap_or_default();
                                cx.notify();
                            }
                        })),
                ),
            );
        }
        form
    }
    fn journal_form(
        &self,
        desk: &Desk,
        page: usize,
        muted: Rgba,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let j = &desk.workspace.journal;
        let edited = self.edited(j, page, cx);
        let mut form=div().pb_4().child(div().text_color(muted).child(if page==12{
            "Шаблон для нового файла. Переменные {{content}}, {{fromTitle}}, {{newTitle}}, {{date:YYYY-MM-DD}}."
        }else if page==9{
            "При совпадении имени используется следующая свободная отметка времени."
        }else if page==10{
            "Выберите файл или папку либо введите пути от корня через |. Чтобы найти следующий путь, добавьте | и часть имени. Исключения действуют только на случайный выбор, включая вложенные папки."
        }else if page==7{
            "Путь относительно хранилища. Подпапки из формата даты создаются при первом открытии."
        }else{
            "Вставляйте {{title}}, {{date}}, {{time}} или укажите формат, например {{date:YYYYMMDD}}."
        }));
        if (7..=9).contains(&page) {
            let slot = page - 7;
            let mut languages = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .mt_3()
                .child(if page == 8 {
                    "Язык дат в шаблонах"
                } else {
                    "Язык даты в имени"
                });
            let bg = desk.selected();
            for (i, (locale, label)) in [
                (vault::DateLocale::Ru, "Русский"),
                (vault::DateLocale::En, "English"),
            ]
            .into_iter()
            .enumerate()
            {
                languages = languages.child(
                    div()
                        .id(("journal-locale", i))
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .when(self.journal_locales[slot] == locale, |d| d.bg(bg))
                        .cursor_pointer()
                        .hover(move |d| d.bg(bg))
                        .child(label)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.journal_locales[slot] = locale;
                            s.error.clear();
                            cx.notify();
                        })),
                );
            }
            form=form.child(languages).child(div().mt_1().text_xs().text_color(muted)
                .child(if page==8 {"D MMMM YYYY · dddd · LL · LT · HH:mm:ss.SSS. Буквальный текст заключайте в [скобки]."}
                else {"D MMMM YYYY · YYYY-DDDD · GGGG-[W]WW-E. Существующие файлы сохранят свои имена."}));
        }
        let labels = [
            ("Формат имени", "YYYY-MM-DD или YYYY/MM/YYYY-MM-DD"),
            ("Папка ежедневных заметок", "Оставьте пустой для корня"),
            (
                "Шаблон новой заметки",
                "Например, Шаблоны/День.md. Можно оставить пустым",
            ),
            ("Папка шаблонов", "Например, Шаблоны. Для корня укажите /"),
            ("Формат даты", "YYYY-MM-DD"),
            ("Формат времени", "HH:mm"),
            (
                "Формат имени уникальной заметки",
                "YYYYMMDDHHmm или YYYYMMDDHHmmss",
            ),
            ("Папка уникальных заметок", "Оставьте пустой для корня"),
            ("Шаблон уникальной заметки", "Например, Шаблоны/Идея.md"),
            (
                "Исключённые файлы и папки",
                "Например, Архив | Черновики/Идея.md",
            ),
            (
                "Шаблон компоновщика",
                "Оставьте пустым для прямого переноса",
            ),
        ];
        let values = journal_fields(j);
        for i in journal_range(page) {
            let (label, hint) = labels[i];
            form = form
                .child(
                    div()
                        .mt_3()
                        .mb_1()
                        .child(label)
                        .child(div().text_xs().text_color(muted).child(hint)),
                )
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .items_center()
                        .child(div().flex_1().min_w_0().child(Input::new(&self.fields[i])))
                        .when(matches!(i, 1..=3 | 7..=10), |d| {
                            d.child(
                                div()
                                    .id(("paths", i))
                                    .px_2()
                                    .py_1()
                                    .cursor_pointer()
                                    .rounded_md()
                                    .bg(desk.selected())
                                    .child(if self.suggestions == Some(i) {
                                        "Скрыть"
                                    } else {
                                        "Выбрать"
                                    })
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.suggestions = if s.suggestions == Some(i) {
                                            None
                                        } else {
                                            Some(i)
                                        };
                                        cx.notify()
                                    })),
                            )
                        }),
                );
            if self.journal_base[i] != values[i] {
                let mut conflict = div()
                    .mt_1()
                    .text_sm()
                    .child(format!("Сейчас в настройках · {}", values[i]));
                let bg = desk.selected();
                let mut actions = div().flex().gap_2().flex_wrap();
                for (use_saved, label) in [
                    (true, "Подставить актуальное"),
                    (false, "Оставить введённое"),
                ] {
                    let value = values[i].to_owned();
                    actions = actions.child(
                        div()
                            .id(("journal-conflict", i * 2 + usize::from(use_saved)))
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .bg(bg)
                            .cursor_pointer()
                            .child(label)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if s.fields[i].read(cx).is_composing() {
                                    return;
                                }
                                if use_saved {
                                    s.fields[i].update(cx, |input, cx| {
                                        input.set_value(value.clone(), w, cx)
                                    });
                                }
                                s.journal_base[i] = value.clone();
                                s.error.clear();
                                s.suggestions = None;
                                cx.notify();
                            })),
                    );
                }
                conflict = conflict.child(actions);
                form = form.child(conflict);
            }
            let presets: &[&'static str] = match i {
                0 => &[
                    "YYYY-MM-DD",
                    "YYYY/MM/YYYY-MM-DD",
                    "D MMMM YYYY",
                    "GGGG-[W]WW-E",
                ],
                4 => &["YYYY-MM-DD", "DD.MM.YYYY", "dddd, D MMMM YYYY", "LL"],
                5 => &["HH:mm", "HH:mm:ss", "h:mm A", "LT"],
                6 => &["YYYYMMDDHHmm", "YYYYMMDD-HHmmss", "YYYY/MM/DD-HHmmss-SSS"],
                _ => &[],
            };
            if !presets.is_empty() {
                let mut row = div().flex().flex_wrap().mt_1().gap_1().text_xs();
                let bg = desk.selected();
                for (idx, &format) in presets.iter().enumerate() {
                    row = row.child(
                        div()
                            .id(("date-format", i * 10 + idx))
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .when(self.fields[i].read(cx).value().as_ref() == format, |d| {
                                d.bg(bg)
                            })
                            .hover(move |d| d.bg(bg))
                            .child(format)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if s.fields[i].read(cx).is_composing() {
                                    return;
                                }
                                s.fields[i].update(cx, |field, cx| {
                                    field.set_value(format, w, cx);
                                    field.focus(w, cx);
                                });
                                s.error.clear();
                                cx.notify();
                            })),
                    );
                }
                form = form.child(row);
            }
            form = self.path_choices(form, i, desk, cx);
        }
        let example = match page {
            12 => "Без {{content}} текст добавляется в конец шаблона".into(),
            9 => edited
                .unique_example()
                .map(|p| format!("Пример · {p}"))
                .unwrap_or_else(|e| e),
            10 => edited
                .exclusion_count()
                .map(|n| format!("Исключений · {n}"))
                .unwrap_or_else(|e| e),
            _ => match edited.examples() {
                Ok([path, date, time]) => {
                    if page == 7 {
                        format!("Сегодня · {path}")
                    } else {
                        format!("Пример · {date}   {time}")
                    }
                }
                Err(e) => e,
            },
        };
        form.child(div().mt_3().child(example)).child(
            div()
                .mt_3()
                .flex()
                .flex_wrap()
                .gap_3()
                .items_center()
                .child(self.button(
                    910 + page,
                    "Сохранить".into(),
                    Setting::SaveJournal(page),
                    cx,
                ))
                .child(div().text_color(muted).child(if &edited == j {
                    "Сохранено"
                } else {
                    "Есть изменения"
                })),
        )
    }
}
