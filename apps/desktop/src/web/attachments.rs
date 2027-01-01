use super::*;
use vault::LocalMedia;

impl Page {
    pub(crate) fn media_kind(&self) -> Option<LocalMedia> {
        if (self.suspended || self.probing)
            && self.video.as_deref().is_some_and(vault::mixed_container)
        {
            return None;
        }
        if self.audio_only {
            return Some(LocalMedia::Audio);
        }
        self.video.as_deref().and_then(vault::PageState::local_kind)
    }

    // A known video may reuse a suspended mixed file, without loading it.
    pub(super) fn matches_video(&self, path: &str, time: vault::MediaTime) -> bool {
        self.video.as_deref() == Some(path)
            && self.time.same_selection(time)
            && (self.is_video()
                || ((self.suspended || self.probing) && vault::mixed_container(path)))
    }

    pub(crate) fn is_video(&self) -> bool {
        !self.probing && self.media_kind() == Some(LocalMedia::Video)
    }
}

impl Desk {
    // Preserve the viewer chosen by the user when multiple groups have the
    // same file open. A suspended duplicate must not mask a live player.
    pub(super) fn preferred_media_page(&self, matches: impl Fn(&Page) -> bool) -> Option<usize> {
        self.web
            .items
            .iter()
            .enumerate()
            .filter(|(_, page)| matches(page))
            .min_by_key(|(i, page)| {
                (
                    page.host.is_none(),
                    page.failed || page.suspended,
                    page.suspended,
                    Some(*i) != self.web.active,
                    !Arc::ptr_eq(self.page_owner(*i), &self.main_links[0].group),
                )
            })
            .map(|(i, _)| i)
    }

    pub(crate) fn reveal_media_tab(
        &mut self,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(i) = self.preferred_media_page(|p| {
            p.video.as_deref() == Some(path) && !p.time.is_explicit() && p.host.is_none()
        }) else {
            return false;
        };
        let group = self.page_owner(i).clone();
        if self.place_page(i, &group, w, cx).is_ok() {
            w.activate_window();
        } else {
            self.status = self
                .appearance
                .language
                .text(
                    "Завершите правку перед переходом к вложению",
                    "Finish editing before switching to the attachment",
                )
                .into();
        }
        cx.notify();
        true
    }

    pub(crate) fn can_new_document_tab(&self, path: &str) -> bool {
        self.v.contains_note(path) || self.v.indexed_page_source(path)
    }

    pub(crate) fn new_document_tab(
        &mut self,
        path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self.v.contains_note(&path) {
            return self.new_note_tab(path, w, cx);
        }
        self.new_media_tab(path, Default::default(), w, cx)
    }

    pub(crate) fn new_media_tab(
        &mut self,
        path: String,
        time: vault::MediaTime,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.check_open_file(&path)?;
        let lang = self.appearance.language;
        if !self.v.indexed_page_source(&path)
            || (self.v.local_media(&path) == Some(LocalMedia::Picture) && time.is_explicit())
        {
            return Err(lang
                .text("Вложение недоступно", "Attachment unavailable")
                .into());
        }
        if self.review.is_some()
            || self.move_progress.is_some()
            || self.rename.is_some()
            || self.deleting.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
            || !self.guard_file_edit(cx)
            || !self.sync(w, cx)
        {
            return Err(lang
                .text(
                    "Завершите правку перед открытием вкладки",
                    "Finish editing before opening a tab",
                )
                .into());
        }
        self.v.explorer_target(&path)?;
        self.dismiss_picker(w, cx);
        // Keep separate instances even for two identical segments of one file.
        let page = self.make_page(
            String::new(),
            Some(path),
            time,
            LoadMode::Probe,
            Rc::new(()),
            w,
            cx,
        );
        self.install_synced_page(page, w, cx);
        w.activate_window();
        Ok(())
    }

    // Only probe explicit opens. Session previews and suspended duplicates never
    // read packets or start a playback engine.
    pub(super) fn probe_group_media(&self, page: &Page, w: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = page.video.clone() else {
            return;
        };
        let key = Rc::downgrade(&page.life);
        let window = w.window_handle();
        let v = self.v.clone();
        let job = cx.background_executor().spawn(async move {
            let result = v.has_video_track(&path);
            (path, result)
        });
        cx.spawn(async move |this, cx| {
            let (path, result) = job.await;
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |desk, cx| {
                    let Some(i) = desk.web.locate(&key) else {
                        return;
                    };
                    let old = &desk.web.items[i];
                    if !old.probing {
                        return;
                    }
                    if old.video.as_ref() != Some(&path) || !desk.v.indexed_page_source(&path) {
                        let p = &mut desk.web.items[i];
                        p.probing = false;
                        p.suspended = true;
                        p.detach_when_ready = None;
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok(true) => {
                            let mut next = desk.make_page(
                                String::new(),
                                Some(path),
                                old.time,
                                old.saved_playback
                                    .map_or(LoadMode::Page, |s| LoadMode::Resume(s, false)),
                                old.life.clone(),
                                w,
                                cx,
                            );
                            next.group = old.group.clone();
                            next.pinned = old.pinned;
                            next.remembered = old.remembered.clone();
                            let detach = old.detach_when_ready.is_some();
                            next.detach_when_ready = old.detach_when_ready;
                            next.window_placement = old.window_placement.clone();
                            desk.web.items[i] = next;
                            if detach && desk.web.items[i].portable.is_some() {
                                desk.web.items[i].detach_when_ready = None;
                                desk.detach_page(i, w, cx);
                            }
                        }
                        Ok(false) => {
                            let p = &mut desk.web.items[i];
                            p.probing = false;
                            p.audio_only = true;
                            p.saved_playback = None;
                            p.loaded = true;
                            p.message.clear();
                            if p.detach_when_ready.take().is_some() {
                                desk.detach_page(i, w, cx);
                            }
                        }
                        Err(message) => {
                            let p = &mut desk.web.items[i];
                            p.probing = false;
                            p.suspended = true;
                            p.detach_when_ready = None;
                            desk.status = message;
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub(super) fn can_open_attachment_window(&self, i: usize) -> bool {
        self.web.items.get(i).is_some_and(|p| {
            !p.suspended
                && !p.probing
                && p.host.is_none()
                && matches!(
                    p.media_kind(),
                    Some(LocalMedia::Picture | LocalMedia::Audio)
                )
                && self.v.local_media(p.destination()) == p.media_kind()
        })
    }

    pub(super) fn open_attachment_window(
        &mut self,
        i: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.can_open_attachment_window(i) {
            return Err(self
                .appearance
                .language
                .text("Вложение недоступно", "Attachment unavailable")
                .into());
        }
        let p = &self.web.items[i];
        let path = p.destination().to_owned();
        if let Some(window) = p.window_placement.clone()
            && !self.media_out.contains_key(&path)
        {
            let kind = p.media_kind().ok_or("Attachment unavailable")?;
            let saved = vault::MediaWindowState {
                window,
                audio_position: None,
                audio_segment: (kind == LocalMedia::Audio)
                    .then(|| p.time.fragment())
                    .filter(|s| !s.is_empty()),
                zoom_milli: None,
                scroll: [0; 2],
            };
            self.open_media_window(path.clone(), kind, Some(&saved), w, cx);
            if !self.media_out.contains_key(&path) {
                return Err(self.status.clone());
            }
            self.web.items[i].window_placement = None;
            Ok(())
        } else if p.media_kind() == Some(LocalMedia::Audio) {
            self.launch_audio_at(path, p.time.selection(), w, cx)
        } else {
            self.open_quick_file(&path, true, w, cx)
        }
    }

    pub(super) fn attachment_operation(&self, i: usize) -> Option<&'static str> {
        let page = self.web.items.get(i)?;
        let path = page.video.as_deref()?;
        if page.suspended
            || page.probing
            || page.host.is_some()
            || self.web_obscured()
            || !self.displayed_pages().any(|j| j == i)
            || self.v.local_media(path) != page.media_kind()
        {
            return None;
        }
        match page.media_kind()? {
            LocalMedia::Picture if self.pictures.board_image(path).is_some() => Some("expandImage"),
            LocalMedia::Audio if !self.audio.busy() => {
                Some(if self.audio.current(path, page.time) {
                    "stopAudio"
                } else {
                    "playAudio"
                })
            }
            _ => None,
        }
    }

    pub(super) fn apply_attachment_operation(
        &mut self,
        i: usize,
        op: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.attachment_operation(i) != Some(op) {
            return Err("Attachment or playback changed. Refresh the visible page");
        }
        let page = &self.web.items[i];
        let path = page.video.clone().ok_or("Attachment closed")?;
        if op == "expandImage" {
            self.show_picture(Some(path), w, cx);
        } else {
            self.play_audio(Ok(path), page.time, None, w, cx)
                .map_err(|_| "Audio unavailable")?;
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn attachment_content(&self, i: usize, cx: &Context<Self>) -> Option<Div> {
        let page = self.web.items.get(i)?;
        let path = page.video.as_deref()?;
        let lang = self.appearance.language;
        let key = Rc::downgrade(&page.life);
        let frame = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .items_center()
            .justify_center()
            .gap_2()
            .p_2();
        if page.probing {
            return Some(frame.child(lang.text("Чтение дорожек…", "Reading tracks…")));
        }
        let operation = self.attachment_operation(i);
        let epoch = self.audio.playback_epoch;
        let expected = path.to_owned();
        let body = div()
            .id(("media-page", i))
            .when_some(operation, |body, op| {
                body.cursor_pointer()
                    .hover(|d| d.bg(rgba(0x88888825)))
                    .on_click(cx.listener(move |desk, _, w, cx| {
                        let Some(index) = desk.web.locate(&key) else {
                            return;
                        };
                        if desk.web.items[index].video.as_ref() != Some(&expected)
                            || (op != "expandImage" && epoch != desk.audio.playback_epoch)
                        {
                            return;
                        }
                        if let Err(message) = desk.apply_attachment_operation(index, op, w, cx) {
                            desk.status = message.into();
                            cx.notify();
                        }
                    }))
            });
        match page.media_kind()? {
            LocalMedia::Picture => {
                let Some((image, [width, height])) = self.pictures.board_image(path) else {
                    return Some(
                        frame.child(
                            self.pictures
                                .board_error(path)
                                .unwrap_or(lang.text("Загрузка…", "Loading…"))
                                .to_owned(),
                        ),
                    );
                };
                Some(
                    frame
                        .child(
                            body.flex_1().min_h_0().w_full().child(
                                gpui::img(image)
                                    .size_full()
                                    .object_fit(gpui::ObjectFit::Contain),
                            ),
                        )
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .child(format!("{path} · {width} × {height}")),
                        ),
                )
            }
            LocalMedia::Audio => {
                let label = if self.audio.busy() {
                    lang.text("Сначала завершите запись", "Finish recording first")
                } else if self.audio.current(path, page.time) {
                    lang.text("■ Остановить", "■ Stop")
                } else {
                    lang.text("▶ Воспроизвести", "▶ Play")
                };
                Some(
                    frame
                        .children(
                            self.audio
                                .playback_error(path, page.time)
                                .map(str::to_owned),
                        )
                        .child(div().w_full().truncate().child(path.to_owned()))
                        .child(page.time.localized_range_label(lang))
                        .child(body.p_2().child(label)),
                )
            }
            _ => None,
        }
    }
}
