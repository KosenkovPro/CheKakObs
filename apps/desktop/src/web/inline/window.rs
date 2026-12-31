use super::*;

// Native controllers are children of a specific OS window. Keep the player
// with that window, and bind it to an occurrence, not just a media path.
#[derive(Clone)]
pub(crate) struct WindowAnchor {
    request: std::rc::Weak<()>,
    pub(super) window: AnyWindowHandle,
    editor: EntityId,
    row: usize,
    source: WindowSource,
}
#[derive(Clone)]
enum WindowSource {
    Reader {
        origin: String,
        source_row: u32,
        generation: std::sync::Weak<vault::ReadingSources>,
    },
    Live {
        owner: AnyWindowHandle,
        attachment: Rc<live::video::Attachment>,
    },
}
impl WindowAnchor {
    pub(crate) fn new(
        request: std::rc::Weak<()>,
        window: AnyWindowHandle,
        editor: EntityId,
        row: usize,
        line: &vault::ReadingLine,
        generation: std::sync::Weak<vault::ReadingSources>,
    ) -> Option<Self> {
        Some(Self {
            request,
            window,
            editor,
            row,
            source: WindowSource::Reader {
                origin: line.origin.as_ref()?.path.clone(),
                source_row: line.source_row,
                generation,
            },
        })
    }
    pub(crate) fn live(
        request: std::rc::Weak<()>,
        window: AnyWindowHandle,
        owner: AnyWindowHandle,
        editor: EntityId,
        row: usize,
        attachment: Rc<live::video::Attachment>,
    ) -> Self {
        Self {
            request,
            window,
            editor,
            row,
            source: WindowSource::Live { owner, attachment },
        }
    }
    pub(crate) fn in_window(&self, window: AnyWindowHandle) -> bool {
        self.window == window
    }
    pub(super) fn player_row(
        &self,
        editor: EntityId,
        reader: Option<&Arc<vault::ReadingSources>>,
        d: &Desk,
        cx: &App,
    ) -> Option<usize> {
        let same = match (&self.source, reader) {
            (WindowSource::Reader { generation, .. }, Some(page)) => {
                generation.ptr_eq(&Arc::downgrade(page))
            }
            (WindowSource::Live { .. }, None) => true,
            _ => false,
        };
        (same && self.editor == editor && self.valid(d, cx)).then_some(self.row)
    }

    pub(crate) fn editing(&self) -> bool {
        matches!(self.source, WindowSource::Live { .. })
    }
    pub(crate) fn valid(&self, d: &Desk, cx: &App) -> bool {
        let id = self.window.window_id();
        if let WindowSource::Live { attachment, .. } = &self.source
            && let Some(editor) = attachment.mirror_id()
        {
            return editor == self.editor
                && d.has_window(self.window)
                && attachment.valid_window(d, self.window, cx);
        }
        let current = match &self.source {
            WindowSource::Reader { generation, .. } => {
                generation.strong_count() > 0 && d.pdf.windows.contains_key(&id)
            }
            WindowSource::Live { attachment, .. } => attachment.valid_window(d, self.window, cx),
        };
        current
            && d.has_window(self.window)
            && d.window_tab(self.window)
                .is_some_and(|t| t.e.entity_id() == self.editor)
            && !d
                .window_blanks
                .get(&id)
                .is_some_and(|tabs| tabs.contains(&true))
            && !d.window_slides.contains_key(&id)
    }
    // Mixed containers are inspected on a worker attached to the main window.
    // Create the resulting video surface only in the originating reader.
    pub(crate) fn open_later(self, path: String, time: vault::MediaTime, cx: &mut Context<Desk>) {
        let desk = cx.weak_entity();
        let window = self.window;
        cx.defer(move |cx| {
            // A later click supersedes any pending container probe.
            if self.request.upgrade().is_none() {
                return;
            }
            let _ = window.update(cx, |_, w, cx| {
                let _ = desk.update(cx, |d, cx| d.start_window_video(self, path, time, w, cx));
            });
        });
    }
}
impl Desk {
    pub(crate) fn start_window_video(
        &mut self,
        anchor: WindowAnchor,
        path: String,
        time: vault::MediaTime,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if anchor.window != w.window_handle()
            || !anchor.valid(self, cx)
            || !(self.v.local_media(&path) == Some(vault::LocalMedia::Video)
                || vault::mixed_container(&path))
        {
            return;
        }
        self.close_window_video(anchor.window);
        let page = self.start_page(String::new(), Some(path), time, w, cx);
        self.web.windows.insert(
            anchor.window.window_id(),
            Player {
                anchor,
                page,
                rect: Rc::default(),
                shown: Rc::default(),
            },
        );
        cx.notify();
    }
    pub(crate) fn close_window_video(&mut self, h: AnyWindowHandle) {
        if let Some(old) = self.web.windows.remove(&h.window_id()) {
            old.page.hide();
        }
    }
    pub(crate) fn hide_window_video(&self, h: AnyWindowHandle) {
        if let Some(player) = self.web.windows.get(&h.window_id()) {
            player.shown.set(false);
            player.rect.set(None);
            player.page.hide();
        }
    }
    pub(crate) fn window_video_panel(
        &mut self,
        h: AnyWindowHandle,
        owner: AnyWindowHandle,
        reader: Option<(EntityId, &[vault::ReadingLine], &Arc<vault::ReadingSources>)>,
        cx: &Context<Self>,
    ) -> Option<(usize, Div)> {
        if let Some(a) = self.audio.window.as_ref().filter(|a| a.window == h)
            && !a.valid(self, cx)
        {
            self.audio.window = None;
        }
        let player = self.web.windows.get(&h.window_id())?;
        if matches!(player.anchor.source, WindowSource::Live { .. }) {
            if reader.is_some() || !player.anchor.valid(self, cx) {
                self.close_window_video(h);
            }
            return None;
        }
        let player = self.web.windows.get_mut(&h.window_id())?;
        let a = &mut player.anchor;
        let WindowSource::Reader {
            origin,
            source_row,
            generation: stamp,
        } = &mut a.source
        else {
            return None;
        };
        let current = reader.and_then(|(id, rows, generation)| {
            let line = rows.get(a.row)?;
            let media = line.media.as_ref()?;
            (id == a.editor
                && line.source_row == *source_row
                && line.origin.as_ref()?.path == *origin
                && player.page.video.as_ref() == Some(&media.path)
                && player.page.time == media.time)
                .then_some((media, generation))
        });
        let Some((media, generation)) = current else {
            self.close_window_video(h);
            return None;
        };
        *stamp = Arc::downgrade(generation);
        let row = a.row;
        let player = self.web.windows.get(&h.window_id())?;
        Some((
            row,
            self.inline_panel_video(player, media, Some((h, owner)), cx),
        ))
    }
    pub(crate) fn window_editor_slots(
        &self,
        h: AnyWindowHandle,
        cx: &App,
    ) -> (Option<(usize, u32, u32)>, Option<usize>) {
        let video = self.web.windows.get(&h.window_id()).and_then(|p| {
            let WindowSource::Live { attachment, .. } = &p.anchor.source else {
                return None;
            };
            p.anchor
                .valid(self, cx)
                .then(|| attachment.slot(p.anchor.row))
        });
        let audio = self.audio.window.as_ref().and_then(|a| {
            let WindowSource::Live { attachment, .. } = &a.source else {
                return None;
            };
            (a.window == h
                && (self
                    .audio
                    .current(&attachment.media.path, attachment.media.time)
                    || self
                        .audio
                        .playback_error(&attachment.media.path, attachment.media.time)
                        .is_some())
                && a.valid(self, cx))
            .then_some(a.row)
        });
        (video, audio)
    }

    pub(crate) fn window_editor_panel(
        &self,
        h: AnyWindowHandle,
        row: usize,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (video, audio) = self.window_editor_slots(h, cx);
        if video.is_some_and(|(at, _, _)| at == row) {
            let player = self.web.windows.get(&h.window_id())?;
            let WindowSource::Live { owner, attachment } = &player.anchor.source else {
                return None;
            };
            return Some(
                self.inline_panel_video(player, &attachment.media, Some((h, *owner)), cx)
                    .into_any_element(),
            );
        }
        if audio != Some(row) {
            return None;
        }
        let WindowSource::Live {
            owner,
            ref attachment,
        } = self.audio.window.as_ref()?.source
        else {
            return None;
        };
        if let Some(reason) = self
            .audio
            .playback_error(&attachment.media.path, attachment.media.time)
        {
            let message = reason.to_owned();
            return Some(
                div()
                    .id(("window-audio-error", row))
                    .w_full()
                    .px_3()
                    .py_2()
                    .text_sm()
                    .bg(self.panel())
                    .truncate()
                    .child(format!("Аудио · {message}"))
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(message.clone()).build(w, cx)
                    })
                    .into_any_element(),
            );
        }
        let controls =
            self.playback_controls(recorder::Bar::Compact, cx, move |_, control, _, cx| {
                // Seeks reload the shared player. Keep that worker on the main window.
                let desk = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |_, main, cx| {
                        let _ = desk.update(cx, |d, cx| {
                            if let Err(message) = d.control_playback(control, main, cx) {
                                d.status = message;
                            }
                            cx.notify();
                        });
                    });
                });
            });
        Some(
            div()
                .id(("window-live-audio", row))
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .px_3()
                .bg(self.panel())
                .child(controls)
                .into_any_element(),
        )
    }

    pub(crate) fn present_window_video(
        &self,
        h: AnyWindowHandle,
        covered: bool,
    ) -> Option<AnyElement> {
        self.web.windows.get(&h.window_id())?.present(covered)
    }
    pub(in crate::web::inline) fn window_video_action(
        &mut self,
        h: AnyWindowHandle,
        owner: AnyWindowHandle,
        life: std::rc::Weak<()>,
        expand: bool,
        cx: &mut Context<Self>,
    ) {
        let id = h.window_id();
        if !self
            .web
            .windows
            .get(&id)
            .is_some_and(|v| life.ptr_eq(&Rc::downgrade(&v.page.life)))
        {
            return;
        }
        if !expand {
            self.close_window_video(h);
            cx.notify();
            return;
        }
        let desk = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, main, cx| {
                let _ = desk.update(cx, |d, cx| {
                    if !d.web.windows.get(&id).is_some_and(|v| {
                        v.anchor.valid(d, cx) && life.ptr_eq(&Rc::downgrade(&v.page.life))
                    }) || !d.sync(main, cx)
                    {
                        return;
                    }
                    let Some(player) = d.web.windows.get(&id) else {
                        return;
                    };
                    if player.page.portable.is_none() {
                        #[cfg(windows)]
                        {
                            let Some(browser) = &player.page.browser else {
                                return;
                            };
                            if let Err(e) = browser.attach(main) {
                                d.status = format!("Не удалось перенести видео · {e}");
                                cx.notify();
                                return;
                            }
                        }
                        #[cfg(not(windows))]
                        return;
                    }
                    // Transfer the existing decoder/controller, including its position.
                    let Some(player) = d.web.windows.remove(&id) else {
                        return;
                    };
                    let index = d.web.items.len();
                    d.web.items.push(player.page);
                    d.select_web(index, main, cx);
                    main.activate_window();
                    cx.notify();
                });
            });
        });
    }
}
