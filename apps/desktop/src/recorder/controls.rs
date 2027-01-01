use super::*;
use std::sync::{
    Weak,
    atomic::{AtomicU32, Ordering},
};

pub(super) struct Level {
    pub(super) gain: Arc<AtomicU32>,
    audible: u32,
}
impl Default for Level {
    fn default() -> Self {
        Self {
            gain: Arc::new(AtomicU32::new(100)),
            audible: 100,
        }
    }
}
impl Level {
    fn get(&self) -> u32 {
        self.gain.load(Ordering::Relaxed)
    }
    fn set(&mut self, level: u32) {
        let level = level.min(100);
        if level != 0 {
            self.audible = level;
        }
        self.gain.store(level, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bar {
    Compact,
    Full,
    Embedded,
}
#[derive(Clone, Copy)]
enum Op {
    Pause,
    Stop,
    Copy,
    CopyUri,
    Seek(u32),
    Skip(i32),
    Change(i32),
    Mute,
}
const SKIP_SECONDS: i32 = 10;
const VOLUME_STEP: i32 = 10;

fn skip_frame(at: u32, rate: u32, first: u32, end: u32, seconds: i32) -> Option<u32> {
    if first >= end || rate == 0 {
        return None;
    }
    let delta = seconds.unsigned_abs().saturating_mul(rate);
    let next = if seconds < 0 {
        at.saturating_sub(delta)
    } else {
        at.saturating_add(delta)
    };
    Some(next.clamp(first, end - 1))
}

#[derive(Clone)]
pub(crate) struct Control {
    session: Weak<()>,
    op: Op,
}

impl Desk {
    // All windows drive the same player. Delayed clicks after a seek or a
    // change of source cannot affect the replacement stream.
    pub(crate) fn control_playback(
        &mut self,
        control: Control,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let lang = self.appearance.language;
        if !self.audio.playing() || !control.session.ptr_eq(&Arc::downgrade(&self.audio.session)) {
            return Err(lang
                .text(
                    "Запись изменилась или воспроизведение завершилось",
                    "Audio changed or playback ended",
                )
                .into());
        }
        let cmd = match control.op {
            Op::Pause => Cmd::PausePlayback,
            Op::Stop => Cmd::StopPlayback,
            Op::Copy => Cmd::CopyAudioTime,
            Op::CopyUri => {
                let p = self.audio.player.as_ref().ok_or_else(|| {
                    lang.text("Дождитесь загрузки записи", "Wait for the audio to load")
                })?;
                let frame = p.position().min(p.frames().saturating_sub(1));
                let at = u64::from(frame) * 1000 / u64::from(p.source_rate().max(1));
                let uri = self.v.media_time_uri(&p.path, at)?;
                cx.write_to_clipboard(ClipboardItem::new_string(uri));
                self.status = self
                    .appearance
                    .language
                    .text(
                        "Ссылка на текущий момент скопирована",
                        "Timestamp URI copied",
                    )
                    .into();
                cx.notify();
                return Ok(());
            }
            Op::Seek(frame) => Cmd::SeekPlayback(frame),
            Op::Skip(seconds) => {
                let player = self.audio.player.as_ref().ok_or_else(|| {
                    lang.text("Дождитесь загрузки записи", "Wait for the audio to load")
                })?;
                let at = player.position();
                let next = skip_frame(
                    at,
                    player.source_rate(),
                    self.audio.first,
                    player.frames(),
                    seconds,
                )
                .ok_or_else(|| {
                    lang.text("Недоступный отрезок записи", "Audio segment unavailable")
                })?;
                if next == at {
                    return Ok(());
                }
                Cmd::SeekPlayback(next)
            }
            Op::Mute | Op::Change(_) => {
                let level = &mut self.audio.level;
                let next = match control.op {
                    Op::Change(by) => level.get().saturating_add_signed(by),
                    _ if level.get() == 0 => level.audible,
                    _ => 0,
                };
                level.set(next);
                cx.notify();
                return Ok(());
            }
        };
        let result = self.record_in(cmd, None, w, cx);
        cx.notify();
        result
    }

    pub(crate) fn playback_controls<V: 'static>(
        &self,
        mode: Bar,
        cx: &Context<V>,
        send: impl Fn(&mut V, Control, &mut Window, &mut Context<V>) + Clone + 'static,
    ) -> Div {
        let lang = self.appearance.language;
        let session = Arc::downgrade(&self.audio.session);
        let button = |id: &'static str, label: String, hint: &'static str, op: Op| {
            let send = send.clone();
            let control = Control {
                session: session.clone(),
                op,
            };
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(hint)
                .flex_none()
                .cursor_pointer()
                .rounded_md()
                .px_1()
                .py_1()
                .hover(|d| d.bg(rgba(0x88888832)))
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
                .child(label)
                .on_click(cx.listener(move |v, event: &gpui::ClickEvent, w, cx| {
                    cx.stop_propagation();
                    let mut control = control.clone();
                    if matches!(control.op, Op::Copy) && event.modifiers().shift {
                        control.op = Op::CopyUri;
                    }
                    send(v, control, w, cx);
                }))
        };
        let row = || div().flex().min_w_0().items_center().gap_1().text_sm();
        let mut bar = row().w_full().py_1();
        let stop = button(
            "audio-stop",
            lang.text("Стоп", "Stop").into(),
            lang.text("Остановить", "Stop playback"),
            Op::Stop,
        );
        if let Some(l) = &self.audio.loading {
            return bar
                .child(div().flex_1().min_w_0().truncate().child(format!(
                    "{} · {}",
                    lang.text("Открытие", "Opening"),
                    l.path
                )))
                .child(stop);
        }
        let Some(p) = &self.audio.player else {
            return bar;
        };
        let at = p.position();
        let first = self.audio.first;
        let end = p.frames();
        let time = |frame: u32| {
            let sec = frame / p.source_rate();
            format!("{}:{:02}", sec / 60, sec % 60)
        };
        let progress =
            (at.saturating_sub(first) as f32 / (end - first).max(1) as f32).clamp(0., 1.);
        let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let measure = bounds.clone();
        let seek = send.clone();
        let token = session.clone();
        let track = div()
            .id("playback-track")
            .relative()
            .flex_1()
            .min_w(px(32.))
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
            .on_click(cx.listener(move |v, event: &ClickEvent, w, cx| {
                cx.stop_propagation();
                let b = bounds.get();
                if b.size.width > px(0.) {
                    let ratio = (f32::from(event.position().x - b.left())
                        / f32::from(b.size.width))
                    .clamp(0., 1.);
                    let frame = first
                        .saturating_add((ratio * (end - first) as f32) as u32)
                        .min(end - 1);
                    seek(
                        v,
                        Control {
                            session: token.clone(),
                            op: Op::Seek(frame),
                        },
                        w,
                        cx,
                    );
                }
            }));
        let full = mode == Bar::Full;
        let pause = if p.paused() {
            lang.text("Продолжить", "Resume")
        } else {
            lang.text("Пауза", "Pause")
        };
        let label = if full {
            pause
        } else if p.paused() {
            "▶"
        } else {
            "Ⅱ"
        };
        let back = || {
            button(
                "audio-back",
                lang.text("−10 с", "−10 s").into(),
                lang.text("Назад на 10 секунд", "Back 10 seconds"),
                Op::Skip(-SKIP_SECONDS),
            )
        };
        let forward = || {
            button(
                "audio-forward",
                lang.text("+10 с", "+10 s").into(),
                lang.text("Вперёд на 10 секунд", "Forward 10 seconds"),
                Op::Skip(SKIP_SECONDS),
            )
        };
        let volume = self.audio.level.get();
        let mute = || {
            button(
                "audio-mute",
                format!("{volume}%"),
                if volume == 0 {
                    lang.text("Включить звук", "Unmute")
                } else {
                    lang.text("Выключить звук", "Mute")
                },
                Op::Mute,
            )
        };
        let level = || {
            row()
                .child(button(
                    "audio-less",
                    "−".into(),
                    lang.text("Тише", "Volume down"),
                    Op::Change(-VOLUME_STEP),
                ))
                .child(mute())
                .child(button(
                    "audio-more",
                    "+".into(),
                    lang.text("Громче", "Volume up"),
                    Op::Change(VOLUME_STEP),
                ))
        };
        if full {
            bar = bar.child(div().flex_1().min_w_0().truncate().child(p.path.clone()));
        }
        bar = bar
            .child(button("audio-pause", label.into(), pause, Op::Pause))
            .when(full, |b| b.child(back()))
            .child(button(
                "audio-link",
                time(at),
                lang.text(
                    "Копировать ссылку на текущий момент · Shift + Click — CheKakObs URI",
                    "Copy timestamp link · Shift + Click for CheKakObs URI",
                ),
                Op::Copy,
            ))
            .child(track)
            .child(time(end))
            .when(full, |b| b.child(forward()).child(level()))
            .when(mode == Bar::Compact, |b| b.child(mute()))
            .child(stop);
        if mode == Bar::Embedded {
            return div().w_full().flex().flex_col().child(bar).child(
                row()
                    .flex_wrap()
                    .child(back())
                    .child(forward())
                    .child(div().flex_1())
                    .child(level()),
            );
        }
        bar
    }
}

#[derive(Default)]
pub(crate) struct PlaybackSession {
    source: Weak<()>,
    serial: u64,
}

impl PlaybackSession {
    fn snapshot(&mut self, audio: &Audio) -> serde_json::Value {
        use serde_json::json;
        if !audio.playing() {
            return json!({"state":"idle","error":audio.failure.as_ref().map(|(path,_,e)|json!({"path":path,"message":e}))});
        }
        let source = Arc::downgrade(&audio.session);
        if !self.source.ptr_eq(&source) {
            self.serial += 1;
            self.source = source;
        }
        let mut state = if let Some(p) = &audio.player {
            json!({"state":if p.paused() {"paused"} else {"playing"},"path":p.path,"paused":p.paused(),
                "firstFrame":audio.first,"endFrame":p.frames(),"frame":p.position(),"framesPerSecond":p.source_rate(),"outputRate":p.output_rate()})
        } else if let Some(l) = &audio.loading {
            json!({"state":"loading","path":l.path,"paused":l.paused})
        } else {
            return json!({"state":"idle"});
        };
        state["session"] = json!(self.serial.to_string());
        let (start, end) = audio.segment.milliseconds();
        state["explicitTime"] = json!(audio.segment.is_explicit());
        state["startMs"] = json!(start);
        state["endMs"] = json!(end);
        state["volumePercent"] = json!(audio.level.get());
        state["volumeStepPercent"] = json!(VOLUME_STEP);
        state["canSkip"] = json!(audio.player.is_some());
        state["skipSeconds"] = json!(SKIP_SECONDS);
        state
    }

    pub(crate) fn handle(
        &mut self,
        d: &mut Desk,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> chekakobs_mcp::Reply {
        let state = self.snapshot(&d.audio);
        if name == "desktop_playback" {
            return Ok(state);
        }
        if let Some(op @ ("playWindow" | "resumeWindow" | "copySegmentUri" | "clearSegment")) =
            a["operation"].as_str()
        {
            if a.get("frame").is_some()
                || a.get("percent").is_some()
                || d.mcp_dialog_open()
                || d.jump_busy(cx)
            {
                return Err("Unexpected parameters or pending operation");
            }
            let path = a["path"].as_str().ok_or("Missing path")?;
            let token = a["session"].as_str().ok_or("Missing audio window token")?;
            if !matches!(op, "playWindow" | "resumeWindow") {
                d.audio_segment_action(path, token, op == "copySegmentUri", cx)
                    .map_err(|_| "Audio segment unavailable. Refresh desktop_views.")?;
                return Ok(
                    serde_json::json!({"copied":op == "copySegmentUri", "audioWindow":d.audio_window_info(path)}),
                );
            }
            d.play_audio_window(path, token, op == "resumeWindow", w, cx)
                .map_err(|_| "Cannot play this segment. Refresh desktop_views.")?;
            return Ok(self.snapshot(&d.audio));
        }
        if !d.audio.playing() || a["path"] != state["path"] || a["session"] != state["session"] {
            return Err("Playback changed. Refresh desktop_playback.");
        }
        let operation = a["operation"].as_str().ok_or("Missing operation")?;
        if (operation == "seek") != a.get("frame").is_some()
            || (operation == "volume") != a.get("percent").is_some()
        {
            return Err("Only seek takes frame and only volume takes percent");
        }
        if operation == "detach" {
            let path = a["path"].as_str().ok_or("Missing path")?;
            if d.v.local_media(path) != Some(vault::LocalMedia::Audio)
                || d.window_move_pending()
                || d.mcp_dialog_open()
                || d.jump_busy(cx)
            {
                return Err("Audio window unavailable");
            }
            d.launch_audio_at(path.to_owned(), d.audio.segment.selection(), w, cx)
                .map_err(|_| "Could not open audio window")?;
            if !d.media_out.contains_key(path) {
                return Err("Could not open audio window");
            }
            return Ok(serde_json::json!({"dispatched":true,"pending":d.window_move_pending()}));
        }
        let op = match operation {
            "pause" | "resume" => {
                if state["paused"] == (operation == "pause") {
                    return Ok(state);
                }
                Op::Pause
            }
            "stop" => Op::Stop,
            "mute" => Op::Mute,
            "volumeDown" => Op::Change(-VOLUME_STEP),
            "volumeUp" => Op::Change(VOLUME_STEP),
            "skipBackward" | "skipForward" => {
                if d.audio.player.is_none() {
                    return Err("Wait for playback to load");
                }
                Op::Skip(if operation == "skipBackward" {
                    -SKIP_SECONDS
                } else {
                    SKIP_SECONDS
                })
            }
            "volume" => Op::Change(
                a["percent"]
                    .as_u64()
                    .filter(|n| *n <= 100)
                    .ok_or("Invalid percent")? as i32
                    - d.audio.level.get() as i32,
            ),
            "copyTime" if d.audio.can_copy_time() => Op::Copy,
            "copyTimeUri" if d.audio.can_copy_time() => Op::CopyUri,
            "seek" => {
                let player = d.audio.player.as_ref().ok_or("Wait for playback to load")?;
                let frame = a["frame"]
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or("Invalid frame")?;
                if !(d.audio.first..player.frames()).contains(&frame) {
                    return Err("Outside playback segment");
                }
                Op::Seek(frame)
            }
            _ => return Err("Playback control unavailable"),
        };
        d.control_playback(
            Control {
                session: self.source.clone(),
                op,
            },
            w,
            cx,
        )
        .map_err(|_| "Playback control failed")?;
        Ok(self.snapshot(&d.audio))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_skip_preserves_the_source_segment() {
        let rate = 44_100;
        let first = 5 * rate;
        let end = 30 * rate;
        let at = 16 * rate;
        assert_eq!(
            skip_frame(at, rate, first, end, -SKIP_SECONDS),
            Some(6 * rate)
        );
        assert_eq!(
            skip_frame(at, rate, first, end, SKIP_SECONDS),
            Some(26 * rate)
        );
        assert_eq!(
            skip_frame(first + 1, rate, first, end, -SKIP_SECONDS),
            Some(first)
        );
        assert_eq!(
            skip_frame(end - 2, rate, first, end, SKIP_SECONDS),
            Some(end - 1)
        );
        assert_eq!(skip_frame(1, rate, 1, 2, SKIP_SECONDS), Some(1));
        assert_eq!(
            skip_frame(u32::MAX - 2, rate, 0, u32::MAX, SKIP_SECONDS),
            Some(u32::MAX - 1)
        );
        assert_eq!(skip_frame(0, rate, 0, 0, 1), None);
        assert_eq!(skip_frame(0, 0, 0, 1, 1), None);
    }
}
