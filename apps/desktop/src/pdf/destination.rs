use super::*;
use vault::{PdfDestination as View, PdfState};

// Both renderers composite onto white. Work on the background decoder's
// rotated raster before overlays, without allocating a second bitmap.
pub(super) fn content_bounds(pixels: &[u8], width: u32, height: u32) -> Option<[f32; 4]> {
    let (w, h) = (width as usize, height as usize);
    let stride = w.checked_mul(4)?;
    if w == 0 || h == 0 || stride.checked_mul(h)? != pixels.len() {
        return None;
    }
    let (mut l, mut t, mut r, mut b) = (w, h, 0, 0);
    let ink = |p: &[u8; 4]| p[3] != 0 && p[..3] != [255; 3];
    for (y, row) in pixels.chunks_exact(stride).enumerate() {
        let Some(first) = row.as_chunks::<4>().0.iter().position(ink) else {
            continue;
        };
        l = l.min(first);
        t = t.min(y);
        b = y + 1;
        if r < w
            && let Some(last) = row.as_chunks::<4>().0.iter().rposition(ink)
        {
            r = r.max(last + 1);
        }
    }
    (l < r && t < b).then_some([
        l as f32 / w as f32,
        t as f32 / h as f32,
        r as f32 / w as f32,
        b as f32 / h as f32,
    ])
}

pub(super) struct Pending {
    key: Key,
    stamp: Stamp,
    view: View,
    origin: Point<f32>,
    zoom: i32,
}

impl Desk {
    pub(super) fn goto_pdf_destination(
        &mut self,
        page: u32,
        view: Option<View>,
        stamp: Stamp,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.pdf.active.as_ref() else {
            return;
        };
        if stamp.is_none() || self.v.pdf_stamp(&t.path) != stamp {
            self.pdf.message = self
                .appearance
                .language
                .text(
                    "PDF изменился. Обновите страницу",
                    "PDF changed. Refresh the page",
                )
                .into();
            cx.notify();
            return;
        }
        let offset = self.pdf.scroll.offset();
        let origin = self.pdf.get(t).map_or(point(0., 0.), |p| {
            let scale = self.pdf.effective_scale(p);
            let fraction =
                |v: Pixels, n: u32| (-f32::from(v) / (n as f32 * scale).max(1.)).clamp(0., 1.);
            point(fraction(offset.x, p.width), fraction(offset.y, p.height))
        });
        let zoom = self.pdf.zoom;
        let mut next = PdfTarget::new(t.path.clone());
        next.page = page;
        if let Some(tab) = self
            .pdf
            .tabs
            .iter_mut()
            .find(|tab| tab.active && tab.path == next.path)
        {
            tab.link = vault::PdfLink::capture(&next, stamp);
        }
        self.pdf.record_jump();
        self.set_pdf_page(page, w, cx);
        self.pdf.destination = view.map(|view| Pending {
            key: key(&next),
            stamp,
            view,
            origin,
            zoom,
        });
        self.pdf.active = Some(next);
        self.pdf.reveal_mark.set(false);
        self.pdf.apply_destination();
    }
}

impl Pdf {
    pub(super) fn apply_destination(&mut self) {
        let Some(pending) = self.destination.take() else {
            return;
        };
        if self.active.as_ref().map(key).as_ref() != Some(&pending.key) || self.zoom != pending.zoom
        {
            return;
        }
        let Some(entry) = self
            .cache
            .get(&pending.key)
            .filter(|c| c.requested_geometry)
        else {
            self.destination = Some(pending);
            return;
        };
        if entry.stamp != pending.stamp {
            return;
        }
        let Ok(page) = &entry.result else { return };
        let Some(geometry) = page.geometry else {
            return;
        };
        let size = self.scroll.bounds().size;
        let (vw, vh) = (f32::from(size.width), f32::from(size.height));
        if vw <= 0. || vh <= 0. {
            self.destination = Some(pending);
            return;
        }
        let (width, height) = (page.width.max(1) as f32, page.height.max(1) as f32);
        let [a, b, c, d, e, f] = geometry.0;
        let units = |v: i64| v as f64 / 1000.;
        let project = |x: Option<i64>, y: Option<i64>| {
            let axis = |u: f64, v: f64, shift: f64| {
                let coord = if u.abs() > v.abs() {
                    u * units(x?)
                } else {
                    v * units(y?)
                };
                Some((coord + shift).clamp(0., 1.) as f32)
            };
            (axis(a, c, e), axis(b, d, f))
        };
        let fixed = |scale: f32| {
            PdfState::zoom_code(((scale * 100.).round() as i32).clamp(25, 400)).unwrap_or(3)
        };
        // Round down to keep the far edge visible at integer zoom steps.
        let fit = |scale: f32| fixed((scale * 100.).floor() / 100.);
        let center = |lo: f32, hi: f32, extent: f32, view: f32, code: i32| {
            let span = view / (extent * Self::zoom_scale(code));
            Some((lo - (span - (hi - lo)).max(0.) * 0.5).max(0.))
        };
        let fit_box = |[l, t, r, bottom]: [f32; 4]| {
            let code = fit((vw / ((r - l) * width)).min(vh / ((bottom - t) * height)));
            (
                code,
                (
                    center(l, r, width, vw, code),
                    center(t, bottom, height, vh, code),
                ),
            )
        };
        let rotated = b.abs() > a.abs();
        let view = match (page.content_bounds, pending.view) {
            (None, View::FitB) => View::Fit,
            (None, View::FitBH(top)) => View::FitH(top),
            (None, View::FitBV(left)) => View::FitV(left),
            (_, view) => view,
        };
        let (code, (x, y)) = match view {
            View::FitB => fit_box(page.content_bounds.unwrap_or([0., 0., 1., 1.])),
            View::FitBH(pos) | View::FitBV(pos) => {
                let [l, t, r, bottom] = page.content_bounds.unwrap_or([0., 0., 1., 1.]);
                let horizontal = matches!(view, View::FitBH(_));
                let (x, y) = if horizontal {
                    project(None, pos)
                } else {
                    project(pos, None)
                };
                if horizontal != rotated {
                    let code = fit(vw / ((r - l) * width));
                    (code, (center(l, r, width, vw, code), y))
                } else {
                    let code = fit(vh / ((bottom - t) * height));
                    (code, (x, center(t, bottom, height, vh, code)))
                }
            }
            View::Fit => (0, (Some(0.), Some(0.))),
            View::FitH(top) => {
                let code = if b.abs() > a.abs() {
                    PdfState::FIT_HEIGHT
                } else {
                    PdfState::FIT_WIDTH
                };
                (code, project(None, top))
            }
            View::FitV(left) => {
                let code = if b.abs() > a.abs() {
                    PdfState::FIT_WIDTH
                } else {
                    PdfState::FIT_HEIGHT
                };
                (code, project(left, None))
            }
            View::Xyz(left, top, factor) => {
                // PDF zoom is relative to physical points at 96 logical pixels per inch.
                let code = factor.map_or(self.zoom, |z| {
                    fixed(
                        (units(z) * 4. / (3. * (a * f64::from(width)).hypot(b * f64::from(height))))
                            as f32,
                    )
                });
                (code, project(left, top))
            }
            View::FitR(rect) => {
                let Some([l, t, r, bottom]) = geometry.project(rect.map(units)) else {
                    return;
                };
                fit_box([l, t, r, bottom])
            }
        };
        self.zoom = code;
        let scale = match code {
            0 => (vw / width).min(vh / height),
            PdfState::FIT_WIDTH => vw / width,
            PdfState::FIT_HEIGHT => vh / height,
            _ => Self::zoom_scale(code),
        };
        let axis = |pos: Option<f32>, extent: f32, view: f32, previous: f32| {
            let offset = pos.unwrap_or(previous) * extent;
            -px(offset.clamp(0., (extent - view).max(0.)))
        };
        let sy = if self.continuous() && pending.key.1 < page.count {
            1.
        } else {
            vh
        };
        self.scroll.set_offset(point(
            axis(x, width * scale, vw, pending.origin.x),
            axis(y, height * scale, sy, pending.origin.y),
        ));
    }
}
