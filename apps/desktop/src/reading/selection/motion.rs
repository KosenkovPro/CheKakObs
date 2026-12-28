use super::*;
use std::{cell::RefCell, rc::Rc, time::Instant};

#[derive(Default)]
pub(super) struct Motion {
    start: Option<Point<Pixels>>,
    last: Option<Instant>,
    hits: Rc<RefCell<Vec<Hit>>>,
}
struct Hit {
    bounds: Bounds<Pixels>,
    row: usize,
    offset: usize,
    text: Option<TextLayout>,
}
impl Motion {
    pub(super) fn track(
        &self,
        div: Stateful<Div>,
        row: usize,
        offset: usize,
        text: Option<TextLayout>,
    ) -> Stateful<Div> {
        let hits = self.hits.clone();
        div.relative().child(
            canvas(
                |_, _, _| (),
                move |bounds, _, _, _| {
                    let bounds = text.as_ref().map_or(bounds, TextLayout::bounds);
                    hits.borrow_mut().push(Hit {
                        bounds,
                        row,
                        offset,
                        text,
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
    }
}
impl Selection {
    pub(super) fn begin_drag(&mut self, pos: Point<Pixels>) {
        self.preferred_column = None;
        self.preferred_x = None;
        self.trailing = false;
        self.dragging = true;
        self.motion = Motion {
            start: Some(pos),
            ..Default::default()
        };
    }

    pub(crate) fn track_page<T: 'static>(
        &self,
        div: Stateful<Div>,
        page: &Arc<Page>,
        scroll: &ScrollHandle,
        blocks: &code::Blocks,
        get: impl Fn(&mut T) -> Option<&mut Selection> + Copy + 'static,
        cx: &Context<T>,
    ) -> Stateful<Div> {
        self.begin_frame(page, blocks);
        let finish = move |owner: &mut T, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<T>| {
            let Some(s) = get(owner) else { return };
            if s.dragging {
                s.end_drag();
                cx.notify();
            }
        };
        let div = div.on_mouse_up(MouseButton::Left, cx.listener(finish));
        if !self.dragging || !self.page.ptr_eq(&Arc::downgrade(page)) {
            // Cover a press and release within one frame. Once painted, the
            // window listener below resolves the final position before release.
            return div.on_mouse_up_out(MouseButton::Left, cx.listener(finish));
        }
        let owner = cx.weak_entity();
        let scroll = scroll.clone();
        let blocks = blocks.clone();
        let hits = self.motion.hits.clone();
        hits.borrow_mut().clear();
        // Keep this child after the rows so their scroll indices never shift.
        div.child(
            canvas(
                |_, _, _| (),
                move |_, _, w, _| {
                    let painted = Rc::new(hits.take());
                    // The page stops receiving moves when a selection crosses
                    // into a sidebar or a neighbouring pane. Observe this drag
                    // only, without claiming events from other controls.
                    let moving = owner.clone();
                    let drag = hits.clone();
                    w.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                        if phase.bubble() {
                            return;
                        }
                        let _ = moving.update(cx, |owner, cx| {
                            let Some(s) = get(owner) else { return };
                            if !s.dragging || !Rc::ptr_eq(&drag, &s.motion.hits) {
                                return;
                            }
                            if e.pressed_button != Some(MouseButton::Left) {
                                s.end_drag();
                            } else if s.motion.start != Some(e.position) {
                                s.motion.start = None;
                            } else {
                                return;
                            }
                            cx.notify();
                        });
                    });
                    let release = owner.clone();
                    let drag = hits.clone();
                    let viewport = scroll.clone();
                    let code = blocks.clone();
                    let targets = painted.clone();
                    w.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                        if phase.bubble()
                            || e.button != MouseButton::Left
                            || viewport.bounds().contains(&e.position)
                        {
                            return;
                        }
                        let _ = release.update(cx, |owner, cx| {
                            let Some(s) = get(owner) else { return };
                            if s.dragging && Rc::ptr_eq(&drag, &s.motion.hits) {
                                s.advance(&viewport, &code, e.position, &targets, true);
                                s.end_drag();
                                cx.notify();
                            }
                        });
                    });
                    w.on_next_frame(move |w, cx| {
                        let _ = owner.update(cx, |owner, cx| {
                            let Some(s) = get(owner) else { return };
                            if !s.dragging || !Rc::ptr_eq(&hits, &s.motion.hits) {
                                return;
                            }
                            if !w.is_window_active() {
                                s.end_drag();
                                cx.notify();
                                return;
                            }
                            if s.motion.start.is_none()
                                && s.advance(&scroll, &blocks, w.mouse_position(), &painted, false)
                            {
                                cx.notify();
                            }
                        });
                    });
                },
            )
            .absolute(),
        )
    }

    fn advance(
        &mut self,
        scroll: &ScrollHandle,
        blocks: &code::Blocks,
        p: Point<Pixels>,
        hits: &[Hit],
        releasing: bool,
    ) -> bool {
        let bounds = scroll.bounds();
        if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
            self.motion.last = None;
            return false;
        }
        let outside = !bounds.contains(&p);
        let p = point(
            p.x.clamp(bounds.left(), bounds.right()),
            p.y.clamp(bounds.top(), bounds.bottom()),
        );
        let speed =
            crate::drag_scroll::edge_speed((p.y - bounds.top()).into(), bounds.size.height.into());
        let nearest = hits
            .iter()
            .filter(|h| h.bounds.intersects(&bounds))
            .min_by_key(|h| {
                let b = h.bounds;
                (
                    (b.top() - p.y).max(p.y - b.bottom()).max(px(0.)),
                    (b.left() - p.x).max(p.x - b.right()).max(px(0.)),
                )
            });
        let horizontal = nearest
            .filter(|hit| {
                self.cells.is_none() && p.y >= hit.bounds.top() && p.y <= hit.bounds.bottom()
            })
            .and_then(|hit| blocks.horizontal(hit.row))
            .and_then(|handle| {
                let b = handle.bounds();
                if b.size.width <= px(0.) {
                    return None;
                }
                let x_in_code = (p.x - b.left()).clamp(px(0.), b.size.width);
                let dx = crate::drag_scroll::edge_speed(x_in_code.into(), b.size.width.into());
                let x = handle.offset().x;
                ((dx > 0. && x < px(0.)) || (dx < 0. && x > -handle.max_offset().x))
                    .then_some((handle, dx))
            });
        if !outside && speed == 0. && horizontal.is_none() {
            self.motion.last = None;
            return false;
        }
        let now = Instant::now();
        let dt = self.motion.last.replace(now).map_or(1. / 60., |prev| {
            now.duration_since(prev).as_secs_f32().min(0.05)
        });
        let mut changed = false;
        if let Some(hit) = nearest {
            let index = hit.offset
                + hit.text.as_ref().map_or(0, |t| {
                    t.index_for_position(p).unwrap_or_else(|i| i).min(t.len())
                });
            let head = match &mut self.cells {
                Some(rect) => &mut rect.head,
                None => &mut self.head,
            };
            changed = *head != (hit.row, index);
            *head = (hit.row, index);
            if self.cells.is_none() {
                let previous = self.trailing;
                self.pointer_edge(p.y);
                changed |= previous != self.trailing;
            }
            if self.cells.is_some()
                && ((speed < 0. && p.y > hit.bounds.bottom())
                    || (speed > 0. && p.y < hit.bounds.top()))
            {
                return changed;
            }
        } else if self.cells.is_some() {
            return false;
        }
        if releasing {
            return changed;
        }
        if let Some((handle, dx)) = horizontal {
            let x = (handle.offset().x + px(dx * dt)).clamp(-handle.max_offset().x, px(0.));
            if x != handle.offset().x {
                handle.set_offset(point(x, px(0.)));
                changed = true;
            }
        }
        let offset = scroll.offset();
        let y = (offset.y + px(speed * dt)).clamp(-scroll.max_offset().y, px(0.));
        if y != offset.y {
            scroll.set_offset(point(offset.x, y));
            return true;
        }
        changed
    }
}
