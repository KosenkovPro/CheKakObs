use super::*;
mod device;

struct Loading {
    token: Arc<()>,
    path: String,
    paused: bool,
}
#[derive(Default)]
pub(super) struct Audio {
    pub saving: bool,
    capture: Option<device::Capture>,
    pending: Option<vault::Recording>,
    player: Option<device::Player>,
    loading: Option<Loading>,
    #[cfg(test)]
    pub allow: bool,
}
impl Audio {
    fn clear_player(&mut self) {
        self.loading = None;
        self.player = None
    }
    #[cfg(test)]
    pub fn loading(&self) -> bool {
        self.loading.is_some()
    }
    pub fn busy(&self) -> bool {
        self.saving || self.capture.is_some() || self.pending.is_some()
    }
    #[cfg(test)]
    pub fn transport(&self) -> Option<(String, bool, u32)> {
        self.player
            .as_ref()
            .map(|p| (p.path.clone(), p.paused(), p.position()))
    }
    pub fn playing(&self) -> bool {
        self.player.is_some() || self.loading.is_some()
    }
    fn stop(&mut self) -> vault::Result<()> {
        if let Some(input) = self.capture.take() {
            let wav = input.finish()?;
            if wav.is_empty() {
                return Err("Нет аудиоданных".into());
            }
            self.pending = Some(wav)
        }
        Ok(())
    }
}
impl Desk {
    pub(super) fn can_leave_recording(&mut self, cx: &mut Context<Self>) -> bool {
        if self.audio.busy() {
            self.status = "Сохраните или отмените запись перед выходом".into();
            cx.notify();
            return false;
        }
        true
    }
    pub(super) fn poll_audio(&mut self, cx: &mut Context<Self>) {
        if let Some(rec) = &self.audio.capture {
            if let Ok(reason) = rec.errors.try_recv() {
                self.status = match self.audio.stop() {
                    Ok(()) => format!("Запись прервана · {reason} · можно сохранить фрагмент"),
                    Err(_) => format!("Запись прервана · {reason}"),
                };
            }
            cx.notify();
        }
        if self.audio.player.as_ref().is_some_and(|p| !p.paused()) {
            cx.notify()
        }
        if let Some(player) = &self.audio.player
            && let Ok(result) = player.done.try_recv()
        {
            self.audio.clear_player();
            self.status = result
                .err()
                .unwrap_or_else(|| "Воспроизведение завершено".into());
            cx.notify();
        }
    }

    pub(super) fn play_audio(
        &mut self,
        path: vault::Result<String>,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let path = path?;
        if self.audio.busy() {
            return Err("Сначала завершите запись".into());
        }
        if self.audio.player.as_ref().is_some_and(|p| p.path == path)
            || self.audio.loading.as_ref().is_some_and(|l| l.path == path)
        {
            self.audio.clear_player();
            self.status = "Воспроизведение остановлено".into();
        } else {
            self.load_audio(path, None, 0, false, cx)
        }
        Ok(())
    }
    fn load_audio(
        &mut self,
        path: String,
        version: Option<vault::AudioVersion>,
        frame: u32,
        paused: bool,
        cx: &mut Context<Self>,
    ) {
        self.audio.clear_player();
        let token = Arc::new(());
        self.audio.loading = Some(Loading {
            token: token.clone(),
            path: path.clone(),
            paused,
        });
        self.status = format!("Открытие · {path}");
        let v = self.v.clone();
        let job = cx.background_executor().spawn(async move {
            if Arc::strong_count(&token) == 1 {
                return (token, Err("Отменено".into()));
            }
            let result = v.playback_at(&path, version.as_ref(), frame);
            (token, result)
        });
        cx.spawn(async move |this, cx| {
            let (token, result) = job.await;
            let _ = this.update(cx, |s, cx| {
                if !s
                    .audio
                    .loading
                    .as_ref()
                    .is_some_and(|l| Arc::ptr_eq(&token, &l.token))
                {
                    return;
                }
                let loading = s.audio.loading.take().unwrap();
                match result.and_then(|clip| {
                    device::Player::start(loading.path, clip, frame, loading.paused)
                }) {
                    Ok(p) => {
                        s.status = if p.paused() {
                            "Пауза"
                        } else {
                            "Воспроизведение"
                        }
                        .into();
                        s.audio.player = Some(p);
                    }
                    Err(e) => s.status = e,
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }
    pub(super) fn record_action(
        &mut self,
        c: Cmd,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.enabled(&c) {
            return Err("Диктофон недоступен".into());
        }
        match c {
            Cmd::RecoverRecording => {
                let clip = self.v.recover_recording()?;
                self.audio.clear_player();
                self.audio.pending = Some(clip);
                self.status = "Восстановлен фрагмент · выберите заметку и сохраните запись".into();
            }
            Cmd::StartRecording => {
                if !self.sync(w, cx) {
                    return Err("Сначала сохраните изменения".into());
                }
                let t = &self.tabs[self.active];
                self.v.check_recording_target(&t.n.path, &t.n.rev)?;
                self.audio.clear_player();
                #[cfg(test)]
                let source = Some(self.audio.allow);
                #[cfg(not(test))]
                let source = None;
                self.audio.capture = Some(device::Capture::start(&self.v, source)?);
                self.status = "Идёт запись звука".into();
            }
            Cmd::CancelRecording => {
                if let Some(capture) = self.audio.capture.take() {
                    drop(capture.finish()?);
                }
                self.audio.pending = None;
                self.status = "Запись отменена".into();
            }
            Cmd::StopRecording => {
                self.audio.stop()?;
                let t = self
                    .tabs
                    .get(self.active)
                    .ok_or("Откройте заметку для вставки записи")?;
                if self.special_view() || self.graph.is_some() || t.popout.is_some() {
                    return Err("Выберите заметку в основном окне и сохраните запись".into());
                }
                if t.conflict.is_some()
                    || t.e.read(cx).is_composing()
                    || self.v.changed(&t.n.path, &t.n.rev)
                {
                    return Err("Проверьте изменения заметки и повторите сохранение записи".into());
                }
                if !self.sync(w, cx) {
                    return Err("Разрешите конфликт и сохраните запись".into());
                }
                let t = &self.tabs[self.active];
                self.v.check_recording_target(&t.n.path, &t.n.rev)?;
                let mut audio = self.audio.pending.take().ok_or("Нет записи")?;
                let expected = (t.e.entity_id(), t.n.path.clone(), t.n.rev.clone());
                let v = self.v.clone();
                let window = w.window_handle();
                self.audio.saving = true;
                let job = cx.background_executor().spawn(async move {
                    let copy = v.prepare_recording(&mut audio);
                    (audio, copy)
                });
                cx.spawn_in(w, async move |this, cx| {
                    let (audio, copy) = job.await;
                    let _ = window.update(cx, |_, w, cx| {
                        let _ = this.update(cx, |s, cx| {
                            s.audio.saving = false;
                            s.audio.pending = Some(audio);
                            if let Err(e) = copy
                                .and_then(|prepared| s.insert_recording(expected, prepared, w, cx))
                            {
                                s.status = e;
                            }
                            cx.notify();
                        });
                    });
                })
                .detach();
            }
            Cmd::PausePlayback => {
                if let Some(l) = &mut self.audio.loading {
                    l.paused = !l.paused
                }
                if let Some(p) = &self.audio.player {
                    p.toggle();
                    self.status = if p.paused() {
                        "Пауза"
                    } else {
                        "Воспроизведение"
                    }
                    .into()
                }
            }

            Cmd::SeekPlayback(frame) => {
                if let Some(p) = &self.audio.player {
                    self.load_audio(
                        p.path.clone(),
                        Some(p.version.clone()),
                        frame.min(p.frames() - 1),
                        p.paused(),
                        cx,
                    )
                }
            }
            Cmd::StopPlayback => {
                self.audio.clear_player();
                self.status = "Воспроизведение остановлено".into();
            }
            _ => {}
        }
        Ok(())
    }
    fn insert_recording(
        &mut self,
        expected: (EntityId, String, String),
        prepared: vault::PreparedRecording,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let changed = "Цель изменилась. Выберите заметку и повторите сохранение";
        let t = self.tabs.get(self.active).ok_or(changed)?;
        if self.special_view()
            || self.graph.is_some()
            || t.e.entity_id() != expected.0
            || t.n.path != expected.1
            || t.n.rev != expected.2
            || t.conflict.is_some()
            || t.popout.is_some()
            || t.e.read(cx).is_composing()
            || t.e.read(cx).value().as_ref() != t.n.text
        {
            return Err(changed.into());
        }
        self.v.check_recording_target(&t.n.path, &t.n.rev)?;
        let file = Arc::make_mut(&mut self.v).commit_recording(prepared)?;
        self.audio.pending = None;
        let link = self
            .v
            .new_link(&t.n.path, &file, "", None, self.workspace.links)
            .map_err(|e| format!("{file} сохранён · {e}"))?;
        let addition = vault::recording_embed(&t.n.text, &link);
        let end = t.n.text.len();
        t.e.update(cx, |e, cx| {
            e.set_selected_range(end..end, cx);
            e.replace(addition, w, cx);
        });
        self.focus_document(w, cx);
        let saved = self.sync(w, cx);
        self.refresh(cx);
        self.status = if saved {
            format!("{file} · Ctrl+Z отменяет вставку ссылки")
        } else {
            format!("{file} сохранён · проверьте ссылку и конфликт заметки")
        };
        Ok(())
    }
    pub(super) fn audio_bar(&self, compact: bool, cx: &Context<Self>) -> Div {
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_3()
            .bg(self.panel());
        if let Some(l) = &self.audio.loading {
            return bar
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .child(format!("Открытие · {}", l.path)),
                )
                .child(self.btn(151003, "Стоп".into(), Cmd::StopPlayback, cx));
        }
        if self.audio.saving {
            return bar.py_2().child("Сохранение и проверка аудиозаписи…");
        }
        if let Some(p) = &self.audio.player {
            let at = p.position();
            let end = p.frames();
            let time = |frame: u32| {
                let sec = frame / p.source_rate();
                format!("{}:{:02}", sec / 60, sec % 60)
            };
            let progress = at as f32 / end as f32;
            let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
            let measure = bounds.clone();
            let path = p.path.clone();
            let track = div()
                .id("playback-track")
                .relative()
                .flex_1()
                .min_w(px(48.))
                .h(px(24.))
                .flex()
                .items_center()
                .cursor_pointer()
                .child(
                    canvas(
                        move |b, _, _| {
                            measure.set(b);
                            #[cfg(test)]
                            crate::smoke::AUDIO_TRACK.with(|p| p.set(Some(b.center())));
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(5.))
                        .rounded_full()
                        .bg(self.selected())
                        .child(
                            div()
                                .h_full()
                                .w(relative(progress))
                                .rounded_full()
                                .bg(self.accent()),
                        ),
                )
                .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                    let b = bounds.get();
                    if b.size.width > px(0.)
                        && s.audio.player.as_ref().is_some_and(|p| p.path == path)
                    {
                        let ratio = (f32::from(event.position().x - b.left())
                            / f32::from(b.size.width))
                        .clamp(0., 1.);
                        s.action(Cmd::SeekPlayback((ratio * end as f32) as u32), w, cx);
                    }
                }));
            if compact {
                return bar
                    .text_sm()
                    .py_1()
                    .child(self.btn(
                        151004,
                        if p.paused() { "▶" } else { "Ⅱ" }.into(),
                        Cmd::PausePlayback,
                        cx,
                    ))
                    .child(time(at))
                    .child(track)
                    .child(time(end))
                    .child(self.btn(151003, "Стоп".into(), Cmd::StopPlayback, cx));
            }
            return bar
                .text_sm()
                .py_1()
                .child(div().flex_1().min_w_0().truncate().child(p.path.clone()))
                .child(
                    self.btn(
                        151004,
                        if p.paused() {
                            "▶ Играть"
                        } else {
                            "Ⅱ Пауза"
                        }
                        .into(),
                        Cmd::PausePlayback,
                        cx,
                    ),
                )
                .child(self.btn(
                    151005,
                    "−10 с".into(),
                    Cmd::SeekPlayback(at.saturating_sub(10 * p.source_rate())),
                    cx,
                ))
                .child(time(at))
                .child(track)
                .child(time(end))
                .child(self.btn(
                    151006,
                    "+10 с".into(),
                    Cmd::SeekPlayback(at.saturating_add(10 * p.source_rate())),
                    cx,
                ))
                .child(self.btn(151003, "Стоп".into(), Cmd::StopPlayback, cx));
        }
        let (seconds, label, action) = if let Some(input) = &self.audio.capture {
            (input.seconds(), "●  Идёт запись", "Остановить и вставить")
        } else {
            (
                self.audio.pending.as_ref().map_or(0, |p| p.seconds()),
                "Запись остановлена",
                "Сохранить и вставить",
            )
        };
        let name = self
            .tabs
            .get(self.active)
            .filter(|t| !self.special_view() && self.graph.is_none() && t.popout.is_none())
            .map_or("Выберите заметку", |t| &t.n.path);
        bar.child(
            div()
                .text_color(rgb(if self.appearance.light {
                    0xae2346
                } else {
                    0xff8094
                }))
                .child(format!("{label}  {:02}:{:02}", seconds / 60, seconds % 60)),
        )
        .child(div().min_w_0().flex_1().truncate().child(name.to_owned()))
        .child(self.btn(151001, action.into(), Cmd::StopRecording, cx))
        .child(self.btn(151002, "Отменить запись".into(), Cmd::CancelRecording, cx))
    }
}
