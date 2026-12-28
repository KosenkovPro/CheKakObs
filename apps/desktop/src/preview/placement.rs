use super::*;
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy)]
struct Drag {
    offset: Point<Pixels>,
    before: Option<Point<Pixels>>,
    pinned: bool,
}

#[derive(Default)]
pub(super) struct Placement {
    pub(super) origin: Option<Point<Pixels>>,
    drag: Rc<Cell<Option<Drag>>>,
}

fn constrain(at: Point<Pixels>, viewport: Size<Pixels>, card: Size<Pixels>) -> Point<Pixels> {
    let edge = |v: Pixels, space: Pixels, extent: Pixels| {
        v.clamp(px(8.), (space - extent - px(8.)).max(px(8.)))
    };
    point(
        edge(at.x, viewport.width, card.width),
        edge(at.y, viewport.height, card.height),
    )
}

impl Hover {
    pub(super) fn moving(&self) -> bool {
        self.placement.drag.get().is_some()
    }

    pub(super) fn cancel_move(&mut self) {
        if let Some(drag) = self.placement.drag.take() {
            self.placement.origin = drag.before;
            self.pinned = drag.pinned;
            self.serial = next_serial();
        }
    }

    pub(super) fn place(
        &mut self,
        at: Option<Point<Pixels>>,
        viewport: Size<Pixels>,
    ) -> Result<(), &'static str> {
        let bounds = self.bounds.get().ok_or("Wait for the preview to render")?;
        self.placement.origin = at.map(|p| constrain(p, viewport, bounds.size));
        self.pinned = true;
        self.serial = next_serial();
        Ok(())
    }

    pub(super) fn grip(&self, lang: vault::UiLanguage) -> impl IntoElement {
        let hint = lang.text(
            "Перетащите для закрепления. Двойной щелчок возвращает к ссылке",
            "Drag to pin and move. Double-click to return to the link",
        );
        let desk = self.desk.clone();
        let serial = self.serial;
        let watch = self.placement.drag.clone();
        let owner = desk.clone();
        let track = move |p: Option<Point<Pixels>>, end: bool, w: &mut Window, cx: &mut App| {
            let Some(drag) = watch.get() else { return };
            let _ = owner.update(cx, |d, cx| {
                let Some(h) = d
                    .hover
                    .as_mut()
                    .filter(|h| Rc::ptr_eq(&watch, &h.placement.drag))
                else {
                    return;
                };
                if let (Some(p), Some(bounds)) = (p, h.bounds.get()) {
                    h.placement.origin =
                        Some(constrain(p - drag.offset, w.viewport_size(), bounds.size));
                }
                if end {
                    watch.set(None);
                    h.serial = next_serial();
                }
                cx.notify();
                cx.stop_propagation();
            });
        };
        div()
            .id("preview-move")
            .relative()
            .flex_none()
            .w(px(16.))
            .h(px(22.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .aria_label(hint)
            .cursor(if self.moving() {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::OpenHand
            })
            .hover(|d| d.bg(rgba(0x88888848)))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
            .child(div().flex().gap(px(2.)).children((0..2).map(|_| {
                div().flex().flex_col().gap(px(2.)).children(
                    (0..3).map(|_| div().size(px(2.)).rounded_full().bg(rgba(0x92929cff))),
                )
            })))
            .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                cx.stop_propagation();
                w.prevent_default();
                let _ = desk.update(cx, |d, cx| {
                    let Some(h) = d.hover.as_mut().filter(|h| h.serial == serial) else {
                        return;
                    };
                    let Some(b) = h.bounds.get() else { return };
                    if e.click_count == 2 {
                        let _ = h.place(None, w.viewport_size());
                    } else {
                        h.placement.drag.set(Some(Drag {
                            offset: e.position - b.origin,
                            before: h.placement.origin,
                            pinned: h.pinned,
                        }));
                        h.pinned = true;
                        h.serial = next_serial();
                    }
                    cx.notify();
                });
            })
            // Track outside the grip even over occluding editor layers.
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, w, _| {
                        let up = track.clone();
                        w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                            if !phase.bubble() {
                                // A release outside the window may arrive only as a buttonless
                                // move. Keep the last dragged position in that case.
                                let down = e.pressed_button == Some(MouseButton::Left);
                                track(down.then_some(e.position), !down, w, cx);
                            }
                        });
                        w.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                            if !phase.bubble() && e.button == MouseButton::Left {
                                up(Some(e.position), true, w, cx);
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_position_keeps_header_and_edges_visible() {
        let viewport = size(px(800.), px(500.));
        let card = size(px(360.), px(272.));
        assert_eq!(
            constrain(point(px(-40.), px(700.)), viewport, card),
            point(px(8.), px(220.))
        );
        assert_eq!(
            constrain(point(px(790.), px(30.)), viewport, card),
            point(px(432.), px(30.))
        );
        assert_eq!(
            constrain(point(px(30.), px(90.)), card, viewport),
            point(px(8.), px(8.))
        );
    }
}
