//! Import only explicit user-supplied JSON. Never resolve a vault config path.
use super::*;
use serde_json::{Value, json};

pub(super) struct Plan {
    before: vault::GraphState,
    next: vault::GraphState,
    pub(super) changes: Vec<Value>,
    pub(super) ignored: usize,
    undo: bool,
}

impl Graph {
    pub(super) fn can_import(&self, cx: &App) -> bool {
        !self.busy(cx) && self.pending.is_none() && !cx.has_active_drag()
    }

    pub(super) fn import_undo(&self, cx: &App) -> Option<&Rc<Plan>> {
        self.import
            .as_ref()?
            .as_ref()
            .ok()
            .filter(|plan| plan.undo && plan.applicable(self, cx))
    }

    fn import_state(&self, cx: &App) -> vault::GraphState {
        let mut state = self.state(false, cx);
        // Navigation, pinned positions and zoom do not participate in this import.
        state.options.pins.clear();
        state.pan = [0.; 2];
        state.zoom = 1.;
        state
    }
}

impl Plan {
    pub(super) fn parse(g: &Graph, text: &str, cx: &App) -> Result<Self, &'static str> {
        let before = g.import_state(cx);
        let vault::graph::GraphImport {
            next,
            changes,
            ignored,
        } = vault::graph::GraphImport::parse(&before, text)?;
        Ok(Self {
            before,
            next,
            changes,
            ignored,
            undo: false,
        })
    }

    pub(super) fn applicable(&self, g: &Graph, cx: &App) -> bool {
        !self.changes.is_empty() && g.can_import(cx) && self.before == g.import_state(cx)
    }
}

impl Desk {
    pub(super) fn apply_graph_import(
        &mut self,
        plan: &Plan,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.mcp_dialog_open() || !self.graph.as_ref().is_some_and(|g| plan.applicable(g, cx)) {
            return false;
        }
        if !self.install_graph_settings(plan.next.clone(), w, cx) {
            return false;
        }
        let g = self.graph.as_mut().expect("installed graph settings");
        g.before_reset = None;
        if !plan.undo {
            g.import = Some(Ok(Rc::new(Plan {
                before: g.import_state(cx),
                next: plan.before.clone(),
                changes: plan.changes.iter().map(|change| json!({
                    "field":change["field"],"before":change["after"],"after":change["before"]
                })).collect(),
                ignored: 0,
                undo: true,
            })));
        }
        cx.notify();
        true
    }

    pub(super) fn graph_import_button(&self, g: &Graph, cx: &Context<Self>) -> impl IntoElement {
        let lang = self.appearance.language;
        let label = lang.text(
            "Предпросмотр graph.json из буфера обмена",
            "Preview graph.json from clipboard",
        );
        let owner = g.query.entity_id();
        let hover = self.chrome_hover();
        div()
            .id(("graph-import", owner))
            .role(Role::Button)
            .aria_label(label)
            .size(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .child("⇩")
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            .on_click(cx.listener(move |desk, _, _, cx| {
                if !desk.graph_active(owner) || !desk.right_panel_open() || desk.mcp_dialog_open() {
                    return;
                }
                let Some(g) = desk.graph.as_mut().filter(|g| g.can_import(cx)) else {
                    return;
                };
                let source = cx
                    .read_from_clipboard()
                    .and_then(|i| i.text())
                    .unwrap_or_default();
                g.import = Some(Plan::parse(g, &source, cx).map(Rc::new));
                cx.notify();
            }))
    }

    pub(super) fn graph_import_panel(&self, g: &Graph, cx: &Context<Self>) -> Option<Div> {
        let lang = self.appearance.language;
        let owner = g.query.entity_id();
        let preview = g.import.as_ref()?;
        let close = div()
            .id(("graph-import-cancel", owner))
            .role(Role::Button)
            .cursor_pointer()
            .px_2()
            .child(lang.text("Закрыть", "Close"))
            .on_click(cx.listener(move |desk, _, _, cx| {
                if desk.graph_active(owner)
                    && let Some(g) = desk.graph.as_mut()
                {
                    g.import = None;
                    cx.notify();
                }
            }));
        let mut actions = div().flex().items_center().flex_wrap().child(close);
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .min_w_0()
            .p_2()
            .gap_1()
            .bg(self.panel())
            .text_sm()
            .border_b_1()
            .border_color(self.chrome_line());
        match preview {
            Err(message) => {
                panel = panel
                    .child(lang.text("Не удалось прочитать graph.json", "Cannot read graph.json"))
                    .child(if lang == vault::UiLanguage::Ru {
                        match *message {
                            "graph.json exceeds 64 KiB" => "Размер файла превышает 64 КиБ",
                            "Expected a boolean graph switch" => {
                                "Для переключателя требуется true или false"
                            }
                            "Expected a numeric graph parameter" => {
                                "Для параметра графа требуется число"
                            }
                            "Graph parameter outside the supported slider range" => {
                                "Значение вне диапазона ползунка"
                            }
                            "Invalid graph search" => "Недопустимый поисковый запрос",
                            "Invalid colorGroups" => "Неверный формат цветовых групп",
                            "Too many graph groups" => "Допускается не более 24 групп",
                            "Expected graph queries and opaque RGB colors" => {
                                "Проверьте запросы и непрозрачные цвета RGB"
                            }
                            "Unsupported graph search or group filter" => {
                                "Запрос или фильтр группы не поддерживается"
                            }
                            _ => "Вставьте JSON с уникальными полями, максимум 512 полей",
                        }
                    } else {
                        *message
                    });
            }
            Ok(plan) => {
                let ready = plan.applicable(g, cx);
                let mut rows = div()
                    .id(("graph-import-list", owner))
                    .max_h(px(175.))
                    .overflow_y_scroll();
                let visible: &[Value] = if plan.undo { &[] } else { &plan.changes };
                for change in visible {
                    let key = change["field"].as_str().unwrap_or_default();
                    let title = match key {
                        "search" => lang.text("Поиск", "Search"),
                        "showTags" => lang.text("Метки", "Tags"),
                        "showAttachments" => lang.text("Вложения", "Attachments"),
                        "hideUnresolved" => lang.text("Скрывать отсутствующие", "Hide unresolved"),
                        "showOrphans" => lang.text("Узлы без связей", "Orphans"),
                        "showArrow" => lang.text("Стрелки", "Arrows"),
                        "nodeSizeMultiplier" => lang.text("Размер узла", "Node size"),
                        "lineSizeMultiplier" => lang.text("Толщина линии", "Line thickness"),
                        "textFadeMultiplier" => lang.text("Порог подписей", "Text fade threshold"),
                        "centerStrength" => lang.text("Притяжение", "Center force"),
                        "repelStrength" => lang.text("Отталкивание", "Repel force"),
                        "linkStrength" => lang.text("Сила связи", "Link force"),
                        "linkDistance" => lang.text("Расстояние", "Link distance"),
                        "colorGroups" => lang.text("Цветовые группы", "Color groups"),
                        _ => key,
                    };
                    rows = rows.child(div().py_1().child(title.to_owned()));
                    for side in ["before", "after"] {
                        let label = if side == "before" {
                            lang.text("Было", "From")
                        } else {
                            lang.text("Станет", "To")
                        };
                        let value = &change[side];
                        if let Some(groups) = value.as_array() {
                            rows = rows.child(format!("{label} · {}", groups.len()));
                            for item in groups {
                                rows = rows.child(div().child(format!(
                                    "#{:06X}  {}",
                                    item["color"].as_u64().unwrap_or(0),
                                    item["query"]
                                )));
                            }
                        } else {
                            let value = match value.as_bool() {
                                Some(true) => lang.text("Да", "Yes").to_owned(),
                                Some(false) => lang.text("Нет", "No").to_owned(),
                                None => value.to_string(),
                            };
                            rows = rows.child(div().child(format!("{label}  {value}")));
                        }
                    }
                }
                panel = if plan.undo {
                    panel.child(lang.text("Настройки графа перенесены", "Graph settings imported"))
                } else {
                    panel
                        .child(format!(
                            "graph.json · {} {} · {} {}",
                            plan.changes.len(),
                            lang.text("изменений", "changes"),
                            plan.ignored,
                            lang.text("пропущено", "ignored")
                        ))
                        .child(rows)
                };
                if ready {
                    let plan = plan.clone();
                    actions = actions.child(
                        div()
                            .id(("graph-import-apply", owner))
                            .role(Role::Button)
                            .cursor_pointer()
                            .px_2()
                            .text_color(self.accent())
                            .child(if plan.undo {
                                lang.text("Отменить импорт", "Undo import")
                            } else {
                                lang.text("Применить", "Apply")
                            })
                            .on_click(cx.listener(move |desk, _, w, cx| {
                                if desk.graph_active(owner)
                                    && desk
                                        .graph
                                        .as_ref()
                                        .and_then(|g| g.import.as_ref())
                                        .and_then(|r| r.as_ref().ok())
                                        .is_some_and(|p| Rc::ptr_eq(p, &plan))
                                {
                                    desk.apply_graph_import(&plan, w, cx);
                                    cx.notify();
                                }
                            })),
                    );
                } else if plan.undo {
                    panel = panel.child(lang.text(
                        "Настройки изменились или заняты",
                        "Settings changed or busy",
                    ));
                } else if !plan.changes.is_empty() {
                    panel = panel.child(lang.text(
                        "Обновите предпросмотр после правки",
                        "Refresh preview after editing",
                    ));
                }
            }
        }
        Some(panel.child(actions))
    }
}
