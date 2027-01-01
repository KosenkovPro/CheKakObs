use super::*;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Gesture {
    last: Option<(AnyWindowHandle, Instant)>,
    remainder: f32,
}

impl Gesture {
    fn step(&mut self, window: AnyWindowHandle, delta: ScrollDelta) -> i8 {
        let now = Instant::now();
        let previous = self.last.replace((window, now));
        match delta {
            // One hardware notch may be reported as several lines, depending
            // on the user's system scrolling preferences.
            ScrollDelta::Lines(lines) => {
                self.remainder = 0.;
                lines.y.signum() as i8
            }
            ScrollDelta::Pixels(pixels) => {
                let y = f32::from(pixels.y);
                if previous.is_none_or(|(w, t)| {
                    w != window || now.duration_since(t) > Duration::from_millis(300)
                }) || self.remainder * y < 0.
                {
                    self.remainder = 0.;
                }
                self.remainder += y;
                let steps = (self.remainder / 48.).trunc();
                self.remainder %= 48.;
                steps.clamp(-3., 3.) as i8
            }
        }
    }
}

// Capture before the editor or reading scroller consumes the event. The
// non-occluding hitbox shares the note's bounds and respects covering dialogs.
pub(super) fn capture(desk: WeakEntity<Desk>, owner: Option<AnyWindowHandle>) -> impl IntoElement {
    canvas(
        |b, w, _| w.insert_hitbox(b, HitboxBehavior::Normal),
        move |_, hit, w, _| {
            w.on_mouse_event(move |e: &ScrollEvent, phase, w, cx| {
                if phase.bubble()
                    || e.source != ScrollSource::Pointer
                    || e.modifiers != Modifiers::secondary_key(cx)
                    || !hit.should_handle_scroll(w)
                {
                    return;
                }
                let vertical = match e.delta {
                    ScrollDelta::Pixels(p) => p.y.abs() > p.x.abs(),
                    ScrollDelta::Lines(p) => p.y.abs() > p.x.abs(),
                };
                if !vertical {
                    return;
                }
                let source = w.window_handle();
                let apply = |main: &mut Window, cx: &mut App| {
                    let _ = desk.update(cx, |d, cx| {
                        if !d.appearance.font_wheel {
                            return;
                        }
                        cx.stop_propagation();
                        if d.picker.is_some()
                            || d.review.is_some()
                            || d.move_progress.is_some()
                            || d.recovery_in_progress()
                            || d.tabs
                                .iter()
                                .chain(d.linked_sources.values())
                                .any(|t| t.e.read(cx).is_composing())
                            || d.split
                                .iter()
                                .chain(d.grid.branches.iter().map(|(_, p)| p))
                                .any(|p| p.mirror.read(cx).is_composing())
                        {
                            d.font_wheel = Gesture::default();
                            return;
                        }
                        let step = d.font_wheel.step(source, e.delta);
                        if step == 0
                            || (step < 0 && d.appearance.note_font() <= 10)
                            || (step > 0 && d.appearance.note_font() >= 32)
                        {
                            return;
                        }
                        if let Err(error) =
                            d.change_setting(settings::Setting::Font(step), main, cx)
                        {
                            d.status = error;
                            cx.notify();
                        }
                    });
                };
                if let Some(owner) = owner {
                    let _ = owner.update(cx, |_, main, cx| apply(main, cx));
                } else {
                    apply(w, cx);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}
