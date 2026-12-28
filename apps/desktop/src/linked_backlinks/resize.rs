use super::*;
use std::{cell::Cell, rc::Rc};
use vault::LinkedSizes;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Dock {
    Right,
    Group(usize),
    Window(WindowId),
}
impl Dock {
    pub(super) fn preference(self, sizes: &mut LinkedSizes) -> &mut Option<u16> {
        match self {
            Self::Right => &mut sizes.width,
            Self::Group(_) => &mut sizes.group_height,
            Self::Window(_) => &mut sizes.window_height,
        }
    }

    pub(super) fn range(self) -> std::ops::RangeInclusive<u16> {
        if self == Self::Right {
            LinkedSizes::WIDTH
        } else {
            LinkedSizes::HEIGHT
        }
    }

    fn cursor(self) -> CursorStyle {
        if self == Self::Right {
            CursorStyle::ResizeColumn
        } else {
            CursorStyle::ResizeRow
        }
    }
}

#[derive(Clone)]
struct Grip {
    id: EntityId,
    dock: Dock,
    origin: Rc<Cell<Point<Pixels>>>,
    size: Rc<Cell<Size<Pixels>>>,
    height: u16,
}
impl Render for Grip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(1.)).cursor(self.dock.cursor())
    }
}
impl Desk {
    pub(crate) fn linked_group_order(&self) -> Vec<usize> {
        if self.split.is_none() {
            return Vec::new();
        }
        crate::grid::visual_slots(&self.grid.branches)
    }

    pub(super) fn panel_dock(&self, panel: &Linked) -> Dock {
        if let Some(window) = self.linked_window(panel) {
            Dock::Window(window)
        } else {
            self.linked_dock(panel).map_or(Dock::Right, Dock::Group)
        }
    }

    pub(super) fn resize_linked(
        &mut self,
        id: EntityId,
        dock: Dock,
        size: Option<u16>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.move_progress.is_some()
            || !self.visible_linked().contains(&id)
            || size.is_some_and(|n| !dock.range().contains(&n))
        {
            return false;
        }
        let Some(i) = self
            .linked_backlinks
            .iter()
            .position(|l| l.id() == id && self.panel_dock(l) == dock)
        else {
            return false;
        };
        let preference = dock.preference(&mut self.linked_backlinks[i].sizes);
        if *preference != size {
            *preference = size;
            cx.notify();
        }
        true
    }

    pub(crate) fn linked_divider(
        &self,
        panel: &Linked,
        dock: Dock,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = panel.id();
        let size = Rc::new(Cell::new(Size::<Pixels>::default()));
        let measured = size.clone();
        let height = match dock {
            Dock::Window(_) => panel.sizes.window_height.unwrap_or(390),
            _ => panel.sizes.group_height.unwrap_or(420),
        };
        let accent = self.accent();
        let label = if dock == Dock::Right {
            "Изменить ширину обратных ссылок"
        } else {
            "Изменить высоту обратных ссылок"
        };
        div()
            .absolute()
            .inset_0()
            .child(
                canvas(move |b, _, _| measured.set(b.size), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(
                div()
                    .id(("linked-grip", id))
                    .absolute()
                    .top_0()
                    .left_0()
                    .when(dock == Dock::Right, |d| d.h_full().w(px(5.)))
                    .when(dock != Dock::Right, |d| d.w_full().h(px(5.)))
                    .cursor(dock.cursor())
                    .hover(move |d| d.bg(accent))
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(format!(
                            "{label} · Двойной щелчок для сброса"
                        ))
                        .build(w, cx)
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                            if e.click_count == 2 {
                                cx.stop_propagation();
                                s.resize_linked(id, dock, None, cx);
                            }
                        }),
                    )
                    .on_drag(
                        Grip {
                            id,
                            dock,
                            origin: Default::default(),
                            size,
                            height,
                        },
                        |drag, _, w, cx| {
                            drag.origin.set(w.mouse_position());
                            cx.new(|_| drag.clone())
                        },
                    )
                    .on_drag_move::<Grip>(cx.listener(move |s, e: &DragMoveEvent<Grip>, _, cx| {
                        let drag = e.drag(cx).clone();
                        if drag.id != id || drag.dock != dock {
                            return;
                        }
                        let delta = drag.origin.get() - e.event.position;
                        let value = if dock == Dock::Right {
                            f32::from(drag.size.get().width + delta.x)
                        } else {
                            let h = f32::from(drag.size.get().height);
                            if h <= 0. {
                                return;
                            }
                            f32::from(drag.height) * (1. + f32::from(delta.y) / h)
                        };
                        let range = dock.range();
                        let next = (value.round() as u16).clamp(*range.start(), *range.end());
                        s.resize_linked(id, dock, Some(next), cx);
                    })),
            )
    }
}
