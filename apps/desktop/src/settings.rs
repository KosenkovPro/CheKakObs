use super::*;
use gpui_component::input::TabSize;

pub(super) fn tab_size(p: &vault::Workspace) -> TabSize {
    TabSize {
        tab_size: p.indent as usize,
        hard_tabs: p.hard_tabs,
    }
}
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
#[derive(Clone, Copy)]
pub(super) enum Setting {
    Theme,
    Font(i8),
    Mono,
    Ribbon,
    Status,
    Live,
    Numbers,
    Wrap,
    Retention,
    Indent,
    Hard,
    Readable,
    Header,
    Recovery,
    FilesView,
    VaultSearch,
    OutgoingLinks,
    BackLinks,
    DocumentBacklinks,
    QuickSwitcher,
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
    ClearRecent,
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
    Links,
    LinkPath,
    Wikilinks,
    Store,
    Mcp,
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
        let owner = w.window_handle();
        let journal = self.workspace.journal.clone();
        let excluded = self.workspace.search.excluded.clone();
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
                ]
                .map(|value| {
                    let input = cx.new(|cx| InputState::new(win, cx).default_value(value));
                    cx.observe(&input, |_, _, cx| cx.notify()).detach();
                    input
                });
                Preferences {
                    suggestions: None,
                    fields,
                    desk,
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
    pub(super) fn change_setting(
        &mut self,
        change: Setting,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        use Setting::*;
        let mut a = self.appearance.clone();
        let mut p = self.workspace.clone();
        match change {
            Theme => a.light = !a.light,
            Font(d) => a.font = a.font.saturating_add_signed(d).clamp(10, 32),
            Mono => a.mono = !a.mono,
            Ribbon => a.ribbon = !a.ribbon,
            Status => a.status = !a.status,
            Live => p.live = !p.live,
            Numbers => p.numbers = !p.numbers,
            Wrap => p.wrap = !p.wrap,
            Retention => p.retention = p.retention.next_period(),
            Indent => {
                p.indent = match p.indent {
                    2 => 4,
                    4 => 8,
                    _ => 2,
                }
            }
            Hard => p.hard_tabs = !p.hard_tabs,
            Readable => p.readable = !p.readable,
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
            Workspaces => p.workspaces = !p.workspaces,
            GraphView => p.graph = !p.graph,
            Bases => p.bases = !p.bases,
            Canvas => p.canvas = !p.canvas,
            Words => p.words = !p.words,
            Tags => p.tags = !p.tags,
            Palette => p.palette = !p.palette,
            Recorder if self.audio.busy() => return Err("Сначала завершите запись".into()),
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
            PinCommand(c) => {
                if p.pinned_commands.iter().any(|id| id == c.id) {
                    p.pinned_commands.retain(|id| id != c.id)
                } else {
                    p.pinned_commands.push(c.id.into())
                }
            }
            RaiseCommand(c) => {
                if let Some(i) = p.pinned_commands.iter().position(|id| id == c.id)
                    && i > 0
                {
                    p.pinned_commands.swap(i - 1, i)
                }
            }
            ClearRecent => p.recent_commands.clear(),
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
            Exclusions | SaveJournal(_) => return Err("Проверьте поля настроек".into()),
            LinkPath => p.links.path = p.links.path.next(),
            Wikilinks => p.links.markdown = !p.links.markdown,
            Links => self.v.set_auto_links(!self.v.auto_links()?)?,
            Mcp => {
                if let Some(root) = rfd::FileDialog::new()
                    .set_title("MCP · Выберите папку для чтения и копирования настроек")
                    .pick_folder()
                {
                    let exe = std::env::current_exe()
                        .map_err(|e| e.to_string())?
                        .with_file_name(format!("chekakobs-mcp{}", std::env::consts::EXE_SUFFIX));
                    let config = mcp_config(&exe, &root)?;
                    cx.write_to_clipboard(ClipboardItem::new_string(config));
                    self.status = "Конфигурация MCP скопирована. Запуск выполняет клиент.".into();
                }
            }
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
            self.appearance = a
        }
        if p != self.workspace {
            self.v.save_workspace(&self.workspace, &p)?;
            for t in &self.tabs {
                t.e.update(cx, |e, cx| {
                    if p.numbers != self.workspace.numbers {
                        e.set_line_number(p.numbers, w, cx)
                    }
                    if p.wrap != self.workspace.wrap {
                        e.set_soft_wrap(p.wrap, w, cx)
                    }
                    if p.indent != self.workspace.indent || p.hard_tabs != self.workspace.hard_tabs
                    {
                        e.set_tab_size(tab_size(&p), cx)
                    }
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
            if !p.tags {
                self.tags = None;
            }
            if !p.bookmarks_enabled {
                self.mark_edit = None;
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
            if !p.web {
                self.web = Default::default()
            }
            let removed_files =
                (!p.canvas && self.workspace.canvas) || (!p.bases && self.workspace.bases);
            if p.retention != self.workspace.retention && self.history.is_some() {
                self.load_history(true, cx);
            }
            let panels_changed = p.files_enabled != self.workspace.files_enabled
                || p.search_enabled != self.workspace.search_enabled;
            self.workspace = p;
            if !self.workspace.files_enabled && !self.workspace.search_enabled {
                self.bookmarks = self.workspace.bookmarks_enabled;
            }
            if panels_changed {
                if !self.workspace.files_enabled {
                    self.selection = Default::default();
                    self.tree_cache = None;
                }
                if !self.workspace.search_enabled {
                    let query = self.q.read(cx).value();
                    if !query.is_empty() {
                        self.parked_query = Some(query.to_string());
                    }
                    let focused = self.q.read(cx).focus_handle(cx).is_focused(w);
                    self.search_open = false;
                    self.search_panel = Default::default();
                    self.term.clear();
                    self.offset = 0;
                    self.q.update(cx, |q, cx| q.set_value("", w, cx));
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
fn mcp_config(exe: &std::path::Path, root: &std::path::Path) -> vault::Result<String> {
    if !exe.is_file() {
        return Err("Рядом с приложением не найден chekakobs-mcp".into());
    }
    let path = |p: &std::path::Path| -> vault::Result<String> {
        let s = p.to_str().ok_or("Недоступный путь")?;
        #[cfg(windows)]
        let s = s.strip_prefix(r"\\?\").unwrap_or(s);
        Ok(s.to_owned())
    };
    let root = path(root)?;
    vault::VaultReader::open(std::path::Path::new(&root))?;
    serde_json::to_string_pretty(&serde_json::json!({"mcpServers":{"chekakobs":{"command":path(exe)?,"args":["--vault",root]}}})).map_err(|e|e.to_string())
}
struct Preferences {
    suggestions: Option<usize>,
    fields: [Entity<InputState>; 12],
    desk: WeakEntity<Desk>,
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
    capture: Option<hotkeys::Command>,
    capture_focus: FocusHandle,
    error: String,
}
const PAGES: [&str; 14] = [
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
];
impl Preferences {
    fn update_keys(
        &mut self,
        cmd: hotkeys::Command,
        change: hotkeys::Change,
        cx: &mut Context<Self>,
    ) {
        if let Some(desk) = self.desk.upgrade() {
            match desk.update(cx, |d, cx| d.bind_key(cmd, change, cx)) {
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
                            s.capture = None;
                            s.error.clear();
                            cx.notify()
                        })),
                );
            }
            list = list.child(filters).child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("Нажмите + для назначения. Нажмите на сочетание, чтобы убрать его."),
            );
        }
        for (i, &cmd) in COMMANDS.iter().enumerate() {
            let keys = cmd.keys(p);
            let custom = p.hotkeys.contains_key(cmd.id);
            if q.is_empty() {
                if match self.filter {
                    1 => keys.is_empty(),
                    2 => !custom,
                    3 => !keys.is_empty(),
                    _ => false,
                } {
                    continue;
                }
            } else if !format!("{} {}", PAGES[5], cmd.label(p))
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
                .child(div().min_w_0().flex_1().child(cmd.title));
            if custom {
                line = line.child(
                    div()
                        .id(("key-reset", i))
                        .cursor_pointer()
                        .text_xs()
                        .text_color(muted)
                        .child("Сбросить")
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.capture = None;
                            s.update_keys(cmd, Change::Reset, cx)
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
                    .child(if self.capture == Some(cmd) {
                        "Отмена"
                    } else {
                        "＋"
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.capture = if s.capture == Some(cmd) {
                            None
                        } else {
                            Some(cmd)
                        };
                        s.error.clear();
                        s.capture_focus.focus(w, cx);
                        cx.notify()
                    })),
            );
            row = row.child(line);
            if self.capture == Some(cmd) {
                row = row.child(
                    div()
                        .text_color(muted)
                        .child("Нажмите сочетание клавиш или Esc для отмены"),
                );
                if !self.error.is_empty() {
                    row = row.child(div().text_color(rgb(0xdf647b)).child(self.error.clone()))
                }
            }
            if !keys.is_empty() {
                let mut chips = div().flex().flex_wrap().gap_1().mt_1();
                for (j, key) in keys.into_iter().enumerate() {
                    chips = chips.child(
                        div()
                            .id((cmd.id, j))
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(selected)
                            .cursor_pointer()
                            .child(format!("{key}   ×"))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.capture = None;
                                s.update_keys(cmd, Change::Remove(j), cx)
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
        self.page = page;
        self.suggestions = None;
        self.capture = None;
        self.filter = 0;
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
        if let Some(desk) = self.desk.upgrade() {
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
                let journal = self.edited(&desk.read(cx).workspace.journal, page, cx);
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
        div()
            .id(id)
            .tab_index(0)
            .role(Role::Button)
            .aria_label(label.clone())
            .focus_visible(|d| d.bg(rgb(0x513792)).underline())
            .flex_none()
            .px_3()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .bg(rgb(0x7253b3))
            .text_color(rgb(0xffffff))
            .hover(|s| s.bg(rgb(0x8364c6)))
            .child(label)
            .on_click(cx.listener(move |s, _, _, cx| s.apply(action, cx)))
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
        let a = &desk.appearance;
        let p = &desk.workspace;
        let light = a.light;
        let panel = rgb(if light { 0xf0eef5 } else { 0x22212a });
        let bg = rgb(if light { 0xffffff } else { 0x19181f });
        let fg = rgb(if light { 0x292634 } else { 0xeeeaf6 });
        let muted = rgb(if light { 0x675f75 } else { 0xb4aebe });
        let selected = rgb(if light { 0xe1d7f6 } else { 0x42335d });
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
                            .focus_visible(|d| {
                                d.text_color(rgb(if light { 0x54329c } else { 0xd5c4ff }))
                                    .underline()
                            })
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
                if a.mono { "Consolas" } else { "Segoe UI" }.into(),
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
                    "Путь к текущей заметке".into(),
                    on(p.header).into(),
                    Some(Header),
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
                    "Номера строк",
                    "Показывать номера в редакторе".into(),
                    on(p.numbers).into(),
                    Some(Numbers),
                ),
                (
                    3,
                    "Ширина табуляции",
                    "Количество пробелов".into(),
                    p.indent.to_string(),
                    Some(Indent),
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
                    "Сравнивать и согласовывать две локальные папки Markdown".into(),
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
                let controls = if page == 6 && !matches!(action, ExtractReplacement) {
                    let checked = value == on(true);
                    let toggle = gpui_component::switch::Switch::new(("module", i))
                        .accessibility_label(title)
                        .checked(checked)
                        .color(rgb(0x8061cb))
                        .on_change(cx.listener(move |s, _, _, cx| s.apply(action, cx)));
                    #[cfg(all(test, windows))]
                    let focus = self.row_focus[i].0.clone();
                    #[cfg(all(test, windows))]
                    let controls = controls.on_children_prepainted(move |children, w, _| {
                        super::smoke::module_clicks::row(
                            title,
                            children[0],
                            checked,
                            w,
                            focus.clone(),
                        );
                    });
                    controls.child(toggle)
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
        if vault.is_some()
            && (self.page == 11 && q.is_empty()
                || !q.is_empty() && "палитра команд закреплённые недавние".contains(&q))
        {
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
                    .child(self.button(4000, "Очистить".into(), ClearRecent, cx)),
            );
            let mut catalog = hotkeys::COMMANDS.to_vec();
            let rank = |c: &hotkeys::Command| p.pinned_commands.iter().position(|id| id == c.id);
            catalog.sort_by_key(|c| (rank(c).unwrap_or(usize::MAX), c.title));
            body = body.child(
                div()
                    .py_3()
                    .text_color(muted)
                    .child("Закреплённые команды показываются первыми в палитре и при вводе /"),
            );
            for (i, c) in catalog.into_iter().enumerate() {
                let pin = rank(&c);
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .py_2()
                        .border_b_1()
                        .border_color(selected)
                        .child(div().min_w_0().flex_1().child(c.title))
                        .when(pin.is_some_and(|n| n > 0), |d| {
                            d.child(self.button(4100 + i, "↑".into(), RaiseCommand(c), cx))
                        })
                        .child(
                            self.button(
                                4300 + i,
                                if pin.is_some() {
                                    "Открепить"
                                } else {
                                    "Закрепить"
                                }
                                .into(),
                                PinCommand(c),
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
            let (list, count) = self.shortcuts(p, &q, selected, muted, cx);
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
            .font_family("Segoe UI")
            .text_sm()
            .child(nav)
            .child(body)
            .track_focus(&self.capture_focus)
            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if let Some(cmd) = s.capture
                    && s.capture_focus.is_focused(w)
                {
                    cx.stop_propagation();
                    w.prevent_default();
                    if e.is_held {
                        return;
                    }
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
            j.format = value(0);
            j.folder = value(1);
            j.template = value(2);
            if !j.template.is_empty() && !j.template.to_ascii_lowercase().ends_with(".md") {
                j.template.push_str(".md")
            }
        } else {
            j.library = value(3);
            j.date = value(4);
            j.time = value(5);
        }
        j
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
            "Введите пути относительно хранилища через |. Папки исключаются вместе с вложенными заметками."
        }else if page==7{
            "Путь относительно хранилища. Подпапки из формата даты создаются при первом открытии."
        }else{
            "Вставляйте {{title}}, {{date}}, {{time}} или укажите формат, например {{date:YYYYMMDD}}."
        }));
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
        for i in match page {
            12 => 10..11,
            7 => 0..3,
            8 => 3..6,
            9 => 6..9,
            _ => 9..10,
        } {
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
                        .when(matches!(i, 1..=3 | 7 | 8 | 10), |d| {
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
            if self.suggestions == Some(i) {
                let query = self.fields[i].read(cx).value();
                let paths = desk
                    .v
                    .path_suggestions(query.as_ref(), !matches!(i, 2 | 8 | 10));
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
                for (n, path) in paths.into_iter().enumerate() {
                    choices = choices.child(
                        div()
                            .id(("suggestion", n))
                            .cursor_pointer()
                            .p_2()
                            .hover(move |d| d.bg(selected))
                            .child(path.clone())
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.fields[i]
                                    .update(cx, |field, cx| field.set_value(path.clone(), w, cx));
                                s.suggestions = None;
                                s.error.clear();
                                cx.notify()
                            })),
                    )
                }
                form = form.child(choices)
            }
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

#[cfg(test)]
mod mcp_tests {
    use super::mcp_config;
    #[test]
    fn config_scopes_mcp_to_selected_directory() {
        let lab = tempfile::Builder::new()
            .prefix("CKObs-config-")
            .tempdir()
            .unwrap();
        let dir = lab.path().join("Мои заметки");
        std::fs::create_dir(&dir).unwrap();
        let exe = std::env::current_exe().unwrap();
        let config: serde_json::Value =
            serde_json::from_str(&mcp_config(&exe, &dir).unwrap()).unwrap();
        let entry = &config["mcpServers"]["chekakobs"];
        assert_eq!(entry["args"], serde_json::json!(["--vault", dir]));
        assert!(std::path::Path::new(entry["command"].as_str().unwrap()).is_file());
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0);
        assert!(mcp_config(&lab.path().join("missing"), lab.path()).is_err());
    }
}
