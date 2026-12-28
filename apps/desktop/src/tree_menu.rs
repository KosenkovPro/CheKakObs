use super::*;
use gpui_component::menu::PopupMenu;

pub(super) fn folder_items(
    mut menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    folder: &str,
    cx: &App,
) -> PopupMenu {
    let Some(owner) = desk.upgrade() else {
        return menu;
    };
    let s = owner.read(cx);
    let lang = s.appearance.language;
    let source = Arc::downgrade(&s.v);
    for (title, cmd) in [
        (lang.text("Новая заметка…", "New note…"), Cmd::New),
        (lang.text("Новая папка…", "New folder…"), Cmd::NewFolder),
        (lang.text("Новый холст…", "New canvas…"), Cmd::NewCanvas),
        (lang.text("Новая база…", "New base…"), Cmd::NewBase),
    ] {
        if !s.enabled(&cmd) {
            continue;
        }
        let desk = desk.clone();
        let folder = folder.to_owned();
        let source = source.clone();
        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
            let _ = desk.update(cx, |s, cx| {
                if source.ptr_eq(&Arc::downgrade(&s.v)) {
                    s.create_in_folder(&folder, &cmd, w, cx)
                }
            });
        }));
    }
    if s.quick_tree_query(folder).is_some() {
        let desk=desk.clone();
        let folder=folder.to_owned();
        let source=source.clone();
        menu=menu.item(PopupMenuItem::new(lang.text("Быстрый переход в папке…","Quick switch in folder…"))
            .on_click(move|_,w,cx|{
                let _=desk.update(cx,|s,cx|{
                    if source.ptr_eq(&Arc::downgrade(&s.v)) {
                        s.quick_tree_folder(&folder,w,cx);
                    }
                });
            }));
    }
    if s.workspace.search_enabled && s.v.folder_query(folder).is_some() {
        let desk = desk.clone();
        let folder = folder.to_owned();
        let source = source.clone();
        menu = menu.item(
            PopupMenuItem::new(lang.text("Искать в папке…", "Search in folder…")).on_click(move |_, w, cx| {
                let _ = desk.update(cx, |s, cx| {
                    if !source.ptr_eq(&Arc::downgrade(&s.v))
                        || !s.workspace.search_enabled
                        || s.q.read(cx).is_composing()
                    {
                        return;
                    }
                    s.search_tree_folder(&folder, w, cx);
                });
            }),
        );
    }
    for (title, fold) in [(lang.text("Свернуть ветку", "Collapse branch"), true), (lang.text("Развернуть ветку", "Expand branch"), false)]
    {
        let desk = desk.clone();
        let folder = folder.to_owned();
        let source = source.clone();
        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, _, cx| {
            let _ = desk.update(cx, |s, cx| {
                if source.ptr_eq(&Arc::downgrade(&s.v)) {
                    s.fold_branch(&folder, fold, cx);
                }
            });
        }));
    }
    for (title, format) in [
        (lang.text("Копировать путь в хранилище", "Copy vault-relative path"), TreeCopy::Path),
        (lang.text("Копировать полный путь", "Copy absolute path"), TreeCopy::Absolute),
    ] {
        let path = folder.to_owned();
        let desk = desk.clone();
        let source = source.clone();
        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, _, cx| {
            let _ = desk.update(cx, |s, cx| {
                if source.ptr_eq(&Arc::downgrade(&s.v)) && tree_selection::selectable(&s.v, &path, &s.collapsed) {
                    let entry = if format == TreeCopy::Path { path.trim_end_matches('/') } else { &path };
                    s.copy_tree_entries(&[entry], format, cx);
                }
            });
        }));
    }
    menu
}

impl Desk {
    pub(super) fn tree_window_available(&self, path: &str) -> bool {
        self.v.contains_note(path)
            || (self.workspace.canvas && self.v.is_board(path))
            || (self.workspace.bases && self.v.is_base(path))
            || self.v.local_media(path).is_some()
    }

    pub(super) fn search_tree_folder(
        &mut self,
        folder: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.workspace.search_enabled || self.q.read(cx).is_composing() {
            return false;
        }
        let Some(query) = self.v.folder_query(folder) else {
            return false;
        };
        let end = query.len();
        self.parked_query = None;
        self.search_open = true;
        self.search_panel = Default::default();
        self.offset = 0;
        self.q.update(cx, |q, cx| {
            q.set_value(query, w, cx);
            q.focus(w, cx);
            q.set_selected_range(end..end, cx);
        });
        cx.notify();
        true
    }

    pub(super) fn create_in_folder(
        &mut self,
        folder: &str,
        cmd: &Cmd,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled(cmd)
            || self.move_progress.is_some()
            || self.rename.is_some()
            || self.picker.is_some()
            || (!folder.is_empty() && !self.v.all_folder_paths().contains(folder))
        {
            return;
        }
        let mode = match cmd {
            Cmd::New => picker::Mode::NewNote,
            Cmd::NewFolder => picker::Mode::NewFolder,
            Cmd::NewCanvas => picker::Mode::NewCanvas,
            Cmd::NewBase => picker::Mode::Base {
                folder: String::new(),
                target: None,
            },
            _ => return,
        };
        self.start_picker_in(mode, Some(folder.to_owned()), w, cx);
    }

    pub(super) fn fold_branch(&mut self, folder: &str, fold: bool, cx: &mut Context<Self>) {
        if !self.v.all_folder_paths().contains(folder) || !self.term.is_empty() {
            return;
        }
        let entries = self
            .v
            .all_folder_paths()
            .range(folder.to_owned()..)
            .take_while(|p| p.starts_with(folder));
        for path in entries {
            if fold {
                self.collapsed.insert(path.clone());
            } else {
                self.collapsed.remove(path);
            }
        }
        self.keep_manual_tree_position();
        self.tree_cursor = Some(folder.to_owned());
        self.selection.revealed_folder = Some(folder.to_owned());
        self.refresh_at(self.v.clone(), Some(folder.to_owned()), cx);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TreeCopy {
    Path,
    Absolute,
    Link(bool),
    Uri(bool),
}

impl TreeCopy {
    pub(crate) fn parse(format: Option<&str>, markdown: bool) -> Result<Self, &'static str> {
        match format {
            Some("path") => Ok(Self::Path),
            Some("absolute") => Ok(Self::Absolute),
            Some("link") => Ok(Self::Link(markdown)),
            Some("wiki") => Ok(Self::Link(false)),
            Some("markdown") => Ok(Self::Link(true)),
            Some("uri") => Ok(Self::Uri(false)),
            Some("obsidianUri") => Ok(Self::Uri(true)),
            _ => Err("Specify clipboard format"),
        }
    }
}

#[derive(Clone, Copy)]
enum FileAction {
    Open,
    NewTab,
    SplitNote(bool),
    Window,
    Paths,
    CopyAs(TreeCopy),
    Duplicate,
    Delete,
    Merge,
    Clear,
    Move,
    Bookmark,
}

pub(super) fn file_items(
    mut menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    path: &str,
    cx: &App,
) -> PopupMenu {
    use FileAction::*;
    let Some(owner) = desk.upgrade() else {
        return menu;
    };
    let s = owner.read(cx);
    let lang = s.appearance.language;
    let note = s.v.contains_note(path);
    let group = s.selection.files.contains(path) && s.selection.files.len() > 1;
    let selected = std::rc::Rc::new(group.then(|| s.selection.files.clone()));
    let source = Arc::downgrade(&s.v);
    let item = |title: &str, action: FileAction| {
        let desk = desk.clone();
        let path = path.to_owned();
        let source = source.clone();
        let selected = selected.clone();
        PopupMenuItem::new(title.to_owned()).on_click(move |_, w, cx| {
            let _ = desk.update(cx, |s, cx| {
                if !source.ptr_eq(&Arc::downgrade(&s.v))
                    || s.move_progress.is_some()
                    || s.review.is_some()
                    || !s.term.is_empty()
                    || !tree_selection::selectable(&s.v, &path, &s.collapsed)
                    || selected
                        .as_ref()
                        .as_ref()
                        .is_some_and(|files| *files != s.selection.files)
                    || (!group && s.selection.files.contains(&path) && s.selection.files.len() > 1)
                {
                    s.status = lang.text("Список изменился. Откройте меню заново", "List changed. Reopen the menu").into();
                    cx.notify();
                    return;
                }
                if matches!(action, Open | Window | Duplicate | Delete | Merge) {
                    s.selection = Default::default();
                }
                match action {
                    Open => s.action(Cmd::Open(path.clone()), w, cx),
                    NewTab | SplitNote(_) => {
                        let result = if let SplitNote(down) = action {
                            s.note_in_split(&path, down, w, cx)
                        } else {
                            s.new_note_tab(path.clone(), w, cx)
                        };
                        if let Err(message) = result {
                            s.status = message;
                        } else {
                            s.selection = Default::default();
                        }
                        cx.notify();
                    }
                    Window => s.open_tree_window(path.clone(), w, cx),
                    CopyAs(format) => {
                        let paths = s.paths.clone();
                        let files = if group {
                            let files: Vec<_> = paths
                                .iter()
                                .filter(|p| s.selection.files.contains(*p))
                                .map(String::as_str)
                                .collect();
                            if files.len() != s.selection.files.len() {
                                return;
                            }
                            files
                        } else {
                            vec![path.as_str()]
                        };
                        s.copy_tree_entries(&files, format, cx);
                    }
                    Paths if group => s.action(Cmd::CopyTreePaths, w, cx),
                    Paths => s.copy_tree_files(&[&path], false, cx),
                    Clear => s.action(Cmd::ClearSelection, w, cx),
                    Move => s.action(Cmd::RenameEntry(path.clone()), w, cx),
                    Bookmark => s.action(
                        if group {
                            Cmd::MarkSelection
                        } else {
                            Cmd::MarkFile(path.clone())
                        },
                        w,
                        cx,
                    ),
                    Duplicate | Delete | Merge => {
                        s.action(Cmd::Open(path.clone()), w, cx);
                        if s.active_tree_path() != Some(path.as_str())
                            || !s
                                .tabs
                                .get(s.active)
                                .is_some_and(|t| t.n.path == path && t.popout.is_none())
                        {
                            return;
                        }
                        let cmd = match action {
                            Duplicate => Cmd::Duplicate,
                            Delete => Cmd::Delete,
                            _ => Cmd::Compose(false),
                        };
                        if s.enabled(&cmd) {
                            s.action(cmd, w, cx)
                        }
                    }
                }
            });
        })
    };
    let links = |menu: PopupMenu| {
        let preferred = s.workspace.links.markdown;
        let label = |markdown| {
            if markdown {
                lang.text("Копировать как Markdown", "Copy as Markdown")
            } else {
                lang.text("Копировать как вики-ссылку", "Copy as Wikilink")
            }
        };
        menu.item(item(label(preferred), CopyAs(TreeCopy::Link(preferred))))
            .item(item(label(!preferred), CopyAs(TreeCopy::Link(!preferred))))
    };
    let locations = |mut menu: PopupMenu| {
        menu = menu.item(item(lang.text("Копировать полный путь", "Copy absolute path"), CopyAs(TreeCopy::Absolute)));
        if note && (!group || s.selection.files.iter().all(|p| s.v.contains_note(p))) {
            menu = menu.item(item(lang.text("Скопировать URI CheKakObs", "Copy CheKakObs URI"), CopyAs(TreeCopy::Uri(false))))
                .item(item(lang.text("Скопировать URI Obsidian", "Copy Obsidian URI"), CopyAs(TreeCopy::Uri(true))));
        }
        menu
    };
    if group {
        menu = locations(menu.item(item(lang.text("Копировать выбранные пути", "Copy selected paths"), Paths)));
        if s.enabled(&Cmd::CopyTreeLinks) {
            menu = links(menu)
        }
        if s.enabled(&Cmd::MarkSelection) {
            menu = menu.item(item(
                &format!("{} · {}", lang.text("Добавить в закладки", "Bookmark selection"), s.selection.files.len()),
                Bookmark,
            ))
        }
        if s.enabled(&Cmd::MoveTreeFiles) {
            menu = menu.item(item(lang.text("Переместить выбранные…", "Move selected items…"), Move))
        }
        return menu.item(item(lang.text("Снять выделение", "Clear selection"), Clear));
    }
    menu = menu.item(item(lang.text("Открыть", "Open"), Open));
    if note {
        menu = menu.item(item(lang.text("Открыть в новой вкладке", "Open in new tab"), NewTab))
            .item(item(lang.text("Открыть справа", "Open to the right"), SplitNote(false)))
            .item(item(lang.text("Открыть снизу", "Open below"), SplitNote(true)));
    }
    if s.tree_window_available(path) {
        menu = menu.item(item(lang.text("Открыть в новом окне", "Open in new window"), Window));
    }
    if s.v.visible_file(path, &s.collapsed) {
        menu = links(menu)
    }
    menu = locations(menu.item(item(lang.text("Копировать путь в хранилище", "Copy vault-relative path"), Paths)));
    if s.workspace.bookmarks_enabled {
        menu = menu.item(item(
            if s.workspace.bookmarks.contains(path) {
                lang.text("Изменить закладку…", "Edit bookmark…")
            } else {
                lang.text("Добавить в закладки…", "Add bookmark…")
            },
            Bookmark,
        ))
    }
    if !s.special_view() && (note || s.v.movable_entry(path)) {
        menu = menu.item(item(lang.text("Переименовать или переместить…", "Rename or move…"), Move));
    }
    if note
        && !s
            .tabs
            .iter()
            .any(|t| t.n.path == path && t.popout.is_some())
    {
        menu = menu.item(item(lang.text("Создать дубликат", "Duplicate"), Duplicate));
        if s.workspace.composer {
            menu = menu.item(item(lang.text("Объединить с другой заметкой…", "Merge with another note…"), Merge))
        }
        menu = menu.item(item(lang.text("Переместить в корзину…", "Move to trash…"), Delete));
    }
    menu
}

impl Desk {
    pub(super) fn copy_tree_files(&mut self, files: &[&str], links: bool, cx: &mut Context<Self>) {
        self.copy_tree_format(files, links.then_some(self.workspace.links.markdown), cx);
    }
    pub(super) fn copy_tree_format(
        &mut self,
        files: &[&str],
        markdown: Option<bool>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.copy_tree_entries(files, markdown.map_or(TreeCopy::Path, TreeCopy::Link), cx)
    }

    pub(crate) fn copy_tree_entries(
        &mut self,
        files: &[&str],
        format: TreeCopy,
        cx: &mut Context<Self>,
    ) -> bool {
        if files.is_empty() { return false; }
        let l = self.appearance.language;
        let result = match format {
            TreeCopy::Link(markdown) => self.v.clipboard_file_links(files, markdown),
            TreeCopy::Path if files.iter().any(|p| p.contains(['\n','\r'])) =>
                Err(l.text("Имя содержит перевод строки", "Name contains a line break").into()),
            TreeCopy::Path => Ok(files.join("\n")),
            TreeCopy::Absolute | TreeCopy::Uri(_) => {
                let target = match format {
                    TreeCopy::Absolute => vault::SearchCopy::Absolute,
                    TreeCopy::Uri(true) => vault::SearchCopy::ObsidianUris,
                    _ => vault::SearchCopy::Uris,
                };
                self.v.clipboard_locations(files.iter().copied(), target).ok_or_else(|| {
                    if format == TreeCopy::Absolute {
                        l.text("Не удалось получить полный путь", "Absolute path unavailable")
                    } else {
                        l.text("Выберите только заметки для URI", "Select only notes to copy URIs")
                    }.to_owned()
                })
            }
        };
        let copied = result.is_ok();
        match result {
            Ok(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.status = format!(
                    "{} · {}",
                    match format {
                        TreeCopy::Link(_) => l.text("Скопировано ссылок", "Links copied"),
                        TreeCopy::Uri(_) => l.text("Скопировано URI", "URIs copied"),
                        _ => l.text("Скопировано путей", "Paths copied"),
                    },
                    files.len()
                );
            }
            Err(e) => self.status = e,
        }
        cx.notify();
        copied
    }
    pub(super) fn tree_command(&mut self, cmd: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled(&cmd) {
            return;
        }
        if matches!(cmd, Cmd::SelectTreeFiles) {
            self.selection
                .all_files(&self.paths, &self.v, &self.collapsed);
            self.status = format!("Выбрано файлов · {}", self.selection.files.len());
            self.tree_focus.focus(w, cx);
            cx.notify();
            return;
        }
        let paths = self.paths.clone();
        let files: Vec<_> = paths
            .iter()
            .filter(|p| self.selection.files.contains(*p))
            .map(String::as_str)
            .collect();
        if files.len() != self.selection.files.len() || files.is_empty() {
            self.status = "Дождитесь обновления проводника".into();
            cx.notify();
            return;
        }
        if matches!(cmd, Cmd::MoveTreeFiles) {
            self.action(Cmd::RenameEntry(files[0].to_owned()), w, cx)
        } else {
            self.copy_tree_files(&files, matches!(cmd, Cmd::CopyTreeLinks), cx)
        }
    }
}
