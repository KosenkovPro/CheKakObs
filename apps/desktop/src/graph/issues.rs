use super::*;

impl Graph {
    fn filter_input(&self, group: Option<usize>) -> Option<&Entity<InputState>> {
        match group {
            None => Some(&self.query),
            Some(i) => self.inputs.get(i).map(|row| &row.input),
        }
    }

    pub(super) fn issue_position(&self, cx: &App) -> Option<usize> {
        let target = self.last_filter?;
        self.current_issues(cx).iter().position(|issue| {
            self.filter_input(issue.group)
                .is_some_and(|field| field.entity_id() == target)
        })
    }

    pub(super) fn focus_filter(
        &mut self,
        group: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<(), &'static str> {
        if self.busy(cx) || cx.has_active_drag() {
            return Err("Finish the current graph operation first");
        }
        let field = self
            .filter_input(group)
            .ok_or("Unknown graph filter")?
            .clone();
        self.panel_open = true;
        self.sections[usize::from(group.is_some())] = true;
        self.controls.set(None);
        self.last_filter = Some(field.entity_id());
        self.reveal_filter.set(self.last_filter);
        field.update(cx, |input, cx| input.focus(w, cx));
        cx.notify();
        Ok(())
    }

    pub(super) fn select_issue(
        &mut self,
        position: usize,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<(), &'static str> {
        let issue = self
            .current_issues(cx)
            .get(position)
            .ok_or("Refresh graph filter issues")?;
        let group = issue.group;
        let range = issue
            .error_range
            .clone()
            .ok_or("No query range for this issue")?;
        let field = self
            .filter_input(group)
            .ok_or("Unknown graph filter")?
            .clone();
        if field.read(cx).value().get(range.clone()).is_none() {
            return Err("Refresh graph filter issues");
        }
        self.focus_filter(group, w, cx)?;
        crate::search_panel::select_text(&field, range, w, cx)
    }

    pub(super) fn reveal_field(&self, row: Div, id: EntityId) -> Div {
        if self.reveal_filter.get() != Some(id) {
            return row;
        }
        let pending = self.reveal_filter.clone();
        let scroll = self.group_scroll.clone();
        row.on_children_prepainted(move |children, w, _| {
            let Some(field) = children.first() else {
                return;
            };
            let bounds = scroll.bounds();
            if pending.get() != Some(id) || bounds.size.height <= px(0.) {
                return;
            }
            pending.set(None);
            // Leave room for the error below the input on short panels.
            let spare = (bounds.size.height - field.size.height).max(px(0.));
            let bottom = field.bottom() + spare.min(px(42.));
            let delta = if field.top() < bounds.top() {
                bounds.top() - field.top()
            } else if bottom > bounds.bottom() {
                bounds.bottom() - bottom
            } else {
                return;
            };
            let mut offset = scroll.offset();
            offset.y = (offset.y + delta).min(px(0.));
            scroll.set_offset(offset);
            w.request_animation_frame();
        })
    }
}

impl Desk {
    pub(super) fn graph_issue_button(
        &self,
        g: &Graph,
        position: usize,
        key: &'static str,
        label: String,
        tip: String,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let owner = g.query.entity_id();
        let hover = self.chrome_hover();
        let job = Arc::downgrade(&g.cancel);
        let id = g
            .current_issues(cx)
            .get(position)
            .and_then(|issue| g.filter_input(issue.group))
            .map_or(owner, |field| field.entity_id());
        div()
            .id((key, id))
            .role(Role::Button)
            .aria_label(tip.clone())
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
            .cursor_pointer()
            .px_2()
            .py_1()
            .rounded_md()
            .min_w_0()
            .hover(move |d| d.bg(hover))
            .child(div().truncate().child(label))
            .on_click(cx.listener(move |s, _, w, cx| {
                if s.mcp_dialog_open() || !s.activate_graph_canvas(owner, w, cx) {
                    return;
                }
                let Some(graph) = &mut s.graph else { return };
                if !job.ptr_eq(&Arc::downgrade(&graph.cancel)) {
                    return;
                }
                let _ = graph.select_issue(position, w, cx);
            }))
    }

    pub(super) fn graph_issue_bar(&self, g: &Graph, cx: &Context<Self>) -> Option<Div> {
        let issues = g.current_issues(cx);
        if issues.is_empty() {
            return None;
        }
        let lang = self.appearance.language;
        let i = g.issue_position(cx).unwrap_or(0);
        let count = issues.len();
        let field = issues[i].group.map_or_else(
            || lang.text("Фильтр", "Filter").to_owned(),
            |j| format!("{} {}", lang.text("Группа", "Group"), j + 1),
        );
        let label = format!("{field} · {}/{}", i + 1, count);
        let tip = format!(
            "{field} · {}",
            crate::search_panel::query_message(&issues[i].message, lang)
        );
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .px_1()
                .text_xs()
                .text_color(self.accent())
                .child(self.graph_issue_button(g, i, "graph-issue-current", label, tip, cx))
                .when(count > 1, |row| {
                    row.child(self.graph_issue_button(
                        g,
                        (i + count - 1) % count,
                        "graph-issue-prev",
                        "↑".into(),
                        lang.text("Предыдущая ошибка", "Previous error").into(),
                        cx,
                    ))
                    .child(self.graph_issue_button(
                        g,
                        (i + 1) % count,
                        "graph-issue-next",
                        "↓".into(),
                        lang.text("Следующая ошибка", "Next error").into(),
                        cx,
                    ))
                }),
        )
    }

    pub(super) fn graph_error_message(&self, g: &Graph, cx: &Context<Self>) -> Option<Div> {
        let message = g.error.as_ref()?;
        let row = div().text_xs().text_color(self.accent()).min_w_0().px_1();
        if g.current_issues(cx).is_empty() {
            return Some(row.child(message.clone()));
        }
        let lang = self.appearance.language;
        let first = &g.current_issues(cx)[0];
        let message = if lang == vault::UiLanguage::En {
            let field = first
                .group
                .map_or_else(|| "Graph filter".to_owned(), |i| format!("Group {}", i + 1));
            format!(
                "{field} · {}",
                crate::search_panel::query_message(&first.message, lang)
            )
        } else {
            message.clone()
        };
        let tip = lang.text("Перейти к ошибке", "Go to error");
        Some(row.child(self.graph_issue_button(
            g,
            0,
            "graph-first-error",
            message.clone(),
            format!("{tip} · {message}"),
            cx,
        )))
    }
}
