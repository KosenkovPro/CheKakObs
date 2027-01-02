use super::*;
pub(crate) mod appearance_import;
mod bookmark_import;
pub(crate) mod css;
mod dictionary;
pub(crate) mod editor_import;
pub(crate) mod file_modules;
mod font_picker;
mod hotkey_chip;
mod journal_import;
mod palette;
mod ribbon_import;
mod shortcut_import;
mod sidebar_import;
pub(crate) mod type_import;
use journal_import::{date_languages, journal_section};
mod agent;
mod editor;
mod recovery;
pub(crate) mod updates;
pub(crate) use editor::EditorDisplay;

mod scheme;
pub(crate) use scheme::{Scheme, resolve_theme};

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
    Language(vault::UiLanguage),
    Theme,
    SetScheme(Scheme),
    SetColorTheme(String),
    Accent(&'static str),
    CustomAccent(String),
    ImportAppearance(Box<appearance_import::Plan>),
    ImportColors(Box<css::Review>),
    Font(i8),
    SetFont(Option<u8>),
    InterfaceZoom(u16),
    LineHeight(Option<u16>),
    FontWheel,
    PdfAdaptTheme,
    Mono,
    Family(crate::fonts::Family, String),
    FontOrder(Box<font_picker::Order>),
    Ribbon,
    RibbonItem(ribbon::Edit),
    Status,
    MainWindowTitle,
    DefaultView(vault::DefaultView),
    Live,
    ImportEditor(Box<editor_import::Plan>),
    Numbers,
    IndentGuides,
    Whitespace,
    CursorMargin(Option<u8>),
    ScrollPastEnd,
    StrictLineBreaks,
    DocumentProperties(vault::PropertyDisplay),
    AutoClose,
    PairMarkdown,
    ConvertHtml,
    SmartLists,
    Vim,
    Spellcheck,
    SpellingLanguages(vault::SpellingLanguages),
    Dictionary,
    SpellingNotices,
    FoldHeading,
    FoldIndent,
    AutoSurround,
    Wrap,
    ScrollTogether,
    Retention,
    SetIndent(u8),
    SetWidth(Option<u16>),
    SetRetention(vault::Retention),
    AutoRetention(Option<vault::Retention>),
    SnapshotInterval(vault::SnapshotInterval),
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
    ShowOtherFiles,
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
    RecorderInput(u64, crate::recorder::Microphone),
    RecorderFormat(vault::RecordingFormat),
    Web,
    ExtractReplacement,
    PreviewPins,
    CancelPins,
    ImportPins(Arc<palette::PinImport>),
    PinCommand(hotkeys::Command),
    PackagePin(String, bool),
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
    PreviewExclusions,
    SaveWeb,
    SaveVaultId,
    SaveCanvasFolder,
    SavePairFolders,
    PairMedia(vault::pair::MediaKind),
    Links(bool),
    LinkPath,
    Wikilinks,
    Store,
    Mcp,
    McpWindow,
    UpdateTask(updates::Task),
    InspectManifest,
    AddPackage,
    UpdatePackage([u8; 32]),
    SetPackage([u8; 32], bool),
}
impl Desk {
    pub(super) fn settings_window(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_preferences(None, None, w, cx);
    }

    pub(crate) fn launch_history(
        &mut self,
        path: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || self.recovery_in_progress()
            || cx.has_active_drag()
        {
            return Err(self
                .appearance
                .language
                .text(
                    "Завершите текущее действие",
                    "Finish the current operation first",
                )
                .into());
        }
        let request = match path {
            Some(path) => recovery::ArchiveOpen::Versions(path),
            None => recovery::ArchiveOpen::Search(String::new()),
        };
        self.open_file_archive(request, w, cx).map_err(|_| {
            self.appearance
                .language
                .text(
                    "Архив недоступен. Проверьте настройки восстановления",
                    "Archive unavailable. Check file recovery settings",
                )
                .to_owned()
        })
    }

    pub(crate) fn history_archive(
        &mut self,
        path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        self.open_file_archive(recovery::ArchiveOpen::Search(path), w, cx)
    }

    pub(crate) fn tree_history_available(&self, path: &str) -> bool {
        !self.mcp_dialog_open() && self.supports_file_history(path)
    }

    pub(crate) fn supports_file_history(&self, path: &str) -> bool {
        self.workspace.recovery_enabled
            && self.workspace.files_enabled
            && (self.v.contains_note(path)
                || self.v.is_board(path)
                || self.v.is_base(path)
                || (vault::pair::attachment_path(path) && self.v.document_kind_at(path).is_some()))
    }

    pub(crate) fn tree_history(
        &mut self,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if !self.tree_history_available(path)
            || self.opening_vault.is_some()
            || self.recovery_in_progress()
            || self.move_progress.is_some()
            || self.jump_busy(cx)
        {
            return Err("File history unavailable. Check recovery settings and pending operations");
        }
        self.open_file_archive(recovery::ArchiveOpen::Versions(path.to_owned()), w, cx)?;
        Ok(serde_json::json!({"state":"dispatched","path":path,"view":"archiveVersions"}))
    }

    fn open_file_archive(
        &mut self,
        request: recovery::ArchiveOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.preferences_pending || !self.workspace.recovery_enabled {
            return Err("Settings unavailable");
        }
        if let Some(handle) = self.preferences_window {
            return recovery::show_archive(handle, &self.vault_session, request, cx);
        }
        self.open_preferences(Some(request), None, w, cx);
        self.preferences_pending
            .then_some(())
            .ok_or("Settings unavailable")
    }

    pub(crate) fn palette_hotkey(
        &mut self,
        cmd: &Cmd,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.preferences_pending
            || self.move_progress.is_some()
            || self.recovery_in_progress()
            || self.command_pin_state(cmd).is_none()
        {
            return Err("Settings or command unavailable");
        }
        let binding = match cmd {
            Cmd::Extension(id, command) => {
                hotkeys::Binding::Package(crate::extensions::command_id(id, command))
            }
            Cmd::LoadLayout(name) => hotkeys::Binding::Layout(name.clone()),
            _ => hotkeys::Binding::Command(hotkeys::Command::lookup(cmd).ok_or("Unknown command")?),
        };
        if let Some(handle) = self.preferences_window {
            return agent::show_binding(handle, self, &binding, cx);
        }
        self.open_preferences(None, Some(binding), w, cx);
        self.preferences_pending
            .then_some(())
            .ok_or("Settings unavailable")
    }

    fn open_preferences(
        &mut self,
        archive: Option<recovery::ArchiveOpen>,
        binding: Option<hotkeys::Binding>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preferences_pending {
            return;
        }
        if let Some(window) = self.preferences_window
            && window.update(cx, |_, w, _| w.activate_window()).is_ok()
        {
            return;
        }
        self.preferences_window = None;
        let parent = crate::placement::parent_display(w, cx);
        let Some((display_id, bounds)) = crate::placement::restore(None, parent, [820., 590.], cx)
        else {
            self.status = self
                .appearance
                .language
                .text(
                    "Нет доступного экрана для настроек",
                    "No eligible display for settings",
                )
                .into();
            cx.notify();
            return;
        };
        let area = bounds.get_bounds().size;
        let desk = cx.weak_entity();
        let vault_session = self.vault_session.clone();
        // Settings can be opened from a detached history panel.
        let owner = self.settings_owner;
        let language = self.appearance.language;
        let journal = self.workspace.journal.clone();
        let excluded = self.workspace.search.excluded.clone();
        let uri_vault_id = self.workspace.uri_vault_id.clone();
        let canvas_folder = self.workspace.canvas_folder.clone();
        let new_note_folder = self.workspace.new_note_folder.clone();
        let attachment_folder = self.workspace.attachment_folder.clone();
        let web_folder = self.workspace.web_folder.clone();
        let web_domains = self.workspace.web_domains.clone();
        let pair_folders = self.workspace.pair_selection.excluded.clone();
        let pair_files = self.workspace.pair_selection.excluded_files.clone();
        let updates = self.update_panel.clone();
        let options = WindowOptions {
            app_id: Some(crate::APP_ID.into()),
            window_min_size: Some(size(area.width.min(px(520.)), area.height.min(px(360.)))),
            display_id,
            window_bounds: Some(bounds),
            titlebar: Some(TitlebarOptions {
                title: Some(
                    language
                        .text("Настройки — CheKakObs", "Settings — CheKakObs")
                        .into(),
                ),
                ..Default::default()
            }),
            ..Default::default()
        };
        self.preferences_pending = true;
        let opening_session = self.vault_session.clone();
        let cli_focus = self.cli_focus.clone();
        let pending = cx.open_window(options, move |win, app| {
            let view = app.new(|cx| {
                cli_focus.track(win, cx);
                // Tab can be consumed by Root's binding before raw key listeners run.
                // Reveal the resulting focus after action dispatch in this window only.
                let settings_id = win.window_handle().window_id();
                cx.on_release(move |s: &mut Preferences, cx| {
                    let owner = s.desk.clone();
                    cx.defer(move |cx| {
                        let _ = owner.update(cx, |d, cx| {
                            if d.preferences_window
                                .is_some_and(|h| h.window_id() == settings_id)
                            {
                                d.preferences_window = None;
                                cx.notify();
                            }
                        });
                    });
                })
                .detach();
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
                let query = cx.new(|cx| {
                    InputState::new(win, cx)
                        .placeholder(language.text("Поиск настроек", "Search settings"))
                });
                cx.observe(&query, |_, _, cx| cx.notify()).detach();
                query.update(cx, |q, cx| q.focus(win, cx));
                let journal_base = journal_fields(&journal).map(str::to_owned);
                let destination_base = [attachment_folder.clone(), new_note_folder.clone()];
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
                    pair_files,
                    String::new(), // Sample path, never persisted
                    String::new(), // Local sync scope before and after a move
                    String::new(),
                    uri_vault_id,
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
                let mapping_query = cx.new(|cx| {
                    InputState::new(win, cx).placeholder(language.text(
                        "Название на русском или английском, ID команды",
                        "Russian or English name, command ID",
                    ))
                });
                cx.subscribe(
                    &mapping_query,
                    |s: &mut Preferences, _, ev: &gpui_component::input::InputEvent, cx| {
                        if matches!(ev, gpui_component::input::InputEvent::Change) {
                            s.body_scroll.set_offset(Point::default());
                            cx.notify();
                        }
                    },
                )
                .detach();
                let shortcut_query = cx.new(|cx| {
                    InputState::new(win, cx).placeholder(
                        language.text("Найти команду или сочетание", "Find command or hotkey"),
                    )
                });
                cx.observe(&shortcut_query, |s: &mut Preferences, field, cx| {
                    if s.shortcut_text != field.read(cx).value().as_ref() {
                        s.shortcut_text = field.read(cx).value().to_string();
                        if s.page != 5 || !s.query.read(cx).value().trim().is_empty() {
                            return;
                        }
                        let chord = s.chord_filter.clone().filter(|key| !key.is_empty());
                        s.filter_shortcuts(s.filter, chord, cx);
                    }
                })
                .detach();
                let font_query = cx.new(|cx| {
                    InputState::new(win, cx).placeholder(
                        language.text("Найти установленный шрифт", "Find installed font"),
                    )
                });
                cx.subscribe(
                    &font_query,
                    |s, _, ev: &gpui_component::input::InputEvent, cx| {
                        if matches!(ev, gpui_component::input::InputEvent::Change) {
                            s.font_cursor = 0;
                            s.body_scroll.set_offset(Point::default());
                            cx.notify();
                        }
                    },
                )
                .detach();
                cx.observe(&updates, |_, _, cx| cx.notify()).detach();
                Preferences {
                    dictionary: dictionary::Panel::new(win, cx),
                    mapping_query,
                    shortcut_query,
                    shortcut_text: String::new(),
                    font_query,
                    font_slot: None,
                    font_cursor: 0,
                    font_focus: std::array::from_fn(|_| cx.focus_handle()),
                    language,
                    recovery: Default::default(),
                    updates,
                    suggestions: None,
                    fields,
                    exclusion_preview: None,
                    journal_base,
                    destination_base,
                    saved_autorun: journal.autorun,
                    daily_autorun: journal.autorun,
                    saved_locales: [
                        journal.daily_locale,
                        journal.template_locale,
                        journal.unique_locale,
                    ],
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
                    navigation: Default::default(),
                    last_query: String::new(),
                    filter: 0,
                    capture: None,
                    transfer: None,
                    reset_review: None,
                    chord_filter: None,
                    shortcut_import: None,
                    editor_import: None,
                    pin_import: None,
                    type_import: None,
                    appearance_import: None,
                    bookmark_import: None,
                    ribbon_import: None,
                    sidebar_import: None,
                    css_review: None,
                    css_pending: None,
                    capture_focus: cx.focus_handle(),
                    error: String::new(),
                }
            });
            app.new(|cx| Root::new(view, win, cx))
        });
        cx.spawn(async move |this, cx| {
            let result = pending.await;
            let _ = this.update(cx, |s, cx| {
                if !Arc::ptr_eq(&opening_session, &s.vault_session) {
                    if let Ok(handle) = result {
                        let _ = handle.update(cx, |_, w, _| w.remove_window());
                    }
                    return;
                }
                s.preferences_pending = false;
                match result {
                    Ok(handle) => {
                        let handle = handle.into();
                        s.preferences_window = Some(handle);
                        if let Some(target) = binding
                            && agent::show_binding(handle, s, &target, cx).is_err()
                        {
                            s.status = language
                                .text("Команда больше недоступна", "Command no longer available")
                                .into();
                        }
                        if let Some(path) = archive
                            && recovery::show_archive(handle, &s.vault_session, path, cx).is_err()
                        {
                            s.status = language
                                .text("Не удалось открыть архив", "Could not open archive")
                                .into();
                        }
                    }
                    Err(e) => s.status = e.to_string(),
                }
                cx.notify()
            });
        })
        .detach();
    }
    pub(super) fn save_pair_exclusions(
        &mut self,
        folders: &str,
        files: &str,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self.pairing.is_some() || self.background_pair().is_some() {
            return Err("Сначала закройте синхронизацию".into());
        }
        let mut next = self.workspace.clone();
        next.pair_selection.excluded = folders.trim().to_owned();
        next.pair_selection.excluded_files = files.trim().to_owned();
        if next != self.workspace {
            self.v.save_workspace(&self.workspace, &next)?;
            self.workspace = next;
            cx.notify();
        }
        Ok(())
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
            self.refresh_exclusions(cx);
        }
        Ok(())
    }
    fn refresh_exclusions(&mut self, cx: &mut Context<Self>) {
        self.cancel_search_rebuild();
        self.scan_tags(cx);
        self.reset_search_scope();
        if !self.term.is_empty() {
            self.offset = 0;
            self.refresh(cx);
        }
        self.refresh_visible_graphs(cx);
        if !self.graph_windows.is_empty() {
            self.poll_graph_windows(cx);
        }
        cx.notify();
    }

    pub(super) fn edit_pin(&self, p: &mut vault::Workspace, key: &str, raise: bool) {
        let pins = &mut p.pinned_commands;
        if let Some(i) = pins.iter().position(|id| id == key) {
            if !raise {
                pins.remove(i);
            } else if let Some(j) = pins[..i].iter().rposition(|id| {
                hotkeys::COMMANDS.iter().any(|c| c.id == id)
                    || id.starts_with("package:")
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
        let toggle_ribbon = matches!(&change, Ribbon);
        let palette_only = matches!(
            &change,
            PinCommand(_)
                | ImportPins(_)
                | RaiseCommand(_)
                | PackagePin(..)
                | LayoutPin(..)
                | ClearRecent
                | ForgetCommand(_)
        );
        let mut a = self.appearance.clone();
        let mut p = self.workspace.clone();
        match change {
            Language(language) => a.language = language,
            Theme => {
                a.system_theme = false;
                a.light = !a.light;
            }
            SetScheme(scheme) if scheme == Scheme::current(&a) => return Ok(()),
            SetScheme(scheme) => scheme.set(&mut a),
            SetColorTheme(name) => a = a.with_theme(&name)?,
            Accent(id) => a.accent = id.into(),
            CustomAccent(value) => {
                let color = accent::hex(&value).ok_or("Expected #RRGGBB")?;
                a.accent = format!("#{color:06x}");
            }
            ImportColors(plan) => {
                if !plan.changed()
                    || !Arc::ptr_eq(&plan.session, &self.vault_session)
                    || plan.before != a.theme_colors
                    || plan.previous_themes != a.themes
                    || plan.previous_snippets != a.css_snippets
                    || plan.metrics != (a.manual_font(), a.line_height_percent)
                    || plan.accent != a.accent
                    || self.picker.is_some()
                    || self.review.is_some()
                    || self.recovery_in_progress()
                    || self.move_progress.is_some()
                {
                    return Err(a
                        .language
                        .text(
                            "Завершите текущую операцию и повторите просмотр.",
                            "Finish current operation and review again.",
                        )
                        .into());
                }
                a.theme_colors = plan.after;
                a.css_snippets = plan.snippets;
                if let Some((before, after)) = plan.catalog {
                    if a.themes != before {
                        return Err(a
                            .language
                            .text(
                                "Каталог тем изменился. Повторите просмотр.",
                                "Theme list changed. Preview again.",
                            )
                            .into());
                    }
                    a.themes = after;
                } else if a.theme_base() != self.appearance.theme_base() {
                    a.themes.clear_selection();
                }
            }
            ImportAppearance(plan) => {
                if !Arc::ptr_eq(&plan.session, &self.vault_session)
                    || self.picker.is_some()
                    || self.review.is_some()
                    || self.move_progress.is_some()
                    || self.recovery_in_progress()
                    || self
                        .tabs
                        .iter()
                        .chain(self.linked_sources.values())
                        .any(|t| t.e.read(cx).is_composing())
                    || self
                        .split
                        .iter()
                        .chain(self.grid.branches.iter().map(|(_, pane)| pane))
                        .any(|p| p.mirror.read(cx).is_composing())
                {
                    return Err(a
                        .language
                        .text(
                            "Завершите ввод или текущую операцию.",
                            "Finish the current input or operation.",
                        )
                        .into());
                }
                plan.apply(&mut a)?;
            }
            InterfaceZoom(n) => a.interface_zoom_percent = (n != 100).then_some(n),
            LineHeight(percent) => a.line_height_percent = percent,
            Font(d) => {
                let current = a.note_font();
                let next = current.saturating_add_signed(d).clamp(10, 32);
                if current != next {
                    a.set_note_font(Some(next));
                }
            }
            SetFont(size) => a.set_note_font(size),
            FontWheel => a.font_wheel = !a.font_wheel,
            PdfAdaptTheme => a.pdf_adapt_theme = !a.pdf_adapt_theme,
            Mono => a.mono = !a.mono,
            FontOrder(order) => {
                if !self.can_change_font(cx) {
                    return Err(a
                        .language
                        .text(
                            "Завершите ввод или текущую операцию.",
                            "Finish current input or operation.",
                        )
                        .into());
                }
                order.apply(&mut a)?;
            }
            Family(family, name) => {
                if !self.can_change_font(cx) {
                    return Err(a
                        .language
                        .text(
                            "Завершите ввод или текущую операцию.",
                            "Finish current input or operation.",
                        )
                        .into());
                }
                let name = crate::fonts::resolve(&name).ok_or("Font unavailable")?;
                family.set(&mut a, name);
            }
            Ribbon => a.ribbon = !self.ribbon_shown(),
            RibbonItem(edit) => return self.edit_ribbon(edit, cx),
            Status => a.status = !a.status,
            MainWindowTitle => a.hide_main_window_title = !a.hide_main_window_title,
            DefaultView(mode) => p.default_view = mode,
            Live => {
                if self
                    .tabs
                    .iter()
                    .chain(self.linked_sources.values())
                    .any(|t| t.e.read(cx).is_composing())
                    || self
                        .split
                        .iter()
                        .chain(self.grid.branches.iter().map(|(_, pane)| pane))
                        .any(|pane| pane.mirror.read(cx).is_composing())
                {
                    return Err(a
                        .language
                        .text(
                            "Завершите ввод перед сменой режима",
                            "Finish composing before changing editor mode",
                        )
                        .into());
                }
                p.live = !p.live;
            }
            ImportEditor(plan) => {
                if !Arc::ptr_eq(&plan.session, &self.vault_session)
                    || self.picker.is_some()
                    || self.review.is_some()
                    || self.move_progress.is_some()
                    || self.recovery_in_progress()
                    || self
                        .tabs
                        .iter()
                        .chain(self.linked_sources.values())
                        .any(|t| t.e.read(cx).is_composing())
                    || self
                        .split
                        .iter()
                        .chain(self.grid.branches.iter().map(|(_, pane)| pane))
                        .any(|p| p.mirror.read(cx).is_composing())
                {
                    return Err(a
                        .language
                        .text(
                            "Проверьте хранилище и завершите ввод или текущую операцию.",
                            "Check the vault and finish the current input or operation.",
                        )
                        .into());
                }
                if !plan.visibility_current(self) {
                    return Err(a.language.text(
                        "Настройки дерева или быстрого перехода изменились. Откройте импорт заново.",
                        "Explorer or quick switcher settings changed. Preview the import again.",
                    ).into());
                }
                if !plan.files_unchanged(self) {
                    return Err(a
                        .language
                        .text(
                            "Состав открытых документов изменился. Откройте импорт модулей заново.",
                            "Open documents changed. Preview the core plugin import again.",
                        )
                        .into());
                }
                if !plan.web_unchanged(self) {
                    return Err(a
                        .language
                        .text(
                            "Веб-страницы изменились. Откройте импорт модулей заново.",
                            "Web pages changed. Preview the core plugin import again.",
                        )
                        .into());
                }
                plan.preview.apply(&mut p).map_err(|_| {
                    a.language
                        .text(
                            "Настройки изменились. Откройте импорт заново.",
                            "Settings changed. Preview again.",
                        )
                        .to_owned()
                })?;
                if ((p.search_enabled != self.workspace.search_enabled
                    || p.search.excluded != self.workspace.search.excluded)
                    && self.q.read(cx).is_composing())
                    || (p.recorder != self.workspace.recorder && self.audio.busy())
                    || (!p.bookmarks_enabled
                        && self.workspace.bookmarks_enabled
                        && (self.mark_edit.is_some() || self.mark_transfer.is_some()))
                    || (!p.workspaces && self.workspace.workspaces && self.manager.is_some())
                {
                    return Err(a
                        .language
                        .text(
                            "Завершите работу с модулем перед импортом.",
                            "Finish the active module operation before importing.",
                        )
                        .into());
                }
            }
            DocumentProperties(mode) => p.property_display = mode,
            Numbers => p.numbers = !p.numbers,
            IndentGuides => p.indent_guides = p.show_indent_guides().then_some(false),
            Whitespace => p.show_whitespace = !p.show_whitespace,
            CursorMargin(lines) => p.cursor_margin = lines,
            ScrollPastEnd => p.scroll_past_end = p.allow_scroll_past_end().then_some(false),
            SpellingNotices => {
                cx.write_to_clipboard(ClipboardItem::new_string(crate::spelling::NOTICES.into()));
                return Ok(());
            }
            SpellingLanguages(languages) => p.spelling_languages = languages,
            Dictionary => return Ok(()),
            Spellcheck => p.spellcheck = !p.spellcheck,
            FoldHeading => p.fold_heading = p.folding().headings.then_some(false),
            FoldIndent => p.fold_indent = p.folding().indents.then_some(false),
            Vim => p.vim_mode = !p.vim_mode,
            SmartLists => p.smart_lists = p.smart_lists_enabled().then_some(false),
            ConvertHtml => p.auto_convert_html = p.convert_html().then_some(false),
            PairMarkdown => p.auto_pair_markdown = p.pair_markdown().then_some(false),
            AutoClose => p.auto_close = !p.auto_close,
            AutoSurround => p.auto_surround = !p.auto_surround,
            Wrap => p.wrap = !p.wrap,
            StrictLineBreaks => p.strict_line_breaks = !p.strict_line_breaks,
            ScrollTogether => return self.change_sync_scroll(cx),
            Retention => p.retention = p.retention.next_period(),
            SetIndent(size) => p.indent = size,
            SetWidth(width) => p.line_width = width,
            SetRetention(period) => p.retention = period,
            AutoRetention(period) => {
                if let Some(period) = period
                    && (!p.recovery_enabled
                        || p.retention != period
                        || period == vault::Retention::Unlimited)
                {
                    return Err(a
                        .language
                        .text(
                            "Проверьте срок хранения и включите восстановление",
                            "Check the retention period and enable file recovery",
                        )
                        .into());
                }
                p.auto_retention = period;
            }
            SnapshotInterval(interval) => p.snapshot_interval = interval,
            SetLinkPath(path) => p.links.path = path,
            SetDestination(kind, path) => kind.set(&mut p, path),
            SetReplacement(value) => p.extract_replacement = value,
            Hard => p.hard_tabs = !p.hard_tabs,
            Readable => p.readable = !p.readable,
            InlineTitle => p.inline_title = p.show_title().then_some(false),
            TextWidth(delta) => {
                p.line_width = (delta != 0).then(|| {
                    p.effective_line_width(&a)
                        .saturating_add_signed(delta)
                        .clamp(440, 1440)
                });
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
            ShowOtherFiles => {
                return if self.set_other_files(!p.show_other_files, cx) {
                    Ok(())
                } else {
                    Err(self.status.clone())
                };
            }
            Workspaces => p.workspaces = !p.workspaces,
            GraphView => p.graph = !p.graph,
            Bases => p.bases = !p.bases,
            Canvas => p.canvas = !p.canvas,
            Words => p.words = !p.words,
            Tags => p.tags = !p.tags,
            Palette => p.palette = !p.palette,
            RecorderFormat(format) => {
                if !p.recorder || self.audio.saving || self.audio.capturing() {
                    return Err("Завершите запись перед сменой формата".into());
                }
                p.recording_format = format;
            }
            RecorderInput(version, action) => return self.change_microphone(version, action, cx),
            Recorder if self.audio.busy() => return Err("Сначала завершите запись".into()),
            PairMedia(kind) => {
                if self.pairing.is_some() || self.background_pair().is_some() {
                    return Err("Сначала закройте синхронизацию".into());
                }
                if !p.pair_selection.disabled.remove(&kind) {
                    p.pair_selection.disabled.insert(kind);
                }
            }
            Pair if self.pairing.is_some() || self.background_pair().is_some() => {
                return Err("Сначала закройте синхронизацию".into());
            }
            Pair => p.pairing = !p.pairing,
            Publish
                if p.publish
                    && self
                        .publish
                        .as_ref()
                        .is_some_and(|panel| panel.note.is_none()) =>
            {
                return Err(self
                    .appearance
                    .language
                    .text(
                        "Закройте окно публикации перед отключением модуля",
                        "Close the publishing window before disabling the module",
                    )
                    .into());
            }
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
            PackagePin(id, raise) => {
                crate::extensions::command(&p, &id).ok_or("Пакет недоступен")?;
                self.edit_pin(&mut p, &id, raise);
            }
            PreviewPins | CancelPins => return Err("Откройте настройки палитры".into()),
            ImportPins(plan) => plan.append(self, &mut p)?,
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
            SaveVaultId | SaveCanvasFolder | SavePairFolders | SaveWeb | Exclusions
            | PreviewExclusions | SaveJournal(_) => {
                return Err("Проверьте поля настроек".into());
            }
            LinkPath => p.links.path = p.links.path.next(),
            Wikilinks => p.links.markdown = !p.links.markdown,
            Links(expected) => {
                if self.move_progress.is_some()
                    || self.rename.is_some()
                    || self.recovery_in_progress()
                {
                    return Err(a
                        .language
                        .text(
                            "Сначала завершите перенос или восстановление",
                            "Finish the move or recovery first",
                        )
                        .into());
                }
                self.v.change_auto_links(expected, !expected)?;
            }
            Mcp | McpWindow => {
                let desktop = matches!(change, McpWindow);
                let lang = a.language;
                let title = if desktop {
                    lang.text(
                        "MCP · Управление отдельным окном",
                        "MCP · Control a separate window",
                    )
                } else {
                    lang.text("MCP · Только чтение", "MCP · Read only")
                };
                if let Some(root) = rfd::FileDialog::new().set_title(title).pick_folder() {
                    let config = if desktop {
                        let warning = lang.text(
                            "После подключения агент сможет менять файлы и настройки, читать буфер обмена и запускать внешние приложения. Доступ выходит за пределы выбранной папки. Скопировать JSON для доверенного клиента?",
                            "Once connected, the agent can change files and settings, read the clipboard and launch external apps. Access extends beyond this folder. Copy JSON for a trusted client?",
                        );
                        if rfd::MessageDialog::new()
                            .set_title(title)
                            .set_description(format!("{}\n\n{warning}", root.display()))
                            .set_level(rfd::MessageLevel::Warning)
                            .set_buttons(rfd::MessageButtons::OkCancel)
                            .show()
                            != rfd::MessageDialogResult::Ok
                        {
                            return Ok(());
                        }
                        crate::mcp_config::for_window(&root)?
                    } else {
                        crate::mcp_config::for_folder(&root)?
                    };
                    cx.write_to_clipboard(ClipboardItem::new_string(config));
                    self.status = lang
                        .text(
                            "Конфигурация MCP скопирована. Запуск выполняет клиент.",
                            "MCP configuration copied. The client starts the server.",
                        )
                        .into();
                    cx.notify();
                }
                return Ok(());
            }
            UpdateTask(_) => return Err("Откройте настройки обновлений".into()),
            InspectManifest => return extensions::inspect(a.language),
            AddPackage => extensions::import(&mut p, a.language)?,
            UpdatePackage(key) => extensions::update(&mut p, key, a.language)?,
            SetPackage(key, remove) => extensions::change(&mut p, key, remove, a.language)?,
            Store => cx.open_url(crate::STORE_URL),
        }
        if a.system_theme && !self.appearance.system_theme {
            resolve_theme(&mut a, cx.window_appearance());
        }
        // Font metrics are resolved during layout, independently of Markdown parsing.
        // Keep the current reading page, its query workers and its selection alive.
        let style_changed = a.note_font() != self.appearance.note_font()
            || a.mono != self.appearance.mono
            || a.line_height_percent != self.appearance.line_height_percent
            || a.font_orders != self.appearance.font_orders
            || a.text_font != self.appearance.text_font
            || a.code_font != self.appearance.code_font
            || a.interface_font != self.appearance.interface_font
            || a.light != self.appearance.light
            || a.theme_colors != self.appearance.theme_colors;
        let refresh_live = style_changed
            || p.live != self.workspace.live
            || p.folding() != self.workspace.folding()
            || p.properties != self.workspace.properties
            || p.property_display != self.workspace.property_display
            || p.page_preview != self.workspace.page_preview;
        let update_ribbon = toggle_ribbon || a.ribbon != self.appearance.ribbon;
        let hiding_ribbon = update_ribbon && self.ribbon_shown() && !a.ribbon;
        if a != self.appearance {
            self.v.save_appearance(&self.appearance, &a)?;
            if style_changed
                || a.accent != self.appearance.accent
                || a.interface_zoom() != self.appearance.interface_zoom()
                || a.system_theme != self.appearance.system_theme
            {
                self.appearance_revision = self.appearance_revision.wrapping_add(1);
            }
            if a.light != self.appearance.light {
                theme(a.light, cx)
            }
            let language_changed = self.appearance.language != a.language;
            if language_changed {
                gpui_component::set_locale(a.language.text("ru", "en"));
                self.translate_link_filters(a.language, w, cx);
                for find in self
                    .reader_find
                    .iter()
                    .chain(self.split.iter().filter_map(|p| p.reader_find.as_ref()))
                    .chain(
                        self.grid
                            .branches
                            .iter()
                            .filter_map(|(_, p)| p.reader_find.as_ref()),
                    )
                {
                    find.translate_query(a.language, w, cx);
                }
                self.q.update(cx, |input, cx| {
                    input.set_placeholder(
                        a.language.text("Поиск по заметкам", "Search notes"),
                        w,
                        cx,
                    );
                });
            }
            crate::fonts::configure(&a);
            crate::reading::colors::configure(&a.theme_colors, a.light);
            self.v.set_base_language(a.language);
            self.appearance = a;
            // A detached editor can open settings while the main window is minimized.
            if self.main_caption.is_some() {
                crate::apply_interface_zoom(self.appearance.interface_zoom(), cx);
            }
            self.sync_child_appearance(cx);
            cx.refresh_windows();
        }
        if update_ribbon {
            if hiding_ribbon {
                self.before_hiding_ribbon(w, cx);
            }
            if let Some(ribbon) = &mut self.layout_ribbon {
                ribbon.shown = self.appearance.ribbon;
            }
            cx.notify();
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
        if p.retention != self.workspace.retention || !p.recovery_enabled {
            p.auto_retention = None;
        }
        if p != self.workspace {
            let disable_canvas = self.workspace.canvas && !p.canvas;
            let disable_bases = self.workspace.bases && !p.bases;
            let disabled = |path: &str| {
                let ext = path.rsplit_once('.').map_or("", |(_, ext)| ext);
                (disable_canvas && ext.eq_ignore_ascii_case("canvas"))
                    || (disable_bases && ext.eq_ignore_ascii_case("base"))
            };
            if self.picker.as_ref().is_some_and(|picker| {
                !picker.editing_disabled_module(&self.workspace)
                    && picker.editing_disabled_module(&p)
            }) {
                return Err(self
                    .appearance
                    .language
                    .text(
                        "Завершите или отмените ввод перед отключением модуля",
                        "Finish or cancel the open form before disabling its module",
                    )
                    .into());
            }
            let hide_live_bases = self.workspace.live
                && !p.live
                && (self
                    .tabs
                    .iter()
                    .chain(self.linked_sources.values())
                    .any(|t| t.live_override.is_none() && self.pending_live_base(t.e.entity_id()))
                    || self
                        .split
                        .iter()
                        .chain(self.grid.branches.iter().map(|(_, p)| p))
                        .any(|pane| {
                            !pane.state.reading
                                && pane.live_override().is_none()
                                && pane.embeds.bases.unfinished_input()
                        }));
            if (disable_bases || hide_live_bases) && !self.guard_base_blocks(None, cx) {
                return Err(self.status.clone());
            }
            if (disable_canvas && !self.guard_board_edit(cx))
                || (disable_bases && !self.guard_base_edit(cx))
                || !self.guard_file_windows(|_, path| disabled(path), cx)
            {
                return Err(self
                    .appearance
                    .language
                    .text(
                        "Завершите или отмените правку перед отключением модуля",
                        "Finish or cancel the edit before disabling this module",
                    )
                    .into());
            }
            self.v.save_workspace(&self.workspace, &p)?;
            if p.automatic_expiry() != self.workspace.automatic_expiry() {
                self.history_expiry = Default::default();
            }
            if disable_canvas || disable_bases {
                self.remove_module_previews(disabled, cx);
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
            let spelling_changed = p.spellcheck != self.workspace.spellcheck
                || p.spelling_languages != self.workspace.spelling_languages;
            if old != display || spelling_changed {
                for pane in self
                    .split
                    .iter()
                    .chain(self.grid.branches.iter().map(|(_, pane)| pane))
                {
                    pane.mirror.update(cx, |e, cx| {
                        display.update(old, e, w, cx);
                        if spelling_changed {
                            e.set_spell_checker(None, cx);
                        }
                    });
                }
            }
            for t in self.tabs.iter().chain(self.linked_sources.values()) {
                t.e.update(cx, |e, cx| {
                    if p.auto_close != self.workspace.auto_close {
                        e.set_auto_close(p.auto_close, w, cx);
                    }
                    if p.pair_markdown() != self.workspace.pair_markdown() {
                        e.set_markdown_pairing(p.pair_markdown(), formatting::markdown_body);
                    }
                    if p.auto_surround != self.workspace.auto_surround
                        || p.pair_markdown() != self.workspace.pair_markdown()
                    {
                        e.set_selection_pair(formatting::surround_policy(&p));
                    }
                    display.update(old, e, w, cx);
                    if spelling_changed {
                        e.set_spell_checker(None, cx);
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
                self.canvas_cache = Default::default();
                self.file_slots
                    .retain(|(p, _)| !p.to_ascii_lowercase().ends_with(".canvas"));
                if self.board.is_some() {
                    self.close_board(w, cx)
                }
            }
            if !p.recovery_enabled && self.workspace.recovery_enabled {
                self.dismiss_history();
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
                // Keep the other inspector tabs, their placements and the note pin.
                // The window selects an enabled tab on its next render.
                for rail in self.window_mentions.values_mut() {
                    rail.panel.reset();
                    rail.plain.reset();
                }
                self.backlinks = None;
                self.park_companion_links(cx);
                self.sidebar.plain = false;
            }
            if !p.backlinks {
                self.sidebar.pin = None;
            }
            if !p.outgoing {
                self.sidebar.outgoing_pin = None;
            }
            if !p.workspaces && self.manager.is_some() {
                self.manage(Cmd::DismissLayouts, w, cx);
            }
            if !p.graph && self.workspace.graph {
                self.clear_graph_windows(cx);
                let active = self.graph.is_some();
                self.leave_graph();
                self.graph_tab = None;
                self.extra_graphs.clear();
                self.graph_slot = 0;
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
                    picker::Mode::Templates { .. } => !p.journal.templates,
                    picker::Mode::Daily(..) => !p.journal.daily,
                    picker::Mode::GraphSources(_) => !p.graph,
                    picker::Mode::Quick | picker::Mode::FileMenu(_) => !p.quick_switcher,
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
            let disable_web = self.workspace.web && !p.web;
            let removed_files = disable_canvas || disable_bases;
            if p.retention != self.workspace.retention
                || p.recovery_enabled != self.workspace.recovery_enabled
            {
                self.invalidate_window_history(None);
                if self.history.is_some() {
                    self.load_history(true, cx);
                }
            }
            let other_files_changed = p.show_other_files != self.workspace.show_other_files;
            let exclusions_changed = p.search.excluded != self.workspace.search.excluded;
            let panels_changed = p.files_enabled != self.workspace.files_enabled
                || p.search_enabled != self.workspace.search_enabled;
            if !p.live
                && self.live_task_origin.as_ref().is_some_and(|(id, _)| {
                    self.link_source(*id)
                        .is_none_or(|t| t.live_override != Some(true))
                })
            {
                self.live_task_origin = None;
                self.task_trail = Default::default();
            }
            let reflow = p.strict_line_breaks != self.workspace.strict_line_breaks
                || p.folding() != self.workspace.folding();
            if p.vim_mode != self.workspace.vim_mode {
                for tab in &mut self.tabs {
                    tab.vim = Default::default();
                }
            }
            if exclusions_changed || !p.search_enabled {
                self.cancel_search_rebuild();
            }
            let packages_changed = self.workspace.extensions != p.extensions;
            self.workspace = p;
            if disable_web {
                self.disable_web_viewer(w, cx);
            }
            if packages_changed {
                self.sync_package_view(cx);
                self.refresh_palette_pins(cx);
            }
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
            if other_files_changed {
                self.other_files_changed(cx);
            }
            if exclusions_changed {
                self.refresh_exclusions(cx);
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
            self.refresh_theme_editors(cx);
        }
        cx.notify();
        Ok(())
    }
}
struct Preferences {
    dictionary: dictionary::Panel,
    language: vault::UiLanguage,
    suggestions: Option<usize>,
    fields: [Entity<InputState>; 24],
    exclusion_preview: Option<(String, String, String)>,
    recovery: recovery::Browser,
    updates: Entity<updates::Panel>,
    journal_base: [String; 11],
    destination_base: [String; 2],
    saved_autorun: bool,
    daily_autorun: bool,
    saved_locales: [vault::DateLocale; 3],
    journal_locales: [vault::DateLocale; 3],
    desk: WeakEntity<Desk>,
    vault_session: Arc<()>,
    owner: AnyWindowHandle,
    query: Entity<InputState>,
    mapping_query: Entity<InputState>,
    shortcut_query: Entity<InputState>,
    shortcut_text: String,
    font_query: Entity<InputState>,
    font_slot: Option<crate::fonts::Family>,
    font_cursor: usize,
    font_focus: [FocusHandle; font_picker::PAGE],
    page: usize,
    _tab_navigation: Subscription,
    page_focus: FocusHandle,
    nav_scroll: ScrollHandle,
    body_scroll: ScrollHandle,
    row_focus: Vec<(FocusHandle, Option<usize>)>,
    navigation: agent::Navigation,
    last_query: String,
    filter: usize,
    capture: Option<hotkeys::Binding>,
    transfer: Option<hotkeys::Transfer>,
    reset_review: Option<String>,
    chord_filter: Option<String>,
    shortcut_import: Option<(String, hotkeys::import::Plan)>,
    editor_import: Option<editor_import::Plan>,
    pin_import: Option<Arc<palette::PinImport>>,
    type_import: Option<type_import::Plan>,
    appearance_import: Option<appearance_import::Plan>,
    bookmark_import: Option<bookmark_import::Plan>,
    ribbon_import: Option<ribbon_import::Plan>,
    sidebar_import: Option<sidebar_import::Plan>,
    css_review: Option<css::Review>,
    css_pending: Option<Arc<()>>,
    capture_focus: FocusHandle,
    error: String,
}
const PAGES: [(&str, &str); 18] = [
    ("Общие", "General"),
    ("Оформление", "Appearance"),
    ("Интерфейс", "Interface"),
    ("Редактор", "Editor"),
    ("Файлы и ссылки", "Files and links"),
    ("Сочетания клавиш", "Hotkeys"),
    ("Встроенные модули", "Core plugins"),
    ("Ежедневные заметки", "Daily notes"),
    ("Шаблоны", "Templates"),
    ("Уникальная заметка", "Unique note creator"),
    ("Случайная заметка", "Random note"),
    ("Палитра команд", "Command palette"),
    ("Компоновщик заметок", "Note composer"),
    ("Восстановление файлов", "File recovery"),
    ("Веб-просмотр", "Web viewer"),
    ("Сторонние расширения", "Community plugins"),
    ("Обновления", "Updates"),
    ("Синхронизация", "Sync"),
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
            self.reset_review = None;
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

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    fn shortcuts(
        &mut self,
        layouts: &vault::Layouts,
        p: &vault::Workspace,
        q: &str,
        stacked: bool,
        selected: Rgba,
        muted: Rgba,
        cx: &Context<Self>,
    ) -> (Vec<AnyElement>, usize) {
        let lang = self.language;
        use hotkeys::*;
        let conflicts = hotkeys::conflicts(p, layouts);
        let mut list = Vec::new();
        let mut count = 0;
        if q.is_empty() {
            if self.shortcut_import.is_some() {
                return (
                    vec![self.import_review(selected, muted, cx).into_any_element()],
                    1,
                );
            }
            list.push(self.import_button(selected, cx).into_any_element());
            list.push(
                div()
                    .mb_2()
                    .child(Input::new(&self.shortcut_query).cleanable(true))
                    .into_any_element(),
            );
            let mut filters = div().flex().flex_wrap().gap_1().mb_2();
            for (i, title) in [
                lang.text("Все", "All"),
                lang.text("Назначенные", "Assigned"),
                lang.text("Пользовательские", "Customized"),
                lang.text("Свободные", "Unassigned"),
                lang.text("Конфликты", "Conflicts"),
                lang.text("Выключенные модули", "Disabled modules"),
            ]
            .into_iter()
            .enumerate()
            {
                filters = filters.child(
                    div()
                        .id(("key-filter", i))
                        .tab_index(0)
                        .role(Role::Button)
                        .aria_label(title)
                        .focus_visible(|d| d.underline())
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .when(self.filter == i, |d| d.bg(selected))
                        .hover(move |d| d.bg(selected))
                        .child(title)
                        .when(i == 4 && !conflicts.is_empty(), |d| {
                            d.child(format!(" ({})", conflicts.len()))
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let chord = s.chord_filter.clone().filter(|key| !key.is_empty());
                            s.filter_shortcuts(i, chord, cx)
                        })),
                );
            }
            let label = match self.chord_filter.as_deref() {
                None => lang.text("По сочетанию…", "Filter by hotkey…").to_owned(),
                Some("") => lang
                    .text(
                        "Нажмите клавиши · Esc для отмены",
                        "Press keys · Esc to cancel",
                    )
                    .to_owned(),
                Some(chord) => format!("{}  ×", display_chord(chord)),
            };
            filters = filters.child(
                div()
                    .id("key-search-chord")
                    .tab_index(0)
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .focus_visible(|d| d.underline())
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .when(self.chord_filter.is_some(), |d| d.bg(selected))
                    .hover(move |d| d.bg(selected))
                    .child(label)
                    .on_click(cx.listener(|s, _, w, cx| {
                        let chord = s.chord_filter.is_none().then(String::new);
                        s.filter_shortcuts(s.filter, chord, cx);
                        s.capture_focus.focus(w, cx);
                        cx.notify();
                    })),
            );
            let hint = match self.chord_filter.as_deref().filter(|s| !s.is_empty()).map(|key|usage(p,layouts,key)) {
                Some("free") => lang.text("Сочетание свободно. Снимите фильтр и нажмите + у команды.", "Hotkey available. Clear the filter and click + next to a command."),
                Some("reserved") => lang.text("Сочетание зарезервировано редактором или системой.", "This hotkey is reserved by the editor or system."),
                Some("disabledModule") => lang.text("Модуль выключен. Назначение сохранено.", "The module is disabled. The binding is retained."),
                Some("disabledLayout") => lang.text("Сочетание назначено раскладке. Включите модуль рабочих пространств для изменения.", "A workspace uses this hotkey. Enable Workspaces to change it."),
                Some("conflict") => lang.text("Сочетание назначено несколько раз. Удалите лишние назначения.", "Multiple assignments. Remove duplicate bindings."),
                _ => lang.text("Нажмите + для назначения, сочетание для поиска или × для удаления.", "Click + to assign, a hotkey to filter or × to remove."),
            };
            list.push(filters.into_any_element());
            list.push(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(hint)
                    .into_any_element(),
            );
        }
        let local = self.shortcut_query.read(cx).value().trim().to_lowercase();
        for (i, (cmd, title, keys, custom)) in shortcut_rows(layouts, p, self.language).enumerate()
        {
            let module = cmd.module(p);
            let disabled = module.is_some_and(|m| !m.active(p));
            if q.is_empty() {
                if !shortcut_in_scope(
                    disabled,
                    SHORTCUT_CATEGORIES[self.filter],
                    self.chord_filter.as_deref(),
                    &keys,
                    custom,
                    &conflicts,
                ) || !shortcut_matches(p, &cmd, &title, &keys, self.language, &local)
                {
                    continue;
                }
            } else if !"сочетания клавиш hotkeys".contains(q)
                && !hotkeys::shortcut_matches(p, &cmd, &title, &keys, self.language, q)
            {
                continue;
            }
            count += 1;
            let (kind, id) = cmd.identity();
            let editable = cmd.editable(p);
            let reset_review = ResetReview::for_binding(&cmd, p, layouts, lang);
            let reviewing = reset_review
                .as_ref()
                .is_some_and(|plan| self.reset_review.as_ref() == Some(&plan.token));
            let (container, label) = self.command_result(serde_json::json!({
                "page":5,"kind":kind,"id":id,"title":title,"keys":keys,"extensionToken":if matches!(cmd,Binding::Package(_)) {cmd.token(p,&keys,custom)} else {None},
                "displayKeys":display_keys(&keys),"custom":custom,"stacked":stacked,
                "editable":editable,"resetReview":reset_review.as_ref().map(ResetReview::snapshot),"reviewingReset":reviewing,
                "defaults":if let Binding::Command(c) = &cmd {c.defaults} else {&[][..]},
                "module":module.map(|m|m.setting()),"moduleDisabled":disabled,
                "modules":cmd.modules(p).into_iter().flatten().map(|m|m.setting()).collect::<Vec<_>>(),
                "conflictKeys":keys.iter().copied().filter(|key| conflicts.contains(key)).collect::<Vec<_>>()
            }), q.is_empty(), selected, cx);
            let mut row = container
                .min_w_0()
                .py_2()
                .border_b_1()
                .border_color(selected);
            let full_title = title.clone();
            let label = label
                .id(("hotkey-title", i))
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(full_title.clone()).build(w, cx)
                })
                .map(|d| if stacked { d.flex_none().w_full() } else { d });
            let mut line = div()
                .flex()
                .min_w_0()
                .gap_2()
                .map(|d| {
                    if stacked {
                        d.flex_col()
                    } else {
                        d.items_center()
                    }
                })
                .child(label);
            let mut controls = div()
                .flex()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap_1()
                .map(|d| {
                    if stacked {
                        d.w_full()
                    } else {
                        d.max_w(relative(0.58)).justify_end()
                    }
                });
            for (j, key) in keys.iter().copied().enumerate() {
                controls = controls.child(self.hotkey_chip(
                    i,
                    j,
                    &cmd,
                    &title,
                    key,
                    conflicts.contains(key),
                    editable,
                    selected,
                    cx,
                ));
            }
            let capturing = self.capture.as_ref() == Some(&cmd);
            let add = cmd.clone();
            if custom && editable {
                let reset = cmd.clone();
                let review_token = reset_review.as_ref().map(|plan| plan.token.clone());
                let reset_label = if reviewing {
                    lang.text("Отмена", "Cancel")
                } else if review_token.is_some() {
                    lang.text("Сбросить…", "Reset…")
                } else {
                    lang.text("Сбросить", "Reset")
                };
                controls = controls.child(
                    div()
                        .flex_none()
                        .px_1()
                        .id(("key-reset", i))
                        .tab_index(0)
                        .role(Role::Button)
                        .aria_label(format!("{reset_label} · {title}"))
                        .focus_visible(|d| d.underline())
                        .cursor_pointer()
                        .text_xs()
                        .text_color(muted)
                        .child(reset_label)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.capture = None;
                            if let Some(token) = &review_token {
                                s.transfer = None;
                                s.error.clear();
                                s.reset_review = (!reviewing).then(|| token.clone());
                                cx.notify();
                            } else {
                                s.update_keys(reset.clone(), Change::Reset, cx)
                            }
                        })),
                );
            }
            controls = controls.when(editable, |controls| {
                controls.child(
                    div()
                        .flex_none()
                        .id(("key-add", i))
                        .tab_index(0)
                        .role(Role::Button)
                        .aria_label(format!(
                            "{} · {title}",
                            if capturing {
                                lang.text("Отмена", "Cancel")
                            } else {
                                lang.text("Назначить сочетание", "Add hotkey")
                            }
                        ))
                        .focus_visible(|d| d.underline())
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(selected)
                        .cursor_pointer()
                        .child(if capturing {
                            lang.text("Отмена", "Cancel")
                        } else {
                            "＋"
                        })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.transfer = None;
                            s.reset_review = None;
                            if s.chord_filter.as_deref() == Some("") {
                                s.chord_filter = None;
                            }
                            s.capture = if s.capture.as_ref() == Some(&add) {
                                None
                            } else {
                                Some(add.clone())
                            };
                            s.error.clear();
                            s.capture_focus.focus(w, cx);
                            cx.notify()
                        })),
                )
            });
            line = line.child(controls);
            row = row.child(line);
            if let Some(owner) = module
                && disabled
            {
                let setting = owner.setting();
                let text = format!(
                    "{} · {} ›",
                    lang.text("Модуль выключен", "Module disabled"),
                    owner.title(lang)
                );
                row = row.child(
                    div()
                        .id(("disabled-module", i))
                        .role(Role::Button)
                        .tab_index(0)
                        .aria_label(text.clone())
                        .text_xs()
                        .text_color(muted)
                        .cursor_pointer()
                        .hover(|d| d.underline())
                        .focus_visible(|d| d.underline())
                        .child(text)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if s.shortcut_query.read(cx).is_composing()
                                || s.query.read(cx).is_composing()
                            {
                                return;
                            }
                            s.select_page(6, w, cx);
                            s.navigation.module = Some(setting);
                        })),
                );
            }
            if custom && let Binding::Command(c) = &cmd {
                let defaults = if c.defaults.is_empty() {
                    lang.text("нет", "none").into()
                } else {
                    display_keys(c.defaults)
                };
                row = row.child(div().text_xs().text_color(muted).child(format!(
                    "{} · {defaults}",
                    lang.text("По умолчанию", "Default")
                )));
            }
            if reviewing && let Some(review) = reset_review {
                row = row.child(self.reset_details(i, cmd.clone(), review, selected, cx));
            }
            if capturing {
                row = row.child(div().text_color(muted).child(lang.text(
                    "Нажмите сочетание клавиш или Esc для отмены",
                    "Press a hotkey or Esc to cancel",
                )));
                if let Some(plan) = self.transfer.as_ref().filter(|plan| plan.target == cmd) {
                    let expected = plan.clone();
                    row = row.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .py_1()
                            .child(format!(
                                "{} {} «{}»",
                                display_chord(&plan.chord),
                                lang.text("уже назначено", "is assigned to"),
                                plan.owner
                            ))
                            .child(
                                div()
                                    .id(("key-transfer", i))
                                    .tab_index(0)
                                    .role(Role::Button)
                                    .aria_label(format!(
                                        "{} · {} · {title}",
                                        lang.text("Переназначить", "Reassign"),
                                        display_chord(&plan.chord)
                                    ))
                                    .focus_visible(|d| d.underline())
                                    .cursor_pointer()
                                    .rounded_md()
                                    .bg(selected)
                                    .px_2()
                                    .py_1()
                                    .child(lang.text("Переназначить", "Reassign"))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if s.transfer.as_ref() != Some(&expected)
                                            || s.capture.as_ref() != Some(&expected.target)
                                        {
                                            return;
                                        }
                                        let Some(desk) = s.desk.upgrade() else {
                                            return;
                                        };
                                        s.transfer = None;
                                        match desk
                                            .update(cx, |d, cx| d.transfer_shortcut(&expected, cx))
                                        {
                                            Ok(()) => {
                                                s.capture = None;
                                                s.error.clear();
                                            }
                                            Err(e) => s.error = e,
                                        }
                                        cx.notify();
                                    })),
                            ),
                    );
                }
                if !self.error.is_empty() {
                    row = row.child(div().text_color(rgb(0xdf647b)).child(self.error.clone()))
                }
            }
            list.push(row.into_any_element());
        }
        if self.reset_review.is_some()
            && !self
                .navigation
                .commands
                .iter()
                .any(|r| r["reviewingReset"] == true)
        {
            self.reset_review = None;
        }
        (list, count)
    }
    fn select_page(&mut self, page: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.recovery.composing(cx) {
            return;
        }
        self.navigation = Default::default();
        if page != 13 {
            self.recovery = Default::default();
        }
        self.page = page;
        self.pin_import = None;
        self.editor_import = None;
        self.type_import = None;
        self.sidebar_import = None;
        self.bookmark_import = None;
        self.ribbon_import = None;
        self.appearance_import = None;
        self.css_review = None;
        self.css_pending = None;
        self.font_slot = None;
        self.shortcut_import = None;
        self.suggestions = None;
        self.capture = None;
        self.filter = 0;
        self.chord_filter = None;
        self.shortcut_text.clear();
        if !self.shortcut_query.read(cx).value().is_empty() {
            self.shortcut_query
                .update(cx, |q, cx| q.set_value("", w, cx));
        }
        self.transfer = None;
        self.reset_review = None;
        // This transition already cleared the previous search's panels. Keep
        // a picker or filter opened by the caller before the next render.
        self.last_query.clear();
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
        } else if self.shortcut_query.read(cx).focus_handle(cx).is_focused(w)
            || self.mapping_query.read(cx).focus_handle(cx).is_focused(w)
        {
            self.body_scroll.set_offset(Point::default());
        } else if let Some((_, Some(index))) = self
            .row_focus
            .iter()
            .find(|(handle, row)| row.is_some() && handle.contains_focused(w, cx))
        {
            self.body_scroll.scroll_to_item(*index);
        } else if !self.reveal_font_focus(w, cx) && !self.reveal_command_focus(w, cx) {
            return;
        }
        w.refresh();
    }
    fn apply(&mut self, change: Setting, cx: &mut Context<Self>) {
        if matches!(change, Setting::PreviewPins | Setting::CancelPins) {
            self.pin_import = None;
            self.error.clear();
            if matches!(change, Setting::PreviewPins) {
                self.paste_palette_pins(cx);
            }
            cx.notify();
            return;
        }
        if let Setting::ImportPins(plan) = &change {
            if !self
                .pin_import
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(p, plan))
            {
                return;
            }
            self.pin_import = None;
        }
        if matches!(change, Setting::Dictionary) {
            self.dictionary.open = !self.dictionary.open;
            self.dictionary.generation = None;
            cx.notify();
            return;
        }
        if let Setting::UpdateTask(task) = change {
            self.updates
                .update(cx, |panel, cx| panel.update_task(task, self.language, cx));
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
                if self.fields[index].read(cx).is_composing() {
                    return;
                }
                let owner = desk.read(cx);
                if !Arc::ptr_eq(&self.vault_session, &owner.vault_session)
                    || (index >= 17
                        && self.destination_base[index - 17] != kind.path(&owner.workspace))
                {
                    self.error = self
                        .language
                        .text(
                            "Папка изменилась. Обновите поле.",
                            "Folder changed. Reload the field.",
                        )
                        .into();
                    cx.notify();
                    return;
                }
                self.suggestions = None;
            }
            if let Setting::SaveVaultId = change {
                let field = self.fields[23].read(cx);
                if field.is_composing() {
                    return;
                }
                let id = field.value().trim().to_owned();
                self.error = desk
                    .update(cx, |s, cx| -> vault::Result<()> {
                        if !Arc::ptr_eq(&self.vault_session, &s.vault_session)
                            || s.opening_vault.is_some()
                            || s.v.name().is_none()
                        {
                            return Err(self
                                .language
                                .text(
                                    "Хранилище изменилось. Откройте настройки заново.",
                                    "The vault changed. Reopen settings.",
                                )
                                .into());
                        }
                        vault::launch::check_vault_id(&id).map_err(|_| {
                            self.language
                                .text(
                                    "ID должен содержать 16 символов 0–9, a–f",
                                    "Enter a 16-character ID using 0–9 and a–f",
                                )
                                .to_owned()
                        })?;
                        if id != s.workspace.uri_vault_id {
                            let mut next = s.workspace.clone();
                            next.uri_vault_id = id;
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
                if self.fields[15].read(cx).is_composing()
                    || self.fields[19].read(cx).is_composing()
                {
                    return;
                }
                if !Arc::ptr_eq(&self.vault_session, &desk.read(cx).vault_session) {
                    self.error = self
                        .language
                        .text(
                            "Хранилище сменилось. Откройте настройки заново.",
                            "Vault changed. Reopen settings.",
                        )
                        .into();
                    cx.notify();
                    return;
                }
                let excluded = self.fields[15].read(cx).value().trim().to_owned();
                let files = self.fields[19].read(cx).value().to_string();
                self.error = desk
                    .update(cx, |s, cx| s.save_pair_exclusions(&excluded, &files, cx))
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
            if matches!(change, Setting::Exclusions | Setting::PreviewExclusions) {
                if self.fields[11].read(cx).is_composing()
                    || self.fields[20].read(cx).is_composing()
                {
                    return;
                }
                let owner = desk.read(cx);
                let lang = self.language;
                if !Arc::ptr_eq(&self.vault_session, &owner.vault_session) {
                    self.error = lang
                        .text(
                            "Хранилище сменилось. Откройте настройки заново.",
                            "Vault changed. Reopen settings.",
                        )
                        .into();
                    cx.notify();
                    return;
                }
                let raw = self.fields[11].read(cx).value().to_string();
                if matches!(change, Setting::PreviewExclusions) {
                    let path = self.fields[20].read(cx).value().to_string();
                    let message = if !vault::Exclusions::valid_sample(&path) {
                        lang.text(
                            "Введите путь от корня, например Проекты/План.md",
                            "Enter a vault-relative path such as Projects/Plan.md",
                        )
                        .to_string()
                    } else {
                        match vault::Exclusions::parse(&raw) {
                            Err(_) => lang
                                .text(
                                    "Проверьте пути, выражения и размер списка.",
                                    "Check paths, regular expressions and list size.",
                                )
                                .to_string(),
                            Ok(rules) => {
                                let matches = rules.matching_rules(&path);
                                if matches.is_empty() {
                                    lang.text("Путь не исключён", "Path is not excluded")
                                        .to_string()
                                } else {
                                    format!(
                                        "{} · {}",
                                        lang.text("Путь исключён", "Path excluded"),
                                        matches.join(" · ")
                                    )
                                }
                            }
                        }
                    };
                    self.exclusion_preview = Some((raw, path, message));
                    cx.notify();
                    return;
                }
                if owner.q.read(cx).is_composing() {
                    self.error = lang
                        .text("Завершите ввод в поиске.", "Finish search input first.")
                        .into();
                    cx.notify();
                    return;
                }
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
                if page == 7 && self.saved_autorun != current.workspace.journal.autorun {
                    self.error = self
                        .language
                        .text(
                            "Автооткрытие изменилось. Выберите значение заново.",
                            "Auto-open changed. Review the current value.",
                        )
                        .into();
                    cx.notify();
                    return;
                }
                if (7..=9).contains(&page)
                    && self.saved_locales[page - 7]
                        != date_languages(&current.workspace.journal)[page - 7]
                {
                    self.error = self
                        .language
                        .text(
                            "Язык дат изменился. Выберите значение.",
                            "Date language changed. Choose a value.",
                        )
                        .into();
                    cx.notify();
                    return;
                }
                if journal_range(page).any(|i| self.journal_base[i] != values[i]) {
                    self.error = self
                        .language
                        .text(
                            "Настройки изменились. Выберите значение для каждого изменённого поля",
                            "Settings changed. Resolve each changed field.",
                        )
                        .into();
                    cx.notify();
                    return;
                }
                let journal = self.edited(&current.workspace.journal, page, cx);
                self.error = desk
                    .update(cx, |s, cx| s.save_journal_form(page, journal, cx))
                    .err()
                    .unwrap_or_default();
                if self.error.is_empty() {
                    if (7..=9).contains(&page) {
                        if page == 7 {
                            self.saved_autorun = self.daily_autorun;
                        }
                        self.saved_locales[page - 7] = self.journal_locales[page - 7];
                    }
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
                        .map_or(id, |c| c.title_in(self.language));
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
                        .map_or(id, |c| c.title_in(self.language));
                    format!("{label} · {title}")
                }
                Setting::PaletteAction(_, ref title, _) => title.clone(),
                Setting::SetIndent(n) => format!("Ширина табуляции · {label} · установить {n}"),
                Setting::CursorMargin(Some(n)) => {
                    format!("Строки вокруг курсора · {label} · установить {n}")
                }
                Setting::CursorMargin(None) => {
                    format!("Строки вокруг курсора · {label} · сбросить")
                }
                Setting::InterfaceZoom(100) => self
                    .language
                    .text("Сбросить масштаб интерфейса", "Reset interface zoom")
                    .to_owned(),
                Setting::InterfaceZoom(n) => format!(
                    "{} {n}%",
                    self.language.text("Масштаб интерфейса", "Interface zoom")
                ),
                Setting::LineHeight(Some(n)) => {
                    self.language
                        .text("Межстрочный интервал", "Line height")
                        .to_owned()
                        + &format!(" {n}%")
                }
                Setting::LineHeight(None) => self
                    .language
                    .text("Сбросить межстрочный интервал", "Reset line height")
                    .to_owned(),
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
fn destination_input(raw: &str) -> String {
    let path = raw.trim().replace('\\', "/");
    match path.trim_end_matches('/') {
        "" => "/".to_owned(),
        "." => "./".to_owned(),
        value => value.to_owned(),
    }
}

impl Render for Preferences {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use Setting::*;
        let Some(d) = self.desk.upgrade() else {
            return div();
        };
        let lang = d.read(cx).appearance.language;
        if self.language != lang {
            self.language = lang;
            window.set_window_title(lang.text("Настройки — CheKakObs", "Settings — CheKakObs"));
            self.mapping_query.update(cx, |field, cx| {
                field.set_placeholder(
                    lang.text(
                        "Название на русском или английском, ID команды",
                        "Russian or English name, command ID",
                    ),
                    window,
                    cx,
                );
            });
            self.shortcut_query.update(cx, |field, cx| {
                field.set_placeholder(
                    lang.text("Найти команду или сочетание", "Find command or hotkey"),
                    window,
                    cx,
                );
            });
            self.font_query.update(cx, |input, cx| {
                input.set_placeholder(
                    lang.text("Найти установленный шрифт", "Find installed font"),
                    window,
                    cx,
                );
            });
            self.query.update(cx, |input, cx| {
                input.set_placeholder(lang.text("Поиск настроек", "Search settings"), window, cx);
            });
        }
        let pages = PAGES.map(|(ru, en)| lang.text(ru, en));
        // Refresh clean inputs after an import, MCP change or folder rename.
        // Leave drafts intact until the owner explicitly reloads the field.
        if Arc::ptr_eq(&self.vault_session, &d.read(cx).vault_session) {
            for (slot, kind) in [vault::Destination::Attachment, vault::Destination::Note]
                .into_iter()
                .enumerate()
            {
                let current = kind.path(&d.read(cx).workspace);
                let base = &mut self.destination_base[slot];
                if current == base {
                    continue;
                }
                let field = &self.fields[17 + slot];
                if field.read(cx).is_composing() {
                    continue;
                }
                let value = field.read(cx).value();
                if value.as_str() == current
                    || (!value.trim().is_empty() && destination_input(&value) == current)
                {
                    *base = current.to_owned();
                } else if value.as_str() == base {
                    *base = current.to_owned();
                    field.update(cx, |input, cx| input.set_value(base.clone(), window, cx));
                }
            }
        }
        let desk = d.read(cx);
        if match &self.capture {
            Some(hotkeys::Binding::Layout(name)) => {
                !desk.workspace.workspaces || !desk.layouts.named.contains_key(name)
            }
            Some(hotkeys::Binding::Package(id)) => {
                crate::extensions::command(&desk.workspace, id).is_none()
            }
            _ => false,
        } {
            self.capture = None;
            self.transfer = None;
            self.reset_review = None;
        }
        let a = &desk.appearance;
        let p = &desk.workspace;
        let light = a.light;
        let panel = rgb(if light { 0xf0eef5 } else { 0x22212a });
        let bg = rgb(if light { 0xffffff } else { 0x19181f });
        let fg = rgb(if light { 0x292634 } else { 0xeeeaf6 });
        let muted = rgb(if light { 0x675f75 } else { 0xb4aebe });
        let colors = accent::palette(a);
        let selected = rgb(colors.selected[usize::from(!light)]);
        let focus_color = rgb(colors.text[usize::from(!light)]);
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
                    .child(lang.text("НАСТРОЙКИ", "SETTINGS")),
            );
        let q = self.query.read(cx).value().trim().to_lowercase();
        if q != self.last_query {
            self.pin_import = None;
            self.editor_import = None;
            self.type_import = None;
            self.sidebar_import = None;
            self.bookmark_import = None;
            self.ribbon_import = None;
            self.appearance_import = None;
            self.css_review = None;
            self.css_pending = None;
            self.font_slot = None;
            self.shortcut_import = None;
            self.chord_filter = None;
            self.capture = None;
            self.transfer = None;
            self.reset_review = None;
            self.body_scroll.set_offset(Point::default());
            self.last_query.clone_from(&q);
        }
        let normalized = q.replace('ё', "е");
        for (i, title) in pages.iter().enumerate() {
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
        let link_policy = vault.as_ref().and_then(|_| desk.v.auto_links().ok());
        let mut body =
            div()
                .id(("prefs", self.page))
                .track_scroll(&self.body_scroll)
                .min_w_0()
                .flex_1()
                .whitespace_normal()
                .h_full()
                .overflow_y_scroll()
                .map(|d| if compact { d.p_3() } else { d.p_6() })
                .child(div().text_xl().mb_2().child(if q.is_empty() {
                    pages[self.page]
                } else {
                    lang.text("Результаты поиска", "Search results")
                }))
                .child(div().text_xs().text_color(muted).mb_3().child(
                    vault.clone().unwrap_or_else(|| {
                        lang.text("Хранилище не открыто", "No vault open").into()
                    }),
                ));
        #[cfg(all(test, windows))]
        super::smoke::module_clicks::observe_scroll(self.body_scroll.clone());
        if !self.error.is_empty() && self.capture.is_none() {
            body = body.child(div().text_color(rgb(0xdf647b)).child(self.error.clone()))
        }
        let on = |b| {
            if b {
                lang.text("Вкл.", "On")
            } else {
                lang.text("Выкл.", "Off")
            }
        };
        let mut rows = vec![
            (
                0,
                lang.text("Язык интерфейса", "Interface language"),
                lang.text(
                    "Для всех хранилищ. Английский перевод пока неполный.",
                    "Applies to all vaults. Some controls are still in Russian.",
                ).into(),
                lang.text("Русский → English", "English → Русский").to_owned(),
                Some(Language(lang.other())),
            ),
            (
                0,
                "CheKakObs",
                format!("{} {} · MIT · Rust + GPUI", lang.text("Версия", "Version"), env!("CARGO_PKG_VERSION")),
                "CheKakStore ↗".to_owned(),
                Some(Store),
            ),
            (0,lang.text("MCP · Только чтение", "MCP · Read only"),lang.text("Скопировать JSON для доверенного клиента. Он получит доступ к заметкам выбранной папки при запуске сервера.", "Copy the JSON configuration for a trusted client. When the server starts, the client can read notes in the selected folder.").into(),lang.text("Выбрать папку…", "Choose folder…").into(),Some(Mcp)),
            (0,lang.text("MCP · Управление отдельным окном", "MCP · Control a separate window"),lang.text("Агент сможет менять файлы и настройки, работать с буфером обмена и запускать приложения.", "The agent can change files and settings, access the clipboard and launch apps.").into(),lang.text("Выбрать папку…", "Choose folder…").into(),Some(McpWindow)),
            (
                1,
                lang.text("Тема", "Theme"),
                lang.text("Для всех хранилищ", "All vaults").into(),
                Scheme::current(a).label(lang).into(),
                Some(SetScheme(Scheme::current(a))),
            ),
            (
                1,
                lang.text("Размер текста", "Font size"),
                lang.text("Правка и чтение. Нажмите на значение для сброса.", "Editing and reading. Click the value to reset.").into(),
                if a.manual_font().is_none() && a.theme_colors.tasks(a.light).text_size().is_some() {
                    format!("{} {} px", lang.text("Тема", "Theme"), a.note_font())
                } else {
                    format!("{} px", a.note_font())
                },
                Some(Font(1)),
            ),
            (
                1,
                lang.text("Межстрочный интервал", "Line height"),
                lang.text("В процентах от размера текста заметки. Нажмите на значение для сброса.",
                    "Percentage of the note font size. Click the value to reset.").into(),
                a.line_height_percent.map_or_else(
                    || a.note_line_height().map_or_else(
                        || lang.text("Авто", "Auto").to_owned(),
                        |n| format!("{} {:.1}%", lang.text("Тема", "Theme"), n * 100.),
                    ),
                    |n| format!("{n}%"),
                ),
                Some(LineHeight(None)),
            ),
            (
                1,
                lang.text("Изменять размер текста колесом", "Adjust font size with mouse wheel"),
                if cfg!(target_os = "macos") {
                    lang.text("Cmd + колесо в заметке", "Cmd + wheel over a note")
                } else {
                    lang.text("Ctrl + колесо в заметке", "Ctrl + wheel over a note")
                }.into(),
                on(a.font_wheel).into(),
                Some(FontWheel),
            ),
            (
                1,
                lang.text("Адаптировать PDF к теме", "Adapt PDFs to theme"),
                lang.text("Затемнять страницы и миниатюры в тёмной теме", "Darken pages and thumbnails in dark mode").into(),
                on(a.pdf_adapt_theme).into(),
                Some(PdfAdaptTheme),
            ),
            (
                1,
                lang.text("Моноширинная заметка", "Monospace note"),
                lang.text("Для всех хранилищ", "All vaults").into(),
                on(a.mono).into(),
                Some(Mono),
            ),
            (
                2,
                lang.text("Лента", "Ribbon"),
                lang.text("Показывать панель действий слева", "Show the action bar on the left").into(),
                on(desk.ribbon_shown()).into(),
                Some(Ribbon),
            ),
            (
                2,
                lang.text("Строка состояния", "Status bar"),
                lang.text("Режим, статистика заметки и состояние индекса", "Note mode, statistics and index status").into(),
                on(a.status).into(),
                Some(Status),
            ),
            (
                2,
                lang.text("Заголовок главного окна", "Main window title"),
                lang.text("Показывать активную вкладку и имя хранилища в Windows", "Show the active tab and vault name in Windows").into(),
                on(!a.hide_main_window_title).into(),
                Some(MainWindowTitle),
            ),
            (
                2,
                lang.text("Масштаб интерфейса", "Interface zoom"),
                lang.text("Для всех окон приложения. Нажмите на значение для возврата к 100%.",
                    "Applies to all app windows. Click the value to reset to 100%.").into(),
                format!("{}%", a.interface_zoom()),
                Some(InterfaceZoom(100)),
            ),
        ];
        if vault.is_some() {
            rows.extend([
                (
                    2,
                    lang.text("Заголовок вкладки", "Tab title bar"),
                    lang.text("Путь к заметке и переход к папкам в дереве файлов", "Show the note path and jump to folders in the file explorer").into(),
                    on(p.header).into(),
                    Some(Header),
                ),
                (
                    2,
                    lang.text("Заголовок в заметке", "Inline title"),
                    lang.text("Показывать имя файла над текстом. Нажмите на заголовок, чтобы изменить имя.", "Show the file name above the note. Click the title to rename it.").into(),
                    on(p.show_title()).into(),
                    Some(InlineTitle),
                ),
                (
                    3,
                    lang.text("Читаемая ширина", "Readable line length"),
                    lang.text("Ограничивать ширину текста", "Limit the width of the text area").into(),
                    on(p.readable).into(),
                    Some(Readable),
                ),
                (
                    3,
                    lang.text("Ширина текста", "Text width"),
                    lang.text("От 440 до 1440 пикселей. Нажмите на значение, чтобы вернуть ширину темы или 760 пикселей. Изменение включает читаемую ширину.", "Choose 440 to 1440 pixels. Click the value to restore the theme width or 760 pixels. Changing this enables readable line length.").into(),
                    p.line_width.map(|v| format!("{v} px")).or_else(|| a.theme_colors.tasks(a.light).css("--file-line-width")).unwrap_or_else(|| "760 px".into()),
                    Some(TextWidth(0)),
                ),
                (
                    3,
                    lang.text("Режим новых вкладок", "Default view for new tabs"),
                    lang.text("Как открывать существующие заметки. Новые заметки открываются для правки.", "Choose how existing notes open. Newly created notes open for editing.").into(),
                    editor_import::view_label(p.default_view, lang).into(),
                    Some(DefaultView(p.default_view)),
                ),
                (
                    3,
                    lang.text("Режим правки по умолчанию", "Default editing mode"),
                    lang.text("Действует для заметок без собственного режима. В Live Preview разметка видна на активных строках.", "Applies to notes without their own mode. Live Preview shows Markdown syntax on active lines.").into(),
                    if p.live {
                        "Live Preview"
                    } else {
                        lang.text("Исходник", "Source mode")
                    }
                    .into(),
                    Some(Live),
                ),
                (
                    3,
                    lang.text("Свойства в документе", "Properties in document"),
                    lang.text("Отображение над текстом в Live Preview и режиме чтения. Боковая панель настраивается отдельно.", "Choose how properties appear above the text in Live Preview and reading view. The sidebar has a separate setting.").into(),
                    match p.property_display {
                        vault::PropertyDisplay::Visible => lang.text("Показывать", "Show"),
                        vault::PropertyDisplay::Hidden => lang.text("Скрывать", "Hide"),
                        vault::PropertyDisplay::Source => lang.text("Исходный YAML", "Source YAML"),
                    }.into(),
                    Some(DocumentProperties(p.property_display)),
                ),
                (
                    3,
                    lang.text("Перенос строк", "Word wrap"),
                    lang.text("Переносить длинные строки по ширине окна", "Wrap long lines to fit the window").into(),
                    on(p.wrap).into(),
                    Some(Wrap),
                ),
                (
                    3,
                    lang.text("Строгие переносы строк", "Strict line breaks"),
                    lang.text("Объединять строки одного абзаца в режиме чтения, встроенных заметках и всплывающем просмотре. Для явного переноса оставьте два пробела или обратную косую черту в конце строки.", "Join lines in the same paragraph in reading view, embedded notes and page previews. End a line with two spaces or a backslash to force a line break.").into(),
                    on(p.strict_line_breaks).into(),
                    Some(StrictLineBreaks),
                ),
                (
                    3,
                    lang.text("Синхронная прокрутка", "Sync scrolling"),
                    lang.text("Прокручивать вместе видимые представления одной заметки в группах, связанных вкладках и отдельных окнах.", "Scroll visible views of the same note together across groups, linked tabs and separate windows.").into(),
                    on(p.sync_scroll).into(),
                    Some(ScrollTogether),
                ),
                (
                    3,
                    lang.text("Номера строк", "Line numbers"),
                    lang.text("Показывать номера в редакторе", "Show line numbers in the editor").into(),
                    on(p.numbers).into(),
                    Some(Numbers),
                ),
                (
                    3,
                    lang.text("Показывать направляющие отступов", "Show indentation guides"),
                    lang.text("Вертикальные линии помогают различать уровни вложенности.", "Vertical lines mark the levels of indentation.").into(),
                    on(p.show_indent_guides()).into(),
                    Some(IndentGuides),
                ),
                (
                    3,
                    lang.text("Проверка орфографии", "Spellcheck"),
                    lang.text("Подчёркивать ошибки в русском и английском тексте. Правый щелчок открывает варианты исправления.", "Underline Russian and English spelling errors. Right-click for suggestions.").into(),
                    on(p.spellcheck).into(),
                    Some(Spellcheck),
                ),
                (
                    3,
                    lang.text("Языки проверки орфографии", "Spellcheck languages"),
                    lang.text("Слова на отключённом языке пропускаются.", "Words in the other language are skipped.").into(),
                    dictionary::label(p.spelling_languages,lang).into(),
                    Some(SpellingLanguages(p.spelling_languages)),
                ),
                (
                    3,
                    lang.text("Личный словарь", "Personal dictionary"),
                    lang.text("Управляйте словами, которые проверка орфографии принимает в этом хранилище.", "Manage words accepted by spellcheck in this vault.").into(),
                    if self.dictionary.open {lang.text("Скрыть","Hide")} else {lang.text("Изменить","Manage")}.into(),
                    vault.is_some().then_some(Dictionary),
                ),
                (
                    3,
                    lang.text("Лицензии словарей", "Spelling licenses"),
                    lang.text("Spellbook и словари русского и английского языков.", "Spellbook and the Russian and English dictionaries.").into(),
                    lang.text("Копировать", "Copy").into(),
                    Some(SpellingNotices),
                ),
                (
                    3,
                    lang.text("Сворачивание заголовков", "Fold heading"),
                    lang.text("Сворачивать содержимое раздела стрелкой у заголовка.", "Collapse a section with the arrow beside its heading.").into(),
                    on(p.folding().headings).into(),
                    Some(FoldHeading),
                ),
                (
                    3,
                    lang.text("Сворачивание отступов", "Fold indent"),
                    lang.text("Сворачивать пункты списка и вложенные строки обычного текста.", "Collapse list items and indented lines of plain text.").into(),
                    on(p.folding().indents).into(),
                    Some(FoldIndent),
                ),
                (
                    3,
                    lang.text("Показывать пробелы и табуляцию", "Show whitespace"),
                    lang.text("Отмечать пробелы точками, а табуляцию стрелками.", "Mark spaces with dots and tabs with arrows.").into(),
                    on(p.show_whitespace).into(),
                    Some(Whitespace),
                ),
                (
                    3,
                    lang.text("Строки вокруг курсора", "Lines around cursor"),
                    lang.text("Запас строк при прокрутке за курсором. Нажмите на значение для возврата к автоматическому отступу.", "Keep this many lines visible around the cursor while scrolling. Click the value to restore automatic spacing.").into(),
                    p.cursor_margin.map_or_else(||lang.text("Авто", "Auto").into(), |n|n.to_string()),
                    Some(CursorMargin(None)),
                ),
                (
                    3,
                    lang.text("Прокрутка за последнюю строку", "Scroll past end"),
                    lang.text("Оставлять свободное место под концом заметки в редакторе.", "Leave space below the last line in the editor.").into(),
                    on(p.allow_scroll_past_end()).into(),
                    Some(ScrollPastEnd),
                ),
                (
                    3,
                    lang.text("Автозакрытие скобок и кавычек", "Auto-pair brackets and quotes"),
                    lang.text("При вводе открывающего символа добавлять закрывающий рядом с курсором.", "Insert the closing character next to the cursor when you type the opening character.").into(),
                    on(p.auto_close).into(),
                    Some(AutoClose),
                ),
                (
                    3,
                    lang.text("Парные символы Markdown", "Auto-pair Markdown syntax"),
                    lang.text("Закрывать курсив, жирный текст, код, выделение и зачёркивание при вводе.", "Complete italic, bold, code, highlight and strikethrough markers as you type.").into(),
                    on(p.pair_markdown()).into(),
                    Some(PairMarkdown),
                ),
                (
                    3,
                    lang.text("Преобразовывать HTML в Markdown", "Convert pasted HTML to Markdown"),
                    lang.text("При вставке из браузера сохранять форматирование и ссылки. Для обычного текста выберите «Вставить без преобразований».", "Keep formatting and links when pasting from a browser. Use Paste as plain text to skip conversion.").into(),
                    on(p.convert_html()).into(),
                    Some(ConvertHtml),
                ),
                (
                    3,
                    lang.text("Умные списки", "Smart lists"),
                    lang.text("Автоматически продолжать списки и менять отступы пунктов.", "Continue lists and adjust item indentation automatically.").into(),
                    on(p.smart_lists_enabled()).into(),
                    Some(SmartLists),
                ),
                (
                    3,
                    lang.text("Клавиши Vim", "Vim key bindings"),
                    lang.text("В заметках нажмите i для ввода, Esc для команд, v для выделения. Поддерживаются основные команды Vim.", "In notes press i to insert, Esc for commands and v to select. Supports basic Vim commands.").into(),
                    on(p.vim_mode).into(),
                    Some(Vim),
                ),
                (
                    3,
                    lang.text("Обрамлять выделенный текст", "Surround selected text"),
                    lang.text("Сохранять выделение внутри скобок, кавычек, обратных апострофов и включённых пар Markdown.", "Keep the selection inside brackets, quotes, backticks and enabled Markdown pairs.").into(),
                    on(p.auto_surround).into(),
                    Some(AutoSurround),
                ),
                (
                    3,
                    lang.text("Ширина табуляции", "Tab size"),
                    lang.text("От 1 до 8 пробелов. Нажмите на значение, чтобы вернуть 4.", "Choose 1 to 8 spaces. Click the value to restore 4.").into(),
                    p.indent.to_string(),
                    Some(SetIndent(4)),
                ),
                (
                    3,
                    lang.text("Символ табуляции", "Indent with tabs"),
                    lang.text("Использовать табуляцию вместо пробелов", "Use tab characters instead of spaces").into(),
                    on(p.hard_tabs).into(),
                    Some(Hard),
                ),
                (
                    13,
                    lang.text("Интервал снимков заметок", "Note snapshot interval"),
                    lang.text("Только для автосохранения Markdown. Запись заметки и черновика не откладывается. Между снимками отдельные правки в истории не сохраняются.", "For Markdown autosaves only. Notes and drafts are still saved immediately. Edits between snapshots have no separate history entries.").into(),
                    if p.snapshot_interval.every_save() {
                        lang.text("При каждом сохранении", "Every save").into()
                    } else {
                        format!("{} {}",p.snapshot_interval.minutes(),lang.text("мин", "min"))
                    },
                    Some(SnapshotInterval(p.snapshot_interval.next_period())),
                ),
                (
                    13,
                    lang.text("Срок хранения версий", "Version retention"),
                    lang.text("Изменение срока отключает автоочистку. Последний снимок и черновики сохраняются.", "Changing retention disables automatic cleanup. The latest snapshot and drafts are preserved.").into(),
                    p.retention.label_in(lang).into(),
                    Some(Retention),
                ),
                (
                    4,
                    lang.text("Показывать все расширения", "Show all file extensions"),
                    lang.text(
                        "Показывать другие файлы в дереве и при поиске вложений через быстрый переход. Enter показывает расположение файла.",
                        "Include other files in the explorer and quick attachment search. Enter shows their location in the file manager.",
                    ).into(),
                    on(p.show_other_files).into(),
                    Some(ShowOtherFiles),
                ),
                (
                    4,
                    lang.text("Формат новых ссылок", "New link format"),
                    lang.text("Как указывать путь при вставке ссылки", "Choose the path format for new links").into(),
                    lang.text(p.links.path.label(), match p.links.path {
                        vault::LinkPath::Shortest => "Shortest unique path",
                        vault::LinkPath::Relative => "Relative to note",
                        vault::LinkPath::Vault => "Absolute path in vault",
                    }).into(),
                    Some(LinkPath),
                ),
                (
                    4,
                    lang.text("Использовать вики-ссылки", "Use Wikilinks"),
                    lang.text("Если выключено, вставлять ссылки Markdown", "Use Markdown links when disabled").into(),
                    on(!p.links.markdown).into(),
                    Some(Wikilinks),
                ),
                (
                    4,
                    lang.text("Обновлять внутренние ссылки", "Automatically update internal links"),
                    lang.text("При переименовании и переносе Markdown", "When renaming or moving Markdown files").into(),
                    match link_policy {
                        Some(true) => lang.text("Всегда", "Always"),
                        Some(false) => lang.text("Спрашивать", "Ask"),
                        None => lang.text("Недоступно", "Unavailable"),
                    }
                    .into(),
                    link_policy.map(Links),
                ),
                (
                    4,
                    lang.text("Удаление файлов", "File deletion"),
                    lang.text("Подтверждение и локальная корзина", "Confirmation and local trash").into(),
                    String::new(),
                    None,
                ),
                (
                    6,
                    lang.text("Случайная заметка", "Random note"),
                    lang.text("Открывать заметку наугад", "Open a random note").into(),
                    on(p.journal.random).into(),
                    Some(RandomNote),
                ),
                (
                    6,
                    lang.text("Уникальная заметка", "Unique note creator"),
                    lang.text("Создавать заметку с отметкой времени", "Create a note with a timestamp").into(),
                    on(p.journal.unique).into(),
                    Some(UniqueNote),
                ),
                (
                    6,
                    lang.text("Ежедневные заметки", "Daily notes"),
                    lang.text("Открывать заметку за день", "Open the note for a day").into(),
                    on(p.journal.daily).into(),
                    Some(Daily),
                ),
                (
                    6,
                    lang.text("Шаблоны", "Templates"),
                    lang.text("Вставлять шаблоны, дату и время", "Insert templates, dates and times").into(),
                    on(p.journal.templates).into(),
                    Some(Templates),
                ),
                (
                    6,
                    lang.text("Свойства", "Properties"),
                    lang.text("Показать свойства заметки справа", "Show note properties on the right").into(),
                    on(p.properties).into(),
                    Some(Properties),
                ),
                (
                    6,
                    lang.text("Теги", "Tags"),
                    lang.text("Дерево тегов и поиск по заметкам", "Browse the tag tree and search notes").into(),
                    on(p.tags).into(),
                    Some(Tags),
                ),
                (
                    6,
                    lang.text("Палитра команд", "Command palette"),
                    lang.text("Поиск доступных команд и сочетаний клавиш", "Find available commands and hotkeys").into(),
                    on(p.palette).into(),
                    Some(Palette),
                ),
                (
                    6,
                    lang.text("Диктофон", "Audio recorder"),
                    lang.text("Записывать звук и добавлять WAV или FLAC в активную заметку", "Record and attach WAV or FLAC audio to the active note").into(),
                    on(p.recorder).into(),
                    Some(Recorder),
                ),
                (
                    6,
                    lang.text("Публикация", "Publish"),
                    lang.text("Собирать локальный сайт без отправки в сеть", "Build a local site without uploading it").into(),
                    on(p.publish).into(),
                    Some(Publish),
                ),
                (
                    6,
                    lang.text("Синхронизация", "Sync"),
                    lang.text("Сравнивать заметки и выбранные вложения в двух локальных папках", "Compare notes and selected attachments in two local folders").into(),
                    on(p.pairing).into(),
                    Some(Pair),
                ),
                (
                    6,
                    lang.text("Веб-просмотр", "Web viewer"),
                    match desk.network_page_count() {
                        (0, _) => lang.text("Открывать веб-ссылки во вкладках", "Open web links in tabs").into(),
                        (pages, windows) => editor_import::web_notice(lang, pages, windows),
                    },
                    on(p.web).into(),
                    Some(Web),
                ),
                (
                    6,
                    lang.text("Слайды", "Slides"),
                    lang.text("Показывать заметку как презентацию", "Present a note as slides").into(),
                    on(p.slides).into(),
                    Some(Slides),
                ),
                (
                    6,
                    lang.text("Компоновщик заметок", "Note composer"),
                    lang.text("Извлекать выделение и объединять файлы", "Extract selections and merge files").into(),
                    on(p.composer).into(),
                    Some(Composer),
                ),
                (
                    6,
                    lang.text("После извлечения", "After extraction"),
                    lang.text("Что оставить вместо выделенного текста", "Choose what replaces the selected text").into(),
                    match p.extract_replacement {
                        vault::Replacement::Link => lang.text("Ссылка", "Link"),
                        vault::Replacement::Embed => lang.text("Встраивание", "Embed"),
                        vault::Replacement::Empty => lang.text("Ничего", "Nothing"),
                    }
                    .into(),
                    Some(ExtractReplacement),
                ),
                (
                    6,
                    lang.text("Слэш-команды", "Slash commands"),
                    lang.text("Введите / в начале строки или после пробела", "Type / at the start of a line or after a space").into(),
                    on(p.slash).into(),
                    Some(Slash),
                ),
                (
                    6,
                    lang.text("Предпросмотр страницы", "Page preview"),
                    lang.text("Показывать заметку при наведении на ссылку", "Preview notes when hovering over links").into(),
                    on(p.page_preview).into(),
                    Some(PagePreview),
                ),
                (
                    6,
                    if cfg!(target_os = "macos") {
                        lang.text("Предпросмотр только с ⌘", "Require ⌘ for previews")
                    } else {
                        lang.text("Предпросмотр только с Ctrl", "Require Ctrl for previews")
                    },
                    if cfg!(target_os = "macos") {
                        lang.text("В редакторе ⌘ нужен всегда", "The editor always requires ⌘")
                    } else {
                        lang.text("В редакторе Ctrl нужен всегда", "The editor always requires Ctrl")
                    }.into(),
                    on(p.preview_ctrl).into(),
                    Some(PreviewCtrl),
                ),
                (
                    6,
                    lang.text("Сноски", "Footnotes"),
                    lang.text("Список сносок активной заметки", "List footnotes in the active note").into(),
                    on(p.footnotes).into(),
                    Some(Footnotes),
                ),
                (
                    6,
                    lang.text("Структура", "Outline"),
                    lang.text("Дерево заголовков текущей заметки", "Browse the headings in the current note").into(),
                    on(p.outline).into(),
                    Some(Outline),
                ),
                (
                    6,
                    lang.text("Восстановление файлов", "File recovery"),
                    lang.text("Сохранять предыдущие версии заметок. При отключении старые снимки остаются, черновики и корзина работают.", "Keep previous versions of notes. Turning this off keeps existing snapshots, drafts and trash available.").into(),
                    on(p.recovery_enabled).into(),
                    Some(Recovery),
                ),
                (
                    6,
                    lang.text("Файловый менеджер", "File explorer"),
                    lang.text("Дерево заметок, папок и вложений", "Browse notes, folders and attachments").into(),
                    on(p.files_enabled).into(),
                    Some(FilesView),
                ),
                (
                    6,
                    lang.text("Поиск", "Search"),
                    lang.text("Поиск по хранилищу и блоки query", "Search the vault and use query blocks").into(),
                    on(p.search_enabled).into(),
                    Some(VaultSearch),
                ),
                (
                    6,
                    lang.text("Исходящие ссылки", "Outgoing links"),
                    lang.text("Ссылки из текущей заметки", "Links from the current note").into(),
                    on(p.outgoing).into(),
                    Some(OutgoingLinks),
                ),
                (
                    6,
                    lang.text("Обратные ссылки", "Backlinks"),
                    lang.text("Ссылки на заметку и упоминания без ссылки", "Links to this note and unlinked mentions").into(),
                    on(p.backlinks).into(),
                    Some(BackLinks),
                ),
                (
                    6,
                    lang.text("Быстрый переход", "Quick switcher"),
                    lang.text("Открывать заметки по имени, пути или псевдониму", "Open notes by name, path or alias").into(),
                    on(p.quick_switcher).into(),
                    Some(QuickSwitcher),
                ),
                (
                    6,
                    lang.text("Только существующие файлы", "Existing files only"),
                    hotkeys::display_chord(lang.text("Отключить создание заметок через Shift+Enter в быстром переходе", "Disable creating notes with Shift+Enter in the quick switcher")),
                    on(p.quick_existing_only).into(),
                    Some(QuickExistingOnly),
                ),
                (
                    6,
                    lang.text("Показывать вложения", "Show attachments"),
                    lang.text("Включать PDF, изображения, аудио и видео в быстрый переход и его недавние файлы", "Include PDFs, images, audio and video in the quick switcher and its recent files").into(),
                    on(p.quick_attachments).into(),
                    Some(QuickAttachments),
                ),
                (
                    6,
                    lang.text("Рабочие пространства", "Workspaces"),
                    lang.text("Сохранять и открывать именованные раскладки", "Save and open named layouts").into(),
                    on(p.workspaces).into(),
                    Some(Workspaces),
                ),
                (
                    6,
                    lang.text("Граф", "Graph view"),
                    lang.text("Показывать связи хранилища или текущей заметки", "Explore connections in the vault or the current note").into(),
                    on(p.graph).into(),
                    Some(GraphView),
                ),
                (
                    6,
                    lang.text("Закладки", "Bookmarks"),
                    lang.text("Файлы, папки, разделы, блоки и поисковые запросы", "Files, folders, headings, blocks and searches").into(),
                    on(p.bookmarks_enabled).into(),
                    Some(Bookmarks),
                ),
                (
                    6,
                    lang.text("Базы (Bases)", "Bases"),
                    file_modules::Kind::Bases.description(desk, cx,
                        lang.text("Таблицы и фильтры из файлов .base", "Tables and filters from .base files")),
                    on(p.bases).into(),
                    Some(Bases),
                ),
                (
                    6,
                    lang.text("Холст (Canvas)", "Canvas"),
                    file_modules::Kind::Canvas.description(desk, cx,
                        lang.text("Просмотр карточек и связей в файлах .canvas", "View cards and connections in .canvas files")),
                    on(p.canvas).into(),
                    Some(Canvas),
                ),
                (
                    6,
                    lang.text("Счётчик слов", "Word count"),
                    lang.text("Слова и символы в строке состояния", "Show word and character counts in the status bar").into(),
                    on(p.words).into(),
                    Some(Words),
                ),
                (3,lang.text("Обратные ссылки в документе", "Backlinks in document"),lang.text("Показывать ссылки и упоминания под заметками при открытии. Требуется модуль «Обратные ссылки».", "Show links and mentions below notes when opened. Requires the Backlinks plugin.").into(),on(p.document_backlinks).into(),Some(DocumentBacklinks)),
            ]);
        }
        if vault.is_some() {
            rows.push((
                2,
                lang.text("Кнопки ленты", "Ribbon buttons"),
                lang.text("Порядок и видимость для этого хранилища. Кнопки можно перетаскивать на самой ленте.", "Set the order and visibility for this vault. You can also drag buttons on the ribbon.").into(),
                lang.text("Сбросить", "Reset").into(),
                Some(RibbonItem(ribbon::Edit::Reset)),
            ));
            for (position, item) in ribbon::items(desk).into_iter().enumerate() {
                let cmd = item.command;
                let visible = !desk.ribbon_hidden().contains(cmd.id);
                let state = if !desk.enabled(&cmd.action()) {
                    lang.text("Команда сейчас недоступна", "Command currently unavailable")
                } else if !desk.ribbon_shown() {
                    lang.text("Лента отключена", "Ribbon disabled")
                } else if visible {
                    lang.text("Показано", "Visible")
                } else {
                    lang.text("Скрыто", "Hidden")
                };
                rows.push((
                    2,
                    cmd.title_in(lang),
                    format!(
                        "{} · {} · {state}",
                        lang.text("Лента", "Ribbon"),
                        position + 1
                    ),
                    if visible {
                        lang.text("Скрыть", "Hide")
                    } else {
                        lang.text("Вернуть", "Restore")
                    }
                    .into(),
                    Some(RibbonItem(ribbon::Edit::Show(cmd.id, !visible))),
                ));
            }
        }
        rows.push((
            1,
            lang.text("Цвет акцента", "Accent color"),
            format!(
                "{} · {}",
                lang.text("Для всех хранилищ", "All vaults"),
                if colors.id == "custom" {
                    &a.accent
                } else {
                    colors.label(lang)
                }
            ),
            colors.label(lang).into(),
            Some(if colors.id == "custom" {
                CustomAccent(a.accent.clone())
            } else {
                Accent(colors.id)
            }),
        ));
        rows.push((
            15,
            lang.text("Манифест Obsidian", "Obsidian manifest"),
            lang.text(
                "Проверить поля manifest.json. Код плагина не загружается.",
                "Check manifest.json fields without loading plugin code.",
            )
            .into(),
            lang.text("Проверить…", "Check…").into(),
            Some(InspectManifest),
        ));
        if vault.is_some() {
            rows.push((
                15,
                lang.text("Пакеты команд CheKakObs", "CheKakObs command packages"),
                lang.text("Локальный JSON с командами для палитры. После импорта пакет выключен.", "Import palette commands from a local JSON file. New packages are disabled by default.").into(),
                lang.text("Импорт…", "Import…").into(),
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
                        .map(|c| format!("{} → {}", c.name, c.action.describe_for(lang)))
                        .collect::<Vec<_>>()
                        .join("\n")
                );
                let key = item.key();
                rows.push((
                    15,
                    if item.enabled {
                        lang.text("Пакет включён", "Package enabled")
                    } else {
                        lang.text("Пакет выключен", "Package disabled")
                    },
                    desc,
                    if item.enabled {
                        lang.text("Выключить", "Disable")
                    } else {
                        lang.text("Включить", "Enable")
                    }
                    .into(),
                    Some(SetPackage(key, false)),
                ));
                rows.push((
                    15,
                    lang.text("Обновить пакет", "Update package"),
                    format!(
                        "{} · {} · {}",
                        package.name,
                        package.version,
                        lang.text(
                            "Выберите новый JSON. После обновления пакет будет выключен",
                            "Choose a newer JSON file. The updated package will be disabled"
                        )
                    ),
                    lang.text("Обновить…", "Update…").into(),
                    Some(UpdatePackage(key)),
                ));
                rows.push((
                    15,
                    lang.text("Удалить пакет", "Remove package"),
                    format!(
                        "{} · {}",
                        package.name,
                        lang.text(
                            "Из настроек хранилища вместе с сочетаниями и закреплениями",
                            "Removes shortcuts and pins from vault settings"
                        )
                    ),
                    lang.text("Удалить…", "Remove…").into(),
                    Some(SetPackage(key, true)),
                ));
            }
        }
        if vault.is_some() {
            use vault::pair::MediaKind::*;
            for (kind, title, desc) in [
                (
                    Image,
                    lang.text("Изображения", "Images"),
                    "JPEG, PNG, GIF, SVG, WebP, AVIF, BMP",
                ),
                (Pdf, lang.text("Документы PDF", "PDF documents"), "PDF"),
                (
                    Audio,
                    lang.text("Аудио", "Audio"),
                    "MP3, OGG, Opus, WAV, M4A, FLAC",
                ),
                (
                    Video,
                    lang.text("Видео", "Video"),
                    "MP4, WebM, 3GP, OGV, MOV, MKV",
                ),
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
        let updates = self.updates.read(cx);
        let check = |task| (!updates.busy).then_some(UpdateTask(task));
        rows.push((
            16,
            lang.text("Стабильные выпуски", "Stable releases"),
            format!(
                "{} {} · {}. {}",
                lang.text("Версия", "Version"),
                crate::updates::CURRENT,
                crate::updates::TARGET,
                lang.text(
                    "Проверка вручную через GitHub. Файлы хранилища не отправляются.",
                    "Check GitHub manually. Vault files stay on this device."
                )
            ),
            lang.text("Проверить", "Check").into(),
            check(updates::Task::Check(false)),
        ));
        rows.push((
            16,
            lang.text("Предварительные выпуски", "Pre-releases"),
            lang.text(
                "Включить пререлизы только в эту ручную проверку. Автообновление на них отключено.",
                "Include pre-releases in this manual check only. Automatic updates to them are disabled.",
            )
            .into(),
            lang.text("Проверить все", "Check all").into(),
            check(updates::Task::Check(true)),
        ));
        {
            #[cfg(target_os="linux")]
            let mut description=lang.text("Сверить файлы комплекта и архитектуру программ с локальным списком SHA256SUMS. Издатель не проверяется.","Compare installed files against the local SHA256SUMS and check executable architectures. Publisher identity is not verified.").to_owned();
            #[cfg(target_os="macos")]
            let mut description=lang.text("Проверить целостность пакета .app системной утилитой codesign, архитектуру программ и наличие ресурсов. Издатель не проверяется.","Check the app bundle with codesign, inspect executable architectures and check for required resources. Publisher identity is not verified.").to_owned();
            #[cfg(windows)]
            let mut description = lang.text(
                "Сверить основные файлы, сведения о кандидате и лицензии с SHA256SUMS без сети. Сверка не подтверждает издателя. Список DLL и привязки текущего пользователя приведены для справки.",
                "Check core files, candidate metadata and license notices against SHA256SUMS offline. This does not verify the publisher. DLL availability and per-user registrations are advisory.",
            ).to_owned();
            if let Some(result) = &updates.installation {
                description.push('\n');
                description.push_str(&result.summary(lang));
            }
            rows.push((
                16,
                lang.text("Файлы установки", "Installation files"),
                description,
                if updates.inspecting_install() {
                    lang.text("Сверяем…", "Checking…")
                } else {
                    lang.text("Сверить файлы", "Check files")
                }
                .into(),
                check(updates::Task::InspectInstall),
            ));
        }
        let status = if updates.message.is_empty() {
            lang.text(
                "Приложение не загружает и не устанавливает обновления автоматически.",
                "The app does not download or install updates automatically.",
            )
            .to_owned()
        } else {
            updates.message.clone()
        };
        rows.push((
            16,
            lang.text("Выпуски на GitHub", "GitHub releases"),
            status,
            lang.text("Открыть ↗", "Open ↗").into(),
            check(updates::Task::Visit),
        ));
        if let Some(report) = &updates.report
            && let Some(release) = &report.latest
        {
            if let Some(platform) = &report.fallback {
                let channel = if platform.preview {
                    lang.text("предварительный", "pre-release")
                } else {
                    lang.text("стабильный", "stable")
                };
                rows.push((
                    16,
                    lang.text("Обновление для этой платформы", "Update for this platform"),
                    format!("{} · {channel} · {}", platform.tag, crate::updates::TARGET),
                    lang.text("Открыть выпуск ↗", "Open release ↗").into(),
                    check(updates::Task::VisitPlatform),
                ));
            }
            if let Some(asset) = report.platform_update().and_then(|r| r.recommended()) {
                rows.push((
                    16,
                    lang.text("Пакет для этой сборки", "Package for this build"),
                    format!(
                        "{} · {:.1} {}",
                        asset.name,
                        asset.size as f64 / 1048576.0,
                        lang.text("МиБ", "MiB")
                    ),
                    lang.text("Копировать имя", "Copy name").into(),
                    check(updates::Task::CopyName),
                ));
                rows.push((
                    16,
                    lang.text("SHA-256 пакета", "Package SHA-256"),
                    asset.digest.clone(),
                    lang.text("Копировать SHA-256", "Copy SHA-256").into(),
                    check(updates::Task::CopyDigest),
                ));
                rows.push((
                    16,
                    lang.text("Прямая ссылка на пакет", "Direct package link"),
                    lang.text(
                        "Откройте ссылку в браузере для скачивания. Затем сверьте файл здесь.",
                        "Open the link in your browser to download the package, then verify the file here.",
                    ).into(),
                    lang.text("Копировать ссылку", "Copy link").into(),
                    check(updates::Task::CopyDownloadUrl),
                ));
            }
            let files = report
                .fallback
                .iter()
                .chain(&report.latest)
                .flat_map(|r| {
                    r.assets.iter().map(move |a| {
                        format!("{} · {} · {}", r.tag, a.platform_label(lang), a.name)
                    })
                })
                .collect::<Vec<_>>()
                .join("\n");
            let info = if files.is_empty() {
                format!(
                    "{} · {}",
                    release.tag,
                    lang.text(
                        "Нет установочных файлов с SHA-256.",
                        "No installers with SHA-256 checksums."
                    )
                )
            } else {
                format!(
                    "{}\n{files}",
                    lang.text("Выберите скачанный файл с исходным именем. Сравнение с GitHub не подтверждает подпись издателя.",
                        "Select the downloaded file with its original name. Comparing with GitHub does not verify the publisher’s signature.")
                )
            };
            rows.push((
                16,
                lang.text("Проверка SHA-256", "SHA-256 verification"),
                info,
                lang.text("Выбрать файл…", "Choose file…").into(),
                if files.is_empty() {
                    None
                } else {
                    check(updates::Task::Verify)
                },
            ));
        }
        if vault.is_some() && p.recorder {
            use crate::recorder::Microphone;
            let (current, next) = match p.recording_format {
                vault::RecordingFormat::Wav => ("WAV → FLAC", vault::RecordingFormat::Flac),
                vault::RecordingFormat::Flac => ("FLAC → WAV", vault::RecordingFormat::Wav),
            };
            rows.push((
                6,
                lang.text("Формат записи", "Recording format"),
                lang.text(
                    "FLAC сжимает звук без потерь. Черновики сохраняются в WAV.",
                    "FLAC compresses audio losslessly. Drafts are stored as WAV.",
                )
                .into(),
                current.into(),
                (!desk.audio.saving && !desk.audio.capturing()).then_some(RecorderFormat(next)),
            ));
            let state = &desk.audio.inputs;
            let system = lang.text("Системный микрофон", "System microphone");
            let enabled = !desk.audio.busy() && !state.pending;
            let action = |op| enabled.then_some(RecorderInput(state.version, op));
            let selected = state.selected.as_deref().unwrap_or(system);
            let mut description = format!(
                "{} · {selected}",
                lang.text("Вход на время сеанса", "Input for this session")
            );
            if let Some(message) = &state.message {
                description.push_str(&format!(" · {message}"));
            }
            rows.push((
                6,
                lang.text("Микрофон диктофона", "Recorder microphone"),
                description,
                if state.pending {
                    lang.text("Поиск…", "Scanning…")
                } else {
                    lang.text("Найти устройства", "Scan inputs")
                }
                .to_owned(),
                action(Microphone::Scan),
            ));
            if state.selected.is_some() {
                rows.push((
                    6,
                    system,
                    lang.text(
                        "Использовать устройство ввода по умолчанию",
                        "Use the default input device",
                    )
                    .into(),
                    lang.text("Выбрать", "Select").into(),
                    action(Microphone::Select(None)),
                ));
            }
            for (index, (name, unique)) in state.items.iter().enumerate() {
                let chosen = state.selected.as_ref() == Some(name);
                let label = if !unique {
                    lang.text("Совпадают имена", "Duplicate names")
                } else if chosen {
                    lang.text("Выбран", "Selected")
                } else {
                    lang.text("Выбрать", "Select")
                };
                rows.push((
                    6,
                    lang.text("Микрофон", "Microphone"),
                    name.clone(),
                    label.to_owned(),
                    action(Microphone::Select(Some(index))).filter(|_| *unique && !chosen),
                ));
            }
        }
        let show_appearance = self.page == 1 && q.is_empty();
        let show_fonts=!q.is_empty() && ("шрифт гарнитура интерфейс текст заметки код моноширинный font family typeface interface note text monospace code".contains(&q)
            || crate::fonts::Family::ALL.iter().any(|f| f.current(a).to_lowercase().contains(&q)
                || f.order(a).iter().any(|name| name.to_lowercase().contains(&q))));
        let mut font_count = 0;
        if show_fonts {
            body = body.child(self.font_panel(a, selected, muted, cx));
        }
        if show_appearance {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .when(
                        self.font_slot.is_none() && self.appearance_import.is_none(),
                        |el| el.child(self.css_panel(a, selected, muted, cx)),
                    )
                    .when(
                        self.font_slot.is_none()
                            && self.css_review.is_none()
                            && self.css_pending.is_none(),
                        |el| el.child(self.appearance_import_panel(selected, muted, cx)),
                    )
                    .when(
                        self.appearance_import.is_none()
                            && self.css_review.is_none()
                            && self.css_pending.is_none(),
                        |el| el.child(self.font_panel(a, selected, muted, cx)),
                    ),
            );
            if let Some(slot) = self.font_slot {
                let samples = self.font_samples(slot, a, selected, cx);
                font_count = samples.len();
                body = body.children(samples);
            }
        }
        let show_import = matches!(self.page, 2 | 3 | 6) && q.is_empty() && vault.is_some();
        if show_import && self.page == 2 {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .when(
                        self.sidebar_import.is_none() && self.ribbon_import.is_none(),
                        |el| el.child(self.bookmark_import_panel(selected, muted, cx)),
                    )
                    .when(
                        self.sidebar_import.is_none() && self.bookmark_import.is_none(),
                        |el| el.child(self.ribbon_import_panel(selected, muted, cx)),
                    )
                    .when(
                        self.ribbon_import.is_none() && self.bookmark_import.is_none(),
                        |el| el.child(self.sidebar_import_panel(selected, muted, cx)),
                    ),
            );
        } else if show_import && self.page == 6 {
            body = body.child(self.editor_import_panel(selected, muted, cx));
        } else if show_import {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .when(self.type_import.is_none(), |el| {
                        el.child(self.editor_import_panel(selected, muted, cx))
                    })
                    .when(self.editor_import.is_none(), |el| {
                        el.child(self.type_import_panel(selected, muted, cx))
                    }),
            );
        }
        let heading_count = 2
            + usize::from(!self.error.is_empty() && self.capture.is_none())
            + usize::from(show_import || show_appearance || show_fonts)
            + font_count;
        for (_, index) in &mut self.row_focus {
            *index = None;
        }
        self.row_focus
            .resize_with(rows.len(), || (cx.focus_handle(), None));
        self.navigation.commands.clear();
        self.navigation.rows.clear();
        let module_counts = if self.page == 6 || !q.is_empty() {
            crate::command_modules::counts(desk)
        } else {
            Default::default()
        };
        self.dictionary.row = None;
        self.navigation.page = Some(self.page);
        let mut total = 0;
        for (i, (page, title, desc, value, action)) in rows.into_iter().enumerate() {
            if if q.is_empty() {
                self.page != page
            } else {
                !(matches!(action, Some(Language(_)))
                    && "язык интерфейса русский английский language russian english"
                        .contains(&normalized))
                    && !action
                        .as_ref()
                        .and_then(Setting::owner)
                        .is_some_and(|owner| {
                            owner.matches_key(
                                normalized.strip_prefix("module:").unwrap_or(&normalized),
                            ) || owner
                                .title(lang.other())
                                .to_lowercase()
                                .replace('ё', "е")
                                .contains(&normalized)
                        })
                    && !format!("{} {title} {desc} {value}", pages[page])
                        .to_lowercase()
                        .replace('ё', "е")
                        .contains(&normalized)
            } {
                continue;
            }
            let dictionary_row = matches!(action, Some(Dictionary));
            if dictionary_row {
                self.dictionary.row = Some(i);
            }
            self.row_focus[i].1 = Some(heading_count + total);
            let module = action.as_ref().and_then(Setting::module_setting);
            let command_count = module
                .and_then(|key| module_counts.get(key).copied())
                .unwrap_or_default();
            self.navigation.rows.push(agent::Row {
                index: i,
                page,
                title: title.to_string(),
                has_control: action.is_some(),
                module,
                command_count,
            });
            total += 1;
            let mut row = div()
                .track_focus(&self.row_focus[i].0)
                .when(self.row_focus[i].0.is_focused(window), |r| r.bg(selected))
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
                        .when(!q.is_empty(), |d| {
                            d.child(
                                div()
                                    .id(("prefs-result-page", i))
                                    .tab_index(0)
                                    .role(Role::Button)
                                    .aria_label(format!("{} · {title}", pages[page]))
                                    .focus_visible(|d| d.underline())
                                    .text_xs()
                                    .text_color(focus_color)
                                    .cursor_pointer()
                                    .hover(|d| d.underline())
                                    .child(format!("{} ›", pages[page]))
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        cx.stop_propagation();
                                        s.show_result(i, w, cx);
                                    })),
                            )
                        })
                        .child(title)
                        .child(div().text_xs().text_color(muted).child(desc))
                        .when_some(module.filter(|_| command_count.total > 0), |d, key| {
                            let mut links = div().flex().flex_wrap().gap_x_3();
                            for (category, count, label) in [
                                (
                                    "all",
                                    command_count.total,
                                    lang.text("Горячие клавиши", "Hotkeys"),
                                ),
                                (
                                    "assigned",
                                    command_count.assigned,
                                    lang.text("Назначено", "Assigned"),
                                ),
                                (
                                    "conflicts",
                                    command_count.conflicts,
                                    lang.text("Конфликты", "Conflicts"),
                                ),
                                (
                                    "disabled",
                                    command_count.disabled,
                                    lang.text("Отключено", "Disabled"),
                                ),
                            ] {
                                if count == 0 {
                                    continue;
                                }
                                let link = format!("{label} · {count} ›");
                                let button = if category == "all" {
                                    "module-commands"
                                } else {
                                    category
                                };
                                links = links.child(
                                    div()
                                        .id((button, i))
                                        .tab_index(0)
                                        .role(Role::Button)
                                        .aria_label(format!("{title} · {link}"))
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(focus_color)
                                        .focus_visible(|d| d.underline())
                                        .hover(|d| d.underline())
                                        .child(link)
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            cx.stop_propagation();
                                            if s.query.read(cx).is_composing()
                                                || s.recovery.composing(cx)
                                            {
                                                return;
                                            }
                                            s.select_page(5, w, cx);
                                            let filter = hotkeys::SHORTCUT_CATEGORIES
                                                .iter()
                                                .position(|k| *k == category)
                                                .unwrap_or_default();
                                            s.filter_shortcuts(filter, None, cx);
                                            let query = format!("module:{key} ");
                                            s.shortcut_text = query.clone();
                                            s.shortcut_query.update(cx, |q, cx| {
                                                q.set_value(query, w, cx);
                                                q.focus(w, cx);
                                            });
                                            cx.notify();
                                        })),
                                );
                            }
                            d.child(links)
                        }),
                );
            if let Some(action) = action {
                let controls = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .justify_end();
                let editor_switch = matches!(
                    action,
                    Readable
                        | Wrap
                        | StrictLineBreaks
                        | ScrollTogether
                        | Numbers
                        | IndentGuides
                        | Whitespace
                        | ScrollPastEnd
                        | AutoClose
                        | PairMarkdown
                        | ConvertHtml
                        | SmartLists
                        | Vim
                        | Spellcheck
                        | FoldHeading
                        | FoldIndent
                        | AutoSurround
                        | Hard
                        | InlineTitle
                        | Header
                );
                let controls = if editor_switch
                    || (page == 6 && !matches!(action, ExtractReplacement))
                {
                    let checked = value == on(true);
                    let toggle = gpui_component::switch::Switch::new((
                        if editor_switch {
                            "editor-setting"
                        } else {
                            "module"
                        },
                        i,
                    ))
                    .accessibility_label(title)
                    .checked(checked)
                    .color(rgb(colors.button))
                    .on_change(cx.listener(move |s, _, _, cx| s.apply(action.clone(), cx)));
                    #[cfg(all(test, windows))]
                    let focus = cx.focus_handle();
                    #[cfg(all(test, windows))]
                    let toggle = div()
                        .id(("test-module-toggle", i))
                        .track_focus(&focus)
                        .child(toggle);
                    #[cfg(all(test, windows))]
                    let controls = controls.on_children_prepainted(move |children, w, _| {
                        if editor_switch {
                            return;
                        }
                        super::smoke::module_clicks::row(
                            title,
                            children[0],
                            checked,
                            w,
                            focus.clone(),
                        );
                    });
                    controls.child(toggle)
                } else if let SpellingLanguages(current) = action {
                    controls.flex_wrap().max_w_full().children(
                        vault::SpellingLanguages::ALL.into_iter().map(|mode| {
                            let label = dictionary::label(mode, lang);
                            let active = mode == current;
                            div()
                                .id(("spell-language", mode as usize))
                                .tab_index(0)
                                .role(Role::Button)
                                .aria_label(format!(
                                    "{title} · {label}{}",
                                    if active {
                                        lang.text(" · выбрано", " · selected")
                                    } else {
                                        ""
                                    }
                                ))
                                .text_sm()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .when(active, |el| {
                                    el.bg(rgb(colors.button)).text_color(rgb(0xffffff))
                                })
                                .when(!active, |el| el.hover(move |el| el.bg(selected)))
                                .focus_visible(|el| el.underline())
                                .child(label)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.apply(SpellingLanguages(mode), cx)
                                }))
                        }),
                    )
                } else if let SetScheme(current) = action {
                    controls.flex_wrap().max_w_full().children(
                        [Scheme::System, Scheme::Light, Scheme::Dark]
                            .into_iter()
                            .map(|mode| {
                                let active = mode == current;
                                let label = mode.label(lang);
                                div()
                                    .id(mode.key())
                                    .tab_index(0)
                                    .role(Role::Button)
                                    .aria_label(format!(
                                        "{title} · {label}{}",
                                        if active {
                                            lang.text(" · выбрано", " · selected")
                                        } else {
                                            ""
                                        }
                                    ))
                                    .text_sm()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .when(active, |el| {
                                        el.bg(rgb(colors.button)).text_color(rgb(0xffffff))
                                    })
                                    .when(!active, |el| el.hover(move |el| el.bg(selected)))
                                    .focus_visible(|el| el.underline())
                                    .child(label)
                                    .on_click(
                                        cx.listener(move |s, _, _, cx| {
                                            s.apply(SetScheme(mode), cx)
                                        }),
                                    )
                            }),
                    )
                } else if let DefaultView(current) = action {
                    controls.flex_wrap().max_w_full().children(
                        [
                            vault::DefaultView::Edit,
                            vault::DefaultView::Read,
                            vault::DefaultView::Inherit,
                        ]
                        .into_iter()
                        .map(|mode| {
                            let label = editor_import::view_label(mode, lang);
                            let active = mode == current;
                            div()
                                .id(("default-view", mode as usize))
                                .tab_index(0)
                                .role(Role::Button)
                                .aria_label(format!(
                                    "{title} · {label}{}",
                                    if active {
                                        lang.text(" · выбрано", " · selected")
                                    } else {
                                        ""
                                    }
                                ))
                                .text_sm()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .when(active, |el| {
                                    el.bg(rgb(colors.button)).text_color(rgb(0xffffff))
                                })
                                .when(!active, |el| el.hover(move |el| el.bg(selected)))
                                .focus_visible(|el| el.underline())
                                .child(label)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if !active {
                                        s.apply(DefaultView(mode), cx);
                                    }
                                }))
                        }),
                    )
                } else if let DocumentProperties(current) = action {
                    controls.flex_wrap().max_w_full().children(
                        [
                            (
                                vault::PropertyDisplay::Visible,
                                lang.text("Показывать", "Show"),
                            ),
                            (
                                vault::PropertyDisplay::Hidden,
                                lang.text("Скрывать", "Hide"),
                            ),
                            (vault::PropertyDisplay::Source, "YAML"),
                        ]
                        .into_iter()
                        .map(|(mode, label)| {
                            let active = mode == current;
                            div()
                                .id(("document-properties", mode as usize))
                                .tab_index(0)
                                .role(Role::Button)
                                .aria_label(format!(
                                    "{title} · {label}{}",
                                    if active {
                                        lang.text(" · выбрано", " · selected")
                                    } else {
                                        ""
                                    }
                                ))
                                .text_sm()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .when(active, |el| {
                                    el.bg(rgb(colors.button)).text_color(rgb(0xffffff))
                                })
                                .when(!active, |el| el.hover(move |el| el.bg(selected)))
                                .focus_visible(move |el| el.underline())
                                .child(label)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if !active {
                                        s.apply(DocumentProperties(mode), cx);
                                    }
                                }))
                        }),
                    )
                } else if matches!(action, Accent(_) | CustomAccent(_)) {
                    controls
                        .flex_wrap()
                        .when_some(accent::hex(&a.accent), |el, color| {
                            el.child(
                                div()
                                    .size(px(26.))
                                    .rounded_full()
                                    .bg(rgb(color))
                                    .border_2()
                                    .border_color(fg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(rgb(if accent::luminance(color) > 0.18 {
                                        0
                                    } else {
                                        0xffffff
                                    }))
                                    .child("✓"),
                            )
                        })
                        .child(
                            div()
                                .id("paste-accent")
                                .role(Role::Button)
                                .tab_index(0)
                                .aria_label(lang.text(
                                    "Вставить цвет #RRGGBB из буфера обмена",
                                    "Paste #RRGGBB from clipboard",
                                ))
                                .rounded_md()
                                .cursor_pointer()
                                .px_2()
                                .py_1()
                                .bg(selected)
                                .child(lang.text("Вставить HEX", "Paste HEX"))
                                .on_click(cx.listener(|s, _, _, cx| {
                                    let input = cx
                                        .read_from_clipboard()
                                        .and_then(|i| i.text())
                                        .unwrap_or_default();
                                    if accent::hex(input.trim()).is_some() {
                                        s.apply(CustomAccent(input.trim().to_owned()), cx);
                                    } else {
                                        s.error = s
                                            .language
                                            .text(
                                                "Скопируйте цвет в формате #RRGGBB.",
                                                "Copy a color in #RRGGBB format.",
                                            )
                                            .into();
                                        cx.notify();
                                    }
                                })),
                        )
                        .children(accent::PALETTES.into_iter().enumerate().map(|(index, p)| {
                            let active = colors.id == p.id;
                            div()
                                .id(("accent", index))
                                .tab_index(0)
                                .role(Role::Button)
                                .aria_label(format!(
                                    "{} · {}{}",
                                    lang.text("Цвет акцента", "Accent color"),
                                    p.label(lang),
                                    if active {
                                        lang.text(" · выбран", " · selected")
                                    } else {
                                        ""
                                    }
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
                                    gpui_component::tooltip::Tooltip::new(p.label(lang))
                                        .build(w, cx)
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
                        .child(self.button(
                            4110,
                            "−".into(),
                            SetIndent(p.indent.saturating_sub(1).max(1)),
                            cx,
                        ))
                        .child(self.button(4111, value, SetIndent(4), cx))
                        .child(self.button(4112, "+".into(), SetIndent((p.indent + 1).min(8)), cx))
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
                } else if matches!(action, InterfaceZoom(_)) {
                    controls
                        .child(self.button(4140, "−".into(), InterfaceZoom(a.zoom_step(-1)), cx))
                        .child(self.button(4141, value, InterfaceZoom(100), cx))
                        .child(self.button(4142, "+".into(), InterfaceZoom(a.zoom_step(1)), cx))
                } else if matches!(action, LineHeight(_)) {
                    let height = (a.note_line_height().unwrap_or(1.5) * 100.).round() as u16;
                    let bounds = vault::Appearance::LINE_HEIGHT;
                    controls
                        .child(self.button(
                            4130,
                            "−".into(),
                            LineHeight(Some((height - 5).max(*bounds.start()))),
                            cx,
                        ))
                        .child(self.button(4131, value, LineHeight(None), cx))
                        .child(self.button(
                            4132,
                            "+".into(),
                            LineHeight(Some((height + 5).min(*bounds.end()))),
                            cx,
                        ))
                } else if matches!(action, Font(_)) {
                    controls
                        .child(self.button(99, "−".into(), Font(-1), cx))
                        .child(self.button(4151, value, SetFont(None), cx))
                        .child(self.button(100 + i, "+".into(), action, cx))
                } else {
                    controls.child(self.button(100 + i, value, action, cx))
                };
                row = row.child(controls);
            }
            #[cfg(test)]
            if page == 0 && q.is_empty() {
                let scroll = self.body_scroll.clone();
                row = row.on_children_prepainted(move |children, w, _| {
                    let [label, controls] = children.as_slice() else {
                        panic!("Missing settings controls")
                    };
                    let viewport = w.viewport_size();
                    if compact != (viewport.width < px(700.)) {
                        return;
                    }
                    if controls.bottom() > viewport.height && compact {
                        scroll.scroll_to_bottom();
                        w.refresh();
                        return;
                    }
                    if controls.top() < px(0.) {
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
                    GENERAL_ROWS.set(GENERAL_ROWS.get() | (1 << (i + if compact { 4 } else { 0 })));
                });
            }
            if dictionary_row
                && self.dictionary.open
                && Arc::ptr_eq(&self.vault_session, &desk.vault_session)
            {
                let panel = self
                    .dictionary
                    .render(desk, lang, selected, focus_color, cx);
                row = div().flex().flex_col().child(row).child(panel);
            }
            body = body.child(row)
        }
        self.navigation.command_start = heading_count + total;
        let all_commands = if q.is_empty() {
            self.page == 11
        } else {
            "палитра команд закреплённые недавние command palette pinned recent commands"
                .contains(&q)
        };
        let mut catalog = if vault.is_some() && (all_commands || !q.is_empty()) {
            desk.palette_settings()
        } else {
            Vec::new()
        };
        let stamp: Arc<str> = if catalog.is_empty() {
            "".into()
        } else {
            desk.palette_token(&catalog).into()
        };
        if !all_commands {
            catalog.retain(|row| row.matches(&q));
        }
        if !catalog.is_empty() {
            if self.page == 11 && q.is_empty() {
                body = body.child(self.pin_import_panel(cx));
                self.navigation.command_start += 1;
            }
            total += 1;
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .py_2()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(format!(
                        "{} · {}",
                        lang.text("Недавние команды", "Recent commands"),
                        p.recent_commands.len()
                    )))
                    .child(
                        self.button(
                            4000,
                            lang.text("Очистить", "Clear").into(),
                            PaletteAction(
                                stamp.clone(),
                                lang.text(
                                    "Очистить все недавние команды",
                                    "Clear all recent commands",
                                )
                                .into(),
                                Box::new(ClearRecent),
                            ),
                            cx,
                        ),
                    ),
            );
            body = body.child(
                div()
                    .py_3()
                    .text_color(muted)
                    .child(lang.text("Закреплённые команды идут первыми в палитре. Раскладки доступны только в палитре, остальные команды также доступны при вводе /.", "Pinned commands appear first. Workspaces are available in the palette only. Type / to access other commands.")),
            );
            for (i, row) in catalog.into_iter().enumerate() {
                let (container, label) = self.command_result(serde_json::json!({
                    "page":11,"kind":row.kind,"id":row.id,"title":row.title,"pin":row.pin,"recent":row.recent
                }), q.is_empty(), selected, cx);
                let palette::Row {
                    pin,
                    title,
                    toggle,
                    raise,
                    lower,
                    forget,
                    recent,
                    ..
                } = row;
                let guarded = |label: &str, action: Setting| {
                    PaletteAction(
                        stamp.clone(),
                        format!("{label} · {title}"),
                        Box::new(action),
                    )
                };
                body = body.child(
                    container
                        .flex()
                        .items_center()
                        .gap_2()
                        .py_2()
                        .border_b_1()
                        .border_color(selected)
                        .child(label)
                        .when_some(forget, |d, action| {
                            d.child(self.button(
                                100_002 + i * 4,
                                format!(
                                    "{} {} ×",
                                    lang.text("Недавняя №", "Recent #"),
                                    recent.unwrap_or_default() + 1
                                ),
                                guarded(
                                    lang.text(
                                        "Убрать из недавних команд",
                                        "Remove from recent commands",
                                    ),
                                    action,
                                ),
                                cx,
                            ))
                        })
                        .when_some(raise, |d, action| {
                            d.child(self.button(
                                100_000 + i * 4,
                                "↑".into(),
                                guarded(lang.text("Переместить выше", "Move up"), action),
                                cx,
                            ))
                        })
                        .when_some(lower, |d, action| {
                            d.child(self.button(
                                100_003 + i * 4,
                                "↓".into(),
                                guarded(lang.text("Переместить ниже", "Move down"), action),
                                cx,
                            ))
                        })
                        .child(
                            self.button(
                                100_001 + i * 4,
                                if pin.is_some() {
                                    lang.text("Открепить", "Unpin")
                                } else {
                                    lang.text("Закрепить", "Pin")
                                }
                                .into(),
                                guarded(
                                    if pin.is_some() {
                                        lang.text("Открепить", "Unpin")
                                    } else {
                                        lang.text("Закрепить", "Pin")
                                    },
                                    toggle,
                                ),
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
                "файлы и ссылки исключения поиск граф быстрый переход регулярные выражения files and links excluded files and folders search graph quick switcher regex"
                    .contains(&q)
            })
        {
            total += 1;
            let changed =
                self.fields[11].read(cx).value().as_ref() != desk.workspace.search.excluded;
            body=body.child(div().flex().flex_col().gap_2().py_3()
                .child(lang.text("Исключённые файлы и папки", "Excluded files and folders"))
                .child(div().text_xs().text_color(muted).child(lang.text(
                    "Скрыть в поиске и графе, понизить в быстром переходе. Разделитель правил — ; внутри имени или выражения пишите \\; Пример — Архив; Личное/План.md; /черновик[0-9]+/",
                    "Hide in search and graph and rank lower in Quick switcher. Separate rules with semicolons. Use \\; for a literal semicolon. Example — Archive; Personal/Plan.md; /draft[0-9]+/",
                )))
                .child(Input::new(&self.fields[11]))
                .child(div().text_xs().text_color(muted).child(lang.text(
                    "Пример пути от корня. Проверка использует правила из поля выше без сохранения и чтения файлов.",
                    "Sample vault path. Check the rules above without saving or reading files.")))
                .child(Input::new(&self.fields[20]))
                .child(self.button(989,lang.text("Проверить путь", "Check path").into(),Setting::PreviewExclusions,cx))
                .children(self.exclusion_preview.as_ref().and_then(|(raw,path,message)| {
                    (raw == self.fields[11].read(cx).value().as_ref()
                        && path == self.fields[20].read(cx).value().as_ref())
                        .then(|| div().text_sm().child(message.clone()))
                }))
                .child(self.button(985,if changed{lang.text("Сохранить исключения", "Save exclusions")}else{lang.text("Сохранено", "Saved")}.into(),Setting::Exclusions,cx)));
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
                "веб-просмотр веб-страницы фильтры блокировка домены папка копии markdown web viewer правила сайтов вырезки шаблоны clipper web clip rules folder for saved web pages additional blocked domains".contains(&q)
            })
        {
            total += 1;
            body = body.child(self.web_form(desk, muted, cx));
        }
        if vault.is_some()
            && (if q.is_empty() {
                self.page == 17
            } else {
                "синхронизация исключить исключения папки файлы вложения sync exclusions folders files attachments".contains(&q)
            })
        {
            total += 1;
            let changed = self.fields[15].read(cx).value().trim() != p.pair_selection.excluded
                || self.fields[19].read(cx).value().trim() != p.pair_selection.excluded_files;
            let preview = |index: usize, title: &'static str| {
                use vault::pair::PathStatus::*;
                let path = self.fields[index].read(cx).value();
                let mut row = div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(title)
                    .child(Input::new(&self.fields[index]));
                if !path.is_empty() && !self.fields[index].read(cx).is_composing() {
                    let mut rules = p.pair_selection.clone();
                    rules.excluded = self.fields[15].read(cx).value().trim().to_owned();
                    rules.excluded_files = self.fields[19].read(cx).value().trim().to_owned();
                    let message = match rules.path_status(&path) {
                        Ok(ExcludedFile) => lang.text(
                            "Файл исключён по точному пути",
                            "Excluded by exact file path",
                        ),
                        Ok(ExcludedFolder) => {
                            lang.text("Файл в исключённой папке", "Inside an excluded folder")
                        }
                        Ok(DisabledMedia) => lang.text(
                            "Синхронизация этого типа вложений выключена",
                            "This media type is disabled",
                        ),
                        Ok(Unsupported) => lang.text(
                            "Тип файла не участвует в синхронизации",
                            "This file type is not synced",
                        ),
                        Ok(Markdown) => lang.text(
                            "Заметка проходит местные правила",
                            "Note passes local rules",
                        ),
                        Ok(Attachment) => lang.text(
                            "Вложение проходит местные правила, если включены вложения",
                            "Passes local rules when attachments are enabled",
                        ),
                        Err(_) => lang.text(
                            "Проверьте относительный путь и списки исключений",
                            "Check the relative path and exclusion lists",
                        ),
                    };
                    row = row.child(div().text_sm().text_color(muted).child(message));
                }
                row
            };
            body=body.child(div().flex().flex_col().gap_2().pb_4()
                .child(lang.text("Исключённые папки", "Excluded folders"))
                .child(div().text_sm().text_color(muted).child(lang.text(
                    "Пути от корня через |, например Личное | Проекты/Архив. Правила обеих папок действуют в обе стороны.",
                    "Separate relative paths with |, e.g. Private | Projects/Archive. Rules from both folders apply in both directions.")))
                .child(Input::new(&self.fields[15]))
                .child(lang.text("Исключённые файлы", "Excluded files"))
                .child(div().text_sm().text_color(muted).child(lang.text(
                    "Точные пути без учёта регистра, например План.md | Документы/Договор.pdf. Для сравнения вложений включите их в окне синхронизации.",
                    "Exact paths, ignoring case, e.g. Plan.md | Documents/Contract.pdf. Enable attachments in the sync dialog to compare them.")))
                .child(Input::new(&self.fields[19]))
                .child(div().text_sm().text_color(muted).child(lang.text(
                    "Проверка использует местные правила выше без сохранения. Вторая папка может добавить свои исключения.",
                    "Preview the local rules above without saving. The other folder may add exclusions.")))
                .child(preview(21, lang.text("Пример пути до переноса", "Sample path before move")))
                .child(preview(22, lang.text("Пример пути после переноса", "Sample path after move")))
                .child(self.button(987,if changed{lang.text("Сохранить исключения", "Save exclusions")}else{lang.text("Сохранено", "Saved")}.into(),Setting::SavePairFolders,cx)));
        }
        for (index, title, keywords, help, current) in [
            (18, lang.text("Папка новых заметок", "New note folder"), "папка новых заметок создание new note folder",
             lang.text("Укажите / для корня, ./ для папки активного документа или выберите существующую папку. Без активного документа ./ означает корень. Явный путь имеет приоритет.", "Use / for the vault root, ./ for the active document’s folder, or choose an existing folder. Without an active document, ./ uses the root. An explicit path takes priority."), p.new_note_folder.as_str()),
            (17, lang.text("Папка новых вложений", "New attachment folder"), "папка новых вложений изображений картинки диктофон записи attachment folder",
             lang.text("Для картинок из буфера и записей диктофона. Укажите / для корня, ./ для папки заметки или ./Вложения для создания подпапки рядом с заметкой. Можно выбрать существующую папку.", "For pasted images and audio recordings, use / for the vault root, ./ for the note’s folder, ./Attachments for a subfolder beside the note, or select an existing folder."), p.attachment_folder.as_str()),
        ] {
            if vault.is_none() || !(if q.is_empty() { self.page == 4 } else { keywords.contains(&q) }) {
                continue;
            }
            total += 1;
            let path = destination_input(&self.fields[index].read(cx).value());
            let changed = path != current;
            let form = div().flex().flex_col().gap_2().pb_4()
                .child(title)
                .when(changed, |d| d.child(div().text_sm().text_color(muted)
                    .child(format!("{} · {}", lang.text("Сейчас используется", "Current folder"), current))))
                .child(div().text_sm().text_color(muted)
                    .child(help))
                .child(div().flex().gap_2().items_center()
                    .child(div().flex_1().min_w_0().child(Input::new(&self.fields[index]).aria_label(title)))
                    .child(div().id(("destination-folder", index)).px_2().py_1().rounded_md().cursor_pointer().bg(desk.selected())
                        .child(if self.suggestions == Some(index) {lang.text("Скрыть", "Hide")} else {lang.text("Выбрать", "Choose")})
                        .on_click(cx.listener(move |s,_,_,cx| {
                            s.suggestions=if s.suggestions==Some(index){None}else{Some(index)};
                            cx.notify();
                        }))));
            if self.destination_base[index - 17] != current {
                let mut conflict = form.child(lang.text("Папка изменилась в другом окне.", "The folder changed elsewhere."));
                for (reload, label) in [
                    (true, lang.text("Загрузить текущее значение", "Reload current value")),
                    (false, lang.text("Оставить черновик без сохранения", "Keep draft without saving")),
                ] {
                    let value = current.to_owned();
                    let id = if reload { "reload-folder" } else { "keep-folder" };
                    conflict = conflict.child(div().id((id, index)).px_2().py_1()
                        .rounded_md().cursor_pointer().bg(desk.selected()).child(label)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if s.fields[index].read(cx).is_composing() { return; }
                            let Some(owner) = s.desk.upgrade() else { return };
                            let desk = owner.read(cx);
                            let kind = if index == 17 { vault::Destination::Attachment } else { vault::Destination::Note };
                            if !Arc::ptr_eq(&s.vault_session, &desk.vault_session)
                                || kind.path(&desk.workspace) != value { return; }
                            if reload {
                                s.fields[index].update(cx, |input, cx| input.set_value(value.clone(), w, cx));
                            }
                            s.destination_base[index - 17] = value.clone();
                            s.error.clear();
                            s.suggestions = None;
                            cx.notify();
                        })));
                }
                body = body.child(conflict);
                continue;
            }
            body = body.child(self.path_choices(form, index, desk, cx).child(
                self.button(972 + index, if changed { lang.text("Сохранить папку", "Save folder") } else { lang.text("Сохранено", "Saved") }.into(),
                    Setting::SetDestination(if index == 17 { vault::Destination::Attachment } else { vault::Destination::Note }, path), cx),
            ));
        }
        if vault.is_some()
            && (if q.is_empty() {
                self.page == 4
            } else {
                "id идентификатор хранилища ссылки obsidian uri vault id links".contains(&q)
            })
        {
            total += 1;
            let title = lang.text(
                "ID хранилища для ссылок Obsidian",
                "Vault ID for Obsidian links",
            );
            let input = self.fields[23].read(cx).value();
            let changed = input.trim() != p.uri_vault_id;
            let label = if !changed {
                lang.text("Сохранено", "Saved")
            } else if input.trim().is_empty() {
                lang.text("Удалить привязку", "Remove binding")
            } else {
                lang.text("Привязать ID", "Bind ID")
            };
            body = body.child(div().flex().flex_col().gap_2().pb_4()
                .child(title)
                .child(div().text_sm().text_color(muted).child(lang.text(
                    "Введите 16 символов после vault= из старой ссылки. Привязка действует только для этой папки на этом устройстве. Чтобы удалить её, очистите поле и сохраните.",
                    "Enter the 16 characters after vault= in an old link. This applies only to this folder on this device. Clear and save to remove the binding.")))
                .child(Input::new(&self.fields[23]).aria_label(title).cleanable(true))
                .child(self.button(10923, label.into(), Setting::SaveVaultId, cx)));
        }
        if vault.is_some()
            && (if q.is_empty() {
                self.page == 6
            } else {
                "холст холсты canvas папка новых холстов folder for new canvases".contains(&q)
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
                .child(lang.text("Папка новых холстов", "Folder for new canvases"))
                .child(div().text_sm().text_color(muted).child(lang.text("Очистите поле для создания в корне. Путь из палитры и выбор папки в проводнике имеют приоритет.", "Leave blank to create canvases at the vault root. The command palette path and the folder selected in the file explorer take priority.")))
                .child(div().flex().gap_2().items_center()
                    .child(div().flex_1().min_w_0().child(Input::new(&self.fields[16])))
                    .child(div().id("canvas-folder").role(Role::Button)
                        .aria_label(if self.suggestions == Some(16) {
                            lang.text("Скрыть папки холстов", "Hide canvas folders")
                        } else { lang.text("Выбрать папку холстов", "Choose canvas folder") }).px_2().py_1().rounded_md().cursor_pointer().bg(desk.selected())
                        .child(if self.suggestions == Some(16) {lang.text("Скрыть", "Hide")} else {lang.text("Выбрать", "Choose")})
                        .on_click(cx.listener(|s,_,_,cx| {
                            s.suggestions=if s.suggestions==Some(16){None}else{Some(16)};
                            cx.notify();
                        }))));
            body = body.child(
                self.path_choices(form, 16, desk, cx).child(
                    self.button(
                        988,
                        if changed {
                            lang.text("Сохранить папку", "Save folder")
                        } else {
                            lang.text("Сохранено", "Saved")
                        }
                        .into(),
                        Setting::SaveCanvasFolder,
                        cx,
                    ),
                ),
            );
        }
        for (page, keywords) in [
            (
                7,
                "формат даты папка шаблон ежедневной заметки автооткрытие при запуске autorun startup daily-notes.json date format new file location template file location open daily note on startup",
            ),
            (
                8,
                "папка шаблонов формат даты времени template folder location date format time format",
            ),
            (
                9,
                "уникальная папка формат имени шаблон zettelkasten unique note folder name format template",
            ),
            (
                10,
                "исключения пути папки случайная random note excluded folders paths",
            ),
            (
                12,
                "шаблон извлечение компоновщик note composer extract template",
            ),
        ] {
            if vault.is_some()
                && if q.is_empty() {
                    self.page == page
                } else {
                    format!("{} {keywords}", pages[page])
                        .to_lowercase()
                        .contains(&q)
                }
            {
                total += 1;
                body = body.child(self.journal_form(desk, page, muted, cx));
            }
        }
        if vault.is_some() && (self.page == 5 || !q.is_empty()) {
            let (list, count) = self.shortcuts(
                &desk.layouts,
                p,
                &q,
                window.viewport_size().width < px(840.),
                selected,
                muted,
                cx,
            );
            total += count;
            body = body.children(list);
        }
        self.navigation
            .command_focus
            .truncate(self.navigation.commands.len());
        self.reveal_result(window, cx);
        if total == 0
            && !show_fonts
            && !(self.page == 5
                && q.is_empty()
                && vault.is_some()
                && self.filter == 0
                && self.shortcut_text.trim().is_empty()
                && self.chord_filter.as_ref().is_some_and(|s| !s.is_empty()))
        {
            body = body.child(if q.is_empty() && vault.is_some() {
                lang.text(
                    "Нет команд для этого фильтра",
                    "No commands match this filter",
                )
            } else if q.is_empty() {
                lang.text(
                    "Откройте хранилище для настройки этого раздела",
                    "Open a vault to configure this section",
                )
            } else {
                lang.text("Ничего не найдено", "No results found")
            })
        }
        div()
            .flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .map(crate::fonts::ui_style)
            .text_sm()
            .child(nav)
            .child(body)
            .track_focus(&self.capture_focus)
            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if s.page == 13 && s.recovery_destination_key(e, w, cx) { return; }
                if s.mapping_query.read(cx).focus_handle(cx).is_focused(w) && s.mapping_query.read(cx).is_composing(){return;}
                if e.keystroke.key == "escape" && s.reset_review.is_some()
                    && !s.query.read(cx).is_composing() && !s.shortcut_query.read(cx).is_composing()
                {
                    s.reset_review = None;
                    cx.stop_propagation();
                    w.prevent_default();
                    cx.notify();
                    return;
                }
                if s.shortcut_query.read(cx).focus_handle(cx).is_focused(w) {
                    if s.shortcut_query.read(cx).is_composing() {
                        return;
                    }
                    if e.keystroke.key == "escape" && !s.shortcut_query.read(cx).value().is_empty() {
                        cx.stop_propagation();
                        w.prevent_default();
                        s.shortcut_query.update(cx, |q, cx| q.replace_all("", w, cx));
                        return;
                    }
                }
                if s.font_slot.is_some() && s.font_key(e,w,cx) {
                    return;
                }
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
                            s.error = if cfg!(target_os = "macos") {
                                s.language.text("Нажмите сочетание с ⌘, ⌃ или ⌥ либо F1–F24", "Press a ⌘, ⌃ or ⌥ shortcut or F1–F24")
                            } else {
                                s.language.text("Нажмите сочетание с Ctrl или Alt либо F1–F24", "Press a Ctrl or Alt shortcut or F1–F24")
                            }.into();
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
                    s.reset_review = None;
                    if e.keystroke.key == "escape" {
                        s.capture = None;
                        s.error.clear();
                    } else if let Some(key) = hotkeys::chord(&e.keystroke) {
                        s.update_keys(cmd, hotkeys::Change::Add(key), cx);
                    } else {
                        s.error = if cfg!(target_os = "macos") {
                            s.language.text("Используйте ⌘, ⌃ или ⌥ с буквой, цифрой, знаком или Page Up/Down либо нажмите F1–F24", "Use ⌘, ⌃ or ⌥ with a letter, digit, punctuation or Page Up/Down, or press F1–F24")
                        } else {
                            s.language.text("Используйте Ctrl или Alt с буквой, цифрой, знаком или Page Up/Down либо нажмите F1–F24", "Use Ctrl or Alt with a letter, digit, punctuation or Page Up/Down, or press F1–F24")
                        }.into();
                    }
                    cx.notify();
                    return;
                }
                let key = &e.keystroke;
                if hotkeys::chord(key).as_deref() == Some("Ctrl+F")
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
                if key.key=="escape" && let Some((_,plan))=&mut s.shortcut_import && plan.picker.is_some() {
                    if s.mapping_query.read(cx).is_composing(){return;}
                    cx.stop_propagation();
                    w.prevent_default();
                    plan.picker=None;
                    cx.notify();
                    return;
                }
                if e.keystroke.key == "escape"
                    || hotkeys::close_view(key)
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
            j.autorun = self.daily_autorun;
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
                let needle = if matches!(query.as_ref(), "/" | "./") {
                    ""
                } else {
                    query.as_ref()
                };
                let mut options = vec![
                    (
                        self.language
                            .text("Корень хранилища", "Vault root")
                            .to_owned(),
                        "/".to_owned(),
                    ),
                    (
                        self.language
                            .text("Рядом с заметкой", "Next to the note")
                            .to_owned(),
                        "./".to_owned(),
                    ),
                ];
                if i == 17 {
                    options.push((
                        self.language
                            .text(
                                "Подпапка «Вложения» рядом с заметкой",
                                "Subfolder “Вложения” next to the note",
                            )
                            .to_owned(),
                        "./Вложения".to_owned(),
                    ));
                }
                options.extend(
                    desk.v
                        .path_suggestions(needle, true)
                        .into_iter()
                        .map(|p| (p.clone(), p)),
                );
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
                choices = choices.child(div().p_2().child(self.language.text(
                    "Нет совпадений. Измените путь в поле выше.",
                    "No matches. Change the path above.",
                )))
            }
            let selected = desk.selected();
            for (n, (path, value)) in paths.into_iter().enumerate() {
                let original = query.clone();
                choices = choices.child(
                    div()
                        .id(("suggestion", n))
                        .role(Role::Button)
                        .aria_label(path.clone())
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
            .child(self.language.text("Папка для копий веб-страниц", "Folder for saved web pages"))
            .child(div().text_xs().text_color(muted).child(self.language.text("Выберите папку хранилища или очистите поле для сохранения в корне. При совпадении имён добавится номер.", "Choose a vault folder or leave blank for the vault root. Duplicate names get a number.")))
            .child(div().flex().gap_2().items_center()
                .child(div().flex_1().min_w_0().child(Input::new(&self.fields[12])))
                .child(div().id("web-folder").role(Role::Button)
                    .aria_label(if self.suggestions == Some(12) {
                        self.language.text("Скрыть папки для копий", "Hide web clip folders")
                    } else { self.language.text("Выбрать папку для копий", "Choose web clip folder") }).px_2().py_1().rounded_md().cursor_pointer().bg(desk.selected())
                    .child(if self.suggestions==Some(12){self.language.text("Скрыть", "Hide")}else{self.language.text("Выбрать", "Choose")})
                    .on_click(cx.listener(|s,_,_,cx|{
                        s.suggestions=if s.suggestions==Some(12){None}else{Some(12)};
                        cx.notify();
                    }))));
        let mut form=self.path_choices(form,12,desk,cx)
            .child(div().mt_3().child(self.language.text("Дополнительные домены для блокировки", "Additional blocked domains")))
            .child(div().text_xs().text_color(muted).child(self.language.text("Через запятую, например ads.example.org, tracker.example.org. Фильтр блокирует переходы, перенаправления и загрузку ресурсов с указанных доменов и их поддоменов.", "Separate domains with commas, for example ads.example.org, tracker.example.org. Blocks navigation, redirects and resources from these domains and their subdomains.")))
            .child(Input::new(&self.fields[13]))
            .child(div().text_xs().text_color(muted).child(self.language.text("Встроенный список остаётся включён. Новые правила действуют для следующих запросов. Чтобы применить их к загруженным ресурсам, обновите страницу.", "The built-in list stays enabled. New rules apply to future requests. Reload the page to update resources already loaded.")))
            .child(self.button(986,if changed{self.language.text("Сохранить настройки", "Save settings")}else{self.language.text("Сохранено", "Saved")}.into(),Setting::SaveWeb,cx));
        form = form.child(div().mt_3().child(format!("{} · {}",self.language.text("Правила веб-вырезок","Web clip rules"),desk.workspace.clip_rules.len())))
            .child(div().text_xs().text_color(muted).child(self.language.text("В предпросмотре вырезки можно запомнить папку и шаблон для точного адреса сайта. Протокол, поддомен и нестандартный порт учитываются отдельно.", "In the clip preview, remember a folder and template for this site. The protocol, subdomain and non-standard port are matched separately.")));
        for (i, (site, rule)) in desk.workspace.clip_rules.iter().enumerate() {
            let key = site.clone();
            let folder = if rule.folder.is_empty() {
                "/"
            } else {
                &rule.folder
            };
            let template = rule
                .template
                .as_deref()
                .unwrap_or(self.language.text("Стандартная вырезка", "Default clip"));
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
                        .role(Role::Button)
                        .aria_label(format!(
                            "{} · {site}",
                            self.language.text("Забыть правило", "Forget rule")
                        ))
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(desk.selected())
                        .cursor_pointer()
                        .child(self.language.text("Забыть", "Forget"))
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
        let lang = self.language;
        let j = &desk.workspace.journal;
        let edited = self.edited(j, page, cx);
        let mut form=div().pb_4().child(div().text_color(muted).child(if page==12{
            lang.text("Шаблон для нового файла. Переменные {{content}}, {{fromTitle}}, {{newTitle}}, {{date:YYYY-MM-DD}}.", "Template for new files. Variables include {{content}}, {{fromTitle}}, {{newTitle}} and {{date:YYYY-MM-DD}}.")
        }else if page==9{
            lang.text("При совпадении имени используется следующая свободная отметка времени.", "If the name exists, the next available timestamp is used.")
        }else if page==10{
            lang.text("Выберите файл или папку либо введите пути от корня через |. Чтобы найти следующий путь, добавьте | и часть имени. Исключения действуют только на случайный выбор, включая вложенные папки.", "Choose a file or folder or enter vault paths separated by |. Type | and part of the next name to search. Exclusions apply only to random notes and include nested folders.")
        }else if page==7{
            lang.text("Путь относительно хранилища. Подпапки из формата даты создаются при первом открытии.", "Paths are relative to the vault. Date-based subfolders are created on first use.")
        }else{
            lang.text("Вставляйте {{title}}, {{date}}, {{time}} или укажите формат, например {{date:YYYYMMDD}}.", "Insert {{title}}, {{date}}, {{time}} or a custom format such as {{date:YYYYMMDD}}.")
        }));
        form = form.child(self.journal_import_row(desk, page, cx));
        if (7..=9).contains(&page) {
            let slot = page - 7;
            let saved = date_languages(j)[slot];
            if page == 7 {
                form = form.child(self.daily_startup_row(desk, muted, cx));
            }
            if self.saved_locales[slot] != saved {
                let message = self.language.text(
                    "Язык дат изменился. Выберите язык ещё раз.",
                    "Date language changed. Select the language again.",
                );
                form = form.child(div().mt_2().child(format!("{message} ({saved:?})")));
            }
            let mut languages = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .mt_3()
                .child(if page == 8 {
                    lang.text("Язык дат в шаблонах", "Date language in templates")
                } else {
                    lang.text("Язык даты в имени", "File name date language")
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
                        .id(("journal-locale", slot * 2 + i))
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .when(self.journal_locales[slot] == locale, |d| d.bg(bg))
                        .cursor_pointer()
                        .hover(move |d| d.bg(bg))
                        .child(label)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.saved_locales[slot] = saved;
                            s.journal_locales[slot] = locale;
                            s.error.clear();
                            cx.notify();
                        })),
                );
            }
            form=form.child(languages).child(div().mt_1().text_xs().text_color(muted)
                .child(if page==8 {lang.text("D MMMM YYYY · dddd · LL · LT · HH:mm:ss.SSS. Буквальный текст заключайте в [скобки].", "D MMMM YYYY · dddd · LL · LT · HH:mm:ss.SSS. Put literal text in [brackets].")}
                else {lang.text("D MMMM YYYY · YYYY-DDDD · GGGG-[W]WW-E. Существующие файлы сохранят свои имена.", "D MMMM YYYY · YYYY-DDDD · GGGG-[W]WW-E. Existing files keep their names.")}));
            let rule = match self.journal_locales[slot] {
                vault::DateLocale::Ru => lang.text(
                    "gggg-[w]ww-e · Неделя с понедельника (0). Первая неделя включает 4 января.",
                    "gggg-[w]ww-e · Monday is day 0. Week 1 includes January 4.",
                ),
                vault::DateLocale::En => lang.text(
                    "gggg-[w]ww-e · Неделя с воскресенья (0). Первая неделя включает 1 января.",
                    "gggg-[w]ww-e · Sunday is day 0. Week 1 includes January 1.",
                ),
            };
            form = form.child(div().text_xs().text_color(muted).child(rule));
        }
        let labels = if lang == vault::UiLanguage::En {
            [
                ("File name format", "YYYY-MM-DD or YYYY/MM/YYYY-MM-DD"),
                ("Daily note folder", "Leave empty for the vault root"),
                ("Template for new notes", "Optional, e.g. Templates/Day.md"),
                (
                    "Template folder",
                    "For example, Templates. Use / for the vault root",
                ),
                ("Date format", "YYYY-MM-DD"),
                ("Time format", "HH:mm"),
                ("Unique file name format", "YYYYMMDDHHmm"),
                ("Unique note folder", "Leave empty for the vault root"),
                ("Unique note template", "For example, Templates/Idea.md"),
                (
                    "Excluded files and folders",
                    "For example, Archive | Drafts/Idea.md",
                ),
                (
                    "Note composer template",
                    "Leave empty to transfer text directly",
                ),
            ]
        } else {
            [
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
            ]
        };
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
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.fields[i]).aria_label(label)),
                        )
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
                                        lang.text("Скрыть", "Hide")
                                    } else {
                                        lang.text("Выбрать", "Choose")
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
            if journal_fields(&edited)[i] != values[i] && self.journal_base[i] == values[i] {
                let saved = if values[i].is_empty() {
                    self.language.text("пусто", "empty")
                } else {
                    values[i]
                };
                form = form.child(div().text_xs().text_color(muted).child(format!(
                    "{} · {saved}",
                    self.language.text("Сохранено", "Saved")
                )));
            }
            if self.journal_base[i] != values[i] {
                let mut conflict = div().mt_1().text_sm().child(format!(
                    "{} · {}",
                    lang.text("Сейчас в настройках", "Current value"),
                    values[i]
                ));
                let bg = desk.selected();
                let mut actions = div().flex().gap_2().flex_wrap();
                for (use_saved, label) in [
                    (true, lang.text("Подставить актуальное", "Use saved value")),
                    (false, lang.text("Оставить введённое", "Keep draft")),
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
            let presets = match i {
                0 | 6 => journal_section(page).format_presets("format"),
                4 => journal_section(page).format_presets("dateFormat"),
                5 => journal_section(page).format_presets("timeFormat"),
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
            12 => lang
                .text(
                    "Без {{content}} текст добавляется в конец шаблона",
                    "Without {{content}}, text is appended to the template",
                )
                .into(),
            9 => edited
                .unique_example()
                .map(|p| format!("{} · {p}", lang.text("Пример", "Example")))
                .unwrap_or_else(|e| e),
            10 => edited
                .exclusion_count()
                .map(|n| format!("{} · {n}", lang.text("Исключений", "Exclusions")))
                .unwrap_or_else(|e| e),
            7 => edited
                .daily_example()
                .map(|path| format!("{} · {path}", self.language.text("Сегодня", "Today")))
                .unwrap_or_else(|e| e),
            _ => edited
                .template_examples()
                .map(|[date, time]| {
                    format!(
                        "{} · {date}   {time}",
                        self.language.text("Пример", "Example")
                    )
                })
                .unwrap_or_else(|e| e),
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
                    self.language.text("Сохранить", "Save").into(),
                    Setting::SaveJournal(page),
                    cx,
                ))
                .child(div().text_color(muted).child(if &edited == j {
                    self.language.text("Сохранено", "Saved")
                } else {
                    self.language.text("Есть изменения", "Unsaved changes")
                })),
        )
    }
}
