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
    Seek(u32),
    Skip(i32),
    Change(i32),
    Mute,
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
        if !self.audio.playing() || !control.session.ptr_eq(&Arc::downgrade(&self.audio.session)) {
            return Err("Запись изменилась или воспроизведение завершилось".into());
        }
        let cmd = match control.op {
            Op::Pause => Cmd::PausePlayback,
            Op::Stop => Cmd::StopPlayback,
            Op::Copy => Cmd::CopyAudioTime,
            Op::Seek(frame) => Cmd::SeekPlayback(frame),
            Op::Skip(seconds) => {
                let Some(player) = self.audio.player.as_ref() else {
                    return Ok(());
                };
                let delta = seconds.unsigned_abs().saturating_mul(player.source_rate());
                let at = player.position();
                let next = if seconds < 0 {
                    at.saturating_sub(delta)
                } else {
                    at.saturating_add(delta)
                };
                Cmd::SeekPlayback(next.max(self.audio.first))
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
                .on_click(cx.listener(move |v, _, w, cx| {
                    cx.stop_propagation();
                    send(v, control.clone(), w, cx);
                }))
        };
        let row = || div().flex().min_w_0().items_center().gap_1().text_sm();
        let mut bar = row().w_full().py_1();
        let stop = button("audio-stop", "Стоп".into(), "Остановить", Op::Stop);
        if let Some(l) = &self.audio.loading {
            return bar
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(format!("Открытие · {}", l.path)),
                )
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
            "Продолжить"
        } else {
            "Пауза"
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
                "−10 с".into(),
                "Назад на 10 секунд",
                Op::Skip(-10),
            )
        };
        let forward = || {
            button(
                "audio-forward",
                "+10 с".into(),
                "Вперёд на 10 секунд",
                Op::Skip(10),
            )
        };
        let volume = self.audio.level.get();
        let mute = || {
            button(
                "audio-mute",
                format!("{volume}%"),
                if volume == 0 {
                    "Включить звук"
                } else {
                    "Выключить звук"
                },
                Op::Mute,
            )
        };
        let level = || {
            row()
                .child(button("audio-less", "−".into(), "Тише", Op::Change(-10)))
                .child(mute())
                .child(button("audio-more", "+".into(), "Громче", Op::Change(10)))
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
                "Копировать ссылку на текущий момент",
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
