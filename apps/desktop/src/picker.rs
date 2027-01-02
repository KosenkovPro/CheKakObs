use super::*;
mod creation_folder;
mod daily;
mod file_menu;
mod quick;
pub(crate) use file_menu::MenuAction;
mod tab_controls;
pub(crate) mod templates;
pub(super) use quick::scope_bar;
pub(crate) mod agent;
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) mod link_choices;
mod result;
pub(super) use result::{QuickLabel, literal_ranges, match_ranges};

pub(super) enum Mode {
    Daily(String, Option<popout::DailyOrigin>),
    GoTo(go_to::Target),
    Property(Box<properties::Edit>),
    PropertyList(Box<popout::fields::Sheet>),
    Destination {
        input: Entity<InputState>,
        excluded: Arc<std::collections::BTreeSet<String>>,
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
    FileMenu(Box<file_menu::FileMenu>),
    Compose(vault::ComposeRequest),
    Links {
        from: String,
        beside: bool,
        // None opens without a split. Some stores whether to split down.
        split_link: Option<bool>,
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
    other_files: bool,
    existing_only: bool,
    creation_folder: String,
    excluded: String,
}

impl QuickContext {
    // Down + Enter toggles to the previous file. Keep deliberately cleared
    // history empty and avoid rewriting the saved order across windows.
    pub(super) fn prioritize_active(recent: &mut [String], active: &str) {
        if let Some(index) = recent.iter().position(|path| path == active) {
            recent[..=index].rotate_right(1);
        }
    }

    pub(super) fn capture(d: &Desk, query: &str) -> Self {
        Self {
            catalog: Arc::downgrade(&d.v),
            aliases: vault::quick::SwitcherQuery::parse(query)
                .uses_aliases()
                .then(|| Arc::downgrade(&d.quick_alias_epoch)),
            epoch: d.window_epoch.clone(),
            recent: d.recent_documents.clone(),
            canvas: d.workspace.canvas,
            bases: d.workspace.bases,
            attachments: d.workspace.quick_attachments,
            other_files: d.workspace.show_other_files,
            existing_only: d.workspace.quick_existing_only,
            creation_folder: d.workspace.new_note_folder.clone(),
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
            && self.other_files == d.workspace.show_other_files
            && self.existing_only == d.workspace.quick_existing_only
            && self.creation_folder == d.workspace.new_note_folder
            && self.excluded == d.workspace.search.excluded
            && self.recent == d.recent_documents
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum QuickTarget {
    FileMenu,
    Views,
    Current,
    Tab,
    Right,
    Down,
    Window,
}

impl Desk {
    // Rendering must never stat the filesystem. The action rechecks the full path on disk.
    pub(crate) fn quick_candidate(
        &self,
        query: &str,
        origin: Option<&str>,
    ) -> vault::Result<String> {
        let lang = self.appearance.language;
        if self.workspace.quick_existing_only {
            return Err(lang
                .text(
                    "Разрешён только переход к файлам",
                    "Only existing files are allowed",
                )
                .into());
        }
        if vault::quick::SwitcherQuery::parse(query).filtered() {
            return Err(lang
                .text(
                    "Для создания заметки уберите фильтры",
                    "Clear filters to create a note",
                )
                .into());
        }
        if query.trim().is_empty() {
            return Err(lang
                .text("Введите название заметки", "Enter a note name")
                .into());
        }
        let invalid = lang.text("Недопустимый путь заметки", "Invalid note path");
        let path = Vault::note_destination(query, &self.workspace.new_note_folder, origin)
            .map_err(|_| invalid)?;
        self.indexed_creation_path(path)
    }

    fn indexed_creation_path(&self, path: String) -> vault::Result<String> {
        let lang = self.appearance.language;
        self.v
            .validate_entry_path(&path)
            .map_err(|_| lang.text("Недопустимый путь", "Invalid path"))?;
        if self.v.document_kind_at(&path).is_some()
            || self.v.all_folder_paths().contains(&format!("{path}/"))
        {
            return Err(format!(
                "{} · {path}",
                lang.text("Имя уже занято", "Name already taken")
            ));
        }
        if let Some((folder, _)) = path.rsplit_once('/')
            && !self.v.all_folder_paths().contains(&format!("{folder}/"))
        {
            return Err(format!(
                "{} · {folder}",
                lang.text("Папка не найдена", "Folder not found")
            ));
        }
        Ok(path)
    }

    pub(crate) fn quick_create_row(
        &self,
        candidate: vault::Result<String>,
        bind: impl FnOnce(String, gpui::Stateful<Div>) -> gpui::Stateful<Div>,
    ) -> Div {
        let row = div().text_xs().min_w_0().py_1();
        match candidate {
            Err(message) => row.truncate().child(message),
            Ok(path) => {
                let title = self
                    .appearance
                    .language
                    .text("Создать заметку", "Create note");
                let hint = path.clone();
                let button = div()
                    .id("quick-create-note")
                    .role(Role::Button)
                    .aria_label(format!("{title} · {path}"))
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                    })
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_color(self.accent())
                    .hover(|r| r.bg(rgba(0x98989a33)))
                    .child(div().flex_shrink_0().child(format!("＋ {title}")))
                    .child(div().flex_1().min_w_0().truncate().child(path.clone()))
                    .on_mouse_down(MouseButton::Left, |_, w, cx| {
                        w.prevent_default();
                        cx.stop_propagation();
                    });
                row.child(bind(path, button))
            }
        }
    }

    pub(crate) fn quick_views_button(&self, index: usize, count: usize) -> gpui::Stateful<Div> {
        let lang = self.appearance.language;
        let label = format!("{} · {count}", lang.text("Открытые вкладки", "Open tabs"));
        div()
            .id(("quick-result-views", index))
            .role(Role::Button)
            .aria_label(label.clone())
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_1()
            .rounded_sm()
            .text_xs()
            .text_color(self.accent())
            .cursor_pointer()
            .hover(|d| d.bg(rgba(0x98989a44)))
            .focus_visible(|d| d.underline())
            .child(self.glyph(Icon::TabList, 14.))
            .child(count.to_string())
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, w, cx| {
                w.prevent_default();
                cx.stop_propagation();
            })
    }

    pub(crate) fn quick_document_tab(
        &mut self,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.can_new_document_tab(path)
            && self.can_open_document_tab(path)
            && self
                .picker
                .as_ref()
                .is_some_and(|p| matches!(p.mode, Mode::Quick))
        {
            self.v.explorer_target(path)?;
            self.dismiss_picker(w, cx);
        }
        self.open_document_tab(path, w, cx)
    }

    pub(crate) fn quick_result_actions(
        &self,
        path: &str,
        detached: bool,
        mut bind: impl FnMut(QuickResultAction, gpui::Stateful<Div>) -> gpui::Stateful<Div>,
    ) -> Div {
        let lang = self.appearance.language;
        let mut row = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .text_xs()
            .text_color(self.accent());
        let note = self.v.contains_note(path);
        let mut actions = Vec::new();
        if self.can_open_document_tab(path) {
            let label = if detached && !note {
                lang.text("Вкладка в главном окне", "Tab in main window")
            } else if self.can_new_document_tab(path) {
                lang.text("Новая вкладка", "New tab")
            } else {
                lang.text("Открыть во вкладке", "Open in tab")
            };
            actions.push((
                QuickResultAction::Open(QuickTarget::Tab),
                "quick-document-tab",
                format!("{}  {label}", hotkeys::display_chord("Ctrl+Enter")),
            ));
        }
        if !self.v.is_other_file(path) {
            let split = note || self.can_split_quick_file(path);
            let destinations = [
                (
                    QuickTarget::Window,
                    "quick-window",
                    "Alt+Enter",
                    lang.text("Отдельное окно", "New window"),
                ),
                (
                    QuickTarget::Right,
                    "quick-right",
                    "Ctrl+Alt+Enter",
                    if detached {
                        lang.text("Справа в главном окне", "Split right in main window")
                    } else {
                        lang.text("Справа", "Split right")
                    },
                ),
                (
                    QuickTarget::Down,
                    "quick-down",
                    "Ctrl+Alt+Shift+Enter",
                    if detached {
                        lang.text("Снизу в главном окне", "Split below in main window")
                    } else {
                        lang.text("Снизу", "Split below")
                    },
                ),
            ];
            for (target, id, key, title) in destinations {
                if !split && target.split_direction().is_some() {
                    continue;
                }
                let label = format!("{}  {title}", hotkeys::display_chord(key));
                actions.push((QuickResultAction::Open(target), id, label));
            }
        }
        for (action, id, title) in QuickFileAction::choices(self, path) {
            actions.push((QuickResultAction::File(action), id, title.to_string()));
        }
        for (target, id, title) in actions {
            let button = div()
                .id(id)
                .role(Role::Button)
                .aria_label(title.clone())
                .tab_index(0)
                .focus_visible(|r| r.underline())
                .px_2()
                .py_1()
                .rounded_sm()
                .cursor_pointer()
                .hover(|r| r.bg(rgba(0x98989a33)))
                .child(title)
                .on_mouse_down(MouseButton::Left, |_, w, cx| {
                    w.prevent_default();
                    cx.stop_propagation();
                });
            row = row.child(bind(target, button));
        }
        row
    }
}

#[derive(Clone, Copy)]
pub(crate) enum QuickResultAction {
    Open(QuickTarget),
    File(QuickFileAction),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuickFileAction {
    Link(bool),
    Uri(bool),
    Relative,
    Absolute,
    Reveal,
}

impl QuickFileAction {
    pub(crate) fn choices(d: &Desk, path: &str) -> Vec<(Self, &'static str, &'static str)> {
        let lang = d.appearance.language;
        let markdown = d.workspace.links.markdown;
        let mut choices = Vec::new();
        if d.v.document_kind_at(path).is_some() {
            for format in [markdown, !markdown] {
                choices.push((
                    Self::Link(format),
                    if format == markdown {
                        "quick-link"
                    } else {
                        "quick-link-other"
                    },
                    if format {
                        lang.text("Копировать Markdown-ссылку", "Copy Markdown link")
                    } else {
                        lang.text("Копировать вики-ссылку", "Copy wikilink")
                    },
                ));
            }
            if d.v.document_uri(path, false).is_some() {
                choices.push((
                    Self::Uri(false),
                    "quick-uri",
                    lang.text("URI CheKakObs", "CheKakObs URI"),
                ));
            }
            if d.v.document_uri(path, true).is_some() {
                choices.push((
                    Self::Uri(true),
                    "quick-obsidian-uri",
                    lang.text("URI Obsidian", "Obsidian URI"),
                ));
            }
        }
        choices.extend([
            (
                QuickFileAction::Relative,
                "quick-relative",
                lang.text("Копировать путь", "Copy path"),
            ),
            (
                QuickFileAction::Absolute,
                "quick-absolute",
                lang.text("Копировать полный путь", "Copy absolute path"),
            ),
            (
                QuickFileAction::Reveal,
                "quick-reveal",
                crate::hotkeys::reveal_title(lang),
            ),
        ]);
        choices.retain(|(action, _, _)| {
            *action != Self::Absolute || d.v.tree_absolute_path(path).is_some()
        });
        choices
    }

    pub(crate) fn operation(self) -> &'static str {
        match self {
            Self::Link(false) => "copyWiki",
            Self::Link(true) => "copyMarkdown",
            Self::Uri(false) => "copyUri",
            Self::Uri(true) => "copyObsidianUri",
            Self::Relative => "copyRelative",
            Self::Absolute => "copyAbsolute",
            Self::Reveal => "revealSystem",
        }
    }

    pub(crate) fn from_op(op: &str, markdown: bool) -> Option<Self> {
        match op {
            "copyLink" => Some(Self::Link(markdown)),
            "copyWiki" => Some(Self::Link(false)),
            "copyMarkdown" => Some(Self::Link(true)),
            "copyUri" => Some(Self::Uri(false)),
            "copyObsidianUri" => Some(Self::Uri(true)),
            "copyRelative" => Some(Self::Relative),
            "copyAbsolute" => Some(Self::Absolute),
            "revealSystem" => Some(Self::Reveal),
            _ => None,
        }
    }

    pub(crate) fn failure(self, lang: vault::UiLanguage, error: &str) -> String {
        match (self, error) {
            (_, "File changed. Refresh desktop_quick") => lang.text(
                "Файл недоступен. Обновите поиск",
                "File unavailable. Refresh search",
            ),
            (Self::Link(_), _) => lang.text(
                "Не удалось создать однозначную ссылку. Скопируйте путь",
                "Cannot create an unambiguous link. Copy the path instead",
            ),
            (Self::Uri(_), _) => {
                lang.text("Ссылка на документ недоступна", "Document URI unavailable")
            }
            _ => lang.text("Файл недоступен", "File unavailable"),
        }
        .into()
    }

    pub(crate) fn run(self, v: &Vault, path: &str, cx: &mut App) -> chekakobs_mcp::Reply {
        let target = v
            .explorer_target(path)
            .map_err(|_| "File changed. Refresh desktop_quick")?;
        let text = match self {
            Self::Link(markdown) => v
                .clipboard_file_links(&[path], markdown)
                .map_err(|_| "Cannot create an unambiguous link. Copy the relative path instead")?,
            Self::Uri(obsidian) => v
                .document_uri(path, obsidian)
                .ok_or("Document URI unavailable")?,
            Self::Relative => path.to_owned(),
            Self::Absolute => v
                .tree_absolute_path(path)
                .ok_or("Absolute path unavailable")?,
            Self::Reveal => {
                cx.reveal_path(&target);
                return Ok(serde_json::json!({"dispatched":true,"path":path}));
            }
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        Ok(serde_json::json!({"copied":true,"path":path}))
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

    pub(super) fn split_direction(self) -> Option<bool> {
        match self {
            Self::Right => Some(false),
            Self::Down => Some(true),
            _ => None,
        }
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
    month_notes: std::cell::RefCell<Option<daily::MonthNotes>>,
    pub(super) tab_origin: Option<AnyWindowHandle>,
    tab_types: std::collections::BTreeSet<&'static str>,
    pub(super) mode: Mode,
    pub(super) graph_plan: Option<vault::graph::MissingPlan>,
    pub(super) parent_folder: Option<String>,
    creation_origin: Option<Box<Picker>>,
    query: String,
    pub(super) error: String,
    pub(super) pending: bool,
    pub(super) review: Option<vault::Composition>,
    pub(super) composition_editor: Option<EntityId>,
    pub(super) composition_suggestion: Option<String>,
    pub(super) composition_generation: u64,
    pub(super) composition_page: usize,
    pub(super) composition_diff: Option<(usize, usize)>,
    pub(super) composition_changes: Option<composer::Changes>,
    pub(super) template: Option<std::rc::Rc<journal::TemplateReview>>,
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
    // The destination chooser temporarily owns the original creation form.
    pub(super) fn editing_disabled_module(&self, next: &vault::Workspace) -> bool {
        if let Some(origin) = &self.creation_origin {
            return origin.editing_disabled_module(next);
        }
        match self.mode {
            Mode::NewCanvas => !next.canvas,
            Mode::Base { .. } => !next.bases,
            Mode::Compose(_) => !next.composer,
            Mode::Property(_) | Mode::PropertyList(_) => !next.properties,
            _ => false,
        }
    }

    pub(super) fn creation_name(&self, input: &str) -> vault::Result<String> {
        let mut name = input.trim().replace('\\', "/");
        if let Some(parent) = &self.parent_folder {
            if name.is_empty() || name.contains('/') || matches!(name.as_str(), "." | "..") {
                return Err("Введите имя без пути к папке".into());
            }
            name.insert_str(0, parent);
        }
        Ok(name)
    }

    pub(super) fn destination_hit(&self, path: &str) -> Option<&vault::quick::Hit> {
        self.quick_hits.get(path)
    }

    pub(super) fn remember_destination(&mut self, destination: &str) {
        // A newly typed path or a direct MCP plan may be outside the visible results.
        self.restoring = self
            .rows
            .iter()
            .find(|(_, cmd)| matches!(cmd, Cmd::Open(path) if path == destination))
            .or_else(|| self.rows.get(self.index))
            .and_then(|(_, cmd)| match cmd {
                Cmd::Open(path) => Some(path.clone()),
                _ => None,
            });
    }

    pub(super) fn destination_query_matches(&self, value: &str) -> bool {
        self.query == value
    }

    pub(crate) fn destination_page(&self) -> usize {
        self.offset / 200 + 1
    }

    pub(super) fn picker_viewport(&self) -> hotkeys::PickerViewport<'_> {
        hotkeys::PickerViewport::new(&self.scroll, self.rows.len(), self.index)
    }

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
    pub(super) fn suggest_linked_note(
        &mut self,
        mut path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !path.contains('/') && self.workspace.new_note_folder != "/" {
            path = format!("./{path}");
        }
        self.start_picker(Mode::NewNote, w, cx);
        if let Some(p) = self
            .picker
            .as_ref()
            .filter(|p| matches!(p.mode, Mode::NewNote))
        {
            p.input.update(cx, |input, cx| input.set_value(path, w, cx));
        }
    }

    pub(crate) fn quick_tree_query(&self, folder: &str) -> Option<String> {
        if !self.enabled(&Cmd::Quick)
            || !folder.ends_with('/')
            || !self.v.all_folder_paths().contains(folder)
        {
            return None;
        }
        let query = vault::quick::SwitcherQuery::default().with_folder(folder)?;
        (query.len() <= 4096).then_some(query)
    }

    pub(crate) fn quick_tree_folder(
        &mut self,
        folder: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.q.read(cx).is_composing()
            || self
                .tabs
                .get(self.active)
                .is_some_and(|t| t.e.read(cx).is_composing())
        {
            return false;
        }
        let Some(query) = self.quick_tree_query(folder) else {
            return false;
        };
        let end = query.len();
        self.start_picker_at(
            Mode::Quick,
            None,
            Some(vault::QuickTab {
                query,
                ..Default::default()
            }),
            w,
            cx,
        );
        let Some(p) = self
            .picker
            .as_ref()
            .filter(|p| matches!(p.mode, Mode::Quick))
        else {
            return false;
        };
        p.input
            .update(cx, |field, cx| field.set_selected_range(end..end, cx));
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
            Mode::Compose(r) if r.heading.is_some() => r.heading.as_ref().unwrap().1.clone(),
            Mode::Quick => resume.as_ref().map(|q| q.query.clone()).unwrap_or_default(),
            Mode::Base { folder, .. } => folder.clone(),
            Mode::Web => self
                .web
                .active
                .map(|i| self.web.items[i].url.clone())
                .unwrap_or_default(),
            Mode::Daily(day, _) => day.clone(),
            Mode::Property(edit) => edit.value.clone(),
            _ => String::new(),
        };
        let lang = self.appearance.language;
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(match &mode {
                    Mode::Base { .. } if parent_folder.is_some() => {
                        lang.text("Название базы", "Base name")
                    }
                    Mode::NewFolder if parent_folder.is_some() => {
                        lang.text("Имя папки", "Folder name")
                    }
                    Mode::NewCanvas if parent_folder.is_some() => {
                        lang.text("Название холста", "Canvas name")
                    }
                    Mode::Property(edit)
                        if edit.extra.is_some() || edit.op == vault::properties::Action::Rename =>
                    {
                        lang.text("Имя свойства", "Property name")
                    }
                    Mode::PropertyList(_) => "",
                    Mode::Property(_) => lang.text("Значение свойства", "Property value"),
                    Mode::Daily(..) => "YYYY-MM-DD",
                    Mode::GoTo(target) => target.placeholder(lang),
                    Mode::Web => "https://…",
                    Mode::Base { .. } => lang.text(
                        "Название базы или путь в существующей папке",
                        "Base name or path in an existing folder",
                    ),
                    Mode::NewCanvas => lang.text(
                        "Название холста или путь в существующей папке",
                        "Canvas name or path in an existing folder",
                    ),
                    Mode::Destination { .. } => lang.text(
                        "Название папки, путь или / для корня",
                        "Folder name, path or / for vault root",
                    ),
                    Mode::NewNote => lang.text("Название заметки", "Note name"),
                    Mode::NewFolder => lang.text(
                        "Имя папки или путь внутри хранилища",
                        "Folder name or path in this vault",
                    ),
                    Mode::Compose(r) if r.heading.is_some() => {
                        lang.text("Новое название", "New heading title")
                    }
                    Mode::Compose(_) => lang.text(
                        "Заметка или путь для нового файла",
                        "Note or path for the new file",
                    ),
                    Mode::FileMenu(_) => lang.text("Найти действие файла", "Search file actions"),
                    Mode::Quick => lang.text(
                        "Введите название, путь или псевдоним",
                        "Type a name, path or alias",
                    ),
                    Mode::GraphSources(_) => {
                        lang.text("Путь документа или ID карточки", "Document path or card ID")
                    }
                    Mode::Links { .. } => {
                        lang.text("Уточните путь к файлу", "Specify the file path")
                    }
                    Mode::Slash(_) => lang.text("Введите команду", "Type a command"),
                    Mode::OpenTabs(_) => lang.text(
                        "Название, путь, folder:Папка, type:pdf, group:2, window:1",
                        "Name, path, folder:Notes, type:pdf, group:2, window:1",
                    ),
                    Mode::Palette => lang.text(
                        "Найти команду или сочетание клавиш",
                        "Find a command or hotkey",
                    ),
                    Mode::Templates { .. } => lang.text(
                        "Найти шаблон по названию или пути",
                        "Find a template by name or path",
                    ),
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
            month_notes: Default::default(),
            tab_origin: None,
            tab_types: Default::default(),
            graph_plan: None,
            creation_origin: None,
            parent_folder,
            mode,
            query: String::new(),
            error: String::new(),
            pending: false,
            review: None,
            composition_editor: None,
            composition_suggestion: None,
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
        if matches!(
            self.picker.as_ref().map(|p| &p.mode),
            Some(Mode::OpenTabs(_))
        ) {
            let id = input.entity_id();
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(350))
                        .await;
                    if !this
                        .update(cx, |s, cx| s.refresh_open_tabs(id, cx))
                        .unwrap_or(false)
                    {
                        break;
                    }
                }
            })
            .detach();
        }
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
    pub(super) fn refresh_composition_destinations(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        if !matches!(p.mode, Mode::Compose(_))
            || p.pending
            || p.review.is_some()
            || p.input.read(cx).is_composing()
            || p.input.read(cx).value().as_ref() != p.query
        {
            return;
        }
        p.restoring = p.rows.get(p.index).and_then(|(_, cmd)| match cmd {
            Cmd::Open(path) => Some(path.clone()),
            _ => None,
        });
        self.back_to_destinations(cx);
    }

    pub(super) fn back_to_destinations(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &self.picker
            && matches!(p.mode, Mode::Compose(_))
        {
            self.filter_picker_at(p.query.clone(), p.offset, None, p.restoring.clone(), cx);
        }
    }

    // Detached windows can change without notifying the main window.
    // Keep the selected view by identity, never by title or list position.
    fn refresh_open_tabs(&mut self, id: gpui::EntityId, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.picker.as_ref().filter(|p| p.input.entity_id() == id) else {
            return false;
        };
        let Mode::OpenTabs(recent) = &p.mode else {
            return false;
        };
        if cx.has_active_drag()
            || p.input.read(cx).is_composing()
            || p.input.read(cx).value().as_ref() != p.query
        {
            return true;
        }
        let mut types = Default::default();
        let rows = self.open_tab_rows(&p.query, *recent, &mut types);
        if p.tab_types == types && rows.len() == p.rows.len()
            && rows.iter().zip(&p.rows).all(|((label, cmd), (old, prior))| {
                label == old && matches!((cmd, prior), (Cmd::TabHit(a), Cmd::TabHit(b)) if !a.changed_since(b))
            })
        {
            return true;
        }
        let index = p
            .rows
            .get(p.index)
            .and_then(|(_, selected)| {
                rows.iter().position(|(_, cmd)| {
                    matches!((cmd, selected),
                (Cmd::TabHit(a), Cmd::TabHit(b)) if a.same(b))
                })
            })
            .unwrap_or_else(|| p.index.min(rows.len().saturating_sub(1)));
        let p = self.picker.as_mut().unwrap();
        p.cancel_enter();
        p.cancel = Arc::default();
        p.tab_generation = p.tab_generation.wrapping_add(1);
        p.tab_types = types;
        p.rows = rows;
        if index != p.index && !p.rows.is_empty() {
            p.scroll.scroll_to_item(index);
        }
        p.index = index;
        cx.notify();
        true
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
            Cmd::LocalLinkHistory(undo) => self
                .visible_note()
                .is_some_and(|t| self.paired_step(t, *undo, cx).is_some()),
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
        ) && !matches!(mode, Mode::Compose(r) if r.heading.is_some());
        let mut tab_types = Default::default();
        let commands = match mode {
            Mode::Daily(..) => self.daily_choice(&query).into_iter().collect(),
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
            Mode::FileMenu(menu) => menu.rows(self, &query),
            Mode::GraphSources(sources) => graph::missing::filtered(sources, &query)
                .map(|source| {
                    let label = format!("{} → {}", graph::missing::label(source), source.target());
                    (label, Cmd::Open(source.source().to_owned()))
                })
                .collect(),
            Mode::OpenTabs(recent) => self.open_tab_rows(&query, *recent, &mut tab_types),
            Mode::Palette => self.palette_commands(&query, cx),
            Mode::Slash(_) => hotkeys::ranked(
                &self.workspace,
                &self.layouts,
                self.appearance.language,
                &query,
                |c| !matches!(c, Cmd::LocalLinkHistory(_)) && self.enabled(c),
            ),
            Mode::Links {
                paths,
                link,
                beside,
                split_link,
                detached,
                ..
            } => link_choices::paths(paths, &query)
                .map(|(_, p)| {
                    (
                        p.clone(),
                        if let Some(down) = split_link {
                            Cmd::FollowSplit(p.clone(), link.clone(), *down)
                        } else if *detached {
                            Cmd::FollowWindow(p.clone(), link.clone())
                        } else if *beside {
                            Cmd::FollowBeside(p.clone(), link.clone())
                        } else {
                            Cmd::Follow(p.clone(), link.clone())
                        },
                    )
                })
                .collect(),
            Mode::Templates { list } => list.rows(&query),
        };
        let context = matches!(mode, Mode::Quick).then(|| QuickContext::capture(self, &query));
        let active_recent = (matches!(mode, Mode::Quick) && query.trim().is_empty())
            .then(|| self.active_tree_path().map(str::to_owned))
            .flatten();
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
            edit.suggest_type(
                self.sidebar
                    .catalog
                    .new_type(&self.v, &self.workspace, &query),
                cx,
            );
        }
        p.query = query.clone();
        p.error.clear();
        p.index = 0;
        p.scroll = ScrollHandle::new();
        p.rows = commands;
        if matches!(&p.mode, Mode::Compose(r) if r.heading.is_some()) {
            p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            p.cancel = Arc::default();
        }
        if let Mode::Daily(month, _) = &mut p.mode {
            let prefix = format!("{query}-01");
            let candidate = if query.len() == 7 { &prefix } else { &query };
            if candidate.len() == 10
                && let Some(value) = vault::properties::month(candidate, 0)
            {
                *month = value.first.to_string();
            }
            if p.rows.is_empty() {
                let lang = self.appearance.language;
                p.error = if query.len() == 7 && month.starts_with(&query) {
                    lang.text("Выберите день", "Choose a day")
                } else if query.len() == 10
                    && vault::properties::month(&query, 0).is_some()
                    && self.workspace.journal.property_day_path(&query).is_none()
                {
                    lang.text(
                        "Нельзя восстановить дату из имени. Проверьте формат ежедневных заметок",
                        "Cannot infer the date from the filename. Check the daily note format",
                    )
                } else {
                    lang.text(
                        "Проверьте дату ГГГГ-ММ-ДД и путь ежедневных заметок",
                        "Check YYYY-MM-DD and the daily notes path",
                    )
                }
                .into();
            }
        }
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
            Mode::Daily(..)
                | Mode::GraphSources(_)
                | Mode::FileMenu(_)
                | Mode::Links { .. }
                | Mode::OpenTabs(_)
                | Mode::GoTo(_)
        ) {
            if matches!(p.mode, Mode::Daily(..)) {
                p.cancel.store(true, Ordering::Relaxed);
            }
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
            Mode::Destination { excluded, .. } => Some(excluded.clone()),
            _ => None,
        };
        let boards = self.workspace.canvas && source.is_none();
        let bases = self.workspace.bases && source.is_none();
        let excluded =
            vault::Exclusions::parse(&self.workspace.search.excluded).unwrap_or_default();
        let index = destination
            .is_none()
            .then(|| self.quick_snapshot(&query, cx));
        let attachments = self.workspace.quick_attachments;
        let mut recent = if index.is_some() && source.is_none() {
            self.recent_documents.clone()
        } else {
            Vec::new()
        };
        if let Some(active) = active_recent {
            QuickContext::prioritize_active(&mut recent, &active);
        }
        let token = cancel.clone();
        let (tx, rx) = async_channel::bounded(2);
        let task = cx.background_executor().spawn(async move {
            let cancelled = || token.load(Ordering::Relaxed);
            if let Some(excluded) = destination {
                let hits = vault::quick::destinations_excluding(
                    &v, &excluded, &query, offset, 201, cancelled,
                );
                let _ = tx.send((hits, true, offset)).await;
                return;
            }
            let Some(index) = index else { return };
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
            if let Some(from) = source {
                let (page, hits) =
                    index().composition_page(&v, &request, &from, anchor.as_deref(), cancelled);
                let _ = tx.send((hits, true, page)).await;
                return;
            }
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
                    if s.picker.as_ref().is_some_and(|p| {
                        Arc::ptr_eq(&cancel, &p.cancel)
                            && p.context.as_ref().is_some_and(|snapshot| !snapshot.current(s))
                    }) {
                        s.sync_quick_picker(cx);
                        return;
                    }
                    let Some(p) = s
                        .picker
                        .as_mut()
                        .filter(|p| Arc::ptr_eq(&cancel, &p.cancel))
                    else {
                        return;
                    };
                    // A queued key must wait for aliases and final ranking.
                    if !done && (p.enter.is_some() || (matches!(p.mode, Mode::Quick) && hits.is_empty())) {
                        return;
                    }
                    if done && matches!(p.mode, Mode::Quick | Mode::Compose(_)) && offset > 0 && hits.is_empty() {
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
                            .push((s.appearance.language.text("← Предыдущие результаты","← Previous results").into(), Cmd::Page(offset - 200)));
                        p.index = usize::from(!hits.is_empty());
                    }
                    for hit in hits.into_iter().take(200) {
                        let path = hit.path.clone();
                        if matches!(p.mode, Mode::Destination { .. }) {
                            let label = if path.is_empty() {
                                s.appearance.language.text("/  Корень хранилища", "/  Vault root").to_owned()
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
                        let label = QuickLabel::new(&path, Some(&hit), recent, s.appearance.language).label();
                        if matches!(p.mode, Mode::Quick | Mode::Compose(_)) {
                            p.quick_hits.insert(path.clone(), hit);
                        }
                        p.rows.push((label, Cmd::Open(path)));
                    }
                    if more {
                        p.rows
                            .push((s.appearance.language.text("Следующие результаты →","Next results →").into(), Cmd::Page(offset + 200)))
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
                                s.appearance.language.text("Выбранный файл исчез из результатов. Выберите другой файл.", "The selected file is no longer in the results. Choose another file.").into();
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
        if matches!(p.mode, Mode::Daily(..)) {
            return self.choose_daily_date(w, cx);
        }
        if let Cmd::FileMenuItem(op) = cmd {
            let _ = self.run_file_menu(op, w, cx);
            return;
        }
        if let Mode::GraphSources(sources) = &p.mode {
            let Cmd::Open(path) = cmd else { return };
            let Some(source) = graph::missing::filtered(sources, &p.query)
                .nth(i)
                .filter(|s| s.source() == path)
                .cloned()
            else {
                return;
            };
            if let Err(message) = self.review_graph_note(&source, w, cx)
                && let Some(p) = &mut self.picker
            {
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
                p.error = self
                    .appearance
                    .language
                    .text(
                        "Завершите ввод или текущую операцию перед переходом",
                        "Finish current input or operation before switching tabs",
                    )
                    .into();
            }
            cx.notify();
            return;
        }
        if let Cmd::TabHit(hit) = &cmd
            && !self.tab_still_open(hit)
        {
            self.filter_picker(p.query.clone(), 0, cx);
            if let Some(p) = &mut self.picker {
                p.error = self
                    .appearance
                    .language
                    .text(
                        "Список вкладок изменился. Выберите вкладку ещё раз",
                        "Tabs changed. Select a tab again",
                    )
                    .into();
            }
            return;
        }
        if let Mode::Links {
            from,
            link,
            paths,
            split_link,
            detached,
            beside,
        } = &p.mode
        {
            let current = self.v.navigation_paths(from, link);
            if current != *paths {
                let chosen = p.rows[i].0.clone();
                let query = p.query.clone();
                let p = self.picker.as_mut().unwrap();
                if let Mode::Links { paths, .. } = &mut p.mode {
                    *paths = current;
                }
                self.filter_picker(query, 0, cx);
                if let Some(p) = &mut self.picker {
                    if let Some(index) = p.rows.iter().position(|(path, _)| path == &chosen) {
                        p.highlight(index);
                    }
                    p.error = self
                        .appearance
                        .language
                        .text(
                            "Список файлов изменился. Уточните выбор",
                            "File list changed. Check your choice.",
                        )
                        .into();
                }
                return;
            }
            let path = &p.rows[i].0;
            if !self.v.contains_note(path) {
                let address = match self.v.selected_file_link(from, link, path) {
                    Ok((address, kind)) => {
                        if (split_link.is_some() && !self.can_split_quick_file(path))
                            || (*beside && !self.can_open_document_tab(path))
                            || (*detached && !self.can_window_document(kind, path))
                        {
                            self.picker.as_mut().unwrap().error = self
                                .appearance
                                .language
                                .text(
                                    "Способ открытия больше недоступен",
                                    "Destination no longer available",
                                )
                                .into();
                            cx.notify();
                            return;
                        }
                        address
                    }
                    Err(message) => {
                        self.picker.as_mut().unwrap().error = message;
                        cx.notify();
                        return;
                    }
                };
                let cmd = if let Some(down) = split_link {
                    Cmd::SplitLink(from.clone(), address, *down)
                } else if *detached {
                    Cmd::WindowLink(from.clone(), address)
                } else if *beside {
                    Cmd::LinkBeside(from.clone(), address)
                } else {
                    Cmd::Link(from.clone(), address)
                };
                self.dismiss_picker(w, cx);
                self.action(cmd, w, cx);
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
            if target == QuickTarget::FileMenu {
                if let Cmd::Open(path) = cmd {
                    self.show_file_menu(path, true, w, cx);
                }
                return;
            }
            if target == QuickTarget::Views {
                if let Cmd::Open(path) = &cmd
                    && let Err(message) = self.quick_views(path, true, w, cx)
                {
                    if let Some(p) = &mut self.picker {
                        p.error = message;
                    } else {
                        self.status = message;
                    }
                    cx.notify();
                }
                return;
            }
            if let Cmd::Open(path) = &cmd
                && self.v.is_other_file(path)
            {
                match self.open_quick_file(path, target != QuickTarget::Current, w, cx) {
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
            if target != QuickTarget::Current
                && let Cmd::Open(path) = &cmd
            {
                let result = match target {
                    QuickTarget::Tab => self.quick_document_tab(path, w, cx),
                    QuickTarget::Right if self.v.contains_note(path) => {
                        self.note_to_right(path, w, cx)
                    }
                    QuickTarget::Right | QuickTarget::Down => {
                        self.split_document(path, target == QuickTarget::Down, w, cx)
                    }
                    QuickTarget::Window if self.v.contains_note(path) => {
                        self.quick_note_window(path, w, cx)
                    }
                    QuickTarget::Window => {
                        self.dismiss_picker(w, cx);
                        self.open_quick_file(path, true, w, cx)
                    }
                    QuickTarget::FileMenu | QuickTarget::Views | QuickTarget::Current => {
                        unreachable!()
                    }
                };
                if let Err(message) = result {
                    if let Some(p) = &mut self.picker {
                        p.error = message;
                    } else {
                        self.status = message;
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
        if matches!(p.mode, Mode::Destination { .. }) {
            if let Cmd::MoveDestination(path) = cmd {
                let _ = self.choose_destination(&path, w, cx);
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
                self.picker.as_mut().unwrap().error = self
                    .appearance
                    .language
                    .text(
                        "Связанная вкладка изменилась. Откройте палитру заново",
                        "Linked tab changed. Reopen the command palette",
                    )
                    .into();
                cx.notify();
                return;
            }
            if !self.enabled(&cmd) || matches!(&p.mode, Mode::Slash(t) if !self.slash_valid(t,cx)) {
                self.picker.as_mut().unwrap().error = self
                    .appearance
                    .language
                    .text(
                        "Команда недоступна или текст изменился. Нажмите Esc",
                        "Command unavailable or text changed. Press Esc",
                    )
                    .into();
                cx.notify();
                return;
            }
            self.remember_command(&cmd);
        }
        self.dismiss_picker(w, cx);
        self.action(cmd, w, cx)
    }
    pub(super) fn create_from_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let _ = self.submit_creation(w, cx);
    }

    pub(super) fn submit_creation(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let p = self.picker.as_ref()?;
        if p.input.read(cx).is_composing() {
            return None;
        }
        let path = match self.resolve_creation(p, cx) {
            Ok(path) => path,
            Err(error) => {
                self.picker.as_mut()?.error = error;
                cx.notify();
                return None;
            }
        };
        let contextual = p.parent_folder.is_some();
        if matches!(p.mode, Mode::Base { .. }) {
            return match self.finish_base_picker(path, w, cx) {
                Ok(created) => Some(created),
                Err(error) => {
                    if let Some(p) = &mut self.picker {
                        p.error = error;
                    }
                    cx.notify();
                    None
                }
            };
        }
        let canvas = matches!(p.mode, Mode::NewCanvas);
        let folder = matches!(p.mode, Mode::NewFolder);
        let result = if canvas {
            Arc::make_mut(&mut self.v).create_canvas(&path)
        } else if folder {
            Arc::make_mut(&mut self.v).create_folder(&path)
        } else if let Some(plan) = &p.graph_plan {
            Arc::make_mut(&mut self.v).create_graph_note(plan)
        } else {
            Arc::make_mut(&mut self.v).create(&path, "")
        };
        if let Err(e) = result {
            self.picker.as_mut()?.error = e;
            cx.notify();
            return None;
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
            self.action(Cmd::Open(path.clone()), w, cx)
        } else {
            self.edit_note(path.clone(), w, cx)
        }
        self.refresh_at(self.v.clone(), target, cx);
        Some(path)
    }
    pub(super) fn refresh_palette_pins(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.picker else { return };
        let rows = match &p.mode {
            Mode::Palette => self.palette_commands(&p.query, cx),
            Mode::Slash(_) => hotkeys::ranked(
                &self.workspace,
                &self.layouts,
                self.appearance.language,
                &p.query,
                |c| !matches!(c, Cmd::LocalLinkHistory(_)) && self.enabled(c),
            ),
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

    pub(super) fn picker_hotkey(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let p = self.picker.as_ref().ok_or("Picker closed")?;
        if !matches!(p.mode, Mode::Palette | Mode::Slash(_))
            || p.pending
            || p.input.read(cx).is_composing()
            || p.input.read(cx).value().as_ref() != p.query
            || matches!(&p.mode, Mode::Slash(t) if !self.slash_valid(t,cx))
            || cx.has_active_drag()
        {
            return Err("Picker busy or changed");
        }
        let (_, cmd) = p.rows.get(index).cloned().ok_or("Unknown row")?;
        self.palette_hotkey(&cmd, w, cx)?;
        self.dismiss_picker(w, cx);
        Ok(())
    }

    pub(super) fn pin_picker_command(
        &mut self,
        index: usize,
        desired: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let p = self.picker.as_ref().ok_or("Picker closed")?;
        if !matches!(p.mode, Mode::Palette | Mode::Slash(_))
            || p.pending
            || p.input.read(cx).is_composing()
            || p.input.read(cx).value().as_ref() != p.query
            || cx.has_active_drag()
            || self.recovery_in_progress()
            || self.move_progress.is_some()
        {
            return Err("Picker busy or changed");
        }
        let (_, cmd) = p.rows.get(index).cloned().ok_or("Unknown row")?;
        if self.command_pin_state(&cmd) != Some(!desired) {
            return Err("Pin state changed or unavailable");
        }
        if let Some(p) = self.picker.as_mut() {
            p.highlight(index);
        }
        self.toggle_palette_pin(&cmd, cx).map_err(|error| {
            if let Some(p) = self.picker.as_mut() {
                p.error = error;
            }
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
        let Some(pinned) = hit.pinned else {
            return false;
        };
        p.cancel_enter();
        let query = p.query.clone();
        let changed = !self.jump_busy(cx) && self.set_tab_hit_pin(&hit, !pinned, cx);
        self.filter_picker(query, 0, cx);
        if let Some(p) = self.picker.as_mut() {
            if !changed {
                p.error = self
                    .appearance
                    .language
                    .text(
                        "Вкладка изменилась или занята. Проверьте обновлённый список",
                        "Tab changed or busy. Check the refreshed list",
                    )
                    .into();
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
        if self.property_completion_key(e, w, cx) || self.property_list_key(e, w, cx) {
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
        if key == "enter" && p.filter_focus.contains_focused(w, cx) {
            p.cancel_enter();
            return;
        }
        if !e.is_held || key != "enter" {
            p.cancel_enter();
        }
        match key {
            "right"
                if matches!(p.mode, Mode::Quick)
                    && !e.keystroke.modifiers.modified()
                    && p.input.read(cx).focus_handle(cx).is_focused(w)
                    && p.input.read(cx).selected_range() == (p.query.len()..p.query.len())
                    && matches!(p.rows.get(p.index), Some((_, Cmd::Open(_)))) =>
            {
                if !e.is_held
                    && let Some((_, Cmd::Open(path))) = p.rows.get(p.index).cloned()
                {
                    self.show_file_menu(path, true, w, cx);
                }
            }
            "f4" if matches!(p.mode, Mode::OpenTabs(_)) && !e.keystroke.modifiers.modified() => {
                if !e.is_held {
                    self.reveal_picker_file(w, cx);
                }
            }
            "f4" if p.can_pick_creation_folder() && !e.keystroke.modifiers.modified() => {
                if !e.is_held {
                    let _ = self.pick_creation_folder(w, cx);
                }
            }
            "f5" if matches!(p.mode, Mode::Compose(_)) && !e.keystroke.modifiers.modified() => {
                if !e.is_held {
                    self.refresh_composition_destinations(cx);
                }
            }
            "f5" if matches!(p.mode, Mode::Destination { .. })
                && !e.keystroke.modifiers.modified() =>
            {
                if !e.is_held {
                    let query = p.input.read(cx).value().to_string();
                    self.filter_picker(query, 0, cx);
                }
            }
            "f5" if matches!(p.mode, Mode::OpenTabs(_)) && !e.keystroke.modifiers.modified() => {
                if !e.is_held {
                    self.refresh_tab_picker(w, cx);
                }
            }
            "escape" => {
                self.cancel_picker_from_origin(w, cx);
            }
            "enter" if matches!(p.mode, Mode::OpenTabs(_)) && hotkeys::pin_key(&e.keystroke) => {
                if !e.is_held {
                    let index = p.index;
                    self.pin_picker_tab(index, cx);
                }
            }
            "up" | "down" | "home" | "end" | "pageup" | "pagedown" if p.template.is_some() => {
                if let Some(review) = &p.template {
                    review.scroll_key(key);
                }
                cx.notify();
            }
            "backspace" if p.template.is_some() => {
                if !e.is_held {
                    self.back_to_templates(w, cx);
                }
            }
            "enter" if p.template.is_some() => {
                if !e.is_held {
                    self.confirm_template(w, cx);
                }
            }
            "enter" if matches!(p.mode, Mode::Templates { .. }) && e.keystroke.modifiers.shift => {
                if !e.is_held
                    && let Some((_, Cmd::InsertTemplate(path, ..))) = p.rows.get(p.index).cloned()
                    && let Err(message) = self.pick_main_template(&path, true, w, cx)
                    && let Some(p) = self.picker.as_mut()
                {
                    p.error = message;
                    cx.notify();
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
                        // Repeating the shortcut that opened a preview must not commit it.
                        if !e.keystroke.modifiers.modified() && !e.keystroke.modifiers.shift {
                            self.confirm_composition(w, cx)
                        }
                    } else if matches!(&p.mode, Mode::Compose(r) if r.heading.is_some()) {
                        self.plan_heading_rename(cx)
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
                ) || (matches!(p.mode, Mode::Quick)
                    && QuickTarget::create_chord(e.keystroke.modifiers)) =>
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
                    self.quick_enter(QuickTarget::from_modifiers(m), w, cx)
                }
            }
            "pageup" | "pagedown" if matches!(&p.mode, Mode::GoTo(target) if target.is_indexed()) => {
                if !p.pending && !p.tab_input_pending(cx) && !p.rows.is_empty() {
                    let down = key == "pagedown";
                    if e.keystroke.modifiers.control || e.keystroke.modifiers.platform {
                        if !e.is_held && let Mode::GoTo(target) = &p.mode
                            && let Some(i) = p.rows.iter().position(|(_,cmd)| matches!(cmd,Cmd::Page(to) if (*to>target.offset()) == down))
                        {
                            self.choose(i,w,cx);
                        }
                    } else {
                        p.highlight(p.picker_viewport().page(down));
                        cx.notify();
                    }
                }
            }
            "pageup" | "pagedown" if matches!(p.mode, Mode::OpenTabs(_)) => {
                let group = e.keystroke.modifiers.control || e.keystroke.modifiers.platform;
                let direction = match (group, key) {
                    (true, "pageup") => "previousGroup",
                    (true, _) => "nextGroup",
                    (false, "pageup") => "pageUp",
                    (false, _) => "pageDown",
                };
                if !p.pending
                    && !p.tab_input_pending(cx)
                    && !cx.has_active_drag()
                    && let Ok(index) = p.tab_destination(direction)
                {
                    p.highlight(index);
                    cx.notify();
                }
            }
            "pageup" | "pagedown"
                if matches!(
                    p.mode,
                    Mode::Palette
                        | Mode::Slash(_)
                        | Mode::FileMenu(_)
                        | Mode::Links { .. }
                        | Mode::Templates { .. }
                ) && !p.rows.is_empty() =>
            {
                let next = p.picker_viewport().page(key == "pagedown");
                p.highlight(next);
                cx.notify();
            }
            "up" | "down"
                if matches!(p.mode, Mode::Daily(..))
                    && e.keystroke.modifiers == gpui::Modifiers::secondary_key(cx) =>
            {
                if !e.is_held {
                    self.jump_daily_note(key == "down", w, cx);
                }
            }
            "pageup" | "pagedown" | "up" | "down"
                if matches!(p.mode, Mode::Daily(..)) && !e.keystroke.modifiers.modified() =>
            {
                if !p.tab_input_pending(cx)
                    && let Some(pick) = p.daily_key(key)
                {
                    self.pick_daily_date(pick, w, cx);
                }
            }
            "pageup" | "pagedown" if p.review.is_some() => {
                let file = e.keystroke.modifiers.control || e.keystroke.modifiers.platform;
                if !file || !e.is_held {
                    self.turn_composition_page(key == "pagedown", file, cx);
                }
            }
            "pageup" | "pagedown" if matches!(p.mode, Mode::Quick | Mode::Destination { .. }) => {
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
                    self.choose_with_tab(
                        i,
                        if separate {
                            QuickTarget::Tab
                        } else {
                            QuickTarget::Current
                        },
                        w,
                        cx,
                    )
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        w.prevent_default()
    }
    // Used by both desktop_picker and the final submit. Keep disk reads out of rendering.
    pub(super) fn resolve_creation(&self, p: &Picker, cx: &App) -> vault::Result<String> {
        let lang = self.appearance.language;
        let input = p.input.read(cx).value();
        if matches!(p.mode, Mode::Quick) {
            if !self.workspace.quick_switcher {
                return Err(lang
                    .text("Быстрый переход выключен", "Quick Switcher disabled")
                    .into());
            }
            let origin = self.note_origin();
            self.quick_candidate(&input, origin.as_deref())?;
            return self.v.available_note_path(
                &input,
                &self.workspace.new_note_folder,
                origin.as_deref(),
            );
        }
        let expected = self.creation_preview(p, cx)?;
        let name = p.creation_name(&input)?;
        let contextual = p.parent_folder.is_some();
        let path = match p.mode {
            Mode::Base { .. } => self.v.new_base_path(&name)?,
            Mode::NewFolder => self.v.new_folder_path(&name)?,
            Mode::NewCanvas => self.v.new_canvas_path(
                &name,
                if contextual {
                    ""
                } else {
                    &self.workspace.canvas_folder
                },
            )?,
            Mode::NewNote => self.v.available_note_path(
                &name,
                if contextual {
                    "/"
                } else {
                    &self.workspace.new_note_folder
                },
                self.note_origin().as_deref(),
            )?,
            _ => {
                return Err(lang
                    .text("Создание недоступно", "Creation unavailable")
                    .into());
            }
        };
        if path != expected {
            return Err(lang.text("Путь изменился", "Destination changed").into());
        }
        if p.graph_plan
            .as_ref()
            .is_some_and(|plan| !self.graph_plan_current(plan, cx))
        {
            return Err(lang
                .text(
                    "Исходный документ изменился. Повторите переход из графа",
                    "Source changed. Open the graph link again",
                )
                .into());
        }
        Ok(path)
    }

    fn creation_preview(&self, p: &Picker, cx: &App) -> vault::Result<String> {
        let lang = self.appearance.language;
        if self.move_progress.is_some() || self.recovery_in_progress() || self.review.is_some() {
            return Err(lang
                .text(
                    "Завершите текущую операцию",
                    "Finish the current operation first",
                )
                .into());
        }
        let input = p.input.read(cx).value();
        let missing = lang.text("Введите название", "Enter a name");
        if input.trim().is_empty() {
            return Err(missing.into());
        }
        let name = p.creation_name(&input).map_err(|_| {
            lang.text(
                "Введите имя без пути к папке",
                "Enter a name without a folder path",
            )
        })?;
        let contextual = p.parent_folder.is_some();
        let path = match &p.mode {
            Mode::NewNote => {
                let rule = if contextual {
                    "/"
                } else {
                    &self.workspace.new_note_folder
                };
                Vault::note_destination(&name, rule, self.note_origin().as_deref())
                    .map_err(|_| missing)?
            }
            Mode::NewFolder => name,
            Mode::NewCanvas if self.workspace.canvas => {
                let folder = if contextual {
                    ""
                } else {
                    &self.workspace.canvas_folder
                };
                Vault::document_destination(&name, Some(folder)).map_err(|_| missing)?
            }
            Mode::Base { target, .. } if self.workspace.bases => {
                if target
                    .as_ref()
                    .is_some_and(|t| !self.base_insertion_current(t, cx))
                {
                    return Err(lang
                        .text(
                            "Заметка или курсор изменились. Откройте команду заново",
                            "The note or cursor changed. Reopen the command",
                        )
                        .into());
                }
                Vault::document_destination(&name, None).map_err(|_| missing)?
            }
            _ => {
                return Err(lang
                    .text("Создание недоступно", "Creation unavailable")
                    .into());
            }
        };
        if p.graph_plan
            .as_ref()
            .is_some_and(|plan| plan.destination() != path)
        {
            return Err(lang
                .text(
                    "Путь не совпадает со ссылкой графа",
                    "Path differs from the graph link",
                )
                .into());
        }
        self.indexed_creation_path(path)
    }

    pub(super) fn picker_view(&self, p: &Picker, cx: &Context<Self>) -> impl IntoElement {
        let lang = self.appearance.language;
        if let Mode::PropertyList(sheet) = &p.mode {
            return self.property_list_view(sheet, cx);
        }
        let selected = self.selected();
        let accent = self.accent();
        let creation = matches!(
            p.mode,
            Mode::NewFolder | Mode::NewNote | Mode::NewCanvas | Mode::Base { .. }
        );
        let preview =
            (creation && !p.input.read(cx).is_composing()).then(|| self.creation_preview(p, cx));
        let destination = preview
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .cloned();
        let existing_only = self.workspace.quick_existing_only
            || matches!(p.mode, Mode::Quick)
                && vault::quick::SwitcherQuery::parse(&p.query).filtered();
        let candidate = (matches!(p.mode, Mode::Quick)
            && !existing_only
            && !p.pending
            && !p.query.trim().is_empty()
            && !p.input.read(cx).is_composing()
            && p.input.read(cx).value().as_ref() == p.query)
            .then(|| self.quick_candidate(&p.query, self.note_origin().as_deref()));
        let can_create = candidate.as_ref().is_some_and(Result::is_ok);
        let mut list = div()
            .id("picker-list")
            .min_h_0()
            .max_h(px(350.))
            .overflow_y_scroll()
            .track_scroll(&p.scroll);
        let clear_request = p.cancel.clone();
        let conflicts = if matches!(p.mode, Mode::Palette | Mode::Slash(_)) {
            hotkeys::conflicts(&self.workspace, &self.layouts)
        } else {
            Default::default()
        };
        let open = if matches!(p.mode, Mode::Quick) && !p.pending && !p.rows.is_empty() {
            self.quick_tab_counts()
        } else {
            Default::default()
        };
        for (i, (label, cmd)) in p.rows.iter().enumerate() {
            let input = p.input.entity_id();
            let request = p.cancel.clone();
            let remove_request = request.clone();
            let pin_request = request.clone();
            let prepend = match (&p.mode, cmd) {
                (Mode::Compose(_), Cmd::Open(path)) if !p.pending => {
                    Some((request.clone(), path.clone()))
                }
                _ => None,
            };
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
            let palette_row = matches!(p.mode, Mode::Palette | Mode::Slash(_))
                .then(|| (label.clone(), cmd.clone()));
            let layout = matches!(cmd, Cmd::LoadLayout(_));
            let result = expected.as_ref().and_then(|path| p.quick_hits.get(path));
            let block = match (&p.mode, cmd) {
                (Mode::GoTo(target), Cmd::GoToBlock | Cmd::GoToHeading) => {
                    target.result_parts(i, self)
                }
                _ => None,
            };
            let mut command_hint = None;
            let (title, details) = if let Some(parts) = block {
                parts
            } else if palette_row.is_some() {
                let (name, keys, hint) = hotkeys::command_parts(
                    self,
                    cmd,
                    label,
                    true,
                    &p.query,
                    if matches!(p.mode, Mode::Slash(_)) {
                        Default::default()
                    } else {
                        self.command_view()
                    },
                    &conflicts,
                );
                command_hint = Some(hint);
                (name, keys)
            } else if matches!(p.mode, Mode::Links { .. }) {
                (
                    link_choices::title(label, &p.query, self.appearance.light).into_any_element(),
                    div().into_any_element(),
                )
            } else if let Cmd::InsertTemplate(path, ..) = cmd {
                (
                    templates::label(path, &p.query, self).into_any_element(),
                    div().into_any_element(),
                )
            } else if let Cmd::TabHit(hit) = cmd {
                let (title, details) = hit.styled(self.appearance.light);
                (title.into_any_element(), details.into_any_element())
            } else if let Some(hit) = result {
                let (title, details) = QuickLabel::new(&hit.path, Some(hit), recent, lang)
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
                (
                    title.to_owned().into_any_element(),
                    details.to_owned().into_any_element(),
                )
            };
            list = list.child(
                div()
                    .id(("choice", i))
                    .role(Role::Button)
                    .aria_label({
                        let mut name = label.clone();
                        if let Some(path) = expected.as_ref().filter(|path| !name.contains(path.as_str())) {
                            name.push_str(" · ");
                            name.push_str(path);
                        }
                        if pinned == Some(true) {
                            name.push_str(lang.text(" · закреплено", " · pinned"));
                        }
                        if i == p.index {
                            name.push_str(lang.text(" · выбрано", " · selected"));
                        }
                        format!("{} · {} {} {}", name, i + 1, lang.text("из", "of"), p.rows.len())
                    })
                    .when_some(result.map(|hit| QuickLabel::hint(hit, lang)).or_else(||match cmd{
                        Cmd::InsertTemplate(path,..)=>Some(path.clone()),
                        Cmd::TabHit(hit)=>Some(format!("{}\n{}",hit.title,hit.details)),
                        _ if matches!(p.mode, Mode::Links { .. } | Mode::GoTo(_)) => Some(label.clone()),
                        _ if palette_row.is_some() => command_hint,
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
                    .when_some(expected.as_deref().and_then(|path| {
                        let count = *open.get(path)?;
                        tab_search::TabQuery::can_filter_file(path)
                            .then(|| (count, path.to_owned(), request.clone()))
                    }), |row, (count, path, stamp)| {
                        row.child(self.quick_views_button(i, count).on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            if let Some(p) = s.picker.as_mut()
                                && matches!(p.mode, Mode::Quick) && !p.pending
                                && Arc::ptr_eq(&stamp, &p.cancel)
                                && matches!(p.rows.get(i), Some((_, Cmd::Open(now))) if now == &path)
                            {
                                p.cancel_enter();
                                s.choose_with_tab(i, QuickTarget::Views, w, cx);
                            }
                        })))
                    })
                    .when_some(match cmd { Cmd::InsertTemplate(path,..)=>Some(path.clone()), _=>None },|row,path| {
                        let stamp = request.clone();
                        row.child(templates::preview_button(self,i).on_click(cx.listener(move|s,_,w,cx| {
                            cx.stop_propagation();
                            if s.picker.as_ref().is_some_and(|p| Arc::ptr_eq(&stamp,&p.cancel)
                                && matches!(p.rows.get(i),Some((_,Cmd::InsertTemplate(now,..))) if now == &path))
                                && let Err(message)=s.pick_main_template(&path,true,w,cx)
                                && let Some(p) = s.picker.as_mut()
                            {
                                p.error=message;
                                cx.notify();
                            }
                        })))
                    })
                    .when_some(palette_row.as_ref().and_then(|_|self.command_pin_state(cmd)), |d, state| {
                        let shown = cmd.clone();
                        let guard = request.clone();
                        let target = shown.clone();
                        let stamp = guard.clone();
                        d.child(self.palette_hotkey_button(i).on_click(cx.listener(move |s,_,w,cx| {
                            cx.stop_propagation();
                            if s.picker.as_ref().is_some_and(|p| Arc::ptr_eq(&stamp,&p.cancel)
                                && hotkeys::row_index(&p.rows,&target)==Some(i))
                                && s.picker_hotkey(i,w,cx).is_err()
                                && let Some(p) = s.picker.as_mut()
                            {
                                p.error = lang.text("Настройки заняты или команда изменилась", "Settings busy or command changed").into();
                                cx.notify();
                            }
                        }))).child(self.palette_pin_button(i,state).on_click(cx.listener(move|s,_,_,cx|{
                            cx.stop_propagation();
                            if s.picker.as_ref().is_some_and(|p|Arc::ptr_eq(&guard,&p.cancel)
                                && hotkeys::row_index(&p.rows,&shown)==Some(i)) {
                                let _ = s.pin_picker_command(i,!state,cx);
                            }
                        })))
                    })
                    .when_some(pinned,|d,pinned|{
                        let title=if pinned{lang.text("Открепить вкладку", "Unpin tab")}else{lang.text("Закрепить вкладку", "Pin tab")};
                        d.child(div().id(("pin-open-tab",i)).role(Role::Button).aria_label(format!("{title} · {label}"))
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
                    .when_some(prepend, |d, (version,path)| {
                        d.child(div()
                            .id(("compose-prepend", i))
                            .flex_shrink_0().rounded_sm().px_1().text_xs().text_color(accent)
                            .hover(|d| d.bg(rgba(0x98989a44)))
                            .child(lang.text("В начало", "Prepend"))
                            .tooltip(move |w,cx| gpui_component::tooltip::Tooltip::new(
                                lang.text("Вставить в начало · Shift+Enter", "Prepend · Shift+Enter")
                            ).build(w,cx))
                            .on_mouse_down(MouseButton::Left, |_,w,_| w.prevent_default())
                            .on_click(cx.listener(move |s,_,_,cx| {
                                cx.stop_propagation();
                                let Some(p) = s.picker.as_mut().filter(|p|
                                    Arc::ptr_eq(&version, &p.cancel) && !p.pending && p.review.is_none()
                                    && p.input.read(cx).value().as_ref() == p.query
                                    && matches!(p.rows.get(i), Some((_, Cmd::Open(actual))) if actual == &path)
                                ) else { return };
                                p.cancel_enter();
                                s.prepare_composition(path.clone(), vault::PlacementMode::Prepend, cx);
                            })))
                    })
                    .when(recent, |d| {
                        d.child(
                            div()
                                .id(("forget-document", i))
                                .role(Role::Button)
                                .aria_label(format!("{} · {}", lang.text("Убрать из недавних", "Remove from recent files"), label))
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
                        if let Some((shown, expected_cmd))=&palette_row
                            && !p.rows.get(i).is_some_and(|(current, actual)|current==shown && hotkeys::same_row(actual, expected_cmd))
                        {
                            return;
                        }
                        p.cancel_enter();
                        if let Some(offset)=page
                            && !matches!(p.rows.get(i),Some((_,Cmd::Page(actual))) if *actual==offset){return;}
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
            && !matches!(&p.mode, Mode::Compose(r) if r.heading.is_some())
            && p.template.is_none()
            && !matches!(
                p.mode,
                Mode::Web
                    | Mode::GoTo(_)
                    | Mode::Daily(..)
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
            } else if r.heading.is_some() {
                list = list.child(
                    div()
                        .id("review-heading")
                        .cursor_pointer()
                        .p_2()
                        .text_color(accent)
                        .child(if p.pending {
                            lang.text("Поиск ссылок…", "Finding links…")
                        } else {
                            lang.text("Проверить изменения ссылок…", "Review link changes…")
                        })
                        .on_click(cx.listener(|s, _, _, cx| s.plan_heading_rename(cx))),
                );
            } else {
                let version = p.cancel.clone();
                list = list.when(!p.pending, |list| {
                    list.child(
                        div()
                            .id("new-composition")
                            .cursor_pointer()
                            .p_2()
                            .text_color(accent)
                            .child(format!(
                                "＋ {} · {}",
                                lang.text("Создать новую заметку", "Create new note"),
                                p.query
                            ))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(p) = s.picker.as_ref().filter(|p| {
                                    Arc::ptr_eq(&version, &p.cancel)
                                        && p.review.is_none()
                                        && p.input.read(cx).value().as_ref() == p.query
                                }) {
                                    let path = p.input.read(cx).value().trim().replace('\\', "/");
                                    s.prepare_composition(path, vault::PlacementMode::New, cx)
                                }
                            })),
                    )
                });
            }
            list = list.child(div().text_xs().text_color(accent).p_2().child(format!(
                "{} · {}",
                lang.text("Из", "From"),
                r.from
            )));
        }
        if let Mode::Slash(target) = &p.mode {
            let backdrop = div().absolute().inset_0().occlude().on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    cx.stop_propagation();
                    s.dismiss_picker(w, cx)
                }),
            );
            return self.slash_popup(
                target,
                &p.input,
                &p.error,
                list,
                backdrop,
                p.rows.is_empty(),
            );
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
                            if matches!(s.picker.as_ref().map(|p| &p.mode), Some(Mode::Daily(..))) {
                                s.cancel_picker_from_origin(w, cx)
                            } else if s.guard_property_input(cx) {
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
                    .child(div().flex().items_center().justify_between().child(div().id("picker-heading").text_xs().text_color(accent)
                        .when_some(match &p.mode {Mode::FileMenu(menu)=>Some(menu.path.clone()), _=>None}, |row,path| {
                            row.min_w_0().truncate().aria_label(path.clone())
                                .tooltip(move |w,cx|gpui_component::tooltip::Tooltip::new(path.clone()).build(w,cx))
                        })
                        .child(match &p.mode {
                        Mode::PropertyList(_) => "",
                        Mode::Property(edit)=>edit.heading.as_str(),
                            Mode::Daily(_, Some(_)) => lang.text("ЕЖЕДНЕВНАЯ ЗАМЕТКА · ИСХОДНОЕ ОКНО", "DAILY NOTE · ORIGINAL WINDOW"),
                            Mode::Daily(..) => lang.text("ЕЖЕДНЕВНАЯ ЗАМЕТКА", "DAILY NOTE"),
                            Mode::GoTo(target)=>target.title(lang),
                            Mode::Web=>lang.text("ОТКРЫТЬ ВЕБ-СТРАНИЦУ", "OPEN WEB PAGE"),
                            Mode::Base{target:Some(_),..}=>lang.text("ВСТАВИТЬ НОВУЮ БАЗУ", "INSERT NEW BASE"),
                            Mode::Base{..}=>lang.text("СОЗДАТЬ БАЗУ", "CREATE BASE"),
                            Mode::NewCanvas=>lang.text("СОЗДАТЬ ХОЛСТ", "CREATE CANVAS"),
                            Mode::Destination{..}=>lang.text("ПАПКА НАЗНАЧЕНИЯ", "DESTINATION FOLDER"),
                            Mode::NewNote=>lang.text("СОЗДАТЬ ЗАМЕТКУ", "CREATE NOTE"),
                            Mode::NewFolder=>lang.text("СОЗДАТЬ ПАПКУ", "CREATE FOLDER"),
                            Mode::Compose(_) if p.review.is_some()=>lang.text("ПРОВЕРКА ИЗМЕНЕНИЙ", "REVIEW CHANGES"),
                            Mode::Compose(r) if r.heading.is_some()=>lang.text("ПЕРЕИМЕНОВАТЬ ЗАГОЛОВОК", "RENAME HEADING"),
                            Mode::Compose(r) if r.selection.is_some()=>lang.text("ИЗВЛЕЧЬ ВЫДЕЛЕНИЕ", "EXTRACT SELECTION"),
                            Mode::Compose(_)=>lang.text("ОБЪЕДИНИТЬ ЗАМЕТКИ", "MERGE NOTES"),
                            Mode::OpenTabs(true) => lang.text("НЕДАВНИЕ ВКЛАДКИ", "RECENT TABS"),
                            Mode::OpenTabs(false) => lang.text("ОТКРЫТЫЕ ВКЛАДКИ", "OPEN TABS"),
                            Mode::Quick => lang.text("БЫСТРЫЙ ПЕРЕХОД", "QUICK SWITCHER"),
                            Mode::FileMenu(menu) => menu.path.as_str(),
                            Mode::GraphSources(_) => lang.text("ВЫБЕРИТЕ ИСТОЧНИК ССЫЛКИ", "CHOOSE LINK SOURCE"),
                            Mode::Links { .. } => lang.text("НЕСКОЛЬКО ФАЙЛОВ С ЭТИМ ИМЕНЕМ", "MULTIPLE FILES WITH THIS NAME"),
                        Mode::Palette | Mode::Slash(_) => lang.text("ПАЛИТРА КОМАНД", "COMMAND PALETTE"),
                        Mode::Templates { .. } if p.template.is_some() => lang.text("ПРОСМОТР ШАБЛОНА", "TEMPLATE PREVIEW"),
                        Mode::Templates { .. } => lang.text("ВСТАВИТЬ ШАБЛОН", "INSERT TEMPLATE"),
                    }.to_owned())).when(matches!(p.mode,Mode::Palette | Mode::OpenTabs(_) | Mode::Links { .. }), |d|
                        d.child(hotkeys::palette_position(self,p.index,p.rows.len())))
                    .when(p.can_pick_creation_folder(), |row| {
                        row.child(self.creation_folder_button(p, cx))
                    })
                    .when(matches!(p.mode, Mode::Templates {..}) && p.template.is_none(), |row|
                        row.child(hotkeys::palette_position(self,p.index,p.rows.len())))
                    .when_some(match &p.mode {
                        Mode::GoTo(target) if target.is_indexed() && !p.rows.is_empty() => Some(target),
                        _ => None,
                    }, |row,target|row.child(target.position(self,p.index)))
                    .when(matches!(p.mode,Mode::Quick) && !p.pending && matches!(p.rows.get(p.index),Some((_,Cmd::Open(_)))), |header| {
                        let index = p.index.saturating_sub(usize::from(p.offset > 0));
                        header.child(hotkeys::palette_position(self,index,p.quick_hits.len()))
                    })
                    .when(matches!(p.mode,Mode::Quick) && !self.recent_documents.is_empty(),|d|d.child(
                        div().id("clear-recent-documents").cursor_pointer().text_xs().text_color(accent).rounded_md().px_2().py_1()
                        .hover(move|d|d.bg(selected)).child(lang.text("Очистить недавние", "Clear recent files"))
                        .on_click(cx.listener(move|s,_,_,cx|{
                            if let Some(p)=s.picker.as_mut().filter(|p|Arc::ptr_eq(&clear_request,&p.cancel) && !p.input.read(cx).is_composing()){
                                p.cancel_enter();
                                s.forget_documents(None,cx);
                            }
                        })))))
                    .when_some(p.composition_suggestion.as_ref().filter(|_| p.review.is_none()
                        && !p.pending && p.input.read(cx).value().is_empty()), |d, path| {
                        let input = p.input.clone();
                        let label = format!("{} · {path}", lang.text("Подставить путь новой заметки", "Use suggested path for new note"));
                        d.child(div().id("compose-suggestion").role(Role::Button).aria_label(label.clone())
                            .text_sm().text_color(accent).truncate().cursor_pointer()
                            .child(label.clone())
                            .tooltip(move |w,cx|gpui_component::tooltip::Tooltip::new(label.clone()).build(w,cx))
                            .on_click(cx.listener(move |s,_,w,cx| {
                                if s.picker.as_ref().is_some_and(|p|p.input == input) {
                                    let _ = s.use_composition_suggestion(w,cx);
                                }
                            })))
                    })
                    .when(matches!(p.mode,Mode::Quick | Mode::Destination { .. }) && (p.offset>0 || p.rows.iter().any(|(_,cmd)| matches!(cmd,Cmd::Page(_)))),|d|{
                        d.child(div().flex().justify_between().text_xs().text_color(accent)
                            .child(format!("{} {}",lang.text("Страница","Page"),p.offset/200+1))
                            .child(hotkeys::display_chord(lang.text("Ctrl+PgUp / Ctrl+PgDn  Сменить страницу", "Ctrl+PgUp / Ctrl+PgDn  Change page"))))
                    })
                    .when(matches!(p.mode,Mode::NewCanvas) && p.parent_folder.is_none() && !self.workspace.canvas_folder.is_empty(),|d|
                        d.child(div().text_sm().child(format!("{} · {}/   ·   {}",lang.text("По умолчанию","Default"),self.workspace.canvas_folder,lang.text("./Имя для корня","./Name for vault root")))))
                    .when(matches!(p.mode, Mode::Destination { .. }) && !p.pending, |d| {
                        let Some((_, Cmd::MoveDestination(folder))) = p.rows.get(p.index) else { return d };
                        let Some(value) = self.destination_value(p, folder, cx) else {
                            return d.child(div().text_sm().text_color(rgb(0xdf647b))
                                .child(lang.text("Папка недоступна", "Folder unavailable")));
                        };
                        let label = lang.text("Подставить", "Use path");
                        let hint = format!("{label} · {}", if value.is_empty() { "/" } else { &value });
                        d.child(div().id("creation-folder-value").text_sm().text_color(accent).truncate()
                            .child(hint.clone())
                            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)))
                    })
                    .when_some(match &p.mode { Mode::Daily(month, _) => Some(month), _ => None }, |d, month| {
                        d.child(self.date_controls(div().flex().flex_col().gap_1(), false, Some(month), &p.query, Some(&p.indexed_days(self, month)), cx, Self::pick_daily_date))
                            .when(!p.rows.is_empty(), |d| if p.pending {
                                d.child(div().py_1().text_xs().child(lang.text("Поиск записи…", "Finding note…")))
                            } else { d.child(self.daily_jumps(cx)) })
                    })
                    .when_some(preview, |d, result| {
                        if p.input.read(cx).value().trim().is_empty() || (result.is_err() && !p.error.is_empty()) {
                            return d;
                        }
                        let (color, message) = match result {
                            Ok(path) => (accent, format!("{} · {path}", lang.text("Путь в хранилище", "Vault path"))),
                            Err(error) => (rgb(0xdf647b), error),
                        };
                        d.child(div().id("creation-preview").text_sm().text_color(color).truncate()
                            .child(message.clone())
                            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(message.clone()).build(w, cx)))
                    })
                    .when_some(p.graph_plan.as_ref(),|d,plan|d.child(div().text_sm()
                        .child(format!("{} → {}",graph::missing::label(plan.link()),plan.destination()))))
                    .when(p.graph_plan.is_none() && (matches!(p.mode,Mode::NewNote) || (matches!(p.mode, Mode::Quick) && !existing_only && p.query.trim().is_empty())) && p.parent_folder.is_none() && self.workspace.new_note_folder != "/", |d| {
                        d.child(div().text_sm().child(self.new_note_hint(self.note_origin().as_deref())))
                    })
                    .when_some(p.parent_folder.clone(),|d,parent|d.child(div().text_sm().child(format!("{} · {}",lang.text("Папка","Folder"),if parent.is_empty(){"/"}else{&parent}))))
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
                    .when(creation, |d| {
                        let label = match p.mode {
                            Mode::Base { target: Some(_), .. } => lang.text("Создать и вставить", "Create and insert"),
                            Mode::Base { .. } => lang.text("Создать базу", "Create base"),
                            Mode::NewCanvas => lang.text("Создать холст", "Create canvas"),
                            Mode::NewNote => lang.text("Создать заметку", "Create note"),
                            _ => lang.text("Создать папку", "Create folder"),
                        };
                        let input = p.input.entity_id();
                        let button = div().id("create-folder").p_2().bg(selected).rounded_md().child(label);
                        let Some(path) = destination.clone() else { return d.child(button.opacity(0.5)) };
                        d.child(button.role(Role::Button).aria_label(label).cursor_pointer()
                            .on_click(cx.listener(move |s, _, w, cx| {
                                let Some(current) = &s.picker else { return };
                                if current.input.entity_id() == input && !current.input.read(cx).is_composing()
                                    && s.creation_preview(current, cx).as_ref() == Ok(&path)
                                {
                                    s.create_from_picker(w, cx);
                                }
                            })))
                    })
                    .child(list)
                    .when_some(candidate, |panel, candidate| {
                        panel.child(self.quick_create_row(candidate, |path, button| {
                            let request = p.cancel.clone();
                            button.on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                let Some(p) = s.picker.as_ref() else { return };
                                if !matches!(p.mode, Mode::Quick) || !Arc::ptr_eq(&request, &p.cancel)
                                    || p.pending || p.input.read(cx).is_composing()
                                    || p.input.read(cx).value().as_ref() != p.query
                                    || !p.context.as_ref().is_some_and(|c| c.current(s))
                                    || s.quick_candidate(&p.query, s.note_origin().as_deref()).as_ref() != Ok(&path)
                                { return; }
                                s.picker.as_mut().unwrap().cancel_enter();
                                s.create_from_picker(w, cx);
                            }))
                        }))
                    })
                    .when_some(p.template.clone(),|d,review| {
                        let back = review.clone();
                        d.child(div().flex().gap_2()
                        .child(div().id("template-confirm").cursor_pointer().bg(selected).p_2().rounded_md()
                            .child(lang.text("Вставить шаблон", "Insert template")).on_click(cx.listener(move |s,_,w,cx| {
                                if s.picker.as_ref().and_then(|p| p.template.as_ref()).is_some_and(|r| std::rc::Rc::ptr_eq(r, &review)) {
                                    s.confirm_template(w,cx);
                                }
                            })))
                        .child(div().id("template-back").cursor_pointer().p_2().rounded_md()
                            .child(lang.text("К списку", "Back to list")).on_click(cx.listener(move |s,_,w,cx|{
                                if let Some(p)=&s.picker && p.template.as_ref().is_some_and(|r| std::rc::Rc::ptr_eq(r, &back)) {
                                    s.back_to_templates(w,cx);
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
                                let menu_path = path.clone();
                                let request = p.cancel.clone();
                                footer.child(div().id("quick-file-menu").role(Role::Button).tab_index(0)
                                    .cursor_pointer().text_color(self.accent()).focus_visible(|el|el.underline())
                                    .child(lang.text("→  Меню файла", "→  File menu"))
                                    .on_mouse_down(MouseButton::Left, |_,w,_| w.prevent_default())
                                    .on_click(cx.listener(move |s,_,w,cx| {
                                        cx.stop_propagation();
                                        if s.picker.as_ref().is_some_and(|p| Arc::ptr_eq(&request,&p.cancel)) {
                                            s.show_file_menu(menu_path.clone(),true,w,cx);
                                        }
                                    })))
                                .child(self.quick_result_actions(path, false, |action,button| {
                                    let path = path.clone();
                                    let request = p.cancel.clone();
                                    button.on_click(cx.listener(move|s,_,w,cx|{
                                        cx.stop_propagation();
                                        if !s.picker.as_ref().and_then(|p| p.context.as_ref()).is_some_and(|c| c.current(s)) { return; }
                                        let Some(p) = s.picker.as_mut() else { return };
                                        if !Arc::ptr_eq(&request,&p.cancel) || p.pending
                                            || p.input.read(cx).is_composing()
                                            || p.input.read(cx).value().as_ref() != p.query
                                            || !matches!(p.rows.get(p.index),Some((_,Cmd::Open(now))) if now==&path)
                                        {return;}
                                        let index = p.index;
                                        p.cancel_enter();
                                        match action {
                                            QuickResultAction::Open(target) => s.choose_with_tab(index,target,w,cx),
                                            QuickResultAction::File(op) => {
                                                p.error = match op.run(&s.v, &path, cx) {
                                                    Ok(_) => String::new(),
                                                    Err(error) => op.failure(s.appearance.language, error),
                                                };
                                                cx.notify();
                                            }
                                        }
                                    }))
                                }))
                            })
                            .child(hotkeys::display_chord(match &p.mode{
                                Mode::PropertyList(_) => "",
                                Mode::Property(edit) if edit.confirm=>lang.text("Esc  Отмена", "Esc  Cancel"),
                                Mode::Property(_)=>lang.text("Enter  Применить      Esc  Отмена", "Enter  Apply      Esc  Cancel"),
                                Mode::Destination{..}=>lang.text("↑ ↓  Выбор    Enter  Подставить путь    F5  Обновить    Esc  Назад", "↑ ↓  Select    Enter  Use path    F5  Refresh    Esc  Back"),
                                Mode::Daily(..) => lang.text("↑ ↓  День    PgUp PgDn  Месяц    Enter  Выбрать    Esc  Отмена", "↑ ↓  Day    PgUp PgDn  Month    Enter  Select    Esc  Cancel"),
                                Mode::GoTo(target)=>target.footer(lang),
                                Mode::Web=>lang.text("Enter  Открыть в новой вкладке      Esc  Отмена", "Enter  Open in new tab      Esc  Cancel"),
                                Mode::NewNote|Mode::NewFolder|Mode::NewCanvas|Mode::Base{..} if destination.is_none() => lang.text("Esc  Отмена", "Esc  Cancel"),
                                Mode::NewNote|Mode::NewFolder|Mode::NewCanvas|Mode::Base{..}=>lang.text("Enter  Создать      Esc  Отмена", "Enter  Create      Esc  Cancel"),
                                Mode::Compose(r) if r.heading.is_some() && p.review.is_none()=>lang.text("Enter  Проверить    Esc  Отмена", "Enter  Review    Esc  Cancel"),
                                Mode::Compose(_) if p.review.is_some()=>lang.text("PgUp/PgDn  Листать    Enter  Подтвердить    Backspace  К списку    Esc  Отмена", "PgUp/PgDn  Navigate    Enter  Confirm    Backspace  Back to list    Esc  Cancel"),
                                Mode::Compose(_) if cfg!(target_os="macos")=>lang.text("Enter  В конец    Shift+Enter  В начало    ⌘Enter  Новый файл    Esc  Отмена", "Enter  Append    Shift+Enter  Prepend    ⌘Enter  New file    Esc  Cancel"),
                                Mode::Compose(_)=>lang.text("Enter  В конец    Shift+Enter  В начало    Ctrl+Enter  Новый файл    Esc  Отмена", "Enter  Append    Shift+Enter  Prepend    Ctrl+Enter  New file    Esc  Cancel"),
                                Mode::OpenTabs(_) if p.tab_locations().is_some()=>lang.text("Ctrl+PgUp/PgDn  Группа или окно    Enter  Перейти    Ctrl+Enter  Закрепить / открепить", "Ctrl+PgUp/PgDn  Group or window    Enter  Go to    Ctrl+Enter  Pin or unpin"),
                                Mode::OpenTabs(_)=>lang.text("PgUp/PgDn  Листать    Enter  Перейти    Ctrl+Enter  Закрепить / открепить", "PgUp/PgDn  Page    Enter  Go to    Ctrl+Enter  Pin or unpin"),
                                Mode::Quick if p.rows.get(p.index).is_some_and(|(_,cmd)| matches!(cmd, Cmd::Open(path) if self.v.is_other_file(path))) =>
                                    lang.text("Enter  Показать в файловом менеджере    Esc  Закрыть", "Enter  Show in file manager    Esc  Close"),
                                Mode::Quick if p.rows.get(p.index).is_some_and(|(_,cmd)| matches!(cmd, Cmd::Open(path) if self.can_new_document_tab(path))) => {
                                    if !can_create {
                                        lang.text("Enter  Открыть    Ctrl+Enter  Вкладка    Esc  Закрыть", "Enter  Open    Ctrl+Enter  New tab    Esc  Close")
                                    } else {
                                        lang.text("Enter  Открыть    Ctrl+Enter  Вкладка    Shift+Enter  Создать", "Enter  Open    Ctrl+Enter  New tab    Shift+Enter  Create")
                                    }
                                }
                                Mode::Quick if matches!(p.rows.get(p.index),Some((_,Cmd::Page(_))))=>lang.text("↑ ↓  Выбор    Enter  Сменить страницу    Esc  Закрыть", "↑ ↓  Select    Enter  Change page    Esc  Close"),
                                Mode::Quick if p.rows.is_empty() && !can_create=>lang.text("Esc  Закрыть", "Esc  Close"),
                                Mode::Quick if p.rows.is_empty() && !p.pending && p.error.is_empty()=>lang.text("Enter  Создать заметку    Esc  Закрыть", "Enter  Create note    Esc  Close"),
                                Mode::Quick if p.rows.is_empty()=>lang.text("Shift+Enter  Создать заметку    Esc  Закрыть", "Shift+Enter  Create note    Esc  Close"),
                                Mode::Quick if !can_create=>lang.text("Enter  Открыть файл    Alt+Enter  Отдельное окно    Esc  Закрыть", "Enter  Open file    Alt+Enter  New window    Esc  Close"),
                                Mode::Quick=>lang.text("Enter  Открыть файл    Alt+Enter  Отдельное окно    Shift+Enter  Создать", "Enter  Open file    Alt+Enter  New window    Shift+Enter  Create"),
                                Mode::Templates{..} if p.template.is_some()=>lang.text("Enter  Вставить    Backspace  К списку    Esc  Отмена", "Enter  Insert    Backspace  Back to list    Esc  Cancel"),
                                Mode::Templates{..}=>lang.text("↑ ↓  Выбор    Shift+Enter  Просмотр    Enter  Вставить    Esc  Отмена", "↑ ↓  Select    Shift+Enter  Preview    Enter  Insert    Esc  Cancel"),
                                Mode::FileMenu(_)=>lang.text("↑ ↓  Выбор    Enter  Выполнить    Esc  Назад", "↑ ↓  Select    Enter  Run    Esc  Back"),
                                Mode::GraphSources(_)=>lang.text("↑ ↓  Выбор      Enter  Проверить путь      Esc  Отмена", "↑ ↓  Select      Enter  Check path      Esc  Cancel"),
                                Mode::Links{..}=>lang.text("↑ ↓  Выбор      Enter  Открыть      Esc  Отмена", "↑ ↓  Select      Enter  Open      Esc  Cancel"),
                                Mode::Palette | Mode::Slash(_)=>lang.text("Enter  Выполнить    Ctrl+Enter  Закрепить / открепить    Esc  Закрыть", "Enter  Run    Ctrl+Enter  Pin or unpin    Esc  Close"),
                            })),
                    ),
            )
    }
}

impl Desk {
    pub(crate) fn back_to_templates(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.picker else { return };
        let Some(review) = p.template.clone() else {
            return;
        };
        let input = p.input.clone();
        self.filter_picker(p.query.clone(), 0, cx);
        if let Some(p) = &mut self.picker
            && let Some(i) = p.rows.iter().position(
                |(_, cmd)| matches!(cmd,Cmd::InsertTemplate(path,..) if path == &review.plan.path),
            )
        {
            p.highlight(i);
        }
        input.update(cx, |q, cx| q.focus(w, cx));
        cx.notify();
    }

    pub(crate) fn template_preview(&self, review: &journal::TemplateReview) -> Stateful<Div> {
        let selected = self.selected();
        let accent = self.accent();
        let lang = self.appearance.language;
        let mut list = div()
            .id("template-review")
            .track_scroll(&review.scroll)
            .min_h_0()
            .max_h(px(350.))
            .overflow_y_scroll()
            .child(
                div()
                    .text_xs()
                    .text_color(accent)
                    .child(format!("{} → {}", review.plan.path, review.list.target)),
            );
        if let Some(header) = &review.plan.preview {
            list = list
                .child(
                    div()
                        .mt_2()
                        .text_sm()
                        .child(lang.text("Свойства после вставки", "Properties after insertion")),
                )
                .child(
                    div()
                        .map(crate::fonts::code_style)
                        .text_sm()
                        .rounded_md()
                        .bg(selected)
                        .p_2()
                        .child(header.clone()),
                );
        }
        if review.plan.body.is_empty() {
            list = list.child(div().mt_2().child(lang.text(
                "Текст заметки и выделение сохранятся",
                "Note body and selection will be preserved",
            )));
        } else {
            list = list
                .child(
                    div()
                        .mt_2()
                        .text_sm()
                        .child(if review.list.selections.len() > 1 {
                            let replaced = review
                                .list
                                .selections
                                .iter()
                                .filter(|(r, _)| !r.is_empty())
                                .count();
                            format!(
                                "{} · {} · {} · {replaced}",
                                lang.text("Мест вставки", "Insertion points"),
                                review.list.selections.len(),
                                lang.text("Заменяемых выделений", "Selections replaced")
                            )
                        } else if review.list.selections[0].0.is_empty() {
                            lang.text(
                                "Текст для вставки в позицию курсора",
                                "Text to insert at the cursor",
                            )
                            .to_string()
                        } else {
                            lang.text(
                                "Этот текст заменит выделение",
                                "This text will replace the selection",
                            )
                            .to_string()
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
