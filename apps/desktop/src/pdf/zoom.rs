use super::*;

// Keep the raster point under the cursor stationary until an edge of the
// sheet reaches the viewport. Only full-page fit uses centred letterboxing.
fn axis(extent: f32, view: f32, offset: f32, at: f32, old: f32, new: f32, fit: bool) -> f32 {
    let origin = if fit {
        (view - extent * old) * 0.5
    } else {
        offset
    };
    let raster = ((at - origin) / old).clamp(0., extent);
    (at - raster * new).clamp((view - extent * new).min(0.), 0.)
}

impl Pdf {
    pub(super) fn effective_scale(&self, p: &Page) -> f32 {
        let view = self.scroll.bounds().size;
        let width = f32::from(view.width) / p.width.max(1) as f32;
        match self.zoom {
            0 => width.min(f32::from(view.height) / p.height.max(1) as f32),
            vault::PdfState::FIT_WIDTH => width,
            vault::PdfState::FIT_HEIGHT => f32::from(view.height) / p.height.max(1) as f32,
            code => Self::zoom_scale(code),
        }
    }

    pub(super) fn zoom_at(&mut self, code: i32, at: Point<Pixels>) -> Result<(), &'static str> {
        let view = self.scroll.bounds().size;
        let valid = |v: Pixels, limit: Pixels| v >= px(0.) && v <= limit && limit > px(0.);
        if !valid(at.x, view.width) || !valid(at.y, view.height) {
            return Err("Zoom anchor outside PDF viewport");
        }
        let percent = vault::PdfState::zoom_percent(code).ok_or("Anchor requires a fixed zoom")?;
        let p = self
            .active
            .as_ref()
            .and_then(|t| self.get(t))
            .ok_or("Wait for PDF page")?;
        if self.zoom == code {
            return Ok(());
        }
        let old = self.effective_scale(p);
        let new = percent as f32 / 100.;
        if self.continuous()
            && let Some((delta, _)) = self.stack_anchor(at, new)
        {
            self.zoom = code;
            self.width_anchor.set(None);
            self.reveal_mark.set(false);
            self.scroll_pages(delta);
            if let Some(find) = &self.find {
                find.keep_zoom_anchor();
            }
            return Ok(());
        }
        let offset = self.scroll.offset();
        let adjust = |extent: u32, length: Pixels, start: Pixels, anchor: Pixels| {
            px(axis(
                extent as f32,
                length.into(),
                start.into(),
                anchor.into(),
                old,
                new,
                self.zoom == 0,
            ))
        };
        let next = point(
            adjust(p.width, view.width, offset.x, at.x),
            adjust(p.height, view.height, offset.y, at.y),
        );
        self.width_anchor.set(None);
        self.reveal_mark.set(false);
        self.zoom = code;
        self.scroll.set_offset(next);
        if let Some(find) = &self.find {
            find.keep_zoom_anchor();
        }
        Ok(())
    }

    fn gesture_zoom(&mut self, pos: Point<Pixels>, factor: f32, reset: bool) -> bool {
        let Some(t) = &self.active else { return false };
        if self
            .arrival
            .get()
            .is_some_and(|(page, _, _)| page == t.page)
            || self.reveal_mark.get()
        {
            return false;
        }
        let Some(p) = self.get(t) else { return false };
        let view = self.scroll.bounds();
        if !view.contains(&pos) || !factor.is_finite() || factor <= 0. {
            return false;
        }
        let current = 100.
            * if self.continuous() {
                self.stack_anchor(pos - view.origin, 1.)
                    .map_or_else(|| self.effective_scale(p), |(_, scale)| scale)
            } else {
                self.effective_scale(p)
            };
        if reset {
            self.zoom_remainder = 0.;
        }
        let requested = (current + self.zoom_remainder) * factor;
        if current <= 0. || (current < 25. && factor <= 1.) || (current > 400. && factor >= 1.) {
            return false;
        }
        let bounded = requested.clamp(25., 400.);
        let rounded = bounded.round();
        self.zoom_remainder = bounded - rounded;
        let Some(code) = vault::PdfState::zoom_code(rounded as i32) else {
            return false;
        };
        self.zoom != code && self.zoom_at(code, pos - view.origin).is_ok()
    }
}

pub(super) fn capture(owner: WeakEntity<Desk>) -> impl IntoElement {
    canvas(
        |b, w, _| w.insert_hitbox(b, HitboxBehavior::Normal),
        move |_, hit, w, _| {
            let hit = hit.id;
            let wheel_owner = owner.clone();
            w.on_mouse_event(move |e: &ScrollEvent, phase, w, cx| {
                if phase.bubble()
                    || e.source != ScrollSource::Pointer
                    || e.modifiers != Modifiers::secondary_key(cx)
                    || !hit.should_handle_scroll(w)
                {
                    return;
                }
                let delta = e.delta.pixel_delta(px(24.));
                if delta.y.abs() <= delta.x.abs() {
                    return;
                }
                let (factor, reset) = match e.delta {
                    ScrollDelta::Lines(_) => (if delta.y > px(0.) { 1.1 } else { 1. / 1.1 }, true),
                    ScrollDelta::Pixels(_) => {
                        ((f32::from(delta.y) * 0.003).clamp(-1., 1.).exp(), false)
                    }
                };
                apply(&wheel_owner, e.position, factor, reset, cx);
            });
            w.on_mouse_event(move |e: &PinchEvent, phase, w, cx| {
                if phase.bubble() || !hit.should_handle_scroll(w) {
                    return;
                }
                apply(
                    &owner,
                    e.position,
                    1. + e.delta,
                    matches!(e.phase, TouchPhase::Started),
                    cx,
                );
            });
        },
    )
    .absolute()
    .inset_0()
}

fn apply(owner: &WeakEntity<Desk>, pos: Point<Pixels>, factor: f32, reset: bool, cx: &mut App) {
    let _ = owner.update(cx, |d, cx| {
        if d.pdf.active.is_none() {
            return;
        }
        cx.stop_propagation();
        if d.pdf.entry.is_some()
            || d.picker.is_some()
            || d.review.is_some()
            || d.move_progress.is_some()
            || d.recovery_in_progress()
            || cx.has_active_drag()
            || d.pdf
                .find
                .as_ref()
                .is_some_and(|f| f.input.read(cx).is_composing())
        {
            return;
        }
        if factor == 1. {
            if reset {
                d.pdf.zoom_remainder = 0.;
            }
            return;
        }
        if d.pdf.gesture_zoom(pos, factor, reset) {
            cx.notify();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn anchor_accounts_for_letterboxing_offsets_and_viewport_edges() {
        assert_eq!(axis(1000., 800., 0., 300., 0.5, 2., true), -300.);
        assert_eq!(axis(1000., 800., -300., 300., 2., 1., false), 0.);
        assert_eq!(axis(1000., 800., -200., 100., 1., 2., false), -500.);
        assert_eq!(axis(1000., 800., -500., 100., 2., 1., false), -200.);
        assert_eq!(axis(1000., 800., -500., 100., 2., 0.5, false), 0.);
        assert_eq!(axis(1000., 800., 0., 50., 0.5, 2., true), 0.);
    }
}
