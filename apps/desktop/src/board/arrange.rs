use super::*;
use vault::board::Arrangement::{self, *};

use serde_json::{Value, json};

#[derive(Clone, Copy)]
struct Item {
    id: &'static str,
    ru: &'static str,
    en: &'static str,
    mode: Arrangement,
}

impl Item {
    fn title(self, lang: vault::UiLanguage) -> &'static str {
        lang.text(self.ru, self.en)
    }

    fn shortcut(self) -> Option<String> {
        let key = match self.mode {
            Front => "Shift+]",
            Forward => "]",
            Backward => "[",
            Back => "Shift+[",
            _ => return None,
        };
        let modifier = if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Ctrl"
        };
        Some(format!("{modifier}+{key}"))
    }
}

const ITEMS: [Item; 23] = [
    Item {
        id: "left",
        ru: "По левому краю",
        en: "Align left",
        mode: Left,
    },
    Item {
        id: "centerX",
        ru: "По центру по горизонтали",
        en: "Align horizontal centers",
        mode: CenterX,
    },
    Item {
        id: "right",
        ru: "По правому краю",
        en: "Align right",
        mode: Right,
    },
    Item {
        id: "top",
        ru: "По верхнему краю",
        en: "Align top",
        mode: Top,
    },
    Item {
        id: "centerY",
        ru: "По центру по вертикали",
        en: "Align vertical centers",
        mode: CenterY,
    },
    Item {
        id: "bottom",
        ru: "По нижнему краю",
        en: "Align bottom",
        mode: Bottom,
    },
    Item {
        id: "spaceX",
        ru: "Равные интервалы по горизонтали",
        en: "Distribute horizontally",
        mode: SpaceX,
    },
    Item {
        id: "spaceY",
        ru: "Равные интервалы по вертикали",
        en: "Distribute vertically",
        mode: SpaceY,
    },
    Item {
        id: "packRow",
        ru: "Расположить в ряд",
        en: "Arrange in a row",
        mode: PackRow,
    },
    Item {
        id: "packColumn",
        ru: "Расположить в столбец",
        en: "Arrange in a column",
        mode: PackColumn,
    },
    Item {
        id: "packGrid",
        ru: "Расположить по сетке",
        en: "Arrange in a grid",
        mode: PackGrid,
    },
    Item {
        id: "flowRight",
        ru: "По стрелкам слева направо",
        en: "Follow arrows left to right",
        mode: FlowRight,
    },
    Item {
        id: "flowDown",
        ru: "По стрелкам сверху вниз",
        en: "Follow arrows top to bottom",
        mode: FlowDown,
    },
    Item {
        id: "equalWidth",
        ru: "По ширине самой широкой",
        en: "Match widest card",
        mode: EqualWidth,
    },
    Item {
        id: "equalHeight",
        ru: "По высоте самой высокой",
        en: "Match tallest card",
        mode: EqualHeight,
    },
    Item {
        id: "equalSize",
        ru: "Одинаковый размер по максимуму",
        en: "Match maximum width and height",
        mode: EqualSize,
    },
    Item {
        id: "front",
        ru: "На передний план",
        en: "Bring to front",
        mode: Front,
    },
    Item {
        id: "forward",
        ru: "На слой выше",
        en: "Bring forward",
        mode: Forward,
    },
    Item {
        id: "backward",
        ru: "На слой ниже",
        en: "Send backward",
        mode: Backward,
    },
    Item {
        id: "back",
        ru: "На задний план",
        en: "Send to back",
        mode: Back,
    },
    Item {
        id: "autoSelectedEnds",
        ru: "Автопривязка на выделенных карточках",
        en: "Auto-attach selected endpoints",
        mode: AutoSelectedEnds,
    },
    Item {
        id: "autoInternal",
        ru: "Автопривязка внутренних связей",
        en: "Auto-attach internal connections",
        mode: AutoInternal,
    },
    Item {
        id: "fitGroup",
        ru: "Подогнать рамку по содержимому",
        en: "Fit group to contents",
        mode: FitGroup,
    },
];

// Layer and endpoint commands are shared. Internal links also apply to one group.
fn items(view: &View) -> &'static [Item] {
    const FIT: usize = ITEMS.len() - 1;
    const INTERNAL: usize = FIT - 1;
    const LAYERS: usize = INTERNAL - 1 - 4;
    if !view.multi.is_empty() {
        &ITEMS[..FIT]
    } else if view
        .selected_node
        .and_then(|i| view.data.nodes.get(i))
        .is_some_and(|node| matches!(node.kind, Kind::Group { .. }))
    {
        &ITEMS[LAYERS..]
    } else {
        &ITEMS[LAYERS..INTERNAL]
    }
}

pub(super) fn mode(id: &str) -> Option<Arrangement> {
    ITEMS
        .iter()
        .find(|item| item.id == id)
        .map(|item| item.mode)
}

pub(super) struct Menu {
    session: u64,
    index: usize,
    error: Option<String>,
    scroll: ScrollHandle,
}
impl Default for Menu {
    fn default() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            session: NEXT.fetch_add(1, Ordering::Relaxed),
            index: 0,
            error: None,
            scroll: Default::default(),
        }
    }
}

impl Menu {
    fn message(&self, lang: vault::UiLanguage) -> Option<&str> {
        let reason = self.error.as_deref()?;
        let en = match reason {
            "Выберите хотя бы два объекта для изменения размера" => {
                "Select at least two objects to resize."
            }
            "Выбранные размеры уже совпадают" => {
                "The selected dimensions already match."
            }
            "Выберите одну группу" => "Select one group.",
            "В группе нет целиком вложенных объектов" => {
                "No objects are fully inside this group."
            }
            "Рамка уже соответствует содержимому" => {
                "The group already fits its contents."
            }
            "Группа выходит за пределы холста" => {
                "The group would exceed the canvas bounds."
            }
            "Выберите карточку или группу" => "Select a card or group.",
            "Выделение уже на этом уровне" => {
                "The selection is already at this layer."
            }
            "Выделение изменилось" => "The selection has changed.",
            "Нет заданных вручную сторон для этих связей" => {
                "No fixed sides on the matching connections."
            }
            "Между выбранными объектами нет стрелок" => {
                "No arrows connect the selected objects."
            }
            "Нужны хотя бы две независимые карточки или группы" => {
                "Select at least two independent cards or groups."
            }
            "Для равных интервалов нужны три независимые карточки или группы" => {
                "Select at least three independent cards or groups to distribute them."
            }
            "Карточка входит в две группы с разным смещением. Выделите группы по отдельности" => {
                "A shared card would move in two directions. Select the groups separately."
            }
            "Результат выходит за границы холста" => {
                "This move would exceed the canvas bounds."
            }
            "Карточки уже расположены так" => {
                "The cards already have this arrangement."
            }
            _ => return Some(reason),
        };
        Some(lang.text(reason, en))
    }

    fn navigate(&mut self, key: &str, count: usize) {
        self.index = match key {
            "home" => 0,
            "end" => count - 1,
            "up" => (self.index + count - 1) % count,
            "down" => (self.index + 1) % count,
            _ => return,
        };
        self.error = None;
        self.scroll.scroll_to_item(self.index);
    }
}

impl View {
    pub(super) fn arrangement_preview_title(
        &self,
        lang: vault::UiLanguage,
    ) -> Option<&'static str> {
        let menu = self.arrange.as_ref()?;
        self.arrangement_ready().then_some(())?;
        items(self).get(menu.index).map(|item| item.title(lang))
    }

    pub(super) fn arrangement_ready(&self) -> bool {
        self.arrangement_idle()
            && !self.read_only
            && self.external.is_none()
            && !self.options_open
            && self.selected_node.is_some()
    }

    fn arrangement_token(&self) -> String {
        let menu = self
            .arrange
            .as_ref()
            .map(|m| (m.session, m.index, &m.error));
        mcp_session::digest_hex(
            &json!([
                super::mcp::traversal_token(self),
                format!("{:p}", Arc::as_ptr(&self.write_scope)),
                menu,
                self.arrangement_ready()
            ])
            .to_string(),
        )
    }

    pub(super) fn arrangement_snapshot(&self, lang: vault::UiLanguage) -> Value {
        let list = items(self);
        let index = self.arrange.as_ref().map(|m| m.index);
        let ready = self.arrangement_ready();
        let commands = if ready {
            list.iter().map(|item| json!({"mode":item.id, "label":item.title(lang), "shortcut":item.shortcut()})).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        json!({"open":self.arrange.is_some(), "available":ready, "token":self.arrangement_token(),
            "mode":index.and_then(|i|list.get(i)).map(|item|item.id),
            "error":self.arrange.as_ref().and_then(|m|m.message(lang)), "items":commands})
    }

    pub(super) fn control_arrangement(&mut self, a: &Value) -> Result<(), &'static str> {
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        mcp_session::check_parameters(
            a,
            if op == "arrangeSelect" {
                &["mode"]
            } else {
                &[]
            },
        )?;
        if a["token"] != self.arrangement_token() {
            return Err("Refresh desktop_canvas arrangement");
        }
        if op == "arrangeClose" {
            self.arrange = None;
            return Ok(());
        }
        if !self.arrangement_ready() {
            return Err("Select editable Canvas nodes first");
        }
        let list = items(self);
        if op == "arrangeOpen" {
            self.arrange.get_or_insert_with(Default::default);
            return Ok(());
        }
        let menu = self
            .arrange
            .as_mut()
            .ok_or("Open the arrangement menu first")?;
        match op {
            "arrangeNext" => menu.navigate("down", list.len()),
            "arrangePrevious" => menu.navigate("up", list.len()),
            "arrangeSelect" => {
                let index = list
                    .iter()
                    .position(|item| a["mode"] == item.id)
                    .ok_or("Choose a listed arrangement mode")?;
                menu.index = index;
                menu.error = None;
                menu.scroll.scroll_to_item(index);
            }
            _ => return Err("Unknown arrangement action"),
        }
        Ok(())
    }

    pub(super) fn menu_arrangement(
        &mut self,
        a: &Value,
        cx: &mut Context<Desk>,
    ) -> Result<vault::board::ArrangementDraft, &'static str> {
        if !self.arrangement_ready() || a["token"] != self.arrangement_token() {
            return Err("Refresh desktop_canvas arrangement");
        }
        let selection = self.selection();
        let list = items(self);
        let menu = self
            .arrange
            .as_mut()
            .ok_or("Open the arrangement menu first")?;
        let item = list.get(menu.index).ok_or("Selection changed")?;
        match self
            .data
            .arrange_selection(&self.path, &selection, item.mode)
        {
            Ok(draft) => Ok(draft),
            Err(error) => {
                menu.error = Some(error);
                cx.notify();
                Err("Cannot arrange these nodes. Read desktop_canvas arrangement.error")
            }
        }
    }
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
        let Some(item) = items(v).get(index).copied() else {
            return;
        };
        match v.data.arrange_selection(&v.path, &v.selection(), item.mode) {
            Ok(draft) => {
                v.arrange = None;
                self.review_arrangement(item.title(self.appearance.language), draft, w, cx)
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
        if crate::hotkeys::primary(mods)
            && !mods.alt
            && !v.options_open
            && v.drag.is_none()
            && v.gesture.is_none()
            && v.wire.is_none()
            && v.external.is_none()
            && let Some(mode) = match crate::hotkeys::chord(key).as_deref() {
                Some("Ctrl+]") => Some(Forward),
                Some("Ctrl+Shift+]") => Some(Front),
                Some("Ctrl+[") => Some(Backward),
                Some("Ctrl+Shift+[") => Some(Back),
                _ => None,
            }
            && let Some(index) = items(v).iter().position(|item| item.mode == mode)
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
        let count = items(v).len();
        let Some(menu) = &mut v.arrange else {
            return false;
        };
        let index = menu.index;
        match e.keystroke.key.as_str() {
            "escape" => v.arrange = None,
            key @ ("up" | "down" | "home" | "end") => menu.navigate(key, count),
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
        let lang = self.appearance.language;
        for (i, item) in items(v).iter().enumerate() {
            let selected = selected.clone();
            let label = item.title(lang);
            let shortcut = item.shortcut();
            let session = menu.session;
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
                    .when(i > 0 && matches!(item.mode, PackRow | Front), |d| {
                        d.border_t_1().border_color(tint).mt_1()
                    })
                    .when(menu.index == i, |d| d.bg(tint))
                    .hover(move |d| d.bg(tint))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(label)
                    .when_some(shortcut, |row, key| {
                        row.child(div().text_xs().opacity(0.7).child(key))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.board.as_ref().is_some_and(|b| {
                            std::rc::Rc::ptr_eq(&bounds, &b.bounds)
                                && b.selection() == *selected
                                && b.arrange.as_ref().is_some_and(|m| session == m.session)
                        }) {
                            s.apply_arrangement(i, w, cx)
                        }
                    })),
            );
        }
        let hint=menu.message(lang).map(str::to_owned).unwrap_or_else(||match items(v).get(menu.index).map(|item| item.mode) {
            Some(FitGroup) => lang.text(
                "Рамка охватит полностью вложенные объекты. Сами объекты останутся на месте.",
                "Fit around fully enclosed objects without moving them.",
            ).into(),
            Some(AutoInternal) => lang.text(
                "Убрать фиксированные стороны связей внутри выделения, включая содержимое групп. Внешние связи не изменятся.",
                "Remove fixed sides only between selected objects, including group contents. External connections stay unchanged.",
            ).into(),
            Some(AutoSelectedEnds) => lang.text(
                "Убрать фиксированные стороны у выделенных объектов и содержимого групп. Внешние концы связей останутся на месте.",
                "Remove fixed sides on selected objects and group contents. Keep the opposite endpoints on external cards.",
            ).into(),
            Some(FlowRight | FlowDown) => lang.text(
                "Уровни определяются стрелками между выбранными объектами. Циклы остаются на одном уровне. Группы перемещаются целиком.",
                "Arrows between selected objects determine levels. Cycles share a level. Groups move with their contents.",
            ).into(),
            Some(EqualWidth | EqualHeight | EqualSize) => lang.text(
                "Размеры увеличатся до наибольших в выделении. Левые верхние углы останутся на месте.",
                "Expand to the largest selected dimensions. Top left corners stay fixed.",
            ).into(),
            _ if v.multi.is_empty() => {
            lang.text("Alt + щелчок выбирает карточку под текущей. Группа меняет слой вместе с содержимым.", "Alt + click selects the card underneath. Groups change layers with their contents.").into()
            }
            _ => {
            lang.text("Группы перемещаются вместе с содержимым. Для интервалов выберите от трёх объектов.", "Groups move with their contents. Select at least three independent objects to distribute them.").into()
            }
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
                        .child(v.layer_label(i, self.appearance.language)),
                )
            })
            .child(list)
            .child(div().p_2().text_xs().child(hint))
    }
}
