use super::*;
use vault::board::Arrangement::{self, *};

const LAYERS: [(&str, Arrangement); 4] = [
    ("На передний план", Front),
    ("На слой выше", Forward),
    ("На слой ниже", Backward),
    ("На задний план", Back),
];
const ITEMS: [(&str, Arrangement); 12] = [
    ("По левому краю", Left),
    ("По центру по горизонтали", CenterX),
    ("По правому краю", Right),
    ("По верхнему краю", Top),
    ("По центру по вертикали", CenterY),
    ("По нижнему краю", Bottom),
    ("Равные интервалы по горизонтали", SpaceX),
    ("Равные интервалы по вертикали", SpaceY),
    LAYERS[0],
    LAYERS[1],
    LAYERS[2],
    LAYERS[3],
];
fn items(single: bool) -> &'static [(&'static str, Arrangement)] {
    if single { &LAYERS } else { &ITEMS }
}

#[derive(Default)]
pub(super) struct Menu {
    index: usize,
    error: Option<String>,
    scroll: ScrollHandle,
}
impl Desk {
    fn apply_arrangement(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = &mut self.board else { return };
        if v.read_only
            || v.arrange.is_none()
            || v.selected_node.is_none()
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
        let Some(&(title, mode)) = items(v.multi.is_empty()).get(index) else {
            return;
        };
        match v.data.arrange_selection(&v.path, &v.selection(), mode) {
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
        if v.read_only
            || v.edit.is_some()
            || v.history.is_some()
            || v.selected_node.is_none()
            || !self.view_focus.is_focused(w)
        {
            return false;
        }
        let key = &e.keystroke;
        let mods = key.modifiers;
        if (mods.control || mods.platform)
            && !mods.alt
            && !v.options_open
            && v.drag.is_none()
            && v.gesture.is_none()
            && v.wire.is_none()
            && v.external.is_none()
            && let Some(mode) = match key.key.as_str() {
                "]" | "}" => Some(if mods.shift { Front } else { Forward }),
                "[" | "{" => Some(if mods.shift { Back } else { Backward }),
                _ => None,
            }
            && let Some(index) = items(v.multi.is_empty())
                .iter()
                .position(|(_, item)| *item == mode)
        {
            w.prevent_default();
            cx.stop_propagation();
            if !e.is_held {
                let menu = v.arrange.get_or_insert_with(Default::default);
                menu.index = index;
                menu.scroll.scroll_to_item(index);
                self.apply_arrangement(index, w, cx);
            }
            return true;
        }
        let Some(menu) = &mut v.arrange else {
            return false;
        };
        let index = menu.index;
        let count = items(v.multi.is_empty()).len();
        match e.keystroke.key.as_str() {
            "escape" => v.arrange = None,
            "up" | "down" => {
                menu.index = if e.keystroke.key == "up" {
                    (index + count - 1) % count
                } else {
                    (index + 1) % count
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
        let selected = std::rc::Rc::new(v.selection());
        for (i, &(label, mode)) in items(v.multi.is_empty()).iter().enumerate() {
            let selected = selected.clone();
            let shortcut = match mode {
                Front => Some("Shift+]"),
                Forward => Some("]"),
                Backward => Some("["),
                Back => Some("Shift+["),
                _ => None,
            };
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
                    .when(i == 8, |d| d.border_t_1().border_color(tint).mt_1())
                    .when(menu.index == i, |d| d.bg(tint))
                    .hover(move |d| d.bg(tint))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(label)
                    .when_some(shortcut, |row, key| {
                        let modifier = if cfg!(target_os = "macos") {
                            "Cmd"
                        } else {
                            "Ctrl"
                        };
                        row.child(
                            div()
                                .text_xs()
                                .opacity(0.7)
                                .child(format!("{modifier}+{key}")),
                        )
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.board.as_ref().is_some_and(|b| {
                            std::rc::Rc::ptr_eq(&bounds, &b.bounds) && b.selection() == *selected
                        }) {
                            s.apply_arrangement(i, w, cx)
                        }
                    })),
            );
        }
        let hint=menu.error.clone().unwrap_or_else(||if v.multi.is_empty(){
            "Alt + щелчок выбирает карточку под текущей. Группа меняет слой вместе с содержимым.".into()
        }else{
            "Группы перемещаются вместе с содержимым. Для интервалов выберите от трёх объектов.".into()
        });
        div()
            .absolute()
            .top(px(50.))
            .right_2()
            .w(px(314.))
            .max_w_full()
            .occlude()
            .bg(self.panel())
            .rounded_lg()
            .shadow_lg()
            .p_2()
            .text_sm()
            .when_some(v.selected_node.filter(|_| v.multi.is_empty()), |d, i| {
                d.child(
                    div()
                        .px_2()
                        .py_1()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(v.layer_label(i)),
                )
            })
            .child(list)
            .child(div().p_2().text_xs().child(hint))
    }
}
