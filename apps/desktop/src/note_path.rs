use super::*;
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
    Uri,
    ObsidianUri,
    Relative,
    Link,
    ToggleWidth,
    ToggleHeader,
    ToggleTitle,
    Absolute,
    System,
    External,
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
                | Cmd::ToggleWidth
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
            Cmd::ToggleTitle => Action::ToggleTitle,
            Cmd::ToggleWidth => Action::ToggleWidth,
            Cmd::ToggleHeader => Action::ToggleHeader,
            _ => return,
        };
        self.invoke(action, w, cx)
    }
    fn invoke(&self, action: Action, w: &mut Window, cx: &mut App) {
        let run = |w: &mut Window, cx: &mut App| {
            let _ = self.desk.update(cx, |s, cx| {
                if !self.valid(s)
                    || s.move_progress.is_some()
                    || s.review.is_some()
                    || s.rename.is_some()
                    || s.picker.is_some()
                    || s.q.read(cx).is_composing()
                    || s.tabs.iter().any(|t| t.e.read(cx).is_composing())
                {
                    return;
                }
                s.dismiss_hover(cx);
                match action {
                    Action::Reveal(end) => {
                        if !s.workspace.files_enabled {
                            return;
                        }
                        s.reveal_tree_path(self.path[..end].to_owned(), w, cx);
                    }
                    Action::LocalGraphWindow => {
                        let (source, selected) = match self.origin {
                            Origin::Window { child, editor, visit, .. } => {
                                let active = s.selected_window_note(child)
                                    .is_some_and(|(t, id)| t.e.entity_id() == editor && visit == id);
                                (Some(child), active)
                            }
                            Origin::Group(target) | Origin::Linked(target, ..) => (None, target == PaneTarget::Active),
                        };
                        if let Err(message) = s.local_graph_window_at(source, self.path.to_string(), selected, w, cx) {
                            s.status = message.into();
                        }
                    }
                    Action::LocalGraph => {
                        if !s.workspace.graph {
                            return;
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
                            return;
                        }
                        let inline = match self.origin {
                            Origin::Group(target)
                                if matches!(action, Action::EditTitle)
                                    && s.workspace.show_title() =>
                            {
                                Some(target)
                            }
                            _ => None,
                        };
                        s.rename_title(self.path.to_string(), inline, w, cx);
                        if matches!(action, Action::Move) {
                            s.browse_destination(w, cx);
                        }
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
                        }
                    }
                    Action::Uri => s.copy_uri(&self.path, false, cx),
                    Action::ObsidianUri => s.copy_uri(&self.path, true, cx),
                    Action::Link | Action::Relative => {
                        s.copy_note_reference(&self.path, matches!(action, Action::Link), cx);
                    }
                    Action::External => s.open_note_external(&self.path, cx),
                    Action::Absolute | Action::System => match s.v.document_path(&self.path) {
                        Ok(path) if matches!(action, Action::System) => cx.reveal_path(&path),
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
                        Err(e) => s.status = e,
                    },
                }
                if matches!(self.origin, Origin::Window { .. })
                    && matches!(
                        action,
                        Action::Reveal(_)
                            | Action::Rename
                            | Action::EditTitle
                            | Action::Move
                            | Action::LocalGraph
                    )
                {
                    w.activate_window();
                }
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
    fn title_button(&self, large: bool) -> impl IntoElement {
        let target = self.clone();
        let menu_target = self.clone();
        let lang = self.language;
        let tip = if large && matches!(self.origin, Origin::Group(_)) {
            format!("{}\nИзменить имя · Правая кнопка — меню заметки", self.path)
        } else {
            format!("{}\nПереименовать или переместить", self.path)
        };
        let hover = self.hover;
        let name = self.name();
        div()
            .id(if large { "inline-title" } else { "path-file" })
            .role(Role::Button)
            .aria_label(format!("Переименовать · {name}"))
            .min_w_0()
            .truncate()
            .rounded_sm()
            .px_1()
            .cursor_pointer()
            .font_weight(FontWeight::SEMIBOLD)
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
                for (title, action) in [
                    (lang.text("Переименовать или переместить…", "Rename or move…"), Action::Rename),
                    (
                        lang.text("Показать в дереве файлов", "Reveal in file explorer"),
                        Action::Reveal(menu_target.path.len()),
                    ),
                    (lang.text("Открыть во внешней программе", "Open in default app"), Action::External),
                    (lang.text("Показать в проводнике", "Show in system file manager"), Action::System),
                    (lang.text("Скопировать ссылку на заметку", "Copy note link"), Action::Link),
                    (lang.text("Скопировать URI CheKakObs", "Copy CheKakObs URI"), Action::Uri),
                    (lang.text("Скопировать URI Obsidian", "Copy Obsidian URI"), Action::ObsidianUri),
                    (lang.text("Сменить ширину текста", "Toggle readable line length"), Action::ToggleWidth),
                    (
                        lang.text("Показать или скрыть заголовок в заметке", "Toggle inline title"),
                        Action::ToggleTitle,
                    ),
                    (lang.text("Скопировать путь от корня хранилища", "Copy vault-relative path"), Action::Relative),
                    (lang.text("Скопировать полный путь", "Copy absolute path"), Action::Absolute),
                ] {
                    if !menu_target.files && matches!(action, Action::Reveal(_)) {
                        continue;
                    }
                    let target = menu_target.clone();
                    menu = menu.item(
                        PopupMenuItem::new(title)
                            .on_click(move |_, w, cx| target.invoke(action, w, cx)),
                    );
                }
                menu
            })
    }
    pub(super) fn title(&self, s: &Desk, cx: Option<&Context<Desk>>) -> Div {
        let p = &s.workspace;
        let font = s.appearance.font;
        let row = div()
            .w_full()
            .min_w_0()
            .flex_none()
            .flex()
            .px_1()
            .pt_1()
            .pb_2()
            .when(p.readable, |d| d.max_w(px(p.readable_width() as f32)))
            .text_size(px((font as f32 * 1.65).clamp(20., 40.)))
            .items_center();
        if let Some(cx) = cx
            && let Origin::Group(target) = self.origin
            && let Some(r) = s
                .rename
                .as_ref()
                .filter(|r| s.title_target(r) == Some(target) && r.source == self.path.as_ref())
        {
            return row
                .gap_1()
                .child(div().min_w_0().flex_1().child(Input::new(&r.input)))
                .child(s.tool(4130, Icon::Confirm, Cmd::PlanMove, cx))
                .child(s.tool(4131, Icon::Close, Cmd::Cancel, cx));
        }
        row.when_some(reading::colors::get(s.appearance.light,"--inline-title-color"),|el,c|el.text_color(c)).child(self.title_button(true))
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
            .justify_center()
            .text_sm()
            .whitespace_nowrap();
        if folders.len() > 2 && self.files {
            let target = self.clone();
            bar = bar.child(
                Button::new("folder-ancestors")
                    .ghost()
                    .w(px(26.))
                    .label("…")
                    .tooltip(self.language.text("Все родительские папки", "All parent folders"))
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
        bar.child(parents).child(self.title_button(false))
    }
}

impl Desk {
    pub(super) fn copy_note_reference(&mut self, path: &str, link: bool, cx: &mut Context<Self>) {
        self.try_copy_note_reference(path, link, cx);
    }

    pub(super) fn try_copy_note_reference(&mut self, path: &str, link: bool, cx: &mut Context<Self>) -> bool {
        if !self.v.contains_note(path) {
            return false;
        }
        let value = if link {
            self.v.clipboard_link(path, self.workspace.links.markdown)
        } else {
            Ok(path.to_owned())
        };
        match value {
            Ok(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.status = if link {
                    "Ссылка на заметку скопирована"
                } else {
                    "Путь от корня хранилища скопирован"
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
        let result = (|| -> vault::Result<()> {
            let t = self
                .tabs
                .iter()
                .find(|t| t.n.path == path)
                .ok_or("Заметка уже закрыта")?;
            if !path.to_ascii_lowercase().ends_with(".md") || !self.v.contains_note(path) {
                return Err("Можно открыть только заметку Markdown".into());
            }
            if self.review.is_some()
                || self.move_progress.is_some()
                || t.opening
                || t.e.read(cx).is_composing()
            {
                return Err("Сначала завершите текущую операцию".into());
            }
            if t.conflict.is_some() || self.v.changed(path, &t.n.rev) {
                return Err("Файл изменился на диске. Сначала сверьте версии".into());
            }
            if t.e.read(cx).value().as_ref() != t.n.text {
                return Err("Сначала сохраните изменения заметки".into());
            }
            let file = self.v.document_path(path)?;
            cx.open_with_system(&file);
            Ok(())
        })();
        self.status = result
            .err()
            .unwrap_or_else(|| "Запрос на открытие заметки передан системе".into());
        cx.notify();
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
