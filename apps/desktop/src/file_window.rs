use super::*;
use std::collections::BTreeMap;

pub(super) type Windows = BTreeMap<String, Link>;
// Pointer identity guards the asynchronous OS request. A later PDF link can
// replace its destination without opening another window for the same file.
pub(super) type Openings = BTreeMap<String, std::rc::Rc<std::cell::Cell<Option<vault::PdfTarget>>>>;
pub(super) struct Link {
    pub window: AnyWindowHandle,
    pub view: Entity<Desk>,
    _closed: Subscription,
}
pub(super) struct Host {
    pub path: String,
    owner: AnyWindowHandle,
    desk: WeakEntity<Desk>,
    epoch: Arc<()>,
}
impl Host {
    pub(super) fn pdf_shortcut(&self, chord: &str, cx: &App) -> Option<Cmd> {
        self.desk
            .read_with(cx, |owner, _| {
                if !Arc::ptr_eq(&owner.window_epoch, &self.epoch) {
                    return None;
                }
                owner.resolve_shortcut(chord)
            })
            .ok()
            .flatten()
    }

    pub(super) fn owner_desk(&self, cx: &App) -> Option<Entity<Desk>> {
        self.desk
            .upgrade()
            .filter(|owner| Arc::ptr_eq(&self.epoch, &owner.read(cx).window_epoch))
    }
    pub(super) fn can_edit_cell(&self, path: &str, cx: &App) -> bool {
        self.desk.upgrade().is_some_and(|owner| {
            let desk = owner.read(cx);
            Arc::ptr_eq(&self.epoch, &desk.window_epoch)
                && desk.workspace.properties
                && desk.workspace.bases
                && desk.move_progress.is_none()
                && desk.rename.is_none()
                && desk.deleting.is_none()
                && desk.tabs.iter().all(|t| t.n.path != path)
        })
    }
    pub fn route(&self, c: Cmd, cx: &mut Context<Desk>) {
        let path = self.path.clone();
        self.with_owner(
            move |s, w, cx| {
                if matches!(
                    c,
                    Cmd::CopyUri | Cmd::CopyObsidianUri | Cmd::CopyVaultPath | Cmd::CopyNoteLink
                ) {
                    s.copy_document_command(&path, &c, cx);
                    return;
                }
                if matches!(c, Cmd::FindTabs | Cmd::RecentTabs) {
                    let origin = s.files_out[&path].window;
                    s.show_window_tabs(c, origin, w, cx);
                    return;
                }
                if matches!(c, Cmd::Pin) {
                    let row = s.detached_file_row(&path);
                    let group = row.group.clone();
                    let enabled = !row.file_pins.contains(&path);
                    s.set_file_pin(&group, &path, enabled, cx);
                    return;
                }
                if matches!(c, Cmd::Quick) {
                    s.quick_from_window(w, cx);
                    return;
                }
                s.action(c, w, cx);
                w.activate_window();
            },
            cx,
        )
    }
    pub(super) fn with_owner(
        &self,
        action: impl FnOnce(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
        cx: &mut Context<Desk>,
    ) {
        let owner = self.owner;
        let desk = self.desk.clone();
        let epoch = self.epoch.clone();
        let source = cx.entity_id();
        let path = self.path.clone();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, w, cx| {
                desk.update(cx, |s, cx| {
                    if Arc::ptr_eq(&s.window_epoch, &epoch)
                        && s.files_out
                            .get(&path)
                            .is_some_and(|link| link.view.entity_id() == source)
                    {
                        action(s, w, cx);
                    }
                })
            });
        });
    }
}
#[derive(Clone)]
pub(super) struct ReturnDrag {
    path: String,
    epoch: Arc<()>,
}
impl Render for ReturnDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .child(self.path.rsplit('/').next().unwrap().to_owned())
    }
}
use vault::FileView as File;
pub(super) trait FileState: Sized {
    fn get(s: &Desk, path: &str) -> Option<Self>;
    fn put(
        self,
        boards: &mut Vec<vault::BoardState>,
        bases: &mut Vec<vault::BaseState>,
        pdfs: &mut Vec<vault::PdfState>,
    );
}
impl FileState for File {
    fn get(s: &Desk, path: &str) -> Option<Self> {
        if let Some(b) = s.board_states().into_iter().find(|t| t.path == path) {
            return Some(Self::Board(b));
        }
        if let Some(b) = s.base_states().into_iter().find(|t| t.path == path) {
            return Some(Self::Base(b));
        }
        s.pdf
            .states()
            .into_iter()
            .find(|t| t.path == path)
            .map(Self::Pdf)
    }
    fn put(
        self,
        boards: &mut Vec<vault::BoardState>,
        bases: &mut Vec<vault::BaseState>,
        pdfs: &mut Vec<vault::PdfState>,
    ) {
        macro_rules! store {
            ($items:expr,$item:ident) => {{
                if let Some(old) = $items.iter_mut().find(|t| t.path == $item.path) {
                    $item.active = old.active;
                    *old = $item;
                } else {
                    $item.active = false;
                    $items.push($item);
                }
            }};
        }
        match self {
            Self::Board(mut b) => store!(boards, b),
            Self::Base(mut b) => store!(bases, b),
            Self::Pdf(mut b) => store!(pdfs, b),
        }
    }
}

impl Desk {
    pub(super) fn quick_from_window(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.workspace.quick_switcher {
            return;
        }
        if let Some(p) = &self.picker {
            if matches!(p.mode, picker::Mode::Quick) {
                p.input.update(cx, |input, cx| input.focus(w, cx));
            }
        } else if self.move_progress.is_none()
            && self.review.is_none()
            && self.rename.is_none()
            && self.deleting.is_none()
        {
            self.action(Cmd::Quick, w, cx);
        }
        w.activate_window();
    }

    pub(super) fn launch_video_at(
        &mut self,
        path: &str,
        time: vault::MediaTime,
        detached: bool,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if let Some(host) = self.video_window_at(path, time) {
            host.update(cx, |_, w, _| w.activate_window())
                .map_err(|_| "Окно видео закрывается. Повторите переход".to_owned())?;
            self.visit_document(path);
            cx.notify();
            return Ok(());
        }
        if self.picker.is_some() || self.rename.is_some() || self.deleting.is_some() {
            return Err("Завершите действие в главном окне".into());
        }
        if detached {
            self.video_in_window_at(path.to_owned(), time, main, cx);
        } else {
            self.open_video(path.to_owned(), time, main, cx);
            main.activate_window();
        }
        self.video_launch_result(path, time)
    }

    pub(super) fn open_quick_file(
        &mut self,
        path: &str,
        detached: bool,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self.v.is_other_file(path) {
            let lang = self.appearance.language;
            if detached || !self.workspace.show_other_files || !self.workspace.quick_attachments {
                return Err(lang
                    .text(
                        "Для этого файла доступен только показ расположения через Enter",
                        "Use Enter to show this file in the system file manager",
                    )
                    .into());
            }
            let target = self.v.explorer_target(path)?;
            cx.reveal_path(&target);
            return Ok(());
        }
        if self.v.is_board(path) {
            if !self.workspace.canvas {
                return Err("Модуль «Холст» выключен".into());
            }
        } else if self.v.is_base(path) {
            if !self.workspace.bases {
                return Err("Модуль Bases выключен".into());
            }
        } else {
            use vault::LocalMedia;
            match self.v.local_media(path) {
                Some(LocalMedia::Pdf) => {}
                Some(kind @ (LocalMedia::Picture | LocalMedia::Audio)) => {
                    self.open_media_window(path.to_owned(), kind, None, main, cx);
                    return if self.media_out.contains_key(path) {
                        Ok(())
                    } else {
                        Err(self.status.clone())
                    };
                }
                Some(LocalMedia::Video) => {
                    return self.launch_video_at(path, Default::default(), detached, main, cx);
                }
                None => return Err("Файл больше не доступен. Обновите поиск".into()),
            }
        }
        if let Some(link) = self.files_out.get(path) {
            link.window
                .update(cx, |_, w, _| w.activate_window())
                .map_err(|_| "Окно файла закрывается. Повторите переход".to_owned())?;
            self.visit_document(path);
            cx.notify();
            return Ok(());
        }
        if self.picker.is_some() || self.rename.is_some() || self.deleting.is_some() {
            return Err("Завершите действие в главном окне".into());
        }
        self.action(Cmd::Open(path.to_owned()), main, cx);
        if self.active_file_path().as_deref() != Some(path) {
            return Err(format!("Не удалось открыть «{path}». {}", self.status));
        }
        main.activate_window();
        if detached {
            self.detach_file(path.to_owned(), None, main, cx);
            if !self.file_openings.contains_key(path) && !self.files_out.contains_key(path) {
                return Err(format!(
                    "Не удалось вынести «{path}» в окно. {}",
                    self.status
                ));
            }
        }
        Ok(())
    }

    pub(super) fn active_file_path(&self) -> Option<String> {
        self.file_items()
            .into_iter()
            .find(|(_, a)| *a)
            .map(|(p, _)| p.to_owned())
    }
    pub(super) fn guard_file_edit(&mut self, cx: &mut Context<Self>) -> bool {
        self.guard_pane_base(PaneTarget::Active, cx)
            && self.guard_board_edit(cx)
            && self.guard_base_edit(cx)
    }

    pub(super) fn guard_file_windows(
        &mut self,
        affected: impl Fn(&Desk, &str) -> bool,
        cx: &mut Context<Self>,
    ) -> bool {
        for (path, link) in &self.files_out {
            if affected(self, path) && !link.view.update(cx, |child, cx| child.guard_file_edit(cx))
            {
                let _ = link.window.update(cx, |_, win, _| win.activate_window());
                self.status = format!("Завершите редактирование «{path}» в отдельном окне");
                cx.notify();
                return false;
            }
        }
        true
    }

    pub(super) fn guard_active_file(&mut self, cx: &mut Context<Self>) -> bool {
        let path = self.active_file_path();
        self.guard_file_edit(cx) && self.guard_file_windows(|_, p| path.as_deref() == Some(p), cx)
    }

    pub(super) fn relocate_file_windows(
        &mut self,
        moves: &[(String, String)],
        cx: &mut Context<Self>,
    ) {
        let changes: Vec<_> = self
            .files_out
            .keys()
            .filter_map(|path| {
                let next = moves
                    .iter()
                    .find_map(|(from, to)| vault::relocated(path, from, to))?;
                (next != *path).then(|| (path.clone(), next))
            })
            .collect();
        for (old, next) in changes {
            // A stale viewer can still reference a destination removed on disk.
            // Retire that viewer before transferring ownership of the new key.
            self.dismiss_file_window(&next, cx);
            let Some(link) = self.files_out.remove(&old) else {
                continue;
            };
            link.view.update(cx, |child, cx| {
                child.v = self.v.clone();
                if let Some(host) = &mut child.file_host {
                    host.path = next.clone();
                }
                child.relocate_file_views(&old, &next, cx);
                cx.notify();
            });
            let _ = link.window.update(cx, |_, w, _| {
                w.set_window_title(&format!("{next} — CheKakObs"));
            });
            self.files_out.insert(next, link);
        }
    }

    pub(super) fn clear_file_windows(&mut self, cx: &mut Context<Self>) {
        self.clear_media_windows(cx);
        self.clear_graph_windows(cx);
        self.file_openings.clear();
        for (_, link) in std::mem::take(&mut self.files_out) {
            let h = link.window;
            drop(link);
            let _ = h.update(cx, |_, w, _| w.remove_window());
        }
    }
    pub(super) fn close_linked_file(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.active_file_path() {
            self.dismiss_file_window(&path, cx);
        }
    }

    pub(super) fn dismiss_file_window(&mut self, path: &str, cx: &mut Context<Self>) {
        self.file_openings.remove(path);
        if let Some(link) = self.files_out.remove(path) {
            let h = link.window;
            drop(link);
            let _ = h.update(cx, |_, w, _| w.remove_window());
        }
    }
    pub(super) fn capture_file_windows(&self, result: &mut vault::Layout, cx: &mut App) {
        for (path, link) in &self.files_out {
            if !self.file_items().iter().any(|(p, _)| *p == path) {
                continue;
            }
            if let Some(pos) = link
                .window
                .update(cx, |_, w, cx| placement::capture(w, cx))
                .ok()
                .flatten()
            {
                result.file_windows.insert(path.clone(), pos);
                if let Some(file) = File::get(link.view.read(cx), path) {
                    if let Some(owner) = self.grid_file_owner(path)
                        && owner >= 2
                        && let Some(view) = result
                            .grid
                            .as_mut()
                            .and_then(|grid| grid.branches.get_mut(owner - 2))
                            .and_then(|(_, s)| s.shared.iter_mut().find(|f| f.path() == path))
                    {
                        *view = file.clone();
                    }
                    file.put(&mut result.boards, &mut result.bases, &mut result.pdfs);
                }
            }
        }
    }
    fn detachable_file(&self, path: &str) -> Option<File> {
        if self.shared_file(path) || !self.file_items().iter().any(|(p, _)| *p == path) {
            return None;
        }
        let file = match self.grid.file(path) {
            Some(view) => {
                self.grid_file_owner(path)?;
                view.clone()
            }
            None => File::get(self, path)?,
        };
        let available = match &file {
            File::Board(_) => self.workspace.canvas && self.v.is_board(path),
            File::Base(_) => self.workspace.bases && self.v.is_base(path),
            File::Pdf(_) => matches!(self.v.local_media(path), Some(vault::LocalMedia::Pdf)),
        };
        available.then_some(file)
    }

    pub(super) fn detach_file(
        &mut self,
        path: String,
        saved: Option<&vault::Placement>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.detach_file_at(path, saved, None, w, cx);
    }

    pub(super) fn detach_file_at(
        &mut self,
        path: String,
        saved: Option<&vault::Placement>,
        base_view: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.detach_document(path, saved, base_view, None, false, w, cx);
    }

    pub(super) fn detach_canvas_match(
        &mut self,
        view: board::View,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = view.path.clone();
        if self.file_openings.contains_key(&path) {
            self.status = self
                .appearance
                .language
                .text(
                    "Дождитесь открытия окна холста и повторите переход",
                    "Wait for the canvas window to open and retry",
                )
                .into();
            cx.notify();
            return;
        }
        // Keep a regular tab for the viewer to return to when the window closes.
        if self.detachable_file(&path).is_none() {
            if self.shared_file(&path) || self.grid.file(&path).is_some() {
                self.status = self
                    .appearance
                    .language
                    .text(
                        "Перед выносом в окно закройте второй вид холста",
                        "Close the other canvas view before detaching",
                    )
                    .into();
                cx.notify();
                return;
            }
            self.action(Cmd::Open(path.clone()), w, cx);
            if self.active_file_path().as_deref() != Some(&path) {
                return;
            }
        }
        self.detach_document(path, None, None, Some(Box::new(view)), false, w, cx);
    }

    pub(super) fn restore_file_window(
        &mut self,
        path: String,
        saved: &vault::Placement,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.detach_document(path, Some(saved), None, None, true, w, cx);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    fn detach_document(
        &mut self,
        path: String,
        saved: Option<&vault::Placement>,
        base_view: Option<String>,
        canvas: Option<Box<board::View>>,
        restoring: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_file_edit(cx) {
            return;
        }
        if self.shared_file(&path)
            || (self.grid.file(&path).is_some() && self.grid_file_owner(&path).is_none())
        {
            self.status = "Перед выносом в окно закройте второй вид этого вложения".into();
            cx.notify();
            return;
        }
        if let Some(link) = self.files_out.get(&path) {
            if !restoring {
                let _ = link.window.update(cx, |_, win, _| win.activate_window());
            }
            return;
        }
        if self.file_openings.contains_key(&path) {
            return;
        }
        if self.detachable_file(&path).is_none() {
            self.status = format!("Вкладка «{path}» больше недоступна");
            cx.notify();
            return;
        }
        let Some((display_id, bounds)) = placement::restore(
            saved,
            crate::placement::parent_display(w, cx),
            [740., 600.],
            cx,
        ) else {
            self.status = "Второй экран недоступен".into();
            return;
        };
        let options = WindowOptions {
            focus: !restoring,
            app_id: Some(crate::APP_ID.into()),
            display_id,
            window_bounds: Some(bounds),
            titlebar: Some(TitlebarOptions {
                title: Some(format!("{path} — CheKakObs").into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let owner = w.window_handle();
        let epoch = self.window_epoch.clone();
        let host = Host {
            path: path.clone(),
            owner,
            desk: cx.weak_entity(),
            epoch: epoch.clone(),
        };
        let (vault, appearance, workspace) = (
            self.v.clone(),
            self.appearance.clone(),
            self.workspace.clone(),
        );
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        let request = std::rc::Rc::new(std::cell::Cell::new(None));
        self.file_openings.insert(path.clone(), request.clone());
        let lease = std::rc::Rc::downgrade(&self.window_openings);
        let pending = cx.open_window(options, move |win, cx| {
            let view = cx.new(|cx| {
                let mut s = Desk::build(vault, appearance, workspace, String::new(), win, cx);
                s.file_host = Some(host);
                s.status = "Открытие файла…".into();
                s
            });
            let weak = view.downgrade();
            win.on_window_should_close(cx, move |_, cx| {
                weak.update(cx, |child, cx| child.guard_file_edit(cx))
                    .unwrap_or(true)
            });
            out.replace(Some(view.clone()));
            cx.new(|cx| Root::new(view, win, cx))
        });
        cx.spawn(async move |desk, cx| {
            let _lease = lease;
            let result = pending.await;
            let _ = desk.update(cx, |s, cx| {
                // Closing and reopening the same path creates a different request.
                // A late completion must not consume the replacement's reservation.
                if !Arc::ptr_eq(&s.window_epoch, &epoch)
                    || !s
                        .file_openings
                        .get(&path)
                        .is_some_and(|p| std::rc::Rc::ptr_eq(p, &request))
                {
                    if let Ok(handle) = result {
                        let _ = handle.update(cx, |_, w, _| w.remove_window());
                    }
                    return;
                }
                s.file_openings.remove(&path);
                let Ok(handle) = result else {
                    s.status = "Не удалось открыть окно файла".into();
                    cx.notify();
                    return;
                };
                if s.active_file_path().as_deref() == Some(path.as_str()) && !s.guard_file_edit(cx)
                {
                    let _ = handle.update(cx, |_, w, _| w.remove_window());
                    return;
                }
                let Some(file) = s
                    .detachable_file(&path)
                    .filter(|_| !s.files_out.contains_key(&path) && s.move_progress.is_none())
                else {
                    let _ = handle.update(cx, |_, w, _| w.remove_window());
                    s.status = format!(
                        "Положение или доступность «{path}» изменились. Повторите перенос."
                    );
                    cx.notify();
                    return;
                };
                // A search result pins a particular node in a particular revision.
                // The OS may have taken long enough to open for that node to change.
                if canvas.as_ref().is_some_and(|board| {
                    !s.v.board_revision_matches(&path, board.data.file_revision())
                }) {
                    let _ = handle.update(cx, |_, w, _| w.remove_window());
                    s.status = s
                        .appearance
                        .language
                        .text(
                            "Холст изменился или недоступен. Повторите поиск.",
                            "Canvas changed or is unavailable. Repeat the search.",
                        )
                        .into();
                    cx.notify();
                    return;
                }
                let window: AnyWindowHandle = handle.into();
                let view = slot.take().unwrap();
                // Start loading only after the parent has resolved the live tab.
                // This also picks up changes to the viewport while the OS opened the window.
                let opened = window.update(cx, |_, win, cx| {
                    let active = view.update(cx, |child, cx| {
                        child.v = s.v.clone();
                        child.workspace = s.workspace.clone();
                        child.appearance = s.appearance.clone();
                        file.put(&mut child.boards, &mut child.bases, &mut child.pdf.tabs);
                        if let Some(board) = canvas {
                            child.show_prepared_board(path.clone(), Some(*board), win, cx);
                        } else if let Some(name) = base_view {
                            child.open_base_selection(path.clone(), None, Some(name), win, cx);
                        } else if let Some(target) = request.take() {
                            child.show_pdf(target, false, win, cx);
                        } else if let Some(target) =
                            s.pdf.active.as_ref().filter(|t| t.path == path)
                        {
                            child.show_pdf(target.clone(), true, win, cx);
                        } else {
                            child.action(Cmd::Open(path.clone()), win, cx);
                        }
                        let active = child.active_file_path().as_deref() == Some(path.as_str());
                        if active && child.board.as_ref().is_some_and(|v| v.path == path) {
                            s.hand_off_canvas_history(&path, child, cx);
                        }
                        active
                    });
                    if !active {
                        win.remove_window();
                    }
                    active
                });
                if !matches!(opened, Ok(true)) {
                    s.status = format!("Не удалось открыть «{path}» в отдельном окне");
                    cx.notify();
                    return;
                }
                let weak = cx.weak_entity();
                let linked_view = view.entity_id();
                let closed = cx.on_window_closed(move |cx, id| {
                    if id != window.window_id() {
                        return;
                    }
                    // The owner can be on GPUI's update stack during a layout
                    // change or a nested close. Re-enter it only after dispatch.
                    let weak = weak.clone();
                    cx.defer(move |cx| {
                        let _ = owner.update(cx, |_, w, cx| {
                            weak.update(cx, |s, cx| {
                                // The same native window can follow a move and its undo.
                                let Some(key) = s.files_out.iter().find_map(|(path, link)| {
                                    (link.window.window_id() == id
                                        && link.view.entity_id() == linked_view)
                                        .then(|| path.clone())
                                }) else {
                                    return;
                                };
                                let Some(link) = s.files_out.remove(&key) else {
                                    return;
                                };
                                if let Some(file) = File::get(link.view.read(cx), &key)
                                    && s.file_items().iter().any(|(p, _)| *p == key)
                                {
                                    let selected = s.active_file_path().as_ref() == Some(&key);
                                    // The parent may have started editing the same file
                                    // while this close callback was waiting in the queue.
                                    if selected && !s.guard_file_edit(cx) {
                                        return;
                                    }
                                    if selected {
                                        s.leave_board();
                                        s.leave_base();
                                    }
                                    if matches!(&file, File::Board(_)) {
                                        link.view.update(cx, |child, cx| {
                                            child.hand_off_canvas_history(&key, s, cx);
                                        });
                                    }
                                    s.update_returned_preview(&file, cx);
                                    file.put(&mut s.boards, &mut s.bases, &mut s.pdf.tabs);
                                    if selected {
                                        if let Some(target) = link
                                            .view
                                            .read(cx)
                                            .pdf
                                            .active
                                            .clone()
                                            .filter(|t| t.path == key)
                                        {
                                            s.show_pdf(target, true, w, cx);
                                        } else {
                                            s.action(Cmd::Open(key.clone()), w, cx);
                                        }
                                    }
                                }
                                cx.notify();
                            })
                        });
                    });
                });
                s.files_out.insert(
                    path,
                    Link {
                        window,
                        view,
                        _closed: closed,
                    },
                );
                cx.notify();
            });
        })
        .detach();
    }

    fn update_returned_preview(&mut self, file: &File, cx: &mut Context<Self>) {
        let path = file.path();
        if self.shared_file(path) {
            return;
        }
        let branch = self.grid_file_owner(path).filter(|&i| i >= 2);
        let target = if let Some(i) = branch {
            PaneTarget::Branch(self.grid.branches[i - 2].1.mirror.entity_id())
        } else if self.grid.file(path).is_none() {
            PaneTarget::Secondary
        } else {
            return;
        };
        let Some(p) = target.pane_mut(self) else {
            return;
        };
        if let Some(view) = p.state.shared.iter_mut().find(|v| v.path() == path) {
            *view = file.clone();
        }
        if p.state.selected_file.as_deref() == Some(path) {
            let mut view = self.preview_file(path, Some(file), cx);
            if let pane_file::Preview::Board(board) = &mut view {
                self.canvas_cache
                    .resume_preview(board, &self.detached_file_row(path).group);
            }
            target.pane_mut(self).unwrap().file = Some(view);
        }
    }

    pub(super) fn finish_file_return(&mut self, file: File, cx: &mut Context<Self>) {
        // Park the parent placeholder before adopting the child history.
        // Otherwise leave_board would replace the returned steps with an empty stack.
        if self.active_file_path().as_deref() == Some(file.path()) {
            self.leave_board();
            self.leave_base();
        }
        if let Some(link) = self.files_out.remove(file.path()) {
            if matches!(&file, File::Board(_)) {
                link.view.update(cx, |child, cx| {
                    child.hand_off_canvas_history(file.path(), self, cx);
                });
            }
            let source = link.window;
            drop(link);
            let _ = source.update(cx, |_, win, _| win.remove_window());
        }
        file.put(&mut self.boards, &mut self.bases, &mut self.pdf.tabs);
    }

    fn stage_file_return(&self) -> bool {
        !self.grid.branches.is_empty()
            || (self.split.is_some()
                && (self.graph.is_some() || self.row_graph(&self.main_links[1]).is_some()))
    }

    pub(super) fn dock_file_view(
        &mut self,
        path: &str,
        source: AnyWindowHandle,
        at: Option<(usize, usize)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.guard_file_edit(cx)
            || !self.guard_file_windows(|_, p| p == path, cx)
            || !self.file_items().iter().any(|(p, _)| *p == path)
        {
            return false;
        }
        let Some(link) = self
            .files_out
            .get(path)
            .filter(|link| link.window == source)
        else {
            return false;
        };
        let Some(file) = File::get(link.view.read(cx), path) else {
            return false;
        };
        let pdf_target = link
            .view
            .read(cx)
            .pdf
            .active
            .clone()
            .filter(|t| t.path == path);
        if let Some((role, pos)) = at {
            if self.shared_file(path) {
                return false;
            }
            if self.stage_file_return() {
                return self.return_grid_file(file, (role, pos), w, cx);
            }
            let Some(site) = self.window_site(role, pos) else {
                return false;
            };
            return self.return_file_to_strip(file, site, w, cx);
        }
        if !self.sync(w, cx) {
            return false;
        }
        let selected = self.active_file_path().as_deref() == Some(path);
        self.update_returned_preview(&file, cx);
        self.finish_file_return(file, cx);
        if selected {
            if let Some(target) = pdf_target {
                self.show_pdf(target, true, w, cx);
            } else {
                self.action(Cmd::Open(path.to_owned()), w, cx);
            }
        }
        w.activate_window();
        cx.notify();
        true
    }

    pub(super) fn transfer_file(
        &mut self,
        drag: &ReturnDrag,
        source: AnyWindowHandle,
        target: AnyWindowHandle,
        screen: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if target.window_id() != w.window_handle().window_id()
            || !Arc::ptr_eq(&self.window_epoch, &drag.epoch)
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return;
        }
        let path = &drag.path;
        if !self.guard_file_edit(cx) || !self.guard_file_windows(|_, p| p == path, cx) {
            return;
        }
        let Some(link) = self
            .files_out
            .get(path)
            .filter(|l| l.window.window_id() == source.window_id())
        else {
            return;
        };
        let local = screen - w.bounds().origin;
        let Some(file) = File::get(link.view.read(cx), path) else {
            return;
        };
        if self.stage_file_return() {
            if let Some(at) = self.window_drop_at(local) {
                self.return_grid_file(file, at, w, cx);
            }
            return;
        }
        let Some(site) = self
            .pane_drop(local, false)
            .or_else(|| self.pane_drop(local, true))
        else {
            return;
        };
        self.return_file_to_strip(file, site, w, cx);
    }

    fn return_file_to_strip(
        &mut self,
        file: File,
        site: tabs::DropSite,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let path = file.path().to_owned();
        let Some(k) = self.file_items().iter().position(|(p, _)| *p == path) else {
            return false;
        };
        if !self.sync(w, cx) {
            return false;
        }
        let from_other = self
            .split
            .as_ref()
            .is_some_and(|p| p.state.file_slots.iter().any(|(p, _)| p == &path));
        self.finish_file_return(file, cx);
        if from_other != site.other {
            self.move_file_state(&path, from_other);
        }
        self.place_file(&path, k, site);
        self.action(Cmd::Open(path), w, cx);
        self.settle_groups(w, cx);
        w.activate_window();
        cx.notify();
        true
    }

    pub(super) fn file_window_view(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        self.images(false, cx);
        self.sync_figures(cx);
        self.pdf_pages(false, cx);
        self.sync_canvas_bases(false, cx);
        let mut area = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .relative()
            .overflow_hidden();
        if let Some(board) = &self.board {
            area = area.child(self.board_view(board, cx));
        } else if let Some(base) = &self.base {
            area = area.child(self.base_view(base, cx));
        } else if let Some(target) = &self.pdf.active {
            area = area.child(self.pdf_overlay(target, w.viewport_size().width < px(600.), cx));
        } else {
            area = area.child(self.status.clone());
        }
        let host = self.file_host.as_ref().unwrap();
        let desk = host.desk.clone();
        let owner = host.owner;
        let menu_desk = desk.clone();
        let pinned = desk
            .read_with(cx, |d, _| {
                d.detached_file_row(&host.path)
                    .file_pins
                    .contains(&host.path)
            })
            .unwrap_or(false);
        let pin_label = if pinned {
            "Открепить вкладку"
        } else {
            "Закрепить вкладку"
        };
        let source = w.window_handle();
        let editor = cx.entity_id();
        let pick = tab_search::WindowTab::File(editor);
        if w.is_window_active() {
            let _ = desk.read_with(cx, |d, _| d.tab_visits.detached(cx.entity_id()));
        }
        div()
            .capture_any_mouse_up(tabs::outside)
            .on_mouse_up_out(MouseButton::Left, tabs::outside)
            .size_full()
            .flex()
            .flex_col()
            .font_family(crate::fonts::ui())
            .text_sm()
            .bg(self.tab_surface())
            .text_color(self.normal_text())
            .track_focus(&self.view_focus)
            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if s.zoom.is_some() {
                    s.key(e, w, cx);
                    return;
                }
                if s.pdf_entry_key(e, w, cx) {
                    return;
                }
                if s.card_edit_key(e, w, cx) || s.base_edit_key(e, w, cx) {
                    return;
                }
                let k = &e.keystroke;
                if let Some(host) = &s.file_host
                    && let Some(chord) = hotkeys::chord(k)
                    && let Ok(Some(cmd)) = host.desk.read_with(cx, |owner, _| {
                        if !Arc::ptr_eq(&owner.window_epoch, &host.epoch) {
                            return None;
                        }
                        match hotkeys::resolve(&owner.workspace, &chord)? {
                            Cmd::Quick if owner.workspace.quick_switcher => Some(Cmd::Quick),
                            cmd @ (Cmd::CopyUri
                            | Cmd::CopyObsidianUri
                            | Cmd::CopyVaultPath
                            | Cmd::CopyNoteLink
                            | Cmd::FindTabs
                            | Cmd::Pin
                            | Cmd::RecentTabs
                            | Cmd::Close
                            | Cmd::CloseWindow) => Some(cmd),
                            _ => None,
                        }
                    })
                {
                    w.prevent_default();
                    cx.stop_propagation();
                    if !e.is_held {
                        if matches!(
                            cmd,
                            Cmd::Quick
                                | Cmd::CopyUri
                                | Cmd::CopyObsidianUri
                                | Cmd::CopyVaultPath
                                | Cmd::CopyNoteLink
                        ) {
                            host.route(cmd, cx);
                        } else {
                            s.action(cmd, w, cx);
                        }
                    }
                    return;
                }
                if s.pdf.active.is_some() {
                    s.key(e, w, cx);
                } else if k.key == "escape" && !e.is_held {
                    s.action(Cmd::Close, w, cx);
                } else if k.modifiers.shift
                    && matches!(k.key.as_str(), "1" | "!")
                    && let Some(v) = &mut s.board
                    && v.nudge_preview().is_none()
                {
                    v.fit();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_2()
                    .bg(self.panel())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .id("window-file-tab")
                            .h(px(36.))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .on_drag(
                                ReturnDrag {
                                    path: host.path.clone(),
                                    epoch: host.epoch.clone(),
                                },
                                move |drag, _, w, cx| {
                                    tabs::begin_drag(drag, desk.clone(), owner, w, cx)
                                },
                            )
                            .child(div().truncate().child(host.path.clone()))
                            .context_menu(move |menu, w, cx| {
                                let menu = popout::transfer::move_menu(
                                    menu, owner, &menu_desk, source, pick, cx,
                                );
                                Desk::detached_document_menu(
                                    menu.separator(),
                                    &menu_desk,
                                    source,
                                    editor,
                                    owner,
                                    w,
                                    cx,
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("file-pin")
                            .role(Role::Button)
                            .aria_label(pin_label)
                            .flex_none()
                            .px_2()
                            .py_1()
                            .cursor_pointer()
                            .when(pinned, |b| b.bg(self.panel_active()))
                            .child(self.glyph(Icon::PinView, 16.))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(pin_label).build(w, cx)
                            })
                            .on_click(cx.listener(|s, _, w, cx| s.action(Cmd::Pin, w, cx))),
                    )
                    .children([false, true].map(|recent| {
                        self.window_tab_button(recent)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.action(
                                    if recent {
                                        Cmd::RecentTabs
                                    } else {
                                        Cmd::FindTabs
                                    },
                                    w,
                                    cx,
                                );
                            }))
                    }))
                    .child(self.btn(187001, "Вернуть в основное окно".into(), Cmd::Popout, cx)),
            )
            .child(area)
            .when_some(self.card_overlay(cx), |d, overlay| d.child(overlay))
            .when_some(self.base_rename_overlay(cx), |d, overlay| d.child(overlay))
            .when_some(self.zoom.as_ref(), |d, path| {
                d.child(self.picture_overlay(path, cx))
            })
    }
}
