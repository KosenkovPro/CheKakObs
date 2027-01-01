//! The selection stays in page coordinates when the window or zoom changes.
//! It needs no text layer (scans, diagrams and photographs work too).
use super::*;
use std::{cell::Cell, rc::Rc};

#[derive(Default)]
pub(super) struct Region {
    bounds: Rc<Cell<Bounds<Pixels>>>,
    anchor: Option<[u16; 2]>,
    rect: Option<[u16; 4]>,
}

impl Region {
    pub(super) fn from_rect(rect: [u16; 4]) -> Self {
        Self {
            rect: Some(rect),
            ..Default::default()
        }
    }

    fn update(&mut self, pos: Point<Pixels>, start: bool, end: bool) {
        let fit = self.bounds.get();
        if start {
            self.anchor = None;
            self.rect = None;
            if !fit.contains(&pos) {
                return;
            }
        }
        if fit.size.width <= px(0.) || fit.size.height <= px(0.) {
            return;
        }
        let delta = pos - fit.origin;
        let [x, y] = [delta.x / fit.size.width, delta.y / fit.size.height]
            .map(|v| (v.clamp(0., 1.) * 65535.).round() as u16);
        if start {
            self.anchor = Some([x, y]);
            return;
        }
        let Some([a, b]) = self.anchor else {
            return;
        };
        let dx = fit.size.width * (a.abs_diff(x) as f32 / 65535.);
        let dy = fit.size.height * (b.abs_diff(y) as f32 / 65535.);
        self.rect =
            (dx >= px(2.) && dy >= px(2.)).then_some([a.min(x), b.min(y), a.max(x), b.max(y)]);
        if end {
            self.anchor = None;
        }
    }

    pub(super) fn selected(&self) -> Option<[u16; 4]> {
        self.rect.filter(|_| self.anchor.is_none())
    }

    pub(super) fn overlay(&self, ratio: f32, cx: &Context<Desk>) -> impl IntoElement {
        let bounds = self.bounds.clone();
        let rect = self.rect;
        let identity = Rc::downgrade(&bounds);
        let drag = identity.clone();
        let finish =
            move |s: &mut Desk, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Desk>| {
                if let Some(region) = &mut s.pdf.region
                    && identity.ptr_eq(&Rc::downgrade(&region.bounds))
                    && region.anchor.is_some()
                {
                    region.update(e.position, false, true);
                    cx.notify();
                }
            };
        let begin = Rc::downgrade(&bounds);
        div()
            .absolute()
            .inset_0()
            .cursor(CursorStyle::Crosshair)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    if let Some(region) = &mut s.pdf.region
                        && begin.ptr_eq(&Rc::downgrade(&region.bounds))
                    {
                        s.view_focus.focus(w, cx);
                        s.pdf.message.clear();
                        region.update(e.position, true, false);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if let Some(region) = &mut s.pdf.region
                    && drag.ptr_eq(&Rc::downgrade(&region.bounds))
                    && region.anchor.is_some()
                {
                    if e.dragging() {
                        region.update(e.position, false, false)
                    } else {
                        region.anchor = None;
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(finish.clone()))
            .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
            .child(layer(ratio, rect, Some(bounds)))
    }
}

pub(super) fn layer(
    ratio: f32,
    rect: Option<[u16; 4]>,
    bounds: Option<Rc<Cell<Bounds<Pixels>>>>,
) -> impl IntoElement {
    canvas(
        move |b, _, _| {
            let width = b.size.width.min(b.size.height * ratio);
            let height = width / ratio;
            let fit = Bounds::new(
                b.center() - point(width * 0.5, height * 0.5),
                size(width, height),
            );
            if let Some(bounds) = &bounds {
                bounds.set(fit);
            }
            fit
        },
        move |_, fit, w, _| {
            let Some(rect) = rect else {
                return;
            };
            let [l, t, r, b] = rect.map(|v| v as f32 / 65535.);
            let origin = fit.origin + point(fit.size.width * l, fit.size.height * t);
            let area = Bounds::new(
                origin,
                size(fit.size.width * (r - l), fit.size.height * (b - t)),
            );
            w.paint_quad(fill(area, rgba(0x806aff55)));
            w.paint_quad(outline(area, rgb(0x6246cc), BorderStyle::Solid));
        },
    )
    .size_full()
}

impl Desk {
    pub(crate) fn choosing_pdf_region(&self) -> bool {
        self.pdf.region.is_some()
    }

    pub(super) fn region_bar(&self, region: &Region, cx: &Context<Self>) -> impl IntoElement {
        let target = self.pdf.active.as_ref();
        let available = target
            .and_then(|t| self.pdf.cache.get(&key(t)))
            .filter(|c| c.requested_geometry);
        let ready =
            available.is_some_and(|c| c.result.as_ref().is_ok_and(|p| p.geometry.is_some()));
        let selected = region.selected().is_some();
        let lang = self.appearance.language;
        let hint = if available.is_none() {
            lang.text("Подготовка страницы…", "Preparing page…")
        } else if !ready {
            lang.text(
                "Координаты страницы недоступны",
                "Page coordinates unavailable",
            )
        } else if selected {
            lang.text("Область выделена", "Region selected")
        } else {
            lang.text("Обведите область мышью", "Drag to select a region")
        };
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .flex_wrap()
            .gap_2()
            .px_3()
            .py_1()
            .text_sm()
            .child(hint);
        for (action, label) in [
            ("region-link", lang.text("Копировать ссылку", "Copy link")),
            (
                "region-embed",
                lang.text("Копировать вложение", "Copy embed"),
            ),
            ("region-uri", lang.text("URI области", "Region URI")),
            ("region", lang.text("Готово  Esc", "Done  Esc")),
        ] {
            let enabled = action == "region" || (selected && ready);
            bar = bar.child(
                div()
                    .id(action)
                    .role(Role::Button)
                    .aria_label(label)
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .child(label)
                    .when(!enabled, |d| d.opacity(0.45))
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .bg(rgb(0x514280))
                            .hover(|d| d.bg(rgb(0x684ea8)))
                            .on_click(cx.listener(move |s, _, w, cx| s.pdf_key(action, w, cx)))
                    }),
            );
        }
        bar
    }
}
