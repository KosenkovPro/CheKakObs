use super::*;
mod controls;
mod device;
mod inputs;
pub(crate) use controls::{Bar, PlaybackSession};
pub(super) use device::VideoSound;
pub(crate) use inputs::Microphone;

fn playback_status(lang: vault::UiLanguage, paused: bool) -> &'static str {
    if paused {
        lang.text("Пауза", "Paused")
    } else {
        lang.text("Воспроизведение", "Playing")
    }
}

// An asynchronous container probe follows the latest requested occurrence.
// If that occurrence disappears, never fall back to opening an unrelated tab.
enum ProbeDestination {
    Tab,
    Main(web::Anchor),
    Window(web::WindowAnchor),
}
// An action may be delivered after the recorder bar was drawn, or deferred
// from another window. Never apply it to a new capture or a different editor.
pub(super) struct RecordingIntent {
    epoch: std::sync::Weak<()>,
    note: Option<(EntityId, String, String)>,
    host: Option<AnyWindowHandle>,
    binds_note: bool,
}

impl RecordingIntent {
    pub(super) fn current(&self, desk: &Desk) -> bool {
        if !self.epoch.ptr_eq(&desk.audio.capture_stamp()) {
            return false;
        }
        if !self.binds_note {
            return true;
        }
        match (&self.note, desk.recording_tab(self.host)) {
            (None, None) => true,
            (Some((id, path, rev)), Some(t)) => {
                *id == t.e.entity_id() && path == &t.n.path && rev == &t.n.rev
            }
            _ => false,
        }
    }
}

struct RecordingTarget {
    editor: EntityId,
    path: String,
    revision: String,
    host: Option<AnyWindowHandle>,
    folder: String,
    format: vault::RecordingFormat,
    links: vault::LinkFormat,
}

enum AudioStart {
    Beginning,
    Seek(vault::AudioVersion, u32, u32),
    Resume(vault::AudioPosition),
}

struct Loading {
    position: Option<vault::AudioPosition>,
    destination: ProbeDestination,
    token: Arc<()>,
    path: String,
    paused: bool,
}
#[derive(Default)]
pub(super) struct Audio {
    pub saving: bool,
    pub(super) inputs: inputs::Inputs,
    origin: Option<(EntityId, String)>,
    owner: Option<AnyWindowHandle>,
    pub(super) notice: String,
    capture: Option<device::Capture>,
    capture_epoch: Arc<()>,
    peak: u32,
    pending: Option<vault::Recording>,
    player: Option<device::Player>,
    level: controls::Level,
    session: Arc<()>,
    pub(super) playback_epoch: u64,
    failure: Option<(String, vault::MediaTime, String)>,
    segment: vault::MediaTime,
    pub(super) anchor: Option<web::Anchor>,
    pub(super) window: Option<web::WindowAnchor>,
    first: u32,
    loading: Option<Loading>,
    #[cfg(test)]
    pub allow: bool,
}
impl Audio {
    fn matches(&self, t: &Tab) -> bool {
        self.origin
            .as_ref()
            .is_none_or(|(id, path)| *id == t.e.entity_id() && *path == t.n.path)
    }
    pub(super) fn capture_stamp(&self) -> std::sync::Weak<()> {
        Arc::downgrade(&self.capture_epoch)
    }
    fn recording_seconds(&self) -> Option<u32> {
        self.capture
            .as_ref()
            .map(|c| c.seconds())
            .or_else(|| self.pending.as_ref().map(|clip| clip.seconds()))
    }
    pub(super) fn recording_info(&self, enabled: bool) -> serde_json::Value {
        let phase = if self.saving {
            "saving"
        } else if let Some(input) = &self.capture {
            if input.paused() {
                "paused"
            } else {
                "recording"
            }
        } else if self.pending.is_some() {
            "pending"
        } else {
            "idle"
        };
        let timing = self
            .capture
            .as_ref()
            .map(|c| (c.frame_count(), c.rate))
            .or_else(|| {
                self.pending
                    .as_ref()
                    .map(|clip| (clip.frame_count(), clip.rate))
            });
        serde_json::json!({
            "enabled": enabled,
            "microphones": self.inputs.info(enabled && !self.busy()),
            "phase": phase,
            "seconds": timing.map(|(frames, rate)| frames / rate),
            "durationMs": timing.map(|(frames, rate)| u64::from(frames) * 1000 / u64::from(rate)),
            "frames": timing.map(|(frames, _)| frames),
            "sampleRate": timing.map(|(_, rate)| rate),
            "recoveredTailBytes": self.pending.as_ref().and_then(vault::Recording::recovered_tail_bytes),
            "inputChannels": self.capture.as_ref().map(|c| c.input_channels),
            "inputFormat": self.capture.as_ref().map(|c| c.input_format.to_string()),
            "origin": self.origin.as_ref().filter(|_| self.busy()).map(|(_, path)| path),
            "canPause": enabled && self.can_pause_recording(true),
            "canResume": enabled && self.can_pause_recording(false),
            "canStop": enabled && self.busy() && !self.saving,
            "canCancel": enabled && self.busy() && !self.saving,
            "hasNotice": !self.notice.is_empty() && self.busy()
        })
    }
    pub(super) fn can_pause_recording(&self, pause: bool) -> bool {
        !self.saving && self.capture.as_ref().is_some_and(|c| c.paused() != pause)
    }
    pub(super) fn pause_button(&self, lang: vault::UiLanguage) -> Option<(&'static str, Cmd)> {
        let paused = self.capture.as_ref()?.paused();
        let label = if paused {
            lang.text("Продолжить", "Resume")
        } else {
            lang.text("Пауза", "Pause")
        };
        Some((label, Cmd::PauseRecording(!paused)))
    }
    pub(super) fn recording_label(
        &self,
        tab: Option<&Tab>,
        lang: vault::UiLanguage,
    ) -> (String, &'static str) {
        let live = self.capture.is_some();
        let seconds = self.recording_seconds().unwrap_or(0);
        let same = tab.is_some_and(|t| self.matches(t));
        let action = match (live, same, tab.is_some()) {
            (true, true, _) => lang.text("Остановить и вставить", "Stop and insert"),
            (true, false, true) => lang.text("Остановить и вставить сюда", "Stop and insert here"),
            (true, false, false) => lang.text("Остановить", "Stop"),
            (false, false, true) => lang.text("Вставить сюда", "Insert here"),
            _ => lang.text("Сохранить и вставить", "Save and insert"),
        };
        let state = if self.capture.as_ref().is_some_and(|c| c.paused()) {
            lang.text("Ⅱ Пауза", "Ⅱ Paused")
        } else if live {
            lang.text("● Запись", "● Recording")
        } else {
            lang.text("Остановлено", "Stopped")
        };
        let origin = self
            .origin
            .as_ref()
            .map(|(_, p)| p.as_str())
            .unwrap_or(lang.text("Восстановлено", "Recovered"));
        let target = if (!same || self.origin.is_none()) && (!live || tab.is_some()) {
            format!(
                " → {}",
                tab.map_or(
                    lang.text("Выберите заметку", "Select a note"),
                    |t| t.n.path.as_str()
                )
            )
        } else {
            String::new()
        };
        let duration = if seconds >= 3600 {
            format!(
                "{}:{:02}:{:02}",
                seconds / 3600,
                seconds / 60 % 60,
                seconds % 60
            )
        } else {
            format!("{:02}:{:02}", seconds / 60, seconds % 60)
        };
        let partial = self
            .pending
            .as_ref()
            .and_then(vault::Recording::recovered_tail_bytes)
            .is_some_and(|bytes| bytes > 0);
        let prefix = if partial {
            lang.text("Фрагмент · ", "Partial · ")
        } else {
            ""
        };
        (
            format!("{prefix}{state} {duration} · {origin}{target}"),
            action,
        )
    }
    pub(super) fn level_meter(&self) -> Option<Div> {
        self.capture.as_ref().filter(|c| !c.paused())?;
        let db = 20. * ((self.peak.max(1) as f32) / 32768.).log10();
        let level = ((db + 60.) / 60.).clamp(0., 1.);
        let color = if db >= -1. {
            0xe34860
        } else if db >= -9. {
            0xe2a648
        } else {
            0x42b38b
        };
        Some(
            div()
                .flex_none()
                .w(px(60.))
                .h(px(7.))
                .rounded_md()
                .overflow_hidden()
                .bg(rgba(0x88888855))
                .child(div().h_full().w(relative(level)).bg(rgb(color))),
        )
    }
    fn clear_player(&mut self) {
        self.session = Arc::new(());
        self.playback_epoch = self.playback_epoch.wrapping_add(1);
        self.failure = None;
        self.loading = None;
        self.anchor = None;
        self.window = None;
        self.player = None
    }
    #[cfg(test)]
    pub fn loading(&self) -> bool {
        self.loading.is_some()
    }
    pub(super) fn capturing(&self) -> bool {
        self.capture.is_some()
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
    pub(super) fn playing_source(&self) -> Option<(&str, u64)> {
        let p = self.player.as_ref()?;
        (!p.paused()).then_some((p.path.as_str(), self.playback_epoch))
    }
    pub(super) fn resume_position(
        &self,
        path: &str,
        time: vault::MediaTime,
    ) -> Option<vault::AudioPosition> {
        if !self.current(path, time) {
            return None;
        }
        if let Some(loading) = &self.loading {
            return loading.position.filter(|p| p.valid(time));
        }
        let player = self.player.as_ref()?;
        let frame = player.position();
        if frame >= player.frames() {
            return None;
        }
        player
            .version
            .position(frame, player.source_rate())
            .filter(|p| p.valid(time))
    }
    pub(super) fn current_path(&self) -> Option<&str> {
        self.player
            .as_ref()
            .map(|p| p.path.as_str())
            .or_else(|| self.loading.as_ref().map(|l| l.path.as_str()))
    }
    pub(super) fn current(&self, path: &str, time: vault::MediaTime) -> bool {
        if self.segment != time {
            return false;
        }
        self.player.as_ref().is_some_and(|p| p.path == path)
            || self.loading.as_ref().is_some_and(|l| l.path == path)
    }
    pub(super) fn bind_video_probe(&mut self, reader: web::WindowAnchor) {
        if let Some(loading) = &mut self.loading {
            loading.destination = ProbeDestination::Window(reader);
        }
    }
    pub(super) fn move_inline_playback(&mut self, anchor: web::Anchor) {
        self.window = None;
        self.anchor = Some(anchor.clone());
        if let Some(loading) = &mut self.loading {
            loading.destination = ProbeDestination::Main(anchor);
        }
    }
    pub(super) fn playback_error(&self, path: &str, time: vault::MediaTime) -> Option<&str> {
        self.failure.as_ref().and_then(|(file, segment, error)| {
            (file == path && *segment == time).then_some(error.as_str())
        })
    }
    pub(super) fn can_copy_time(&self) -> bool {
        self.player.is_some()
    }
    pub fn playing(&self) -> bool {
        self.player.is_some() || self.loading.is_some()
    }
    pub(super) fn stop_window_capture(&mut self, h: AnyWindowHandle) -> Option<String> {
        if self.owner != Some(h) || self.capture.is_none() {
            return None;
        }
        Some(match self.stop() {
            Ok(()) => "Окно закрыто. Запись остановлена, выберите заметку для вставки".into(),
            Err(e) => e,
        })
    }
    fn stop(&mut self) -> vault::Result<()> {
        self.owner = None;
        if let Some(input) = self.capture.take() {
            self.capture_epoch = Arc::new(());
            let (wav, interruption) = input.finish()?;
            if wav.is_empty() {
                return Err(interruption.unwrap_or_else(|| "Нет аудиоданных".into()));
            }
            self.pending = Some(wav);
            if let Some(reason) = interruption {
                let message = format!("Запись прервана · {reason} · можно сохранить фрагмент");
                self.notice.clone_from(&message);
                return Err(message);
            }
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
            self.audio.peak = rec.take_peak();
            if let Ok(reason) = rec.errors.try_recv() {
                self.status = match self.audio.stop() {
                    Ok(()) => format!("Запись прервана · {reason} · можно сохранить фрагмент"),
                    Err(message) if self.audio.pending.is_some() => message,
                    Err(_) => format!("Запись прервана · {reason}"),
                };
                self.audio.notice = self.status.clone();
            }
            cx.notify();
        }
        if self.audio.player.as_ref().is_some_and(|p| !p.paused()) {
            cx.notify()
        }
        if let Some(player) = &self.audio.player
            && let Ok(result) = player.done.try_recv()
        {
            let failure = result
                .as_ref()
                .err()
                .map(|message| (player.path.clone(), self.audio.segment, message.clone()));
            let window = self.audio.window.take();
            self.audio.clear_player();
            if failure.is_some() {
                self.audio.window = window;
            }
            self.audio.failure = failure;
            self.status = result.err().unwrap_or_else(|| {
                self.appearance
                    .language
                    .text("Воспроизведение завершено", "Playback finished")
                    .into()
            });
            cx.notify();
        }
    }

    pub(super) fn play_audio(
        &mut self,
        path: vault::Result<String>,
        time: vault::MediaTime,
        anchor: Option<web::Anchor>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.begin_audio(path?, time, anchor, None, w, cx)
    }
    pub(super) fn begin_audio(
        &mut self,
        path: String,
        time: vault::MediaTime,
        anchor: Option<web::Anchor>,
        resume: Option<vault::AudioPosition>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.check_open_file(&path)?;
        if self.audio.busy() {
            return Err(self
                .appearance
                .language
                .text("Сначала завершите запись", "Finish recording first")
                .into());
        }
        if self.audio.current(&path, time) {
            self.audio.clear_player();
            self.status = self
                .appearance
                .language
                .text("Воспроизведение остановлено", "Playback stopped")
                .into();
        } else {
            self.visit_document(&path);
            self.audio.segment = time;
            self.load_audio(
                path,
                resume.map_or(AudioStart::Beginning, AudioStart::Resume),
                false,
                anchor,
                w,
                cx,
            )
        }
        Ok(())
    }
    fn load_audio(
        &mut self,
        path: String,
        start: AudioStart,
        paused: bool,
        anchor: Option<web::Anchor>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (version, frame, resume, position) = match start {
            AudioStart::Beginning => (None, 0, None, None),
            AudioStart::Resume(position) => (None, 0, Some(position), Some(position)),
            AudioStart::Seek(version, frame, rate) => {
                let position = version.position(frame, rate);
                (Some(version), frame, None, position)
            }
        };
        let window_anchor = if version.is_some() {
            self.audio.window.take()
        } else {
            None
        };
        self.audio.clear_player();
        self.audio.window = window_anchor;
        // Keep the row reserved during a seek. A stale snapshot is discarded
        // by the parent before the editor lays out its spacers.
        self.audio.anchor = anchor.clone();
        let token = Arc::new(());
        self.audio.loading = Some(Loading {
            position,
            destination: anchor.map_or(ProbeDestination::Tab, ProbeDestination::Main),
            token: token.clone(),
            path: path.clone(),
            paused,
        });
        self.status = format!(
            "{} · {path}",
            self.appearance.language.text("Открытие", "Opening")
        );
        let v = self.v.clone();
        let time = self.audio.segment;
        let job = cx.background_executor().spawn(async move {
            if Arc::strong_count(&token) == 1 {
                return (token, Err("Отменено".into()));
            }
            if version.is_none() && vault::mixed_container(&path) {
                match v.has_video_track(&path) {
                    Ok(true) if resume.is_some() => {
                        return (token, Err("Тип вложения изменился".into()));
                    }
                    Ok(true) => return (token, Ok(None)),
                    Ok(false) => {}
                    Err(e) => return (token, Err(e)),
                }
            }
            let result = v
                .playback_at(&path, version.as_ref(), 0)
                .and_then(|mut clip| {
                    let (first, end) = time.frames(clip.rate, clip.frames)?;
                    let start = match resume {
                        Some(pos) => pos.checked_frame(&clip, time)?,
                        None => frame.clamp(first, end - 1),
                    };
                    clip.frames = end;
                    if start != 0 {
                        clip.seek_frame(start)?;
                    }
                    Ok(Some((clip, start, first)))
                });
            (token, result)
        });
        let window = w.window_handle();
        cx.spawn_in(w, async move |this, cx| {
            let (token, result) = job.await;
            let _ = window.update(cx, |_, w, cx| {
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
                    let result = match result {
                        Ok(None) => {
                            s.audio.anchor = None;
                            s.audio.window = None;
                            s.status.clear();
                            match loading.destination {
                                ProbeDestination::Window(reader) => {
                                    reader.open_later(loading.path, time, cx)
                                }
                                ProbeDestination::Main(anchor) => {
                                    s.play_inline(anchor, loading.path, time, w, cx)
                                }
                                ProbeDestination::Tab => s.open_video(loading.path, time, w, cx),
                            }
                            cx.notify();
                            return;
                        }
                        Ok(Some(audio)) => Ok(audio),
                        Err(e) => Err(e),
                    };
                    match result.and_then(|(clip, start, first)| {
                        s.audio.first = first;
                        device::Player::start(
                            loading.path.clone(),
                            clip,
                            start,
                            loading.paused,
                            s.audio.level.gain.clone(),
                        )
                    }) {
                        Ok(p) => {
                            s.status = playback_status(s.appearance.language, p.paused()).into();
                            s.clear_audio_resume(&loading.path, time);
                            s.audio.player = Some(p);
                        }
                        Err(e) => {
                            s.audio.anchor = None;
                            s.audio.failure = Some((loading.path, time, e.clone()));
                            s.status = e;
                        }
                    }
                    cx.notify()
                });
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
        self.record_in(c, None, w, cx)
    }
    pub(super) fn recording_intent(
        &self,
        cmd: &Cmd,
        host: Option<AnyWindowHandle>,
    ) -> Option<RecordingIntent> {
        let binds_note = match cmd {
            Cmd::StartRecording | Cmd::StopRecording => true,
            Cmd::CancelRecording | Cmd::PauseRecording(_) | Cmd::RecoverRecording => false,
            _ => return None,
        };
        let note = if binds_note {
            self.recording_tab(host)
                .map(|t| (t.e.entity_id(), t.n.path.clone(), t.n.rev.clone()))
        } else {
            None
        };
        Some(RecordingIntent {
            epoch: self.audio.capture_stamp(),
            note,
            host,
            binds_note,
        })
    }

    pub(super) fn recording_tab(&self, window: Option<AnyWindowHandle>) -> Option<&Tab> {
        let tab = match window {
            Some(h) => {
                if self
                    .window_blanks
                    .get(&h.window_id())
                    .is_some_and(|v| v.contains(&true))
                    || self.window_slides.contains_key(&h.window_id())
                {
                    return None;
                }
                self.window_tab(h)?
            }
            None => {
                if self.special_view() || self.graph.is_some() {
                    return None;
                }
                self.tabs.get(self.active).filter(|t| t.popout.is_none())?
            }
        };
        (!tab.opening).then_some(tab)
    }
    pub(super) fn record_in(
        &mut self,
        c: Cmd,
        host: Option<AnyWindowHandle>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if matches!(
            c,
            Cmd::StartRecording
                | Cmd::StopRecording
                | Cmd::CancelRecording
                | Cmd::RecoverRecording
                | Cmd::PauseRecording(_)
        ) && (!self.workspace.recorder || self.audio.saving)
        {
            return Err("Диктофон недоступен".into());
        }
        if matches!(c, Cmd::StartRecording | Cmd::RecoverRecording) && self.audio.busy() {
            return Err("Уже есть запись".into());
        }
        if matches!(
            c,
            Cmd::StartRecording | Cmd::StopRecording | Cmd::CancelRecording | Cmd::RecoverRecording
        ) {
            self.audio.notice.clear();
        }
        match c {
            Cmd::RecoverRecording => {
                let mut clip = self.v.recover_recording()?;
                clip.preserve_draft();
                self.audio.clear_player();
                self.audio.origin = None;
                self.audio.capture_epoch = Arc::new(());
                let lang = self.appearance.language;
                self.status = if let Some(bytes) = clip.recovered_tail_bytes().filter(|n| *n > 0) {
                    let message = format!(
                        "{} · {bytes} {}",
                        lang.text(
                            "Восстановлен подтверждённый фрагмент",
                            "Recovered the last confirmed recording"
                        ),
                        lang.text(
                            "байт в конце исключено",
                            "unconfirmed trailing bytes omitted"
                        )
                    );
                    self.audio.notice.clone_from(&message);
                    message
                } else {
                    lang.text(
                        "Восстановлен фрагмент · выберите заметку и сохраните запись",
                        "Recording recovered · choose a note and save the recording",
                    )
                    .into()
                };
                self.audio.pending = Some(clip);
            }
            Cmd::StartRecording => {
                let t = self
                    .recording_tab(host)
                    .ok_or("Откройте заметку для записи")?;
                let id = t.e.entity_id();
                if t.conflict.is_some()
                    || t.e.read(cx).is_composing()
                    || !t.e.read(cx).is_editable()
                    || self.move_progress.is_some()
                    || self.review.is_some()
                    || !self.sync_one_note(id, w, cx)
                {
                    return Err("Сначала завершите ввод и сохраните заметку".into());
                }
                let t = self
                    .recording_tab(host)
                    .filter(|t| t.e.entity_id() == id)
                    .ok_or("Заметка изменилась")?;
                self.v.check_recording_target(&t.n.path, &t.n.rev)?;
                let origin = (id, t.n.path.clone());
                self.audio.clear_player();
                #[cfg(test)]
                let source = Some(self.audio.allow);
                #[cfg(not(test))]
                let source = None;
                self.audio.capture = Some(device::Capture::start_on(
                    &self.v,
                    source,
                    self.audio.inputs.selected.as_deref(),
                )?);
                self.audio.capture_epoch = Arc::new(());
                self.audio.origin = Some(origin);
                self.audio.owner = host;
                self.audio.peak = 0;
                self.status = "Идёт запись звука".into();
            }
            Cmd::PauseRecording(pause) => {
                let input = self.audio.capture.as_ref().ok_or("Запись не запущена")?;
                input.set_paused(pause)?;
                self.audio.capture_epoch = Arc::new(());
                self.audio.peak = 0;
                self.audio.notice.clear();
                self.status = if pause {
                    self.appearance
                        .language
                        .text("Запись приостановлена", "Recording paused")
                } else {
                    self.appearance
                        .language
                        .text("Запись продолжена", "Recording resumed")
                }
                .into();
                cx.notify();
            }
            Cmd::CancelRecording => {
                self.audio.capture_epoch = Arc::new(());
                self.audio.owner = None;
                self.audio.origin = None;
                let clip = if let Some(capture) = self.audio.capture.take() {
                    Some(capture.finish()?.0)
                } else {
                    self.audio.pending.take()
                };
                if let Some(clip) = clip {
                    clip.discard()
                        .map_err(|e| format!("Не удалось удалить черновик записи · {e}"))?;
                }
                self.status = "Запись отменена".into();
            }
            Cmd::StopRecording => {
                // Stop targets the active note in the window issuing the command.
                // Keep the clip pending if that note is unavailable or changes.
                self.audio.stop()?;
                let t = self
                    .recording_tab(host)
                    .ok_or("Запись остановлена. Выберите заметку для вставки")?;
                let id = t.e.entity_id();
                if t.conflict.is_some()
                    || t.e.read(cx).is_composing()
                    || !t.e.read(cx).is_editable()
                    || self.v.changed(&t.n.path, &t.n.rev)
                    || self.move_progress.is_some()
                    || self.review.is_some()
                {
                    return Err("Проверьте изменения заметки и повторите сохранение записи".into());
                }
                if !self.sync_one_note(id, w, cx) {
                    return Err("Разрешите конфликт и сохраните запись".into());
                }
                let t = self
                    .recording_tab(host)
                    .filter(|t| t.e.entity_id() == id)
                    .ok_or("Заметка изменилась")?;
                self.v.check_recording_target(&t.n.path, &t.n.rev)?;
                let expected = RecordingTarget {
                    editor: id,
                    path: t.n.path.clone(),
                    revision: t.n.rev.clone(),
                    host,
                    folder: self.workspace.attachment_folder.clone(),
                    format: self.workspace.recording_format,
                    links: self.workspace.links,
                };
                let mut audio = self.audio.pending.take().ok_or("Нет записи")?;
                let v = self.v.clone();
                let window = w.window_handle();
                self.audio.capture_epoch = Arc::new(());
                self.audio.saving = true;
                let format = expected.format;
                let job = cx.background_executor().spawn(async move {
                    let copy = v.prepare_recording_as(&mut audio, format);
                    (audio, copy)
                });
                let stamp = self.audio.capture_stamp();
                cx.spawn(async move |this, cx| {
                    let (audio, copy) = job.await;
                    // Return ownership before touching the destination window. If
                    // the editor closed, a surviving desk can still save the clip.
                    let accepted = this.update(cx, |s, cx| {
                        if !s.audio.saving || !stamp.ptr_eq(&s.audio.capture_stamp()) {
                            return None;
                        }
                        s.audio.capture_epoch = Arc::new(());
                        s.audio.saving = false;
                        s.audio.pending = Some(audio);
                        s.status = match &copy {
                            Err(error) => error.clone(),
                            Ok(_) => s
                                .appearance
                                .language
                                .text(
                                    "Выберите заметку и повторите сохранение записи",
                                    "Choose a note and retry saving the recording",
                                )
                                .into(),
                        };
                        s.audio.notice = s.status.clone();
                        cx.notify();
                        Some(s.audio.capture_stamp())
                    });
                    let Ok(Some(active)) = accepted else { return };
                    let Ok(prepared) = copy else { return };
                    let _ = window.update(cx, |_, w, cx| {
                        let _ = this.update(cx, |s, cx| {
                            if !active.ptr_eq(&s.audio.capture_stamp()) || s.audio.pending.is_none()
                            {
                                return;
                            }
                            if let Err(e) = s.insert_recording(expected, prepared, w, cx) {
                                s.status = e;
                            }
                            s.audio.notice = s.status.clone();
                            cx.notify();
                        });
                    });
                })
                .detach();
            }
            Cmd::CopyAudioTime => {
                if let Some(p) = &self.audio.player {
                    let text = self.v.clipboard_audio_time(
                        &p.path,
                        p.position().min(p.frames() - 1),
                        p.source_rate(),
                        self.workspace.links.markdown,
                    )?;
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.status = self
                        .appearance
                        .language
                        .text(
                            "Ссылка на текущий момент скопирована",
                            "Timestamp link copied",
                        )
                        .into();
                }
            }
            Cmd::PausePlayback => {
                if let Some(l) = &mut self.audio.loading {
                    l.paused = !l.paused
                }
                if let Some(p) = &self.audio.player {
                    p.toggle();
                    self.audio.playback_epoch = self.audio.playback_epoch.wrapping_add(1);
                    self.status = playback_status(self.appearance.language, p.paused()).into()
                }
            }

            Cmd::SeekPlayback(frame) => {
                if let Some(p) = &self.audio.player {
                    self.load_audio(
                        p.path.clone(),
                        AudioStart::Seek(
                            p.version.clone(),
                            frame.min(p.frames() - 1),
                            p.source_rate(),
                        ),
                        p.paused(),
                        self.audio.anchor.clone(),
                        w,
                        cx,
                    )
                }
            }
            Cmd::StopPlayback => {
                self.audio.clear_player();
                self.status = self
                    .appearance
                    .language
                    .text("Воспроизведение остановлено", "Playback stopped")
                    .into();
            }
            _ => {}
        }
        Ok(())
    }
    fn insert_recording(
        &mut self,
        expected: RecordingTarget,
        prepared: vault::PreparedRecording,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let changed = "Цель изменилась. Выберите заметку и повторите сохранение";
        let t = self.recording_tab(expected.host).ok_or(changed)?;
        if self.move_progress.is_some()
            || self.review.is_some()
            || !t.e.read(cx).is_editable()
            || t.e.entity_id() != expected.editor
            || t.n.path != expected.path
            || t.n.rev != expected.revision
            || t.conflict.is_some()
            || t.popout != expected.host
            || self.workspace.attachment_folder != expected.folder
            || self.workspace.recording_format != expected.format
            || self.workspace.links != expected.links
            || t.e.read(cx).is_composing()
            || t.e.read(cx).value().as_ref() != t.n.text
        {
            return Err(changed.into());
        }
        self.v.check_recording_target(&t.n.path, &t.n.rev)?;
        let editor = t.e.clone();
        let end = t.n.text.len();
        let (file, link) = Arc::make_mut(&mut self.v).commit_recording_in(
            prepared,
            &expected.folder,
            Some((&expected.path, expected.links)),
        )?;
        // The attachment is already durable. A cleanup error must not cause
        // a second publication or prevent the intended link from being inserted.
        let cleanup = self
            .audio
            .pending
            .take()
            .map(vault::Recording::discard)
            .transpose();
        self.audio.origin = None;
        let t = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == expected.editor)
            .ok_or(changed)?;
        let addition = vault::recording_embed(&t.n.text, &link);
        self.in_note_window(t, w, cx, |window, cx| {
            editor.update(cx, |e, cx| {
                e.set_selected_range(end..end, cx);
                e.replace(addition, window, cx);
            });
            Ok(())
        })
        .map_err(|e| format!("{file} сохранён · {e}"))?;
        if expected.host.is_none() {
            self.focus_document(w, cx);
        }
        let saved = self.sync_one_note(expected.editor, w, cx);
        self.refresh(cx);
        self.status = if saved {
            crate::hotkeys::link_inserted(self.appearance.language, &file)
        } else {
            format!("{file} сохранён · проверьте ссылку и конфликт заметки")
        };
        if let Err(error) = cleanup {
            self.status
                .push_str(&format!(" · Не удалось удалить черновик записи · {error}"));
        }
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
        if self.audio.playing() {
            let mode = if compact { Bar::Compact } else { Bar::Full };
            let hint = self.appearance.language.text(
                "Открыть проигрыватель в отдельном окне",
                "Open player in a separate window",
            );
            let session = Arc::downgrade(&self.audio.session);
            let bar = bar.when(
                !compact
                    && self
                        .audio
                        .current_path()
                        .is_some_and(|p| self.v.local_media(p) == Some(vault::LocalMedia::Audio)),
                |d| {
                    d.child(
                        div()
                            .id("audio-window")
                            .role(Role::Button)
                            .aria_label(hint)
                            .cursor_pointer()
                            .rounded_md()
                            .px_2()
                            .hover(|b| b.bg(rgba(0x88888832)))
                            .child("↗")
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if session.ptr_eq(&Arc::downgrade(&s.audio.session))
                                    && let Some(path) = s.audio.current_path().map(str::to_owned)
                                    && let Err(message) =
                                        s.launch_audio_at(path, s.audio.segment.selection(), w, cx)
                                {
                                    s.status = message;
                                    cx.notify();
                                }
                            })),
                    )
                },
            );
            return bar.child(self.playback_controls(mode, cx, |s, control, w, cx| {
                if let Err(message) = s.control_playback(control, w, cx) {
                    s.status = message;
                    cx.notify();
                }
            }));
        }
        let lang = self.appearance.language;
        if self.audio.saving {
            return bar.py_2().child(lang.text(
                "Сохранение и проверка аудиозаписи…",
                "Saving and verifying recording…",
            ));
        }
        let (label, action) = self.audio.recording_label(self.recording_tab(None), lang);
        bar.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rgb(if self.appearance.light {
                    0xae2346
                } else {
                    0xff8094
                }))
                .child(label),
        )
        .when(!compact, |bar| bar.children(self.audio.level_meter()))
        .when_some(self.audio.pause_button(lang), |bar, (label, cmd)| {
            bar.child(self.btn(151003, label.into(), cmd, cx))
        })
        .child(self.btn(151001, action.into(), Cmd::StopRecording, cx))
        .child(self.btn(
            151002,
            lang.text("Отменить запись", "Discard recording").into(),
            Cmd::CancelRecording,
            cx,
        ))
    }
}
