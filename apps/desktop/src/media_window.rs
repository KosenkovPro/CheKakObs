use super::*;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use vault::{LocalMedia, MediaWindowState};

#[derive(Default)]
pub(super) struct Viewport {
    dimensions: std::cell::Cell<Option<[u32; 2]>>,
    pub(super) scale: std::cell::Cell<Option<f32>>,
    pub(super) scroll: ScrollHandle,
}
impl Viewport {
    pub(super) fn set_size(&self, size: [u32; 2]) {
        self.dimensions.set(Some(size));
    }
    fn fit(&self) -> Option<f32> {
        let [width, height] = self.dimensions.get()?;
        let size = self.scroll.bounds().size;
        let fit =
            (f32::from(size.width) / width as f32).min(f32::from(size.height) / height as f32);
        (fit > 0.).then_some(fit)
    }
    pub(super) fn key(&self, key: &str) {
        let Some(fit) = self.fit() else { return };
        match key {
            "+" | "=" => self.zoom(2, fit),
            "-" => self.zoom(-2, fit),
            "1" => self.zoom(1, fit),
            "0" => self.zoom(0, fit),
            "left" | "right" | "down" | "up" => {
                let mut pos = self.scroll.offset();
                match key {
                    "left" => pos.x += px(60.),
                    "right" => pos.x -= px(60.),
                    "up" => pos.y += px(60.),
                    _ => pos.y -= px(60.),
                }
                self.pan(pos);
            }
            _ => {}
        }
    }
    fn pan(&self, pos: Point<Pixels>) {
        let max = self.scroll.max_offset();
        self.scroll.set_offset(point(
            pos.x.clamp(-max.x, px(0.)),
            pos.y.clamp(-max.y, px(0.)),
        ));
    }
    fn zoom(&self, step: i32, fit: f32) {
        let old = self.scale.get().unwrap_or(fit);
        self.scale.set(match step {
            0 => None,
            1 => Some(1.),
            _ => Some(
                (self.scale.get().unwrap_or(fit) * if step > 0 { 1.25 } else { 0.8 })
                    .clamp(0.01, 8.),
            ),
        });
        let scroll = &self.scroll;
        if let Some(scale) = self.scale.get() {
            if let Some([width, height]) = self.dimensions.get() {
                let center = |span: Pixels, offset: Pixels, n: u32| {
                    let span = f32::from(span);
                    let old_size = n as f32 * old;
                    let fraction = if old_size <= span {
                        0.5
                    } else {
                        (span * 0.5 - f32::from(offset)) / old_size
                    };
                    let size = n as f32 * scale;
                    px((span * 0.5 - size * fraction).clamp((span - size).min(0.), 0.))
                };
                let bounds = scroll.bounds().size;
                let offset = scroll.offset();
                scroll.set_offset(point(
                    center(bounds.width, offset.x, width),
                    center(bounds.height, offset.y, height),
                ));
            }
        } else {
            scroll.set_offset(point(px(0.), px(0.)));
        }
    }

    pub(super) fn copy_from(&self, source: &Self) {
        self.scale.set(source.scale.get());
        self.dimensions.set(source.dimensions.get());
        self.scroll.set_offset(source.scroll.offset());
    }
    fn restore(saved: Option<&MediaWindowState>) -> Rc<Self> {
        let view = Rc::new(Self::default());
        if let Some(state) = saved
            && let Some(scale) = state.zoom_milli
        {
            view.scale.set(Some(f32::from(scale) / 1000.));
            let [x, y] = state.scroll.map(|n| px(-(n as f32)));
            view.scroll.set_offset(point(x, y));
        }
        view
    }
    fn capture(&self, window: vault::Placement) -> MediaWindowState {
        let zoom_milli = self
            .scale
            .get()
            .map(|z| (z * 1000.).round().clamp(10., 8000.) as u16);
        let scroll = if zoom_milli.is_some() {
            let pos = self.scroll.offset();
            [pos.x, pos.y].map(|p| (-f32::from(p)).round().max(0.) as u32)
        } else {
            [0, 0]
        };
        MediaWindowState {
            window,
            zoom_milli,
            scroll,
        }
    }
}

type PathToken = Rc<RefCell<String>>;
pub(super) type Windows = BTreeMap<String, Slot>;
pub(super) struct NoteOrigin {
    pub window: AnyWindowHandle,
    pub editor: EntityId,
    pub popout: WeakEntity<popout::Popout>,
}
impl NoteOrigin {
    fn current(&self, d: &Desk, cx: &App) -> bool {
        d.window_tab(self.window).is_some_and(|t| {
            t.e.entity_id() == self.editor && !t.opening && !t.e.read(cx).is_composing()
        }) && !d
            .window_blanks
            .get(&self.window.window_id())
            .is_some_and(|b| b.contains(&true))
            && !d.window_slides.contains_key(&self.window.window_id())
            && self.popout.upgrade().is_some()
    }
}
struct Transfer {
    viewport: std::rc::Weak<Viewport>,
    note: Option<NoteOrigin>,
}
pub(super) struct Slot {
    origin: Option<NoteOrigin>,
    viewport: Rc<Viewport>,
    path: PathToken,
    pub(super) window: Option<AnyWindowHandle>,
    pub(super) id: Rc<std::cell::Cell<Option<EntityId>>>,
}
struct Viewer {
    path: PathToken,
    kind: LocalMedia,
    owner: AnyWindowHandle,
    desk: WeakEntity<Desk>,
    focus: FocusHandle,
    viewport: Rc<Viewport>,
    drag: Option<(Point<Pixels>, Point<Pixels>)>,
    error: Option<String>,
}
impl Desk {
    pub(super) fn open_tree_window(
        &mut self,
        path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.v.contains_note(&path) {
            return self.open_in_window(path, w, cx);
        }
        match self.v.local_media(&path) {
            Some(kind @ (LocalMedia::Picture | LocalMedia::Audio)) => {
                self.open_media_window(path, kind, None, w, cx)
            }
            Some(LocalMedia::Video) => self.video_in_window(path, w, cx),
            _ => {
                if let Err(message) = self.open_quick_file(&path, true, w, cx) {
                    self.status = message;
                    cx.notify()
                }
            }
        }
    }
    pub(super) fn clear_media_windows(&mut self, cx: &mut Context<Self>) {
        for slot in std::mem::take(&mut self.media_out).into_values() {
            if let Some(h) = slot.window {
                self.pictures.window_zoom.remove(&h.window_id());
                let _ = h.update(cx, |_, w, _| w.remove_window());
            }
        }
    }
    pub(super) fn relocate_media_windows(
        &mut self,
        moves: &[(String, String)],
        cx: &mut Context<Self>,
    ) {
        for (old, slot) in std::mem::take(&mut self.media_out) {
            let path = moves
                .iter()
                .find_map(|(from, to)| vault::relocated(&old, from, to))
                .unwrap_or_else(|| old.clone());
            if path != old {
                *slot.path.borrow_mut() = path.clone();
                if let Some(h) = slot.window {
                    if let Some(key) = self.pictures.window_zoom.get_mut(&h.window_id()) {
                        *key = path.clone();
                    }
                    let _ = h.update(cx, |_, w, _| {
                        w.set_window_title(&format!("{path} — CheKakObs"))
                    });
                }
            }
            self.media_out.insert(path, slot);
        }
    }
    pub(super) fn capture_media_windows(&self, cx: &mut App) -> BTreeMap<String, MediaWindowState> {
        self.media_out
            .iter()
            .filter_map(|(path, slot)| {
                if !matches!(
                    self.v.local_media(path),
                    Some(LocalMedia::Picture | LocalMedia::Audio)
                ) {
                    return None;
                }
                let window = slot
                    .window?
                    .update(cx, |_, w, cx| placement::capture(w, cx))
                    .ok()
                    .flatten()?;
                Some((path.clone(), slot.viewport.capture(window)))
            })
            .collect()
    }
    pub(super) fn open_media_window(
        &mut self,
        path: String,
        kind: LocalMedia,
        saved: Option<&MediaWindowState>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_media_window(path, kind, saved, None, w, cx)
    }

    pub(super) fn detach_picture(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(path) = self.zoom.clone() else {
            return false;
        };
        if self.v.local_media(&path) != Some(LocalMedia::Picture)
            || self.media_out.contains_key(&path)
            || self.window_move_pending()
        {
            return false;
        }
        let origin = Transfer {
            viewport: Rc::downgrade(&self.pictures.viewport),
            note: None,
        };
        self.start_media_window(path.clone(), LocalMedia::Picture, None, Some(origin), w, cx);
        self.media_out.contains_key(&path)
    }

    pub(super) fn detach_from_note(
        &mut self,
        path: &str,
        view: &Rc<Viewport>,
        note: NoteOrigin,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.v.local_media(path) != Some(LocalMedia::Picture)
            || self.media_out.contains_key(path)
            || self.window_move_pending()
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || !note.current(self, cx)
        {
            return false;
        }
        let transfer = Transfer {
            viewport: Rc::downgrade(view),
            note: Some(note),
        };
        self.start_media_window(
            path.to_owned(),
            LocalMedia::Picture,
            None,
            Some(transfer),
            w,
            cx,
        );
        self.media_out.contains_key(path)
    }

    fn return_to_note(
        &mut self,
        path: &str,
        source: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.v.local_media(path) != Some(LocalMedia::Picture)
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || self.window_move_pending()
        {
            return false;
        }
        let Some(slot) = self
            .media_out
            .get(path)
            .filter(|s| s.window == Some(source))
        else {
            return false;
        };
        let Some(note) = slot.origin.as_ref().filter(|n| n.current(self, cx)) else {
            return false;
        };
        if self
            .hover
            .as_ref()
            .is_some_and(|p| p.in_window(Some(note.window)))
        {
            return false;
        }
        let returned = note
            .window
            .update(cx, |_, w, cx| {
                note.popout
                    .update(cx, |p, cx| {
                        p.receive_picture(note.editor, path.to_owned(), &slot.viewport, w, cx)
                    })
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        if returned {
            self.pictures
                .window_zoom
                .insert(note.window.window_id(), path.to_owned());
            self.finish_media_transfer(path, source, cx);
        }
        returned
    }

    pub(super) fn dock_media(
        &mut self,
        path: &str,
        source: AnyWindowHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(slot) = self
            .media_out
            .get(path)
            .filter(|s| s.window == Some(source))
        else {
            return false;
        };
        match self.v.local_media(path) {
            Some(LocalMedia::Picture)
                if self.zoom.is_none()
                    && !self.web_obscured()
                    && !self.mcp_dialog_open()
                    && !self.jump_busy(cx) =>
            {
                let view = slot.viewport.clone();
                self.show_picture(Some(path.to_owned()), w, cx);
                self.pictures.viewport.copy_from(&view);
            }
            Some(LocalMedia::Audio) => {}
            _ => return false,
        }
        self.finish_media_transfer(path, source, cx);
        w.activate_window();
        true
    }

    fn finish_media_transfer(
        &mut self,
        path: &str,
        source: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        self.media_out.remove(path);
        self.pictures.window_zoom.remove(&source.window_id());
        cx.defer(move |cx| {
            let _ = source.update(cx, |_, win, _| win.remove_window());
        });
        cx.notify();
    }

    fn start_media_window(
        &mut self,
        path: String,
        kind: LocalMedia,
        saved: Option<&MediaWindowState>,
        origin: Option<Transfer>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(slot) = self.media_out.get(&path) {
            if let Some(h) = slot.window {
                if h.update(cx, |_, win, _| win.activate_window()).is_ok() && saved.is_none() {
                    self.visit_document(&path);
                    cx.notify();
                }
            }
            return;
        }
        let size = if kind == LocalMedia::Audio {
            [720., 230.]
        } else {
            [900., 660.]
        };
        let Some((display_id, bounds)) = placement::restore(
            saved.map(|s| &s.window),
            w.display(cx).map(|d| d.id()),
            size,
            cx,
        ) else {
            self.status = "Второй экран недоступен".into();
            cx.notify();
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
        let desk = cx.weak_entity();
        let token = Rc::new(RefCell::new(path.clone()));
        let id = Rc::new(std::cell::Cell::new(None));
        let remember = saved.is_none();
        let viewport = Viewport::restore(saved);
        self.media_out.insert(
            path,
            Slot {
                origin: None,
                viewport: viewport.clone(),
                path: token.clone(),
                window: None,
                id: id.clone(),
            },
        );
        let key = token.clone();
        let lease = Rc::downgrade(&self.window_openings);
        let pending = cx.open_window(options, move |w, cx| {
            let h = w.window_handle();
            let view = cx.new(|cx| {
                if let Some(parent) = desk.upgrade() {
                    cx.observe(&parent, |_, _, cx| cx.notify()).detach();
                    cx.observe_release(&parent, move |_, _, cx| {
                        cx.defer(move |cx| {
                            let _ = h.update(cx, |_, win, _| win.remove_window());
                        });
                    })
                    .detach();
                }
                cx.on_release(move |v: &mut Viewer, cx| {
                    let token = v.path.clone();
                    let weak = v.desk.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |s, cx| {
                            let path = token.borrow();
                            if s.media_out
                                .get(&*path)
                                .is_some_and(|slot| Rc::ptr_eq(&slot.path, &token))
                            {
                                s.media_out.remove(&*path);
                                s.pictures.window_zoom.remove(&h.window_id());
                                cx.notify();
                            }
                        });
                    });
                })
                .detach();
                id.set(Some(cx.entity_id()));
                cx.observe_window_activation(w, |_: &mut Viewer, w, cx| {
                    if w.is_window_active() {
                        cx.notify();
                    }
                })
                .detach();
                let focus = cx.focus_handle();
                focus.focus(w, cx);
                Viewer {
                    path: key,
                    kind,
                    owner,
                    desk,
                    focus,
                    viewport,
                    drag: None,
                    error: None,
                }
            });
            cx.new(|cx| Root::new(view, w, cx))
        });
        cx.spawn(async move |desk, cx| {
            let _lease = lease;
            let result = pending.await;
            let mut retained = false;
            let _ = desk.update(cx, |s, cx| {
                let path = token.borrow().clone();
                if !s
                    .media_out
                    .get(&path)
                    .is_some_and(|slot| Rc::ptr_eq(&slot.path, &token))
                {
                    return;
                }
                if let Ok(handle) = &result
                    && s.v.local_media(&path) == Some(kind)
                {
                    let h: AnyWindowHandle = (*handle).into();
                    s.media_out.get_mut(&path).unwrap().window = Some(h);
                    if remember {
                        s.visit_document(&path);
                    }
                    if kind == LocalMedia::Picture {
                        s.pictures.window_zoom.insert(h.window_id(), path.clone());
                        if let Some(transfer) = origin
                            && let Some(view) = transfer.viewport.upgrade()
                        {
                            if let Some(note) = transfer.note {
                                if note.current(s, cx)
                                    && note
                                        .popout
                                        .update(cx, |p, cx| {
                                            p.finish_picture_move(note.editor, &path, &view, cx)
                                        })
                                        .unwrap_or(false)
                                {
                                    let slot = s.media_out.get_mut(&path).unwrap();
                                    slot.viewport.copy_from(&view);
                                    slot.origin = Some(note);
                                }
                            } else if Rc::ptr_eq(&view, &s.pictures.viewport)
                                && s.zoom.as_ref() == Some(&path)
                            {
                                s.media_out[&path].viewport.copy_from(&view);
                                s.pictures.viewport = Default::default();
                                s.zoom = None;
                            }
                        }
                    }
                    let _ = h.update(cx, |_, w, _| {
                        w.set_window_title(&format!("{path} — CheKakObs"))
                    });
                    retained = true;
                } else {
                    s.media_out.remove(&path);
                    s.status = format!("Не удалось открыть «{path}» в отдельном окне");
                }
                cx.notify();
            });
            if !retained && let Ok(handle) = result {
                let _ = handle.update(cx, |_, win, _| win.remove_window());
            }
        })
        .detach();
    }
}
impl Viewer {
    fn with_owner(
        &mut self,
        cx: &mut Context<Self>,
        action: impl FnOnce(&mut Desk, &mut Window, &mut Context<Desk>, String) -> vault::Result<()>,
    ) {
        let key = self.path.clone();
        let result = self.owner.update(cx, |_, w, cx| {
            self.desk.update(cx, |s, cx| {
                let path = key.borrow().clone();
                if !s
                    .media_out
                    .get(&path)
                    .is_some_and(|slot| Rc::ptr_eq(&slot.path, &key))
                    || s.v.local_media(&path) != Some(self.kind)
                {
                    return Err("Вложение недоступно".into());
                }
                let result = action(s, w, cx, path);
                cx.notify();
                result
            })
        });
        self.error = match result {
            Ok(Ok(outcome)) => outcome.err(),
            _ => Some("Главное окно недоступно".into()),
        };
        cx.notify();
    }
    fn show_tabs(&mut self, cmd: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        let origin = w.window_handle();
        let owner = self.owner;
        let desk = self.desk.clone();
        let source = cx.entity_id();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, main, cx| {
                let _ = desk.update(cx, |s, cx| {
                    if s.media_out
                        .values()
                        .any(|slot| slot.id.get() == Some(source) && slot.window == Some(origin))
                    {
                        if matches!(cmd, Cmd::Quick) {
                            s.quick_from_window(main, cx);
                        } else {
                            s.show_window_tabs(cmd, origin, main, cx);
                        }
                    }
                });
            });
        });
    }
    fn zoom(&mut self, step: i32, fit: f32, cx: &mut Context<Self>) {
        self.drag = None;
        self.viewport.zoom(step, fit);
        cx.notify()
    }
}
impl Render for Viewer {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let path = self.path.borrow().clone();
        let Some(parent) = self.desk.upgrade() else {
            return div();
        };
        let d = parent.read(cx);
        if !d
            .media_out
            .get(&path)
            .is_some_and(|slot| Rc::ptr_eq(&slot.path, &self.path))
        {
            return div();
        }
        if w.is_window_active() {
            d.tab_visits.detached(cx.entity_id());
        }
        let mut area = div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .text_sm()
            .bg(d.panel())
            .text_color(rgb(if d.appearance.light {
                0x272433
            } else {
                0xeeeaf9
            }))
            .overflow_hidden();
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .cursor_pointer()
                .rounded_md()
                .px_3()
                .py_1()
                .hover(|b| b.bg(rgba(0x88888832)))
                .child(label)
        };
        let mut bar = div()
            .flex()
            .items_center()
            .gap_1()
            .flex_none()
            .h(px(42.))
            .px_2()
            .child(div().min_w_0().flex_1().truncate().child(path.clone()));
        bar = bar.children([false, true].map(|recent| {
            d.window_tab_button(recent)
                .on_click(cx.listener(move |v, _, w, cx| {
                    v.show_tabs(
                        if recent {
                            Cmd::RecentTabs
                        } else {
                            Cmd::FindTabs
                        },
                        w,
                        cx,
                    );
                }))
        }));
        let mut body = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .items_center()
            .justify_center();
        let mut fit = 1.;
        if d.v.local_media(&path) != Some(self.kind) {
            body = body.child("Файл больше недоступен")
        } else if self.kind == LocalMedia::Picture {
            if let Some((image, [width, height])) = d.pictures.board_image(&path) {
                self.viewport.set_size([width, height]);
                let viewport = w.viewport_size();
                fit = (f32::from(viewport.width) / width as f32)
                    .min((f32::from(viewport.height) - 42.).max(1.) / height as f32);
                let scale = self.viewport.scale.get().unwrap_or(fit);
                bar = bar.child(format!("{width} × {height}   {:.0}%", scale * 100.));
                for (id, label, step) in [
                    ("minus", "−", -2),
                    ("plus", "+", 2),
                    ("native", "100%", 1),
                    ("fit", "Вписать", 0),
                ] {
                    bar = bar.child(
                        button(id, label)
                            .on_click(cx.listener(move |v, _, _, cx| v.zoom(step, fit, cx))),
                    );
                }
                let size = size(px(width as f32 * scale), px(height as f32 * scale));
                body = body.child(
                    div()
                        .id("picture-scroll")
                        .track_scroll(&self.viewport.scroll)
                        .when(self.viewport.scale.get().is_some() && scale > fit, |d| {
                            d.cursor(CursorStyle::OpenHand)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|v, e: &MouseDownEvent, _, cx| {
                                        v.drag = Some((e.position, v.viewport.scroll.offset()));
                                        cx.stop_propagation();
                                    }),
                                )
                                .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| {
                                    let Some((origin, start)) = v.drag else {
                                        return;
                                    };
                                    if !e.dragging() {
                                        v.drag = None;
                                        return;
                                    }
                                    let max = v.viewport.scroll.max_offset();
                                    let pos = start + (e.position - origin);
                                    v.viewport.scroll.set_offset(point(
                                        pos.x.clamp(-max.x, px(0.)),
                                        pos.y.clamp(-max.y, px(0.)),
                                    ));
                                    cx.notify();
                                }))
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|v, _, _, _| v.drag = None),
                                )
                                .on_mouse_up_out(
                                    MouseButton::Left,
                                    cx.listener(|v, _, _, _| v.drag = None),
                                )
                        })
                        .size_full()
                        .overflow_scroll()
                        .child(
                            div()
                                .flex_none()
                                .min_w_full()
                                .min_h_full()
                                .w(size.width)
                                .h(size.height)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    img(image)
                                        .flex_none()
                                        .w(size.width)
                                        .h(size.height)
                                        .object_fit(ObjectFit::Contain),
                                ),
                        ),
                );
            } else {
                body = body.child(
                    d.pictures
                        .board_error(&path)
                        .unwrap_or("Загрузка…")
                        .to_owned(),
                );
            }
        } else {
            let time = vault::MediaTime::default();
            body = body.flex_col().gap_2().px_4();
            if d.audio.current_path() == Some(path.as_str()) {
                body = body.child(d.playback_controls(
                    recorder::Bar::Embedded,
                    cx,
                    |v, control, _, cx| {
                        v.with_owner(cx, |s, w, cx, _| s.control_playback(control, w, cx));
                    },
                ));
            } else {
                body = body.child(button("play", "▶ Воспроизвести").on_click(cx.listener(
                    move |v, _, _, cx| {
                        v.with_owner(cx, |s, w, cx, path| {
                            s.play_audio(Ok(path), time, None, w, cx)
                        });
                    },
                )));
                if let Some(message) = d.audio.playback_error(&path, time) {
                    body = body.child(message.to_owned())
                }
            }
            body = body.child("Общий проигрыватель · закрытие окна не остановит звук");
        }
        if let Some(error) = &self.error {
            body = body.child(error.clone());
        }
        if d.media_out.get(&path).is_some_and(|s| s.origin.is_some()) {
            bar = bar.child(
                button("return-note", "В окно заметки").on_click(cx.listener(|v, _, w, cx| {
                    let source = w.window_handle();
                    v.with_owner(cx, move |s, _, cx, path| {
                        if s.return_to_note(&path, source, cx) {
                            Ok(())
                        } else {
                            Err(
                                "Откройте исходную вкладку и завершите действие в окне заметки"
                                    .into(),
                            )
                        }
                    });
                })),
            );
        }
        bar = bar.child(button("dock-media", "В главное окно").on_click(cx.listener(
            |v, _, w, cx| {
                let source = w.window_handle();
                v.with_owner(cx, move |s, w, cx, path| {
                    if s.dock_media(&path, source, w, cx) {
                        Ok(())
                    } else {
                        Err("Завершите действие в главном окне".into())
                    }
                });
            },
        )));
        bar = bar.child(button("close", "Закрыть").on_click(|_, w, _| w.remove_window()));
        area = area.child(bar).child(body);
        area.on_key_down(cx.listener(move |v, e: &KeyDownEvent, w, cx| {
            let k = &e.keystroke;
            if let Some(chord) = hotkeys::chord(k)
                && let Ok(Some(cmd @ (Cmd::Quick | Cmd::FindTabs | Cmd::RecentTabs))) = v
                    .desk
                    .read_with(cx, |s, _| hotkeys::resolve(&s.workspace, &chord))
            {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    v.show_tabs(cmd, w, cx);
                }
                return;
            }
            if k.key == "escape" || (k.key == "w" && (k.modifiers.control || k.modifiers.platform))
            {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    w.remove_window()
                }
            } else if v.kind == LocalMedia::Picture {
                let step = match k.key.as_str() {
                    "+" | "=" => 2,
                    "-" => -2,
                    "0" => 0,
                    "1" => 1,
                    _ => return,
                };
                v.zoom(step, fit, cx)
            }
        }))
    }
}

impl Viewport {
    pub(crate) fn mcp(
        &self,
        name: &str,
        a: &serde_json::Value,
        pictures: &pictures::Cache,
        path: &str,
    ) -> chekakobs_mcp::Reply {
        let dimensions = pictures.board_image(path).map(|(_, size)| size);
        let max = self.scroll.max_offset();
        if name == "desktop_picture_control" {
            if dimensions.is_none() || dimensions != self.dimensions.get() || self.fit().is_none() {
                return Err("Wait for image rendering");
            }
            let op = a["operation"].as_str().ok_or("Missing operation")?;
            if (op == "pan") != a.get("x").is_some() || (op == "pan") != a.get("y").is_some() {
                return Err("Only pan takes x and y");
            }
            match op {
                "zoomIn" => self.key("+"),
                "zoomOut" => self.key("-"),
                "fit" => self.key("0"),
                "native" => self.key("1"),
                "pan" => {
                    let x = px(a["x"].as_u64().ok_or("Specify x")? as f32);
                    let y = px(a["y"].as_u64().ok_or("Specify y")? as f32);
                    self.pan(point(-x, -y));
                }
                _ => return Err("Unavailable image action"),
            }
        }
        let offset = self.scroll.offset();
        let error = pictures.board_error(path);
        Ok(
            serde_json::json!({"path":path,"dimensions":dimensions,"error":error,"ready":dimensions.is_some() && dimensions==self.dimensions.get() && self.fit().is_some(),
            "fit":self.scale.get().is_none(),"scale":self.scale.get().or_else(||self.fit()),
            "x":-f32::from(offset.x),"y":-f32::from(offset.y),"maxX":f32::from(max.x),"maxY":f32::from(max.y)}),
        )
    }
}
impl Desk {
    pub(crate) fn mcp_picture(
        &mut self,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> chekakobs_mcp::Reply {
        let path = a["path"].as_str().ok_or("Missing path")?;
        let close = a["operation"] == "close";
        if a["operation"] == "detach" {
            if a["detached"] == true
                || a.get("view").is_some()
                || a.get("x").is_some()
                || a.get("y").is_some()
                || self.zoom.as_deref() != Some(path)
                || !self.detach_picture(w, cx)
            {
                return Err("Expected an open main image with no existing separate window");
            }
            return Ok(serde_json::json!({"pending":true}));
        }
        if a["detached"] == true {
            if a.get("view").is_some() || self.v.local_media(path) != Some(LocalMedia::Picture) {
                return Err("Expected standalone image window");
            }
            let slot = self.media_out.get(path).ok_or("Image window unavailable")?;
            let window = slot.window.ok_or("Window opening")?;
            if a["operation"] == "returnToNote" {
                if a.get("x").is_some()
                    || a.get("y").is_some()
                    || !self.return_to_note(path, window, cx)
                {
                    return Err(
                        "Focus the original note in its window and close any open dialog or image",
                    );
                }
                return Ok(serde_json::json!({"detached":false,"returnedToNote":true}));
            }
            if a["operation"] == "dock" {
                if a.get("x").is_some()
                    || a.get("y").is_some()
                    || !self.dock_media(path, window, w, cx)
                {
                    return Err("Cannot return picture while main view is busy");
                }
                return Ok(serde_json::json!({"detached":false}));
            }
            return window
                .update(cx, |_, win, _| {
                    if close {
                        win.remove_window();
                        return Ok(serde_json::json!({"closed":true}));
                    }
                    let mut state = slot.viewport.mcp(name, a, &self.pictures, path)?;
                    state["originWindow"] = serde_json::json!(
                        slot.origin
                            .as_ref()
                            .map(|note| format!("{:?}", note.window.window_id()))
                    );
                    state["originNote"] =
                        serde_json::json!(slot.origin.as_ref().and_then(|note| {
                            self.tabs
                                .iter()
                                .find(|t| {
                                    t.e.entity_id() == note.editor && t.in_window(note.window)
                                })
                                .map(|t| &t.n.path)
                        }));
                    if name == "desktop_picture_control" {
                        win.refresh();
                    }
                    Ok(state)
                })
                .map_err(|_| "Image window closed")?;
        }
        if self.zoom.as_deref() != Some(path) {
            return Err("Image not open in main overlay");
        }
        if close {
            self.show_picture(None, w, cx);
            return Ok(serde_json::json!({"closed":true}));
        }
        let state = self.pictures.viewport.mcp(name, a, &self.pictures, path)?;
        if name == "desktop_picture_control" {
            cx.notify();
        }
        Ok(state)
    }
}
