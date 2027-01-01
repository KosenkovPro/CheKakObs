use super::*;
use std::collections::BTreeMap;
mod shared;

mod registry;
pub(super) use registry::{Openings, Windows};
pub(crate) struct Link {
    pub window: AnyWindowHandle,
    pub view: Entity<Desk>,
    pub(crate) owner_group: Option<shared::Group>,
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
        let source = cx.entity_id();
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
                    let Some(origin) = s.files_out.entity(&path, source).map(|l| l.window) else {
                        return;
                    };
                    s.show_window_tabs(c, origin, w, cx);
                    return;
                }
                if matches!(c, Cmd::Pin) {
                    let Some(link) = s.files_out.entity(&path, source) else {
                        return;
                    };
                    let row = s.link_row(&path, link);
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
                        && s.files_out.entity(&path, source).is_some()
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
    fn update_from_window(&mut self, saved: &Self);
    fn get(s: &Desk, path: &str) -> Option<Self>;
    fn put(
        self,
        boards: &mut Vec<vault::BoardState>,
        bases: &mut Vec<vault::BaseState>,
        pdfs: &mut Vec<vault::PdfState>,
    );
}
impl FileState for File {
    // The child has a single active document, but its parent may now be
    // showing a different tab. Only transfer the document's own state.
    fn update_from_window(&mut self, saved: &Self) {
        if self.path() != saved.path() {
            return;
        }
        macro_rules! copy_view {
            ($old:ident, $new:ident) => {{
                let active = $old.active;
                $old.clone_from($new);
                $old.active = active;
            }};
        }
        match (self, saved) {
            (Self::Board(old), Self::Board(new)) => copy_view!(old, new),
            (Self::Base(old), Self::Base(new)) => copy_view!(old, new),
            (Self::Pdf(old), Self::Pdf(new)) => copy_view!(old, new),
            _ => {}
        }
    }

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
                .map_err(|_| {
                    self.appearance
                        .language
                        .text(
                            "Окно видео закрывается. Повторите переход",
                            "Video window is closing. Try again",
                        )
                        .to_owned()
                })?;
            self.visit_document(path);
            cx.notify();
            return Ok(());
        }
        if self.picker.is_some() || self.rename.is_some() || self.deleting.is_some() {
            return Err(self
                .appearance
                .language
                .text(
                    "Завершите действие в главном окне",
                    "Finish the action in the main window",
                )
                .into());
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
        self.check_open_file(path)?;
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
                return Err(self
                    .appearance
                    .language
                    .text("Модуль «Холст» выключен", "Canvas is disabled")
                    .into());
            }
        } else if self.v.is_base(path) {
            if !self.workspace.bases {
                return Err(self
                    .appearance
                    .language
                    .text("Модуль Bases выключен", "Bases is disabled")
                    .into());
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
                None => {
                    return Err(self
                        .appearance
                        .language
                        .text(
                            "Файл больше не доступен. Обновите поиск",
                            "File no longer available. Refresh search",
                        )
                        .into());
                }
            }
        }
        if let Some(link) = self.files_out.get(path) {
            link.window
                .update(cx, |_, w, _| w.activate_window())
                .map_err(|_| {
                    self.appearance
                        .language
                        .text(
                            "Окно файла закрывается. Повторите переход",
                            "File window is closing. Try again",
                        )
                        .to_owned()
                })?;
            self.visit_document(path);
            cx.notify();
            return Ok(());
        }
        if self.picker.is_some() || self.rename.is_some() || self.deleting.is_some() {
            return Err(self
                .appearance
                .language
                .text(
                    "Завершите действие в главном окне",
                    "Finish the action in the main window",
                )
                .into());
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
        for (path, link) in self.files_out.iter() {
            if affected(self, path) && !link.view.update(cx, |child, cx| child.guard_file_edit(cx))
            {
                let _ = link.window.update(cx, |_, win, _| win.activate_window());
                self.status = self
                    .appearance
                    .language
                    .text(
                        &format!("Завершите редактирование «{path}» в отдельном окне"),
                        &format!("Finish editing “{path}” in its window"),
                    )
                    .to_owned();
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
            for link in self.files_out.drain_path(&old) {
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
                self.files_out.insert(next.clone(), link);
            }
        }
    }

    pub(super) fn clear_file_windows(&mut self, cx: &mut Context<Self>) {
        self.clear_media_windows(cx);
        self.clear_graph_windows(cx);
        self.file_openings.clear();
        for link in self.files_out.drain() {
            let h = link.window;
            drop(link);
            let _ = h.update(cx, |_, w, _| w.remove_window());
        }
    }
    pub(super) fn close_linked_file(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.active_file_path() {
            let group = Arc::downgrade(&self.main_links[0].group);
            if let Some(id) = self
                .files_out
                .for_group(&path, Some(&group))
                .map(|l| l.view.entity_id())
                && let Some(link) = self.files_out.take(&path, id)
            {
                let h = link.window;
                drop(link);
                let _ = h.update(cx, |_, w, _| w.remove_window());
            }
            self.file_openings.cancel_group(&path, &group);
        }
    }

    pub(super) fn dismiss_file_window(&mut self, path: &str, cx: &mut Context<Self>) {
        self.file_openings.remove(path);
        for link in self.files_out.drain_path(path) {
            let h = link.window;
            drop(link);
            let _ = h.update(cx, |_, w, _| w.remove_window());
        }
    }
    pub(super) fn capture_file_windows(&self, result: &mut vault::Layout, cx: &mut App) {
        for (path, link) in self.files_out.iter() {
            if link.owner_group.is_none() && !self.file_items().iter().any(|(p, _)| *p == path) {
                continue;
            }
            if let Some(pos) = link
                .window
                .update(cx, |_, w, cx| placement::capture(w, cx))
                .ok()
                .flatten()
            {
                let group_slot = link
                    .owner_group
                    .as_ref()
                    .and_then(|g| self.file_group_slot(g));
                if link.owner_group.is_some() {
                    let Some(slot) = group_slot else { continue };
                    let present = match slot {
                        0 => self.file_in_slot(path, 0),
                        1 => result
                            .split
                            .as_ref()
                            .is_some_and(|p| p.file_slots.iter().any(|(k, _)| k == path)),
                        i => result
                            .grid
                            .as_ref()
                            .and_then(|g| g.branches.get(i - 2))
                            .is_some_and(|(_, p)| p.file_slots.iter().any(|(k, _)| k == path)),
                    };
                    if !present {
                        continue;
                    }
                    if result.file_windows.contains_key(path) {
                        result
                            .extra_file_windows
                            .entry(path.clone())
                            .or_default()
                            .push((slot, pos));
                    } else {
                        result.canvas_window_groups.insert(path.clone(), slot);
                        result.file_windows.insert(path.clone(), pos);
                    }
                } else {
                    result.file_windows.insert(path.clone(), pos);
                }
                if let Some(file) = File::get(link.view.read(cx), path) {
                    if let Some(slot) = group_slot {
                        if slot == 0 {
                            result.file_slots = self.group_file_slots(false);
                        }
                        let peer = match slot {
                            0 => None,
                            1 => result.split.as_mut(),
                            i => result
                                .grid
                                .as_mut()
                                .and_then(|g| g.branches.get_mut(i - 2))
                                .map(|(_, p)| p),
                        };
                        if let Some(state) =
                            peer.and_then(|p| p.shared.iter_mut().find(|f| f.path() == path))
                        {
                            state.update_from_window(&file);
                            continue;
                        }
                        file.put(&mut result.boards, &mut result.bases, &mut result.pdfs);
                        continue;
                    }
                    if let Some(owner) = self.grid_file_owner(path)
                        && owner >= 2
                        && let Some(view) = result
                            .grid
                            .as_mut()
                            .and_then(|grid| grid.branches.get_mut(owner - 2))
                            .and_then(|(_, s)| s.shared.iter_mut().find(|f| f.path() == path))
                    {
                        view.update_from_window(&file);
                    }
                    file.put(&mut result.boards, &mut result.bases, &mut result.pdfs);
                }
            }
        }
    }
    fn detachable_file(&self, path: &str, group: Option<&shared::Group>) -> Option<File> {
        if let Some(group) = group {
            return self.group_file_state(path, group);
        }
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
        self.detach_document(path, saved, base_view, None, false, None, w, cx);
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
        if self
            .detachable_file(&path, self.file_origin(&path, None).as_ref())
            .is_none()
        {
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
        self.detach_document(path, None, None, Some(Box::new(view)), false, None, w, cx);
    }

    pub(super) fn restore_file_window(
        &mut self,
        path: String,
        saved: &vault::Placement,
        slot: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group = slot
            .and_then(|i| self.file_row_at(i))
            .map(|row| Arc::downgrade(&row.group));
        if slot.is_some() && group.is_none() {
            return;
        }
        self.detach_document(path, Some(saved), None, None, true, group, w, cx);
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
        requested: Option<shared::Group>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_removing_file(&path, cx) {
            return;
        }
        if !self.guard_file_edit(cx) {
            return;
        }
        let multiple = self.shared_file(&path)
            || (self.grid.file(&path).is_some() && self.grid_file_owner(&path).is_none());
        let owner_group = if self.supports_group_window(&path) && (multiple || requested.is_some())
        {
            let Some(group) = self.file_origin(&path, requested) else {
                self.status = self
                    .appearance
                    .language
                    .text("Группа документа изменилась", "Document group changed")
                    .into();
                cx.notify();
                return;
            };
            Some(group)
        } else {
            None
        };
        if multiple && owner_group.is_none() {
            self.status = self
                .appearance
                .language
                .text(
                    "Перед выносом в окно закройте второй вид этого вложения",
                    "Close the second view of this attachment before detaching it",
                )
                .into();
            cx.notify();
            return;
        }
        if let Some(link) = self.files_out.for_group(&path, owner_group.as_ref()) {
            if !restoring {
                let _ = link.window.update(cx, |_, win, _| win.activate_window());
            }
            return;
        }
        if self.file_openings.pending(&path, owner_group.as_ref()) {
            return;
        }
        if self.detachable_file(&path, owner_group.as_ref()).is_none() {
            self.status = self
                .appearance
                .language
                .text(
                    &format!("Вкладка «{path}» больше недоступна"),
                    &format!("Tab “{path}” is no longer available"),
                )
                .to_owned();
            cx.notify();
            return;
        }
        let Some((display_id, bounds)) = placement::restore(
            saved,
            crate::placement::parent_display(w, cx),
            [740., 600.],
            cx,
        ) else {
            self.status = self
                .appearance
                .language
                .text("Второй экран недоступен", "Second display unavailable")
                .into();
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
        self.file_openings
            .entry(path.clone())
            .or_default()
            .push((owner_group.clone(), request.clone()));
        let lease = std::rc::Rc::downgrade(&self.window_openings);
        let cli_focus = self.cli_focus.clone();
        let pending = cx.open_window(options, move |win, cx| {
            let view = cx.new(|cx| {
                cli_focus.track(win, cx);
                let mut s = Desk::build(vault, appearance, workspace, String::new(), win, cx);
                s.file_host = Some(host);
                s.status = s
                    .appearance
                    .language
                    .text("Открытие файла…", "Opening file…")
                    .into();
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
                    || !s.file_openings.complete(&path, &request)
                {
                    if let Ok(handle) = result {
                        let _ = handle.update(cx, |_, w, _| w.remove_window());
                    }
                    return;
                }
                let Ok(handle) = result else {
                    s.status = s
                        .appearance
                        .language
                        .text(
                            "Не удалось открыть окно файла",
                            "Could not open the file window",
                        )
                        .into();
                    cx.notify();
                    return;
                };
                if s.active_file_path().as_deref() == Some(path.as_str()) && !s.guard_file_edit(cx)
                {
                    let _ = handle.update(cx, |_, w, _| w.remove_window());
                    return;
                }
                let Some(file) = s.detachable_file(&path, owner_group.as_ref()).filter(|_| {
                    s.files_out.for_group(&path, owner_group.as_ref()).is_none()
                        && s.move_progress.is_none()
                }) else {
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
                        let pdf = matches!(&file, File::Pdf(_));
                        file.put(&mut child.boards, &mut child.bases, &mut child.pdf.tabs);
                        if let Some(board) = canvas {
                            child.show_prepared_board(path.clone(), Some(*board), win, cx);
                        } else if let Some(name) = base_view {
                            child.open_base_selection(path.clone(), None, Some(name), win, cx);
                        } else if let Some(target) = request.take() {
                            child.show_pdf(target, false, win, cx);
                        } else if pdf {
                            child.select_pdf(path.clone(), win, cx);
                        } else {
                            child.action(Cmd::Open(path.clone()), win, cx);
                        }
                        let active = child.active_file_path().as_deref() == Some(path.as_str());
                        if active && child.board.as_ref().is_some_and(|v| v.path == path) {
                            s.hand_off_canvas_history(&path, child, owner_group.as_ref(), cx);
                        }
                        active
                    });
                    if !active {
                        win.remove_window();
                    }
                    active
                });
                if !matches!(opened, Ok(true)) {
                    s.status = s
                        .appearance
                        .language
                        .text(
                            &format!("Не удалось открыть «{path}» в отдельном окне"),
                            &format!("Could not open “{path}” in a separate window"),
                        )
                        .to_owned();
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
                                let Some(link) = s.files_out.take(&key, linked_view) else {
                                    return;
                                };
                                if let Some(file) = File::get(link.view.read(cx), &key)
                                    && (link.owner_group.is_some()
                                        || s.file_items().iter().any(|(p, _)| *p == key))
                                {
                                    if let Some(group) = &link.owner_group
                                        && s.file_group_slot(group)
                                            .is_none_or(|slot| !s.file_in_slot(&key, slot))
                                    {
                                        cx.notify();
                                        return;
                                    }
                                    let selected = s.active_file_path().as_ref() == Some(&key)
                                        && link.owner_group.as_ref().is_none_or(|g| {
                                            s.file_group_slot(g).is_none_or(|i| i == 0)
                                        });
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
                                            child.hand_off_canvas_history(
                                                &key,
                                                s,
                                                link.owner_group.as_ref(),
                                                cx,
                                            );
                                        });
                                    }
                                    if let Some(group) = &link.owner_group
                                        && s.restore_file_peer(&file, group, cx)
                                    {
                                        cx.notify();
                                        return;
                                    }
                                    if link.owner_group.is_none() {
                                        s.update_returned_preview(&file, cx);
                                    }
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
                        owner_group,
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
            view.update_from_window(file);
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

    pub(super) fn finish_file_return(
        &mut self,
        file: File,
        source: AnyWindowHandle,
        moving_group: bool,
        cx: &mut Context<Self>,
    ) {
        // Park the parent placeholder before adopting the child history.
        // Otherwise leave_board would replace the returned steps with an empty stack.
        let mut returned_to_peer = false;
        let Some(link) = self.files_out.window(file.path(), source) else {
            return;
        };
        let id = link.view.entity_id();
        if self.active_file_path().as_deref() == Some(file.path())
            && link
                .owner_group
                .as_ref()
                .is_none_or(|group| self.file_group_slot(group) == Some(0))
        {
            self.leave_board();
            self.leave_base();
        }
        if let Some(link) = self.files_out.take(file.path(), id) {
            if let Some(group) = &link.owner_group
                && self
                    .file_group_slot(group)
                    .is_none_or(|slot| !self.file_in_slot(file.path(), slot))
            {
                returned_to_peer = true;
            } else {
                if matches!(&file, File::Board(_)) {
                    link.view.update(cx, |child, cx| {
                        child.hand_off_canvas_history(
                            file.path(),
                            self,
                            link.owner_group.as_ref(),
                            cx,
                        );
                    });
                }
                // Grid transfer has staged the destination as primary. Its new
                // state must come from the child, not from the source snapshot.
                if !moving_group && let Some(group) = &link.owner_group {
                    returned_to_peer = self.restore_file_peer(&file, group, cx);
                }
            }
            let source = link.window;
            drop(link);
            let _ = source.update(cx, |_, win, _| win.remove_window());
        }
        if !returned_to_peer {
            file.put(&mut self.boards, &mut self.bases, &mut self.pdf.tabs);
        }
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
        if !self.guard_file_edit(cx) || !self.guard_file_windows(|_, p| p == path, cx) {
            return false;
        }
        let Some(link) = self.files_out.window(path, source) else {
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
        let owner = link
            .owner_group
            .as_ref()
            .and_then(|g| self.file_group_slot(g));
        // A branch can own a parked view even when no main pane stores
        // this file. Validate that exact strip, not another view of the path.
        if let Some(slot) = owner {
            if !self.file_in_slot(path, slot) {
                return false;
            }
        } else if link.owner_group.is_some() || !self.file_items().iter().any(|(p, _)| *p == path) {
            return false;
        }
        if let Some((role, pos)) = at
            && let Some(slot) = owner
        {
            let origin = self.parked_role(slot);
            if role != origin {
                return self.move_parked_file((file, source), origin, (role, pos), w, cx);
            }
            if !self.sync(w, cx) || !self.reorder_parked_file(role, path, pos, cx) {
                return false;
            }
        } else if let Some((role, pos)) = at {
            if self.shared_file(path) {
                return false;
            }
            if self.stage_file_return() {
                return self.return_grid_file((file, source), (role, pos), w, cx);
            }
            let Some(site) = self.window_site(role, pos) else {
                return false;
            };
            return self.return_file_to_strip(file, source, site, w, cx);
        }
        if at.is_none() && !self.sync(w, cx) {
            return false;
        }
        let selected = self.active_file_path().as_deref() == Some(path) && owner.unwrap_or(0) == 0;
        if self
            .files_out
            .window(path, source)
            .is_none_or(|link| link.owner_group.is_none())
        {
            self.update_returned_preview(&file, cx);
        }
        self.finish_file_return(file, source, false, cx);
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
        let Some(link) = self.files_out.window(path, source) else {
            return;
        };
        let local = screen - w.bounds().origin;
        if link.owner_group.is_some() {
            if let Some(at) = self.window_drop_at(local) {
                self.dock_file_view(path, source, Some(at), w, cx);
            }
            return;
        }
        let Some(file) = File::get(link.view.read(cx), path) else {
            return;
        };
        if self.stage_file_return() {
            if let Some(at) = self.window_drop_at(local) {
                self.return_grid_file((file, source), at, w, cx);
            }
            return;
        }
        let Some(site) = self
            .pane_drop(local, false)
            .or_else(|| self.pane_drop(local, true))
        else {
            return;
        };
        self.return_file_to_strip(file, source, site, w, cx);
    }

    fn return_file_to_strip(
        &mut self,
        file: File,
        source: AnyWindowHandle,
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
        self.finish_file_return(file, source, false, cx);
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
        let child_id = cx.entity_id();
        let pinned = desk
            .read_with(cx, |d, _| {
                d.files_out
                    .entity(&host.path, child_id)
                    .is_some_and(|link| d.link_row(&host.path, link).file_pins.contains(&host.path))
            })
            .unwrap_or(false);
        let pin_label = if pinned {
            self.appearance
                .language
                .text("Открепить вкладку", "Unpin tab")
        } else {
            self.appearance
                .language
                .text("Закрепить вкладку", "Pin tab")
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
            .map(crate::fonts::ui_style)
            .text_sm()
            .bg(self.tab_surface())
            .text_color(self.normal_text())
            .track_focus(&self.view_focus)
            .on_key_up(cx.listener(Self::canvas_space_up))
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
                        match hotkeys::resolve_window(&owner.workspace, &owner.layouts, &chord)? {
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
                    .child(
                        self.btn(
                            187001,
                            self.appearance
                                .language
                                .text("Вернуть в основное окно", "Return to main window")
                                .into(),
                            Cmd::Popout,
                            cx,
                        ),
                    ),
            )
            .child(area)
            .when_some(self.card_overlay(cx), |d, overlay| d.child(overlay))
            .when_some(self.base_rename_overlay(cx), |d, overlay| d.child(overlay))
            .when_some(self.zoom.as_ref(), |d, path| {
                d.child(self.picture_overlay(path, cx))
            })
    }
}
