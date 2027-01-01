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
            audio_segment: None,
            audio_position: None,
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
    fn source<'a>(&self, d: &'a Desk) -> Option<&'a Tab> {
        if let Some(row) = d.window_rows.get(&self.window.window_id()) {
            for link in row.links.values() {
                if link.editor().is_some_and(|e| e.entity_id() == self.editor) {
                    return d.link_source(link.source);
                }
            }
        }
        d.tabs
            .iter()
            .find(|t| t.e.entity_id() == self.editor && t.in_window(self.window))
    }

    fn current(&self, d: &Desk, cx: &App) -> bool {
        let window = self.window.window_id();
        if d.window_slides.contains_key(&window) || self.popout.upgrade().is_none() {
            return false;
        }
        if let Some(index) = d
            .window_blanks
            .get(&window)
            .and_then(|b| b.iter().position(|&a| a))
        {
            let Some(link) = d.linked_tab(self.window, index) else {
                return false;
            };
            return link
                .editor()
                .is_some_and(|e| e.entity_id() == self.editor && !e.read(cx).is_composing())
                && d.link_source(link.source)
                    .is_some_and(|t| !t.opening && !t.e.read(cx).is_composing());
        }
        d.window_tab(self.window).is_some_and(|t| {
            t.e.entity_id() == self.editor && !t.opening && !t.e.read(cx).is_composing()
        })
    }
}
mod base;
enum Origin {
    Note(NoteOrigin),
    Base(base::BaseOrigin),
}
struct Transfer {
    viewport: std::rc::Weak<Viewport>,
    origin: Option<Origin>,
}
pub(super) struct Slot {
    resume: Option<vault::AudioPosition>,
    segment: Option<vault::MediaTime>,
    origin: Option<Origin>,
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
                let mut state = slot.viewport.capture(window);
                if self.v.local_media(path) == Some(LocalMedia::Audio) {
                    state.audio_segment = slot.segment.map(vault::MediaTime::fragment);
                    let time = slot.segment.unwrap_or_default();
                    state.audio_position = self.audio.resume_position(path, time).or(slot.resume);
                }
                Some((path.clone(), state))
            })
            .collect()
    }
    pub(crate) fn audio_window_info(&self, path: &str) -> Option<serde_json::Value> {
        let slot = self.media_out.get(path)?;
        if self.v.local_media(path) != Some(LocalMedia::Audio) {
            return None;
        }
        let id = slot.id.get()?;
        slot.window?;
        let time = slot.segment.unwrap_or_default();
        let (start, end) = time.milliseconds();
        let shared = self.audio.current_path() == Some(path)
            && (slot.segment.is_none() || self.audio.current(path, time));
        let key = crate::mcp_session::digest_hex(&format!(
            "{id:?}:{:?}:{:?}:{path}",
            slot.segment, slot.resume
        ));
        Some(
            serde_json::json!({"explicitTime":slot.segment.is_some(),"startMs":start,"endMs":end,"sharedControls":shared,
            "segmentToken":slot.segment.map(|_| &key[32..]),
            "resumeMs":slot.resume.map(vault::AudioPosition::milliseconds),
            "canResume":!shared && slot.resume.is_some(),
            "playToken":(!shared).then_some(&key[..32])}),
        )
    }

    pub(crate) fn audio_segment_action(
        &mut self,
        path: &str,
        token: &str,
        copy: bool,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self
            .audio_window_info(path)
            .is_none_or(|value| value["segmentToken"] != token)
        {
            return Err(self
                .appearance
                .language
                .text("Фрагмент изменился", "Audio segment changed")
                .into());
        }
        if copy {
            let time = self.media_out[path].segment.ok_or("Фрагмент недоступен")?;
            let uri = self.v.media_segment_uri(path, time)?;
            cx.write_to_clipboard(ClipboardItem::new_string(uri));
            self.status = self
                .appearance
                .language
                .text("Ссылка на фрагмент скопирована", "Segment URI copied")
                .into();
        } else if let Some(slot) = self.media_out.get_mut(path) {
            // Changing the next start must not stop or seek the shared player.
            slot.segment = None;
            slot.resume = None;
        }
        cx.refresh_windows();
        cx.notify();
        Ok(())
    }

    pub(super) fn clear_audio_resume(&mut self, path: &str, time: vault::MediaTime) {
        if let Some(slot) = self.media_out.get_mut(path)
            && slot.segment.unwrap_or_default() == time
        {
            slot.resume = None;
        }
    }

    pub(crate) fn play_audio_window(
        &mut self,
        path: &str,
        token: &str,
        resume: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self
            .audio_window_info(path)
            .is_none_or(|value| value["playToken"] != token)
        {
            return Err(self
                .appearance
                .language
                .text(
                    "Окно или фрагмент изменился",
                    "Audio window or segment changed",
                )
                .into());
        }
        let time = self.media_out[path].segment.unwrap_or_default();
        let position = if resume {
            Some(self.media_out[path].resume.ok_or_else(|| {
                self.appearance
                    .language
                    .text("Нет сохранённой позиции", "No saved position")
            })?)
        } else {
            None
        };
        self.begin_audio(path.to_owned(), time, None, position, w, cx)
    }

    pub(super) fn launch_audio_at(
        &mut self,
        path: String,
        segment: Option<vault::MediaTime>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.open_media_window(path.clone(), LocalMedia::Audio, None, w, cx);
        let Some(slot) = self.media_out.get_mut(&path) else {
            return Err(self.status.clone());
        };
        slot.segment = segment.map(vault::MediaTime::with_explicit_start);
        slot.resume = None;
        cx.refresh_windows();
        Ok(())
    }

    pub(super) fn open_media_window(
        &mut self,
        path: String,
        kind: LocalMedia,
        saved: Option<&MediaWindowState>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if kind == LocalMedia::Audio
            && saved.is_none()
            && let Some(slot) = self.media_out.get_mut(&path)
        {
            slot.segment = None;
            slot.resume = None;
        }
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
        if self.file_host.is_some() {
            return self.detach_from_base(path, w, cx);
        }
        let origin = Transfer {
            viewport: Rc::downgrade(&self.pictures.viewport),
            origin: None,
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
            origin: Some(Origin::Note(note)),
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
        let Some(Origin::Note(note)) = slot.origin.as_ref() else {
            return false;
        };
        if !note.current(self, cx) {
            return false;
        }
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

    pub(super) fn finish_media_transfer(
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

    fn finish_picture_transfer(
        &mut self,
        path: &str,
        transfer: Transfer,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = transfer.viewport.upgrade() else {
            return !matches!(transfer.origin, Some(Origin::Base(_)));
        };
        match &transfer.origin {
            Some(Origin::Base(base)) => {
                if !base.finish_detach(self, path, &view, cx) {
                    return false;
                }
            }
            Some(Origin::Note(note)) => {
                if !note.current(self, cx)
                    || !note
                        .popout
                        .update(cx, |p, cx| {
                            p.finish_picture_move(note.editor, path, &view, cx)
                        })
                        .unwrap_or(false)
                {
                    return true;
                }
            }
            None => {
                if !Rc::ptr_eq(&view, &self.pictures.viewport) || self.zoom.as_deref() != Some(path)
                {
                    return true;
                }
                self.pictures.viewport = Default::default();
                self.zoom = None;
            }
        }
        let slot = self.media_out.get_mut(path).expect("pending media window");
        slot.viewport.copy_from(&view);
        slot.origin = transfer.origin;
        true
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
        if self.block_removing_file(&path, cx) {
            return;
        }
        if let Some(slot) = self.media_out.get(&path) {
            if let Some(h) = slot.window
                && saved.is_none()
                && h.update(cx, |_, win, _| win.activate_window()).is_ok()
            {
                self.visit_document(&path);
                cx.notify();
            }
            return;
        }
        let size = if kind == LocalMedia::Audio {
            [720., 280.]
        } else {
            [900., 660.]
        };
        let preferred = match origin.as_ref().and_then(|t| t.origin.as_ref()) {
            Some(Origin::Base(base)) => base.display,
            _ => None,
        };
        let Some((display_id, bounds)) = placement::restore(
            saved.map(|s| &s.window),
            preferred.or_else(|| crate::placement::parent_display(w, cx)),
            size,
            cx,
        ) else {
            self.status = "Второй экран недоступен".into();
            cx.notify();
            return;
        };
        let options = WindowOptions {
            focus: saved.is_none(),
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
        let desk = cx.weak_entity();
        let token = Rc::new(RefCell::new(path.clone()));
        let id = Rc::new(std::cell::Cell::new(None));
        let remember = saved.is_none();
        let viewport = Viewport::restore(saved);
        self.media_out.insert(
            path,
            Slot {
                segment: saved
                    .and_then(MediaWindowState::segment)
                    .map(vault::MediaTime::with_explicit_start),
                resume: saved.and_then(|s| s.audio_position),
                origin: None,
                viewport: viewport.clone(),
                path: token.clone(),
                window: None,
                id: id.clone(),
            },
        );
        let key = token.clone();
        let lease = Rc::downgrade(&self.window_openings);
        let cli_focus = self.cli_focus.clone();
        let pending = cx.open_window(options, move |w, cx| {
            let h = w.window_handle();
            let view = cx.new(|cx| {
                cli_focus.track(w, cx);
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
                    if let Some(transfer) = origin
                        && !s.finish_picture_transfer(&path, transfer, cx)
                    {
                        s.media_out.remove(&path);
                        cx.notify();
                        return;
                    }
                    s.media_out.get_mut(&path).unwrap().window = Some(h);
                    if remember {
                        s.visit_document(&path);
                    }
                    if kind == LocalMedia::Picture {
                        s.pictures.window_zoom.insert(h.window_id(), path.clone());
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
        let lang = d.appearance.language;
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
        let owner = self.owner;
        let desk = self.desk.clone();
        let editor = cx.entity_id();
        let source = w.window_handle();
        let mut bar = div()
            .flex()
            .items_center()
            .gap_1()
            .flex_none()
            .h(px(42.))
            .px_2()
            .child(
                div()
                    .id("media-path")
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .child(path.clone())
                    .context_menu(move |menu, w, cx| {
                        Desk::detached_document_menu(menu, &desk, source, editor, owner, w, cx)
                    }),
            );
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
            body = body.child(lang.text("Файл больше недоступен", "File no longer available"))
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
                    ("fit", lang.text("Вписать", "Fit"), 0),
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
                        .unwrap_or(lang.text("Загрузка…", "Loading…"))
                        .to_owned(),
                );
            }
        } else {
            let segment = d.media_out.get(&path).and_then(|slot| slot.segment);
            let time = segment.unwrap_or_default();
            body = body.flex_col().gap_2().px_4();
            let info = d.audio_window_info(&path);
            if let Some(time) = segment {
                let mut row = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(format!(
                        "{} {}",
                        lang.text("Фрагмент", "Segment"),
                        time.segment_label()
                    ));
                if let Some(token) = info.as_ref().and_then(|v| v["segmentToken"].as_str()) {
                    for (id, label, copy) in [
                        (
                            "copy-segment",
                            lang.text("Ссылка на фрагмент", "Copy segment URI"),
                            true,
                        ),
                        (
                            "clear-segment",
                            lang.text("Сбросить диапазон", "Clear segment"),
                            false,
                        ),
                    ] {
                        let token = token.to_owned();
                        row = row.child(button(id, label).on_click(cx.listener(
                            move |v, _, _, cx| {
                                v.with_owner(cx, |s, _, cx, path| {
                                    s.audio_segment_action(&path, &token, copy, cx)
                                });
                            },
                        )));
                    }
                }
                body = body.child(row);
            }
            if d.audio.current_path() == Some(path.as_str())
                && (segment.is_none() || d.audio.current(&path, time))
            {
                body = body.child(d.playback_controls(
                    recorder::Bar::Embedded,
                    cx,
                    |v, control, _, cx| {
                        v.with_owner(cx, |s, w, cx, _| s.control_playback(control, w, cx));
                    },
                ));
            } else {
                let token = info
                    .as_ref()
                    .and_then(|v| v["playToken"].as_str())
                    .unwrap_or_default()
                    .to_owned();
                let saved = d.media_out.get(&path).and_then(|slot| slot.resume);
                if let Some(position) = saved {
                    let resume_token = token.clone();
                    body = body.child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(
                                button("resume-window", lang.text("▶ Продолжить", "▶ Resume"))
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.with_owner(cx, |s, w, cx, path| {
                                            s.play_audio_window(&path, &resume_token, true, w, cx)
                                        });
                                    })),
                            )
                            .child(position.label()),
                    );
                }
                let label = if saved.is_some() {
                    lang.text("С начала", "From start")
                } else {
                    lang.text("▶ Воспроизвести", "▶ Play")
                };
                body = body.child(button("play", label).on_click(cx.listener(
                    move |v, _, _, cx| {
                        v.with_owner(cx, |s, w, cx, path| {
                            s.play_audio_window(&path, &token, false, w, cx)
                        });
                    },
                )));
                if let Some(message) = d.audio.playback_error(&path, time) {
                    body = body.child(message.to_owned())
                }
            }
            body = body.child(lang.text(
                "Общий проигрыватель · закрытие окна не остановит звук",
                "Shared player · closing this window keeps audio playing",
            ));
        }
        if let Some(error) = &self.error {
            body = body.child(error.clone());
        }
        if let Some(Origin::Base(base)) = d.media_out.get(&path).and_then(|s| s.origin.as_ref())
            && base.current(d).is_some()
        {
            bar = bar.child(
                button("return-base", lang.text("В окно базы", "Return to base")).on_click(
                    cx.listener(move |v, _, w, cx| {
                        let source = w.window_handle();
                        v.with_owner(cx, move |s, _, cx, path| {
                            if s.return_to_base(&path, source, cx) {
                                Ok(())
                            } else {
                                Err(lang
                                    .text(
                                        "Завершите действие в исходном окне базы",
                                        "Finish the current action in the original base window",
                                    )
                                    .into())
                            }
                        });
                    }),
                ),
            );
        }
        if matches!(
            d.media_out.get(&path).and_then(|s| s.origin.as_ref()),
            Some(Origin::Note(_))
        ) {
            bar = bar.child(
                button("return-note", lang.text("В окно заметки","Return to note")).on_click(cx.listener(move |v, _, w, cx| {
                    let source = w.window_handle();
                    v.with_owner(cx, move |s, _, cx, path| {
                        if s.return_to_note(&path, source, cx) {
                            Ok(())
                        } else {
                            Err(
                                lang.text("Откройте исходную вкладку и завершите действие в окне заметки","Open the original tab and finish the current action in the note window")
                                    .into(),
                            )
                        }
                    });
                })),
            );
        }
        bar = bar.child(
            button("dock-media", lang.text("В главное окно", "Main window")).on_click(cx.listener(
                move |v, _, w, cx| {
                    let source = w.window_handle();
                    v.with_owner(cx, move |s, w, cx, path| {
                        if s.dock_media(&path, source, w, cx) {
                            Ok(())
                        } else {
                            Err(lang
                                .text(
                                    "Завершите действие в главном окне",
                                    "Finish the current action in the main window",
                                )
                                .into())
                        }
                    });
                },
            )),
        );
        bar = bar.child(
            button("close", lang.text("Закрыть", "Close")).on_click(|_, w, _| w.remove_window()),
        );
        area = area.child(bar).child(body);
        area.on_key_down(cx.listener(move |v, e: &KeyDownEvent, w, cx| {
            let k = &e.keystroke;
            if let Some(chord) = hotkeys::chord(k)
                && let Ok(Some(cmd @ (Cmd::Quick | Cmd::FindTabs | Cmd::RecentTabs))) =
                    v.desk.read_with(cx, |s, _| {
                        hotkeys::resolve_window(&s.workspace, &s.layouts, &chord)
                    })
            {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    v.show_tabs(cmd, w, cx);
                }
                return;
            }
            if k.key == "escape" || crate::hotkeys::close_view(k) {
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
        if let Some(base) = a.get("basePath")
            && (!self
                .file_host
                .as_ref()
                .is_some_and(|host| *base == host.path)
                || !self.base.as_ref().is_some_and(|v| *base == v.path)
                || a.get("view").is_some()
                || a.get("detached").is_some()
                || matches!(
                    a["operation"].as_str(),
                    Some("dock" | "returnToNote" | "returnToBase")
                ))
        {
            return Err("Use basePath only for an image overlay in a separate Base window");
        }
        let close = a["operation"] == "close";
        if a["operation"] == "detach" {
            if a["detached"] == true
                || a.get("view").is_some()
                || a.get("x").is_some()
                || a.get("y").is_some()
                || self.zoom.as_deref() != Some(path)
                || !self.detach_picture(w, cx)
            {
                return Err(
                    "Expected an open image in an idle window with no existing separate viewer",
                );
            }
            return Ok(serde_json::json!({"pending":true}));
        }
        if a["detached"] == true {
            if a.get("view").is_some() || self.v.local_media(path) != Some(LocalMedia::Picture) {
                return Err("Expected standalone image window");
            }
            let slot = self.media_out.get(path).ok_or("Image window unavailable")?;
            let window = slot.window.ok_or("Window opening")?;
            if a["operation"] == "returnToBase" {
                if a.get("x").is_some()
                    || a.get("y").is_some()
                    || !self.return_to_base(path, window, cx)
                {
                    return Err("The original Base window must still be open and idle");
                }
                return Ok(serde_json::json!({"detached":false,"returnedToBase":true}));
            }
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
                    state["originWindow"] =
                        serde_json::json!(slot.origin.as_ref().map(|origin| match origin {
                            Origin::Note(note) => format!("{:?}", note.window.window_id()),
                            Origin::Base(base) => format!("{:?}", base.window.window_id()),
                        }));
                    state["originBase"] =
                        serde_json::json!(slot.origin.as_ref().and_then(|origin| {
                            let Origin::Base(base) = origin else {
                                return None;
                            };
                            base.current(self).map(|(path, _)| path)
                        }));
                    state["originNote"] =
                        serde_json::json!(slot.origin.as_ref().and_then(|origin| {
                            let Origin::Note(note) = origin else {
                                return None;
                            };
                            note.source(self).map(|t| &t.n.path)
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
