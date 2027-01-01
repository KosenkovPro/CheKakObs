use super::*;
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

const PAGE: usize = 6;

fn normalized(text: &str) -> String {
    text.trim().nfc().flat_map(char::to_lowercase).collect()
}

struct Entry {
    node: usize,
    title: String,
    search: String,
}

pub(super) struct Picker {
    input: Entity<InputState>,
    _subscription: gpui::Subscription,
    rows: Vec<Entry>,
    visible: Vec<usize>,
    cursor: usize,
    query: String,
    revision: String,
}

impl Picker {
    fn filter(&mut self, query: String) {
        if self.query == query {
            return;
        }
        self.query = query;
        let needle = normalized(&self.query);
        self.visible = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| r.search.contains(&needle).then_some(i))
            .collect();
        self.cursor = 0;
    }

    fn page(&self) -> impl Iterator<Item = (usize, &Entry)> {
        self.visible
            .iter()
            .enumerate()
            .skip(self.cursor / PAGE * PAGE)
            .take(PAGE)
            .map(|(i, &r)| (i, &self.rows[r]))
    }

    fn advance(&mut self, forward: bool, page: bool) {
        let n = self.visible.len();
        if n == 0 {
            return;
        }
        self.cursor = if page {
            let start = self.cursor / PAGE * PAGE;
            if forward {
                if start + PAGE < n { start + PAGE } else { 0 }
            } else if start == 0 {
                (n - 1) / PAGE * PAGE
            } else {
                start - PAGE
            }
        } else if forward {
            (self.cursor + 1) % n
        } else {
            (self.cursor + n - 1) % n
        };
    }
}

impl View {
    pub(super) fn group_composing(&self, cx: &App) -> bool {
        self.group_jump
            .as_ref()
            .is_some_and(|p| p.input.read(cx).is_composing())
    }

    fn can_jump_group(&self) -> bool {
        self.viewport_ready()
            && self.external.is_none()
            && !self.diagram_pending()
            && self.bounds.get().size.width > px(0.)
            && self.bounds.get().size.height > px(48.)
    }

    pub(super) fn group_jump_snapshot(&self, cx: &App) -> Value {
        let mut state =
            json!({"open":false,"canOpen":self.can_jump_group() && !self.find_composing(cx)});
        if let Some(p) = &self.group_jump {
            let input = p.input.read(cx);
            let rows = p
                .page()
                .map(|(i, r)| json!({"groupIndex":r.node,"label":r.title,"selected":i==p.cursor}))
                .collect::<Vec<_>>();
            state = json!({"open":true,"filter":p.query.chars().take(256).collect::<String>(),
                "composing":input.is_composing() || input.value()!=p.query,
                "count":p.visible.len(),"page":p.cursor/PAGE,"pages":p.visible.len().div_ceil(PAGE),
                "items":rows});
        }
        let identity = self
            .group_jump
            .as_ref()
            .map(|p| (format!("{:?}", p.input.entity_id()), p.query.as_str()));
        state["token"] = json!(mcp_session::digest_hex(
            &json!([mcp::traversal_token(self), identity, state]).to_string()
        ));
        state
    }
}

impl Desk {
    pub(crate) fn open_group_jump(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let lang = self.appearance.language;
        let Some(v) = self
            .board
            .as_mut()
            .filter(|v| self.workspace.canvas && v.can_jump_group() && !v.find_composing(cx))
        else {
            self.status = lang
                .text(
                    "Откройте холст и завершите редактирование",
                    "Open a Canvas and finish editing first",
                )
                .into();
            cx.notify();
            return;
        };
        let rows: Vec<_> = v
            .data
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(node, n)| {
                let Kind::Group { label, .. } = &n.kind else {
                    return None;
                };
                let text = label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(lang.text("Без названия", "Untitled"));
                let title = text
                    .chars()
                    .take(96)
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect::<String>();
                let title = format!("{} · {} · {}, {}", node + 1, title, n.x, n.y);
                Some(Entry {
                    node,
                    title,
                    search: format!(
                        "{} {} {}, {}",
                        normalized(text),
                        normalized(&n.id),
                        n.x,
                        n.y
                    ),
                })
            })
            .collect();
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(lang.text("Название или ID группы", "Group name or ID"))
        });
        let events = cx.subscribe(&input, |s, q, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(p) = s
                    .board
                    .as_mut()
                    .and_then(|v| v.group_jump.as_mut())
                    .filter(|p| p.input == q)
            {
                p.filter(q.read(cx).value().to_string());
                cx.notify();
            }
        });
        v.options_open = false;
        v.help_open = false;
        v.png_export = None;
        v.group_jump = Some(Picker {
            input: input.clone(),
            _subscription: events,
            visible: (0..rows.len()).collect(),
            rows,
            cursor: 0,
            query: String::new(),
            revision: v.data.file_revision().to_owned(),
        });
        input.update(cx, |field, cx| field.focus(w, cx));
        cx.notify();
    }

    fn finish_group_jump(
        &mut self,
        target: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let v = self.board.as_mut().ok_or("Canvas closed")?;
        let p = v.group_jump.as_ref().ok_or("Group picker closed")?;
        if p.input.read(cx).is_composing() {
            return Err("Finish composing the group filter");
        }
        if let Some(node) = target {
            if p.input.read(cx).value() != p.query
                || !p.page().any(|(_, r)| r.node == node)
                || v.external.is_some()
                || v.data.file_revision() != p.revision
                || !self.v.board_revision_matches(&v.path, &p.revision)
                || !v
                    .data
                    .nodes
                    .get(node)
                    .is_some_and(|n| matches!(n.kind, Kind::Group { .. }))
            {
                return Err("Canvas or group list changed");
            }
            let picker = v.group_jump.take();
            if !v.can_jump_group() {
                v.group_jump = picker;
                return Err("Canvas unavailable");
            }
            v.set_nodes([node].into());
            v.frame_selection();
        } else {
            v.group_jump = None;
        }
        self.view_focus.focus(w, cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn group_jump_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = self.board.as_mut().and_then(|v| v.group_jump.as_mut()) else {
            return false;
        };
        if !p.input.read(cx).focus_handle(cx).is_focused(w) && !self.view_focus.is_focused(w) {
            return false;
        }
        if p.input.read(cx).is_composing() {
            return true;
        }
        let key = e.keystroke.key.as_str();
        match key {
            "up" | "down" | "pageup" | "pagedown" => {
                p.advance(matches!(key, "down" | "pagedown"), key.starts_with("page"))
            }
            "escape" => {
                let _ = self.finish_group_jump(None, w, cx);
            }
            "enter" => {
                if !e.is_held
                    && let Some(&row) = p.visible.get(p.cursor)
                {
                    let node = p.rows[row].node;
                    self.choose_group(node, w, cx);
                }
            }
            _ => return true,
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
        true
    }

    fn choose_group(&mut self, node: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.finish_group_jump(Some(node), w, cx).is_err() {
            self.status = self
                .appearance
                .language
                .text(
                    "Список групп изменился. Откройте его заново",
                    "Group list changed. Reopen it",
                )
                .into();
            cx.notify();
        }
    }

    pub(super) fn group_jump_panel(&self, v: &View, p: &Picker, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let tint = self.selected();
        let mut panel = div()
            .flex()
            .flex_col()
            .p_2()
            .gap_1()
            .text_sm()
            .child(div().px_2().child(format!(
                "{} · {}",
                lang.text("Перейти к группе", "Jump to group"),
                p.visible.len()
            )))
            .child(Input::new(&p.input));
        if p.visible.is_empty() {
            panel = panel.child(
                div()
                    .px_2()
                    .child(lang.text("Группы не найдены", "No groups found")),
            );
        }
        for (i, row) in p.page() {
            let input = p.input.clone();
            let node = row.node;
            panel = panel.child(
                div()
                    .id(("jump-group", node))
                    .role(Role::Button)
                    .aria_label(row.title.clone())
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .truncate()
                    .when(i == p.cursor, |d| d.bg(tint))
                    .hover(move |d| d.bg(tint))
                    .child(row.title.clone())
                    .on_click(cx.listener(move |desk, _, w, cx| {
                        if desk
                            .board
                            .as_ref()
                            .and_then(|v| v.group_jump.as_ref())
                            .is_some_and(|p| p.input == input)
                        {
                            desk.choose_group(node, w, cx);
                        }
                    })),
            );
        }
        let mut actions = div().flex().gap_2();
        for (i, label) in [
            lang.text("Назад", "Previous"),
            lang.text("Далее", "Next"),
            lang.text("Отмена", "Cancel"),
        ]
        .into_iter()
        .enumerate()
        {
            if i < 2 && p.visible.len() <= PAGE {
                continue;
            }
            let input = p.input.clone();
            actions = actions.child(
                div()
                    .id(("jump-group-control", i))
                    .role(Role::Button)
                    .aria_label(label)
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |d| d.bg(tint))
                    .child(label)
                    .on_click(cx.listener(move |desk, _, w, cx| {
                        if let Some(p) = desk
                            .board
                            .as_mut()
                            .and_then(|v| v.group_jump.as_mut())
                            .filter(|p| p.input == input)
                        {
                            if i == 2 {
                                let _ = desk.finish_group_jump(None, w, cx);
                            } else {
                                p.advance(i == 1, true);
                                input.update(cx, |field, cx| field.focus(w, cx));
                                cx.notify();
                            }
                        }
                    })),
            );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000044))
            .flex()
            .items_start()
            .justify_center()
            .pt_2()
            .child(
                panel
                    .child(actions)
                    .id("jump-group-list")
                    .bg(self.panel())
                    .shadow_lg()
                    .rounded_lg()
                    .w(px(440.))
                    .max_w_full()
                    .max_h((v.bounds.get().size.height - px(16.)).max(px(64.)))
                    .overflow_y_scroll(),
            )
    }

    pub(super) fn control_group_jump(
        &mut self,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let v = self.board.as_ref().ok_or("Focus the Canvas")?;
        let snapshot = v.group_jump_snapshot(cx);
        if a["path"] != v.path
            || a["revision"] != v.data.file_revision()
            || a["token"] != snapshot["token"]
            || snapshot["composing"] == true
        {
            return Err("Refresh desktop_canvas groupJump");
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        mcp_session::check_parameters(
            a,
            match op {
                "groupFilter" => &["filter"],
                "groupChoose" => &["groupIndex"],
                _ => &[],
            },
        )?;
        match op {
            "groupOpen" if snapshot["canOpen"] == true => self.open_group_jump(w, cx),
            "groupClose" => self.finish_group_jump(None, w, cx)?,
            "groupChoose" => {
                let node = a["groupIndex"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or("Choose a visible groupIndex")?;
                self.finish_group_jump(Some(node), w, cx)?;
            }
            "groupFilter" | "groupNext" | "groupPrevious" => {
                let p = self
                    .board
                    .as_mut()
                    .and_then(|v| v.group_jump.as_mut())
                    .ok_or("Open the group picker")?;
                if op == "groupFilter" {
                    let text = a["filter"]
                        .as_str()
                        .filter(|s| s.chars().count() <= 256 && !s.contains(['\r', '\n']))
                        .ok_or("Expected single-line filter")?
                        .to_owned();
                    p.input
                        .update(cx, |field, cx| field.set_value(text.clone(), w, cx));
                    p.filter(text);
                } else {
                    p.advance(op == "groupNext", true);
                }
                cx.notify();
            }
            _ => return Err("Group action unavailable"),
        }
        Ok(json!({"groupJump":self.board.as_ref().map(|v|v.group_jump_snapshot(cx))}))
    }
}
