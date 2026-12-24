use super::*;
use vault::board::Arrangement::{self, *};

const ITEMS: [(&str, Arrangement); 8] = [
    ("По левому краю", Left),
    ("По центру по горизонтали", CenterX),
    ("По правому краю", Right),
    ("По верхнему краю", Top),
    ("По центру по вертикали", CenterY),
    ("По нижнему краю", Bottom),
    ("Равные интервалы по горизонтали", SpaceX),
    ("Равные интервалы по вертикали", SpaceY),
];

#[derive(Default)]
pub(super) struct Menu {
    index: usize,
    error: Option<String>,
    scroll: ScrollHandle,
}
impl Desk {
    fn apply_arrangement(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = &mut self.board else { return };
        if v.arrange.is_none()
            || v.multi.is_empty()
            || v.pending.is_some()
            || v.edit.is_some()
            || v.history.is_some()
            || v.external.is_some()
            || !self.workspace.canvas
            || self.review.is_some()
            || self.move_progress.is_some()
        {
            return;
        }
        let (title, mode) = ITEMS[index];
        match v.data.arrange_selection(&v.path, &v.multi, mode) {
            Ok(draft) => {
                v.arrange = None;
                self.review_arrangement(title, draft, w, cx)
            }
            Err(error) => {
                if let Some(menu) = &mut v.arrange {
                    menu.index = index;
                    menu.error = Some(error);
                }
                cx.notify()
            }
        }
    }
    pub(super) fn arrangement_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(v) = &mut self.board else {
            return false;
        };
        if v.edit.is_some()
            || v.history.is_some()
            || v.multi.is_empty()
            || !self.view_focus.is_focused(w)
        {
            return false;
        }
        let Some(menu) = &mut v.arrange else {
            return false;
        };
        let index = menu.index;
        match e.keystroke.key.as_str() {
            "escape" => v.arrange = None,
            "up" | "down" => {
                menu.index = if e.keystroke.key == "up" {
                    (index + ITEMS.len() - 1) % ITEMS.len()
                } else {
                    (index + 1) % ITEMS.len()
                };
                menu.error = None;
                menu.scroll.scroll_to_item(menu.index);
            }
            "enter" if !e.is_held => self.apply_arrangement(index, w, cx),
            _ => {
                v.arrange = None;
                cx.notify();
                return false;
            }
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
        true
    }
    pub(super) fn arrange_panel(
        &self,
        v: &View,
        menu: &Menu,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let mut list = div()
            .id("arrange-list")
            .track_scroll(&menu.scroll)
            .max_h((v.bounds.get().size.height - px(150.)).max(px(64.)))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        for (i, (label, _)) in ITEMS.into_iter().enumerate() {
            let bounds = v.bounds.clone();
            let tint = self.selected();
            list = list.child(
                div()
                    .id(("arrange-item", i))
                    .role(Role::Button)
                    .aria_label(label)
                    .px_2()
                    .py_1()
                    .flex_none()
                    .rounded_md()
                    .cursor_pointer()
                    .when(menu.index == i, |d| d.bg(tint))
                    .hover(move |d| d.bg(tint))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.board
                            .as_ref()
                            .is_some_and(|b| std::rc::Rc::ptr_eq(&bounds, &b.bounds))
                        {
                            s.apply_arrangement(i, w, cx)
                        }
                    })),
            );
        }
        div().absolute().top(px(50.)).right_2().w(px(314.)).max_w_full().occlude()
            .bg(self.panel()).rounded_lg().shadow_lg().p_2().text_sm()
            .child(list)
            .child(div().p_2().text_xs().child(menu.error.clone().unwrap_or_else(||"Группы двигаются вместе с содержимым. Для интервалов выберите от трёх объектов.".into())))
    }
}
