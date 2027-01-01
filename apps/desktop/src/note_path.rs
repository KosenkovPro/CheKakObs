use super::*;
mod mcp;

#[derive(Default)]
pub(super) struct LinkPreviews {
    source: std::sync::Weak<Vault>,
    rows: std::collections::VecDeque<(String, Option<String>, Option<String>)>,
}

impl Desk {
    // Checking a suffix for ambiguity scans the vault. Keep only a short list
    // of recently inspected rows. Arc::make_mut dissociates old weak references.
    pub(crate) fn link_preview(&self, path: &str) -> serde_json::Value {
        let mut cache = self.link_previews.borrow_mut();
        let source = Arc::downgrade(&self.v);
        if !cache.source.ptr_eq(&source) {
            cache.rows.clear();
            cache.source = source;
        }
        let row = cache
            .rows
            .iter()
            .position(|(key, _, _)| key == path)
            .and_then(|i| cache.rows.remove(i))
            .unwrap_or_else(|| {
                (
                    path.to_owned(),
                    self.v.clipboard_file_links(&[path], false).ok(),
                    self.v.clipboard_file_links(&[path], true).ok(),
                )
            });
        let (_, wiki, markdown) = &row;
        let result = serde_json::json!({"path":path,"copyWiki":wiki,"copyMarkdown":markdown,
            "copyLink":if self.workspace.links.markdown {markdown} else {wiki}});
        cache.rows.push_front(row);
        cache.rows.truncate(32);
        result
    }
}

pub(crate) fn styled_title(row: Div, style: vault::theme_colors::InlineTitle) -> Div {
    row.text_size(px(style.font_size_px))
        .font_weight(FontWeight(style.font_weight))
        .when(style.italic, |d| d.italic())
        .when_some(style.line_height, |d, h| d.line_height(relative(h)))
        .when_some(style.margin_bottom_px, |d, margin| d.pb(px(margin)))
}
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::DropdownMenu,
};

#[derive(Clone, Copy)]
enum Origin {
    Group(PaneTarget),
    Linked(PaneTarget, EntityId, u64),
    Window {
        owner: AnyWindowHandle,
        child: AnyWindowHandle,
        editor: EntityId,
        visit: Option<u64>,
    },
}
#[derive(Clone)]
pub(super) struct NotePath {
    desk: WeakEntity<Desk>,
    vault: std::sync::Weak<Vault>,
    origin: Origin,
    path: Arc<str>,
    files: bool,
    header: (Option<f32>, Option<f32>, &'static str),
    language: vault::UiLanguage,
    hover: Rgba,
    muted: Rgba,
}
#[derive(Clone, Copy)]
enum Action {
    Reveal(usize),
    Rename,
    EditTitle,
    Move,
    LocalGraph,
    LocalGraphWindow,
    Export,
    Uri,
    ObsidianUri,
    Relative,
    Link,
    ExplicitLink(bool),
    ToggleWidth,
    ToggleSourceMode,
    DefaultEditorMode,
    ToggleHeader,
    ToggleTitle,
    Absolute,
    System,
    External,
}

fn file_padding(
    area: Div,
    appearance: &vault::Appearance,
    fallback: impl FnOnce(Div) -> Div,
) -> Div {
    match appearance
        .theme_colors
        .tasks(appearance.light)
        .file_margins(appearance.note_font())
    {
        Some([top, right, bottom, left]) => {
            area.pt(px(top)).pr(px(right)).pb(px(bottom)).pl(px(left))
        }
        None => fallback(area),
    }
}

pub(crate) fn file_body(appearance: &vault::Appearance, header: bool) -> Div {
    let area = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .items_center();
    file_padding(area, appearance, |d| {
        d.px_3().pb_4().when(!header, |d| d.pt_1())
    })
}

pub(crate) fn linked_body(appearance: &vault::Appearance) -> Div {
    let area = div().flex_1().min_h_0().flex().justify_center();
    file_padding(area, appearance, |d| d.px_3())
}

pub(crate) mod border;
pub(crate) use border::header_border;

impl Desk {
    pub(crate) fn file_bar(&self, bar: Div) -> Div {
        let style = self.appearance.theme_colors.tasks(self.appearance.light);
        header_border(bar, style, self.normal_text())
    }
}

pub(crate) fn styled_header<T: Styled + FluentBuilder>(
    bar: T,
    header: (Option<f32>, Option<f32>, &'static str),
) -> T {
    bar.map(|bar| match header.2 {
        "flex-start" => bar.justify_start(),
        "flex-end" => bar.justify_end(),
        "space-between" => bar.justify_between(),
        "space-around" => bar.justify_around(),
        "space-evenly" => bar.justify_evenly(),
        _ => bar.justify_center(),
    })
    .text_sm()
    .when_some(header.0, |bar, size| bar.text_size(px(size)))
    .when_some(header.1, |bar, weight| bar.font_weight(FontWeight(weight)))
}

impl NotePath {
    pub(super) fn group(s: &Desk, target: PaneTarget, path: &str, cx: &Context<Desk>) -> Self {
        Self::new(s, cx.weak_entity(), Origin::Group(target), path)
    }
    pub(super) fn linked(
        s: &Desk,
        target: PaneTarget,
        link: &popout::linked::Linked,
        cx: &Context<Desk>,
    ) -> Self {
        Self::new(
            s,
            cx.weak_entity(),
            Origin::Linked(target, link.source, link.visit_id),
            link.path(s),
        )
    }
    pub(super) fn detached(
        s: &Desk,
        desk: WeakEntity<Desk>,
        owner: AnyWindowHandle,
        child: AnyWindowHandle,
        tab: &Tab,
        visit: Option<u64>,
    ) -> Self {
        Self::new(
            s,
            desk,
            Origin::Window {
                owner,
                child,
                editor: tab.e.entity_id(),
                visit,
            },
            &tab.n.path,
        )
    }
    fn new(s: &Desk, desk: WeakEntity<Desk>, origin: Origin, path: &str) -> Self {
        Self {
            desk,
            vault: Arc::downgrade(&s.v),
            origin,
            path: path.into(),
            files: s.workspace.files_enabled,
            header: s
                .appearance
                .theme_colors
                .tasks(s.appearance.light)
                .file_header(),
            language: s.appearance.language,
            hover: s.chrome_hover(),
            muted: s.muted_text(),
        }
    }
    fn valid(&self, s: &Desk) -> bool {
        if !self.vault.ptr_eq(&Arc::downgrade(&s.v)) || !s.v.contains_note(&self.path) {
            return false;
        }
        let path = self.path.as_ref();
        match self.origin {
            Origin::Linked(target, source, visit) => s.pane_link(target).is_some_and(|link| {
                link.source == source
                    && link.visit_id == visit
                    && s.link_source(source)
                        .is_some_and(|t| !t.opening && t.n.path == path)
            }),
            Origin::Group(PaneTarget::Active) => {
                !s.special_view()
                    && s.graph.is_none()
                    && s.tabs.get(s.active).is_some_and(|t| t.n.path == path)
            }
            Origin::Group(target) => target.pane(s).is_some_and(|p| {
                p.state.selected == path && p.file.is_none() && !p.state.empty_tabs.contains(&true)
            }),
            Origin::Window {
                child,
                editor,
                visit,
                ..
            } => {
                // A context menu can belong to a background tab. Never fall back
                // to the selected editor when a slot is moved or reused.
                s.has_window(child)
                    && s.link_source(editor).is_some_and(|t| {
                        !t.opening
                            && t.n.path == path
                            && match visit {
                                None => t.in_window(child),
                                Some(id) => {
                                    s.window_rows.get(&child.window_id()).is_some_and(|row| {
                                        row.links
                                            .values()
                                            .any(|l| l.visit_id == id && l.source == editor)
                                    })
                                }
                            }
                    })
            }
        }
    }
    pub(super) fn handles(cmd: &Cmd) -> bool {
        matches!(
            cmd,
            Cmd::CopyPath
                | Cmd::OpenExternal
                | Cmd::CopyUri
                | Cmd::CopyObsidianUri
                | Cmd::CopyVaultPath
                | Cmd::CopyNoteLink
                | Cmd::Reveal
                | Cmd::RevealTree
                | Cmd::Rename
                | Cmd::MoveCurrent
                | Cmd::Graph(true)
                | Cmd::LocalGraphWindow
                | Cmd::ExportNote
                | Cmd::ToggleWidth
                | Cmd::ToggleSourceMode
                | Cmd::DefaultEditorMode
                | Cmd::ToggleTitle
                | Cmd::ToggleHeader
        )
    }

    pub(super) fn command(&self, cmd: &Cmd, w: &mut Window, cx: &mut App) {
        let action = match cmd {
            Cmd::CopyPath => Action::Absolute,
            Cmd::OpenExternal => Action::External,
            Cmd::CopyUri => Action::Uri,
            Cmd::CopyObsidianUri => Action::ObsidianUri,
            Cmd::CopyVaultPath => Action::Relative,
            Cmd::CopyNoteLink => Action::Link,
            Cmd::Reveal => Action::System,
            Cmd::RevealTree => Action::Reveal(self.path.len()),
            Cmd::Rename => Action::Rename,
            Cmd::MoveCurrent => Action::Move,
            Cmd::Graph(true) => Action::LocalGraph,
            Cmd::LocalGraphWindow => Action::LocalGraphWindow,
            Cmd::ExportNote => Action::Export,
            Cmd::ToggleTitle => Action::ToggleTitle,
            Cmd::ToggleWidth => Action::ToggleWidth,
            Cmd::ToggleSourceMode => Action::ToggleSourceMode,
            Cmd::DefaultEditorMode => Action::DefaultEditorMode,
            Cmd::ToggleHeader => Action::ToggleHeader,
            _ => return,
        };
        self.invoke(action, w, cx)
    }
    fn title_field(&self, w: &mut Window, cx: &mut App) -> Entity<InputState> {
        // InputState subscribes to focus and IME events on its creating window.
        let field = cx.new(|cx| InputState::new(w, cx));
        field.update(cx, |q, cx| q.set_value(self.name(), w, cx));
        let expected = field.clone();
        let desk = self.desk.clone();
        w.defer(cx, move |w, cx| {
            let current = desk
                .read_with(cx, |s, _| {
                    s.rename
                        .as_ref()
                        .and_then(|r| r.window_title())
                        .is_some_and(|(child, _, q)| child == w.window_handle() && q == &expected)
                })
                .unwrap_or(false);
            if current {
                expected.update(cx, |q, cx| {
                    q.focus(w, cx);
                    q.select_all(w, cx);
                });
            }
        });
        field
    }

    fn perform(
        &self,
        action: Action,
        field: Option<Entity<InputState>>,
        s: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<(), &'static str> {
        if !self.valid(s)
            || s.move_progress.is_some()
            || s.review.is_some()
            || s.rename.is_some()
            || s.picker.is_some()
            || s.q.read(cx).is_composing()
            || s.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return Err("Note action unavailable");
        }
        s.dismiss_hover(cx);
        match action {
            Action::Reveal(end) => {
                if !s.workspace.files_enabled {
                    return Err("Note action unavailable");
                }
                if !s.try_reveal_tree_path(self.path[..end].to_owned(), w, cx) {
                    return Err("Cannot reveal this path");
                }
                if matches!(self.origin, Origin::Window { .. }) {
                    s.tree_focus.focus(w, cx);
                    w.activate_window();
                }
            }
            Action::Export => {
                if s.mcp_dialog_open() || s.jump_busy(cx) || s.recovery_in_progress() {
                    return Err("Export unavailable");
                }
                let id = match self.origin {
                    Origin::Window { editor, .. } | Origin::Linked(_, editor, _) => editor,
                    Origin::Group(_) => s
                        .tabs
                        .iter()
                        .find(|t| !t.opening && t.n.path == self.path.as_ref())
                        .map(|t| t.e.entity_id())
                        .ok_or("Note closed")?,
                };
                w.activate_window();
                s.export_editor(id, w, cx);
                if s.publish.is_none() {
                    return Err("Export unavailable");
                }
            }
            Action::LocalGraphWindow => {
                let (source, selected) = match self.origin {
                    Origin::Window {
                        child,
                        editor,
                        visit,
                        ..
                    } => {
                        let active = s
                            .selected_window_note(child)
                            .is_some_and(|(t, id)| t.e.entity_id() == editor && visit == id);
                        (Some(child), active)
                    }
                    Origin::Group(target) | Origin::Linked(target, ..) => {
                        (None, target == PaneTarget::Active)
                    }
                };
                if let Err(message) =
                    s.local_graph_window_at(source, self.path.to_string(), selected, w, cx)
                {
                    s.status = message.into();
                    return Err("Cannot open local graph");
                }
            }
            Action::LocalGraph => {
                if !s.workspace.graph {
                    return Err("Note action unavailable");
                }
                s.show_graph_at(Some(self.path.to_string()), w, cx);
            }
            Action::Rename | Action::EditTitle | Action::Move => {
                if s.deleting.is_some()
                    || s.tabs
                        .iter()
                        .chain(s.linked_sources.values())
                        .any(|t| t.n.path == self.path.as_ref() && t.conflict.is_some())
                {
                    return Err("Note action unavailable");
                }
                let inline = match self.origin {
                    Origin::Group(target)
                        if matches!(action, Action::EditTitle) && s.workspace.show_title() =>
                    {
                        Some(rename::TitleTarget::Group(target))
                    }
                    Origin::Window {
                        child,
                        editor,
                        visit: None,
                        ..
                    } if matches!(action, Action::EditTitle) && s.workspace.show_title() => {
                        if !s
                            .selected_window_note(child)
                            .is_some_and(|(t, visit)| t.e.entity_id() == editor && visit.is_none())
                        {
                            return Err("The selected tab changed");
                        }
                        Some(rename::TitleTarget::Window(
                            child,
                            editor,
                            field.ok_or("Title field unavailable")?,
                        ))
                    }
                    _ => None,
                };
                if !s.rename_title(self.path.to_string(), inline, w, cx) {
                    return Err("Could not start rename. Check pending saves");
                }
                if matches!(action, Action::Move) {
                    s.browse_destination(w, cx);
                }
            }
            Action::ToggleSourceMode | Action::DefaultEditorMode => {
                let id = match self.origin {
                    Origin::Group(pane) if pane != PaneTarget::Active => {
                        let live = if matches!(action, Action::DefaultEditorMode) {
                            s.workspace.live
                        } else {
                            !s.live_in_pane(pane)
                        };
                        return s.change_split_mode(pane, &self.path, live, cx);
                    }
                    Origin::Linked(_, id, _) | Origin::Window { editor: id, .. } => id,
                    Origin::Group(_) => s
                        .tabs
                        .iter()
                        .find(|t| t.n.path == self.path.as_ref())
                        .map(|t| t.e.entity_id())
                        .ok_or("Note closed")?,
                };
                let live = if matches!(action, Action::DefaultEditorMode) {
                    s.workspace.live
                } else {
                    !s.live_for(id)
                };
                s.change_note_mode(id, live, cx)
                    .map_err(|_| "Cannot change editor mode")?;
            }
            Action::ToggleTitle | Action::ToggleWidth | Action::ToggleHeader => {
                let change = if matches!(action, Action::ToggleTitle) {
                    settings::Setting::InlineTitle
                } else if matches!(action, Action::ToggleHeader) {
                    settings::Setting::Header
                } else {
                    settings::Setting::Readable
                };
                if let Err(e) = s.change_setting(change, w, cx) {
                    s.status = e;
                    return Err("Preference update failed");
                }
            }
            Action::Uri | Action::ObsidianUri => {
                if !s.try_copy_uri(&self.path, matches!(action, Action::ObsidianUri), cx) {
                    return Err("Cannot copy note URI");
                }
            }
            Action::ExplicitLink(markdown) => {
                if !s.copy_tree_format(&[&self.path], Some(markdown), cx) {
                    return Err("Cannot copy note link");
                }
            }
            Action::Link | Action::Relative => {
                if !s.try_copy_note_reference(&self.path, matches!(action, Action::Link), cx) {
                    return Err("Cannot copy note reference");
                }
            }
            Action::External => {
                if !s.try_open_note_external(&self.path, cx) {
                    return Err("External open requires a saved, unchanged Markdown file");
                }
            }
            Action::System => {
                let path =
                    s.v.explorer_target(&self.path)
                        .map_err(|_| "Cannot resolve file path")?;
                cx.reveal_path(&path);
            }
            Action::Absolute => match s.v.document_path(&self.path) {
                Ok(path) => {
                    let text = path.to_string_lossy();
                    let normal = if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
                        format!(r"\\{unc}")
                    } else {
                        text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
                    };
                    cx.write_to_clipboard(ClipboardItem::new_string(normal));
                    s.status = "Путь скопирован".into()
                }
                Err(e) => {
                    s.status = e;
                    return Err("Cannot resolve file path");
                }
            },
        }
        if matches!(self.origin, Origin::Window { .. })
            && matches!(
                action,
                Action::Reveal(_) | Action::Rename | Action::Move | Action::LocalGraph
            )
        {
            w.activate_window();
        }
        Ok(())
    }

    pub(crate) fn copy_link_as(&self, markdown: bool, w: &mut Window, cx: &mut App) {
        self.invoke(Action::ExplicitLink(markdown), w, cx)
    }

    fn invoke(&self, action: Action, w: &mut Window, cx: &mut App) {
        let field = (matches!(action, Action::EditTitle)
            && matches!(self.origin, Origin::Window { child, visit: None, .. } if child == w.window_handle()))
            .then(|| self.title_field(w, cx));
        let run = |w: &mut Window, cx: &mut App| {
            let _ = self.desk.update(cx, |s, cx| {
                let _ = self.perform(action, field, s, w, cx);
                cx.notify();
            });
        };
        match self.origin {
            Origin::Group(_) | Origin::Linked(..) => run(w, cx),
            Origin::Window { owner, .. } => {
                let _ = owner.update(cx, |_, w, cx| run(w, cx));
            }
        }
    }

    fn name(&self) -> String {
        let file = self.path.rsplit('/').next().unwrap_or_default();
        if file.len() > 3
            && file
                .get(file.len() - 3..)
                .is_some_and(|ext| ext.eq_ignore_ascii_case(".md"))
        {
            file[..file.len() - 3].to_owned()
        } else {
            file.to_owned()
        }
    }
    fn menu_items(&self) -> impl Iterator<Item = (&'static str, &'static str, Action)> + use<> {
        let lang = self.language;
        let files = self.files;
        [
            (
                "rename",
                lang.text("Переименовать или переместить…", "Rename or move…"),
                Action::Rename,
            ),
            (
                "reveal",
                lang.text("Показать в дереве файлов", "Reveal in file explorer"),
                Action::Reveal(self.path.len()),
            ),
            (
                "exportNote",
                lang.text(
                    "Экспорт в PDF, HTML и печать…",
                    "Export to PDF or HTML and print…",
                ),
                Action::Export,
            ),
            (
                "openExternal",
                lang.text("Открыть во внешней программе", "Open in default app"),
                Action::External,
            ),
            (
                "revealSystem",
                crate::hotkeys::reveal_title(lang),
                Action::System,
            ),
            (
                "copyLink",
                lang.text("Скопировать ссылку на заметку", "Copy note link"),
                Action::Link,
            ),
            (
                "copyWiki",
                lang.text("Копировать вики-ссылку", "Copy wikilink"),
                Action::ExplicitLink(false),
            ),
            (
                "copyMarkdown",
                lang.text("Копировать ссылку Markdown", "Copy Markdown link"),
                Action::ExplicitLink(true),
            ),
            (
                "copyUri",
                lang.text("Скопировать URI CheKakObs", "Copy CheKakObs URI"),
                Action::Uri,
            ),
            (
                "copyObsidianUri",
                lang.text("Скопировать URI Obsidian", "Copy Obsidian URI"),
                Action::ObsidianUri,
            ),
            (
                "defaultEditorMode",
                lang.text(
                    "Использовать режим правки хранилища",
                    "Use vault default editing mode",
                ),
                Action::DefaultEditorMode,
            ),
            (
                "toggleSourceMode",
                lang.text(
                    "Переключить Live Preview и исходный режим",
                    "Toggle Live Preview and source mode",
                ),
                Action::ToggleSourceMode,
            ),
            (
                "toggleWidth",
                lang.text("Сменить ширину текста", "Toggle readable line length"),
                Action::ToggleWidth,
            ),
            (
                "toggleTitle",
                lang.text(
                    "Показать или скрыть заголовок в заметке",
                    "Toggle inline title",
                ),
                Action::ToggleTitle,
            ),
            (
                "copyRelative",
                lang.text(
                    "Скопировать путь от корня хранилища",
                    "Copy vault-relative path",
                ),
                Action::Relative,
            ),
            (
                "copyAbsolute",
                lang.text("Скопировать полный путь", "Copy absolute path"),
                Action::Absolute,
            ),
        ]
        .into_iter()
        .filter(move |(_, _, action)| files || !matches!(action, Action::Reveal(_)))
    }

    fn title_button(&self, large: bool) -> impl IntoElement {
        let target = self.clone();
        let menu_target = self.clone();
        let lang = self.language;
        let tip = if large {
            format!(
                "{}\n{}",
                self.path,
                lang.text(
                    "Изменить имя · Правая кнопка — меню заметки",
                    "Edit title · Right-click for note menu",
                )
            )
        } else {
            format!(
                "{}\n{}",
                self.path,
                lang.text("Переименовать или переместить", "Rename or move")
            )
        };
        let hover = self.hover;
        let name = self.name();
        div()
            .id(if large { "inline-title" } else { "path-file" })
            .role(Role::Button)
            .aria_label(format!("{} · {name}", lang.text("Переименовать", "Rename")))
            .min_w_0()
            .truncate()
            .rounded_sm()
            .px_1()
            .cursor_pointer()
            .when(!large && self.header.1.is_none(), |d| {
                d.font_weight(FontWeight::SEMIBOLD)
            })
            .hover(move |d| d.bg(hover))
            .child(name)
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
            .on_click(move |_, w, cx| {
                cx.stop_propagation();
                target.invoke(
                    if large {
                        Action::EditTitle
                    } else {
                        Action::Rename
                    },
                    w,
                    cx,
                )
            })
            .context_menu(move |mut menu, _, _| {
                for (_, title, action) in menu_target.menu_items() {
                    let target = menu_target.clone();
                    menu = menu.item(
                        PopupMenuItem::new(title)
                            .on_click(move |_, w, cx| target.invoke(action, w, cx)),
                    );
                }
                menu
            })
    }
    pub(super) fn title(
        &self,
        s: &Desk,
        cx: Option<&Context<Desk>>,
        note_width: gpui::Length,
    ) -> Div {
        let p = &s.workspace;
        let style = s
            .appearance
            .theme_colors
            .tasks(s.appearance.light)
            .inline_title(s.appearance.note_font());
        let row = div()
            .w_full()
            .min_w_0()
            .flex_none()
            .flex()
            .px_1()
            .pt_1()
            .pb_2()
            .when(p.readable, |d| d.max_w(note_width))
            .items_center();
        if let Some(cx) = cx
            && let Origin::Group(target) = self.origin
            && let Some(r) = s
                .rename
                .as_ref()
                .filter(|r| s.title_target(r) == Some(target) && r.source == self.path.as_ref())
        {
            return row
                .text_size(px(style.font_size_px))
                .when_some(style.margin_bottom_px, |d, margin| d.pb(px(margin)))
                .gap_1()
                .child(div().min_w_0().flex_1().child(Input::new(&r.input)))
                .child(s.tool(4130, Icon::Confirm, Cmd::PlanMove, cx))
                .child(s.tool(4131, Icon::Close, Cmd::Cancel, cx));
        }
        styled_title(row, style)
            .when_some(
                reading::colors::get(s.appearance.light, "--inline-title-color"),
                |el, c| el.text_color(c),
            )
            .child(self.title_button(true))
    }
    pub(super) fn trail(&self) -> Stateful<Div> {
        let folders: Vec<_> = self.path.match_indices('/').map(|(i, _)| i + 1).collect();
        let mut bar = div()
            .id("note-breadcrumb")
            .flex()
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .items_center()
            .map(|bar| styled_header(bar, self.header))
            .whitespace_nowrap();
        if folders.len() > 2 && self.files {
            let target = self.clone();
            bar = bar.child(
                Button::new("folder-ancestors")
                    .ghost()
                    .w(px(26.))
                    .label("…")
                    .tooltip(
                        self.language
                            .text("Все родительские папки", "All parent folders"),
                    )
                    .dropdown_menu(move |mut menu, _, _| {
                        for (i, _) in target.path.match_indices('/') {
                            let folder = target.clone();
                            menu = menu.item(
                                PopupMenuItem::new(target.path[..i].to_owned()).on_click(
                                    move |_, w, cx| folder.invoke(Action::Reveal(i + 1), w, cx),
                                ),
                            );
                        }
                        menu
                    }),
            );
        }
        let mut parents = div()
            .flex()
            .min_w_0()
            .max_w(relative(0.52))
            .items_center()
            .overflow_hidden()
            .text_color(self.muted);
        for (i, &end) in folders
            .iter()
            .enumerate()
            .skip(folders.len().saturating_sub(2))
        {
            let start = if i == 0 { 0 } else { folders[i - 1] };
            let target = self.clone();
            let label = self.path[start..end - 1].to_owned();
            let tip = self.path[..end].to_owned();
            let hover = self.hover;
            parents = parents
                .child(
                    div()
                        .id(("folder-part", i))
                        .min_w_0()
                        .truncate()
                        .px_1()
                        .rounded_sm()
                        .child(label)
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                        })
                        .when(self.files, |d| {
                            d.cursor_pointer().hover(move |d| d.bg(hover)).on_click(
                                move |_, w, cx| {
                                    cx.stop_propagation();
                                    target.invoke(Action::Reveal(end), w, cx)
                                },
                            )
                        }),
                )
                .child(div().flex_none().child("/"));
        }
        bar.when(!folders.is_empty(), |bar| bar.child(parents))
            .child(self.title_button(false))
    }
}

impl Desk {
    pub(super) fn copy_note_reference(&mut self, path: &str, link: bool, cx: &mut Context<Self>) {
        self.try_copy_note_reference(path, link, cx);
    }

    pub(super) fn try_copy_note_reference(
        &mut self,
        path: &str,
        link: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.v.document_kind_at(path).is_none() {
            return false;
        }
        let value = if link {
            self.v
                .clipboard_file_links(&[path], self.workspace.links.markdown)
        } else {
            Ok(path.to_owned())
        };
        match value {
            Ok(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                let lang = self.appearance.language;
                self.status = if link {
                    lang.text("Ссылка на документ скопирована", "Document link copied")
                } else {
                    lang.text(
                        "Путь от корня хранилища скопирован",
                        "Vault-relative path copied",
                    )
                }
                .into();
                true
            }
            Err(e) => {
                self.status = e;
                false
            }
        }
    }
}

impl Desk {
    // This command only hands off an existing, clean Markdown file. Opening
    // an external program must not implicitly save or overwrite a revision.
    pub(super) fn open_note_external(&mut self, path: &str, cx: &mut Context<Self>) {
        self.try_open_note_external(path, cx);
    }

    pub(crate) fn ensure_external_note_ready(&self, path: &str, cx: &App) -> vault::Result<()> {
        let lang = self.appearance.language;
        if self.review.is_some()
            || self.move_progress.is_some()
            || self.deleting.is_some()
            || self.rename.is_some()
            || self.file_openings.contains_key(path)
        {
            return Err(lang
                .text(
                    "Сначала завершите текущую операцию",
                    "Finish the current operation first",
                )
                .into());
        }
        for t in self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .filter(|t| t.n.path == path)
        {
            if t.opening || t.e.read(cx).is_composing() {
                return Err(lang
                    .text(
                        "Сначала завершите текущую операцию",
                        "Finish the current operation first",
                    )
                    .into());
            }
            if t.conflict.is_some() || self.v.changed(path, &t.n.rev) {
                return Err(lang
                    .text(
                        "Файл изменился на диске. Сначала сверьте версии",
                        "The file changed on disk. Compare versions before opening it externally",
                    )
                    .into());
            }
            if t.committed_dirty(cx) || t.e.read(cx).value().as_ref() != t.n.text {
                return Err(lang
                    .text(
                        "Сначала сохраните изменения заметки",
                        "Save the note before opening it externally",
                    )
                    .into());
            }
        }
        Ok(())
    }

    fn try_open_note_external(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        let lang = self.appearance.language;
        let result = (|| -> vault::Result<()> {
            if !self.tabs.iter().any(|t| t.n.path == path) {
                return Err(lang
                    .text("Заметка уже закрыта", "The note is already closed")
                    .into());
            }
            if !path.to_ascii_lowercase().ends_with(".md") || !self.v.contains_note(path) {
                return Err(lang
                    .text(
                        "Можно открыть только заметку Markdown",
                        "Only Markdown notes can be opened externally",
                    )
                    .into());
            }
            self.ensure_external_note_ready(path, cx)?;
            let file = self.v.document_path(path)?;
            cx.open_with_system(&file);
            Ok(())
        })();
        let sent = result.is_ok();
        self.status = result.err().unwrap_or_else(|| {
            lang.text(
                "Запрос на открытие заметки передан системе",
                "Sent the request to open the note to the system",
            )
            .into()
        });
        cx.notify();
        sent
    }
}

impl Tab {
    pub(super) fn find_in_editor(&self, replace: bool, w: &mut Window, cx: &mut App) {
        if self.opening
            || self.conflict.is_some()
            || self.e.read(cx).is_composing()
            || (replace && !self.e.read(cx).is_replaceable())
        {
            return;
        }
        self.e.update(cx, |editor, cx| {
            editor.focus(w, cx);
            editor.open_search(replace, cx);
        });
    }
}
