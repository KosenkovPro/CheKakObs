//! One GPUI transport for tabs, detached players and Markdown embeds.
use super::*;
use std::cell::Cell;

#[derive(Clone, Copy)]
pub(super) enum Op {
    Seek(u64),
    Percent(u8),
    Speed,
    Louder,
    Quieter,
    Mute,
    Toggle,
    Restart,
    Forward,
    Back,
}

// Source time in milliseconds. Endpoints are exclusive, even while the
// player is stopped on the last frame. An empty interval has no seek bar.
pub(super) fn timeline_end(
    (start, stop): (u64, Option<u64>),
    duration: Option<u64>,
) -> Option<u64> {
    stop.into_iter()
        .chain(duration)
        .min()
        .filter(|end| *end > start)
}

pub(super) fn contains_position(
    (start, stop): (u64, Option<u64>),
    duration: Option<u64>,
    ms: u64,
) -> bool {
    ms >= start && stop.is_none_or(|end| ms < end) && duration.is_none_or(|end| ms < end)
}

/// Keep enough source time for a complete output frame before the exclusive end.
/// The portable decoder limits the output rate, including during fast playback.
pub(super) fn output_rate(source_fps: Option<f64>, speed: u32) -> u64 {
    match source_fps.filter(|fps| fps.is_finite() && *fps > 0.) {
        Some(fps) => (fps * f64::from(speed) * 10.).round().clamp(1000., 60000.) as u64,
        None => 24_000,
    }
}

pub(super) fn seek_tail_ms(source_fps: Option<f64>, speed: u32) -> u64 {
    (10_000 * u64::from(speed))
        .div_ceil(output_rate(source_fps, speed))
        .max(1)
}

pub(super) fn last_seek_position(start: u64, end: u64, fps: Option<f64>, speed: u32) -> u64 {
    end.saturating_sub(seek_tail_ms(fps, speed)).max(start)
}

pub(super) fn percent_position(start: u64, end: u64, last: u64, percent: u8) -> Option<u64> {
    if percent > 100 || end <= start || last < start {
        return None;
    }
    let offset = (u128::from(end - start) * u128::from(percent) / 100) as u64;
    Some((start + offset).min(last).min(end - 1))
}

pub(super) struct Controls {
    pub start: u64,
    pub end: Option<u64>,
    pub last: Option<u64>,
    pub position: u64,
    pub speed: u32,
    pub volume: u32,
    pub muted: bool,
    pub playing: bool,
    pub ended: bool,
    pub silent: bool,
    pub message: String,
    pub dispatch: Rc<dyn Fn(Op)>,
}

impl Controls {
    fn timeline(&self, end: u64) -> impl IntoElement + use<> {
        let start = self.start;
        let span = end - start;
        let last = self.last.unwrap_or(end - 1) - start;
        let progress = if self.ended {
            1.
        } else {
            (self.position.saturating_sub(start) as f64 / span as f64).clamp(0., 1.) as f32
        };
        let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let measure = bounds.clone();
        let dispatch = self.dispatch.clone();
        div()
            .id("video-timeline")
            .relative()
            .w_full()
            .h(px(20.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .cursor_pointer()
            .child(
                canvas(move |b, _, _| measure.set(b), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(
                div()
                    .w_full()
                    .h(px(5.))
                    .rounded_full()
                    .bg(rgb(0x45454e))
                    .child(
                        div()
                            .h_full()
                            .w(relative(progress))
                            .rounded_full()
                            .bg(rgb(0xa58af9)),
                    ),
            )
            .on_click(move |event, _, cx| {
                cx.stop_propagation();
                let b = bounds.get();
                if b.size.width > px(0.) {
                    let ratio = (f32::from(event.position().x - b.left())
                        / f32::from(b.size.width))
                    .clamp(0., 1.);
                    let offset = (f64::from(ratio) * span as f64) as u64;
                    dispatch(Op::Seek(start + offset.min(last)));
                }
            })
    }

    fn view(&self, lang: vault::UiLanguage) -> Div {
        let mut controls = div().flex().flex_wrap().gap_2().items_center().text_sm();
        let label = if self.playing {
            lang.text("Пауза", "Pause")
        } else if self.ended {
            lang.text("▶ Повторить", "▶ Replay")
        } else if self.position == self.start {
            lang.text("▶ Старт", "▶ Play")
        } else {
            lang.text("▶ Далее", "▶ Resume")
        };
        let speed = match self.speed {
            50 => lang.text("0,5×", "0.5×"),
            75 => lang.text("0,75×", "0.75×"),
            125 => lang.text("1,25×", "1.25×"),
            150 => lang.text("1,5×", "1.5×"),
            175 => lang.text("1,75×", "1.75×"),
            200 => "2×",
            _ => "1×",
        };
        for (id, text, command) in [
            ("toggle", label, Op::Toggle),
            ("back", lang.text("−10 с", "−10 s"), Op::Back),
            ("forward", lang.text("+10 с", "+10 s"), Op::Forward),
            ("restart", lang.text("С начала", "Restart"), Op::Restart),
            ("speed", speed, Op::Speed),
            ("quieter", "−", Op::Quieter),
            (
                "sound",
                if self.muted {
                    lang.text("Включить звук", "Unmute")
                } else {
                    lang.text("Звук", "Mute")
                },
                Op::Mute,
            ),
            ("louder", "+", Op::Louder),
        ] {
            let dispatch = self.dispatch.clone();
            controls = controls.child(
                div()
                    .id(id)
                    .cursor_pointer()
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .bg(rgb(0x34343c))
                    .hover(|d| d.bg(rgb(0x56545f)))
                    .child(text)
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        dispatch(command);
                    }),
            );
        }
        let clock = |ms: u64| {
            let sec = ms / 1000;
            if sec >= 3600 {
                format!("{}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60)
            } else {
                format!("{}:{:02}", sec / 60, sec % 60)
            }
        };
        let end = self.end;
        let mut stamp = clock(self.position);
        if let Some(limit) = end {
            stamp.push_str(" / ");
            stamp.push_str(&clock(limit));
        }
        controls = controls.child(stamp);
        if self.silent {
            controls = controls.child(lang.text("Без звука", "No audio"))
        } else {
            controls = controls.child(format!("{}%", self.volume))
        }
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w_full()
            .bg(rgb(0x111111))
            .text_color(rgb(0xeeeeee))
            .when_some(end, |d, limit| {
                d.child(div().px_2().flex_shrink_0().child(self.timeline(limit)))
            })
            .when(!self.message.is_empty(), |d| d.child(self.message.clone()))
            .child(controls.p_2())
    }
}

pub(super) fn shortcut(key: &str) -> Option<Op> {
    Some(match key {
        "space" | " " => Op::Toggle,
        "left" => Op::Back,
        "right" => Op::Forward,
        "up" => Op::Louder,
        "down" => Op::Quieter,
        "m" | "ь" => Op::Mute,
        "home" => Op::Restart,
        "end" => Op::Percent(100),
        key if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() => {
            Op::Percent((key.as_bytes()[0] - b'0') * 10)
        }
        _ => return None,
    })
}

impl Page {
    // Only read the last reported state. Listing background players must
    // never expose their windows or start a decoder.
    pub(super) fn video_snapshot(&self) -> serde_json::Value {
        if let Some(player) = &self.portable {
            return player.snapshot();
        }
        #[cfg(windows)]
        if self.browser.is_some() {
            return self.transport.current.clone();
        }
        serde_json::Value::Null
    }

    #[cfg(windows)]
    pub(super) fn try_video_fallback(
        &mut self,
        fallback: &mut Option<async_channel::Sender<()>>,
        vault: &Arc<Vault>,
        cx: &mut Context<Desk>,
    ) -> bool {
        // Never retry a vault read failure or blocked navigation as a codec error.
        let startup = self.engine_failed && self.browser.is_none();
        if !startup && (self.browser.is_none() || !self.transport.codec_error()) {
            return false;
        }
        let (Some(wake), Some(path)) = (fallback.take(), self.video.as_ref()) else {
            return false;
        };
        if portable::system_tool("ffmpeg.exe").is_none() {
            return false;
        }
        let mut player = portable::Player::from_webview(wake, self.time, &self.transport.current);
        if let Some(saved) = self.saved_playback
            && (startup || self.transport.current["readyState"] == 0)
        {
            player.restore(saved);
        }
        if let Some(view) = self.browser.take() {
            view.pause_video();
            view.place(None);
        }
        self.transport = Default::default();
        player.prepare(vault.clone(), path.clone(), cx);
        self.portable = Some(player);
        self.failed = false;
        self.message.clear();
        true
    }

    pub(super) fn video_duration(&self) -> Option<u64> {
        if let Some(player) = &self.portable {
            return player.duration();
        }
        #[cfg(windows)]
        if self.browser.is_some() {
            return self.transport.current["durationMs"].as_u64();
        }
        None
    }

    pub(super) fn video_key(&self, key: &str, repeat: bool) -> bool {
        if self.video.is_none() || !self.presented.get() || self.opening {
            return false;
        }
        let Some(op) = shortcut(key) else {
            return false;
        };
        if repeat && matches!(op, Op::Toggle | Op::Mute | Op::Restart | Op::Percent(_)) {
            return true;
        }
        if let Some(player) = &self.portable {
            player.dispatch(op);
            return true;
        }
        #[cfg(windows)]
        if let Some(view) = &self.browser {
            self.transport.send(view, self.time, op);
            return true;
        }
        false
    }

    pub(super) fn video_bar(&self, lang: vault::UiLanguage) -> Option<Div> {
        if let Some(player) = &self.portable {
            return Some(player.controls(lang).view(lang));
        }
        #[cfg(windows)]
        if self.video.is_some()
            && let Some(view) = &self.browser
        {
            return Some(
                self.transport
                    .controls(view.clone(), self.time, lang)
                    .view(lang),
            );
        }
        None
    }
}

#[cfg(windows)]
#[derive(Default)]
pub(super) struct Transport {
    pending: Rc<Cell<bool>>,
    result: Rc<Cell<Option<serde_json::Value>>>,
    current: serde_json::Value,
}

#[cfg(windows)]
impl Transport {
    pub(super) fn playback(&self, time: vault::MediaTime) -> Option<vault::VideoPlayback> {
        let state = &self.current;
        if state["readyState"].as_u64()? < 1 || !state["error"].is_null() {
            return None;
        }
        let position_ms = if state["ended"] == true {
            time.milliseconds().0
        } else {
            state["positionMs"].as_u64()?
        };
        let saved = vault::VideoPlayback {
            position_ms,
            volume_percent: state["volumePercent"].as_u64()?.try_into().ok()?,
            speed_percent: state["speedPercent"].as_u64()?.try_into().ok()?,
            muted: state["muted"].as_bool()?,
        };
        saved.valid(time).then_some(saved)
    }
    fn codec_error(&self) -> bool {
        matches!(self.current["error"].as_u64(), Some(3 | 4))
    }

    pub(super) fn poll(&mut self, view: &Browser, time: vault::MediaTime) -> bool {
        let changed = self.result.take().is_some_and(|next| {
            if self.current == next {
                return false;
            }
            self.current = next;
            true
        });
        if !self.pending.get() && view.video_visible() {
            self.pending.set(true);
            let pending = self.pending.clone();
            let result = self.result.clone();
            if view
                .local_video(mcp::Action::Inspect, time, move |reply| {
                    pending.set(false);
                    if let Ok(value) = reply {
                        result.set(Some(value))
                    }
                })
                .is_err()
            {
                self.pending.set(false)
            }
        }
        changed
    }

    fn send(&self, view: &Browser, time: vault::MediaTime, op: Op) {
        let data = &self.current;
        let ended = data["ended"].as_bool().unwrap_or(false);
        Self::apply(view, time, op, ended)
    }

    fn apply(view: &Browser, time: vault::MediaTime, op: Op, ended: bool) {
        use super::mcp::Action;
        let action = match op {
            Op::Seek(ms) => Action::Seek(ms),
            Op::Percent(percent) => Action::Percent(percent),
            Op::Restart => Action::Restart,
            Op::Forward | Op::Back => Action::Jump {
                forward: matches!(op, Op::Forward),
            },
            Op::Toggle if ended => Action::Restart,
            _ => Action::Control(op),
        };
        if view.video_visible() {
            let _ = view.local_video(action, time, |_| {});
        }
    }

    fn controls(
        &self,
        view: Rc<Browser>,
        time: vault::MediaTime,
        lang: vault::UiLanguage,
    ) -> Controls {
        let start = time.milliseconds().0;
        let data = &self.current;
        let end = timeline_end(time.milliseconds(), data["durationMs"].as_u64());
        let muted = data["muted"].as_bool().unwrap_or(false);
        let position = data["positionMs"].as_u64().unwrap_or(start).max(start);
        let ended = data["ended"].as_bool().unwrap_or(false) || end.is_some_and(|n| position >= n);
        Controls {
            start,
            end,
            last: data["lastSeekMs"]
                .as_u64()
                .filter(|&ms| ms >= start && end.is_some_and(|stop| ms < stop)),
            position,
            ended,
            muted,
            playing: data["playing"].as_bool().unwrap_or(false) && !ended,
            speed: data["speedPercent"].as_u64().unwrap_or(100) as u32,
            volume: if muted {
                0
            } else {
                data["volumePercent"].as_u64().unwrap_or(100) as u32
            },
            silent: data["hasAudioTrack"] == false,
            message: if data["error"].is_null() {
                String::new()
            } else if self.codec_error() {
                lang.text(
                    "Кодек не поддерживается. Установите FFmpeg или задайте CK_FFMPEG.",
                    "Unsupported codec. Install FFmpeg or set CK_FFMPEG.",
                )
                .into()
            } else {
                lang.text("Не удалось воспроизвести видео", "Video playback failed")
                    .into()
            },
            dispatch: Rc::new(move |op| {
                Self::apply(&view, time, op, ended);
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Op, percent_position, shortcut};

    #[test]
    fn end_seek_uses_source_rate_even_after_paused_speed_changes() {
        use super::{last_seek_position, seek_tail_ms};
        for speed in [50, 75, 100, 125, 150, 175, 200] {
            assert_eq!(last_seek_position(100, 1100, Some(25.), speed), 1060);
            assert_eq!(last_seek_position(1099, 1100, Some(25.), speed), 1099);
        }
        assert_eq!(seek_tail_ms(Some(60.), 200), 34);
        assert_eq!(seek_tail_ms(Some(60.), 50), 17);
        assert_eq!(seek_tail_ms(None, 100), 42);
        assert_eq!(seek_tail_ms(Some(f64::NAN), 100), 42);
        assert_eq!(last_seek_position(0, 7, None, 100), 0);
    }

    #[test]
    fn percentages_respect_segment_start_and_exclusive_end() {
        assert_eq!(percent_position(1200, 4201, 4168, 0), Some(1200));
        assert_eq!(percent_position(1200, 4201, 4168, 50), Some(2700));
        assert_eq!(percent_position(1200, 4201, 4168, 100), Some(4168));
        assert_eq!(percent_position(1200, 1201, 1200, 100), Some(1200));
        assert_eq!(
            percent_position(0, u64::MAX, u64::MAX, 100),
            Some(u64::MAX - 1)
        );
        assert_eq!(percent_position(1, 1, 1, 0), None);
        assert_eq!(percent_position(1, 999, 998, 101), None);
        assert!(matches!(shortcut("7"), Some(Op::Percent(70))));
        assert!(matches!(shortcut("end"), Some(Op::Percent(100))));
        assert!(matches!(shortcut("home"), Some(Op::Restart)));
    }
}
