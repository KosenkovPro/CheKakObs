use super::*;
use std::collections::BTreeMap;

pub(super) type Windows = BTreeMap<String, Link>;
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
    pub fn route(&self, c: Cmd, cx: &mut Context<Desk>) {
        let owner = self.owner;
        let desk = self.desk.clone();
        let epoch = self.epoch.clone();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, w, cx| {
                desk.update(cx, |s, cx| {
                    if Arc::ptr_eq(&s.window_epoch, &epoch) {
                        s.action(c, w, cx);
                        w.activate_window();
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
    pub(super) fn active_file_path(&self) -> Option<String> {
        self.file_items()
            .into_iter()
            .find(|(_, a)| *a)
            .map(|(p, _)| p.to_owned())
    }
    pub(super) fn clear_file_windows(&mut self, cx: &mut Context<Self>) {
        for (_, link) in std::mem::take(&mut self.files_out) {
            let h = link.window;
            drop(link);
            let _ = h.update(cx, |_, w, _| w.remove_window());
        }
    }
    pub(super) fn close_linked_file(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.active_file_path()
            && let Some(link) = self.files_out.remove(&path)
        {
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
    pub(super) fn detach_file(
        &mut self,
        path: String,
        saved: Option<&vault::Placement>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shared_file(&path)
            || (self.grid.file(&path).is_some() && self.grid_file_owner(&path).is_none())
        {
            self.status = "Перед выносом в окно закройте второй вид этого вложения".into();
            cx.notify();
            return;
        }
        if let Some(link) = self.files_out.get(&path) {
            let _ = link.window.update(cx, |_, win, _| win.activate_window());
            return;
        }
        let Some(file) = self
            .grid
            .file(&path)
            .cloned()
            .or_else(|| File::get(self, &path))
        else {
            return;
        };
        let Some((display_id, bounds)) =
            placement::restore(saved, w.display(cx).map(|d| d.id()), [740., 600.], cx)
        else {
            self.status = "Второй экран недоступен".into();
            return;
        };
        let options = WindowOptions {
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
        let pending = cx.open_window(options, move |win, cx| {
            let view = cx.new(|cx| {
                let mut s = Desk::build(vault, appearance, workspace, String::new(), win, cx);
                file.put(&mut s.boards, &mut s.bases, &mut s.pdf.tabs);
                let path = host.path.clone();
                s.file_host = Some(host);
                s.action(Cmd::Open(path), win, cx);
                s
            });
            out.replace(Some(view.clone()));
            cx.new(|cx| Root::new(view, win, cx))
        });
        cx.spawn(async move |desk, cx| {
            let result = pending.await;
            let _ = desk.update(cx, |s, cx| {
                let Ok(handle) = result else {
                    s.status = "Не удалось открыть окно файла".into();
                    cx.notify();
                    return;
                };
                if !Arc::ptr_eq(&s.window_epoch, &epoch)
                    || s.files_out.contains_key(&path)
                    || !s.file_items().iter().any(|(p, _)| *p == path)
                {
                    let _ = handle.update(cx, |_, w, _| w.remove_window());
                    return;
                }
                let window: AnyWindowHandle = handle.into();
                let view = slot.take().unwrap();
                let weak = cx.weak_entity();
                let key = path.clone();
                let closed = cx.on_window_closed(move |cx, id| {
                    if id != window.window_id() {
                        return;
                    }
                    // The owner can be on GPUI's update stack during a layout
                    // change or a nested close. Re-enter it only after dispatch.
                    let weak = weak.clone();
                    let key = key.clone();
                    cx.defer(move |cx| {
                        let _ = owner.update(cx, |_, w, cx| {
                            weak.update(cx, |s, cx| {
                                if s.files_out
                                    .get(&key)
                                    .is_none_or(|link| link.window.window_id() != id)
                                {
                                    return;
                                }
                                let Some(link) = s.files_out.remove(&key) else {
                                    return;
                                };
                                if let Some(file) = File::get(link.view.read(cx), &key)
                                    && s.file_items().iter().any(|(p, _)| *p == key)
                                {
                                    let selected = s.active_file_path().as_ref() == Some(&key);
                                    if selected {
                                        s.leave_board();
                                        s.leave_base();
                                    }
                                    s.update_returned_preview(&file, cx);
                                    file.put(&mut s.boards, &mut s.bases, &mut s.pdf.tabs);
                                    if selected {
                                        s.action(Cmd::Open(key.clone()), w, cx);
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
            let view = self.preview_file(path, Some(file), cx);
            target.pane_mut(self).unwrap().file = Some(view);
        }
    }

    pub(super) fn finish_file_return(&mut self, file: File, cx: &mut Context<Self>) {
        // Unsubscribe first to prevent the normal close handler from reopening the old slot.
        if let Some(link) = self.files_out.remove(file.path()) {
            let source = link.window;
            drop(link);
            let _ = source.update(cx, |_, win, _| win.remove_window());
        }
        if self.active_file_path().as_deref() == Some(file.path()) {
            self.leave_board();
            self.leave_base();
        }
        file.put(&mut self.boards, &mut self.bases, &mut self.pdf.tabs);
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
        if !self.grid.branches.is_empty() {
            self.return_grid_file(file, local, w, cx);
            return;
        }
        let Some(site) = self
            .pane_drop(local, false)
            .or_else(|| self.pane_drop(local, true))
        else {
            return;
        };
        let Some(k) = self.file_items().iter().position(|(p, _)| *p == path) else {
            return;
        };
        if !self.sync(w, cx) {
            return;
        }
        self.finish_file_return(file, cx);
        self.place_file(path, k, site);
        self.action(Cmd::Open(path.clone()), w, cx);
        self.settle_groups(w, cx);
        w.activate_window();
        cx.notify();
    }

    pub(super) fn file_window_view(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        self.images(false, cx);
        self.pdf_pages(false, cx);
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
        div()
            .capture_any_mouse_up(tabs::outside)
            .on_mouse_up_out(MouseButton::Left, tabs::outside)
            .size_full()
            .flex()
            .flex_col()
            .font_family("Segoe UI")
            .text_sm()
            .bg(rgb(if self.appearance.light {
                0xffffff
            } else {
                0x1e1e20
            }))
            .text_color(rgb(if self.appearance.light {
                0x272433
            } else {
                0xeeeaf9
            }))
            .track_focus(&self.view_focus)
            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if s.card_edit_key(e, w, cx) || s.base_edit_key(e, w, cx) {
                    return;
                }
                let k = &e.keystroke;
                if s.pdf.active.is_some() {
                    s.key(e, w, cx);
                } else if k.key == "escape" || (k.key == "w" && k.modifiers.control) {
                    w.remove_window();
                } else if k.modifiers.shift
                    && matches!(k.key.as_str(), "1" | "!")
                    && let Some(v) = &mut s.board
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
                            .child(div().truncate().child(host.path.clone())),
                    )
                    .child(self.btn(187001, "Вернуть в основное окно".into(), Cmd::Popout, cx)),
            )
            .child(area)
            .when_some(self.card_overlay(cx), |d, overlay| d.child(overlay))
            .when_some(self.base_rename_overlay(cx), |d, overlay| d.child(overlay))
    }
}
