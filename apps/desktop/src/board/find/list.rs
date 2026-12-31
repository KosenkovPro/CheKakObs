use super::*;

impl Desk {
    pub(super) fn select_canvas_matches(
        &mut self,
        kind: SelectionKind,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<usize, &'static str> {
        let v = self
            .board
            .as_mut()
            .filter(|v| {
                v.viewport_ready()
                    && v.external.is_none()
                    && !v.options_open
                    && v.nudge_preview().is_none()
                    && v.bounds.get().size.height > px(48.)
                    && v.bounds.get().size.width > px(0.)
            })
            .ok_or("Завершите действие на холсте")?;
        let results = &v
            .find
            .as_ref()
            .filter(|f| {
                !f.pending
                    && !f.results.invalid
                    && !f.input.read(cx).is_composing()
                    && f.query == f.input.read(cx).value()
            })
            .ok_or("Дождитесь окончания поиска")?
            .results;
        let nodes = match kind {
            SelectionKind::Nodes => &results.nodes,
            SelectionKind::Endpoints => &results.endpoints,
        };
        if nodes.is_empty() || nodes.last().is_some_and(|&i| i >= v.data.nodes.len()) {
            return Err("Нет подходящих карточек");
        }
        if !matches!(
            self.v.board_if_changed(&v.path, v.data.file_revision()),
            Ok(None)
        ) || (matches!(kind, SelectionKind::Nodes)
            && results.matched_preview
            && v.stale_sources(&self.v))
        {
            return Err("Холст или предпросмотр изменился. Обновите результаты поиска");
        }
        let count = nodes.len();
        v.set_nodes(nodes.clone());
        v.find = None;
        v.frame_selection();
        self.view_focus.focus(w, cx);
        cx.notify();
        Ok(count)
    }

    pub(super) fn canvas_match_list(
        &self,
        view: &View,
        f: &Find,
        cx: &Context<Self>,
    ) -> AnyElement {
        let lang = self.appearance.language;
        let start = f.index / PAGE * PAGE;
        let total = f.results.hits.len();
        let end = (start + PAGE).min(total);
        let size = view.bounds.get().size;
        let width = (size.width - px(16.)).clamp(px(80.), px(410.));
        let mut panel = div()
            .id(("canvas-match-list", start))
            .absolute()
            .top(px(48.))
            .right(px(8.))
            .w(width)
            .max_h((size.height - px(56.)).max(px(36.)))
            .overflow_y_scroll()
            .occlude()
            .bg(self.panel())
            .border_1()
            .border_color(self.chrome_line())
            .rounded_md()
            .shadow_md()
            .p_1()
            .text_sm();
        let mut header = div().flex().items_center().gap_1().h(px(32.)).px_1().child(
            div()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(self.muted_text())
                .child(format!(
                    "{}–{} {} {}{} · {} {}",
                    start + 1,
                    end,
                    lang.text("из", "of"),
                    total,
                    if f.results.truncated { "+" } else { "" },
                    lang.text("объектов", "objects"),
                    f.results.edges.len() + f.results.nodes.len()
                )),
        );
        if total > PAGE {
            for (next, label, title) in [
                (
                    false,
                    "‹",
                    lang.text("Предыдущая страница", "Previous page"),
                ),
                (true, "›", lang.text("Следующая страница", "Next page")),
            ] {
                header = header.child(self.canvas_result_button(
                    f,
                    Op::Page(next),
                    title,
                    div().px_2().child(label),
                    cx,
                ));
            }
        }
        panel = panel.child(header);
        for (kind, title, count) in [
            (
                SelectionKind::Nodes,
                lang.text("Выделить найденные карточки", "Select matching cards"),
                f.results.nodes.len(),
            ),
            (
                SelectionKind::Endpoints,
                lang.text(
                    "Выделить концы найденных связей",
                    "Select endpoints of matching edges",
                ),
                f.results.endpoints.len(),
            ),
        ] {
            if count > 0 {
                let caption = format!("{title} ({count})");
                panel = panel.child(self.canvas_result_button(
                    f,
                    Op::SelectCards(kind),
                    caption.clone(),
                    div().px_2().py_1().child(caption),
                    cx,
                ));
            }
        }
        for i in start..end {
            let Some((field, hit, id)) = view.result(i) else {
                continue;
            };
            let kind = match field.name {
                "text" => lang.text("Текст", "Text"),
                "file" => lang.text("Файл", "File"),
                "subpath" => lang.text("Раздел", "Section"),
                "preview" | "rendered" => lang.text("Просмотр", "Preview"),
                "url" => "URL",
                "group" => lang.text("Группа", "Group"),
                "background" => lang.text("Фон", "Background"),
                "label" => lang.text("Связь", "Edge"),
                _ => continue,
            };
            let position = hit
                .position
                .map(|(line, column)| format!(" {line}:{column}"))
                .unwrap_or_default();
            let label = format!(
                "{} · {kind}{position} · {}",
                i + 1,
                id.chars().take(64).collect::<String>()
            );
            let excerpt = field.excerpt(&hit.span);
            let row = div()
                .flex()
                .flex_col()
                .w_full()
                .px_2()
                .py_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(
                    div()
                        .text_xs()
                        .text_color(self.muted_text())
                        .child(label.clone()),
                )
                .child(search::excerpt(
                    &excerpt,
                    width - px(32.),
                    self.appearance.light,
                ));
            panel = panel.child(self.canvas_result_button(f, Op::Select(i), label, row, cx));
        }
        panel.into_any_element()
    }

    fn canvas_result_button(
        &self,
        f: &Find,
        op: Op,
        label: impl Into<SharedString>,
        content: Div,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = match op {
            Op::Select(i) => ("canvas-find-match", i),
            Op::Page(forward) => ("canvas-find-page", usize::from(forward)),
            Op::SelectCards(kind) => (
                "canvas-find-select",
                usize::from(matches!(kind, SelectionKind::Endpoints)),
            ),
            _ => unreachable!(),
        };
        let generation = Arc::downgrade(&f.generation);
        let serial = f.serial;
        let current = f.index;
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label.into())
            .cursor_pointer()
            .rounded_md()
            .when(matches!(op, Op::Select(i) if i == current), |d| {
                d.bg(self.selected())
            })
            .hover(|d| d.bg(rgba(0x88888848)))
            .child(content)
            .on_click(cx.listener(move |s, _, w, cx| {
                let Some(v) = s.board.as_ref() else { return };
                if !v.viewport_ready()
                    || v.external.is_some()
                    || v.options_open
                    || s.mcp_dialog_open()
                    || s.jump_busy(cx)
                {
                    return;
                }
                let Some(f) = v.find.as_ref().filter(|f| {
                    f.list
                        && f.serial == serial
                        && f.query == f.input.read(cx).value()
                        && f.index == current
                        && generation.ptr_eq(&Arc::downgrade(&f.generation))
                        && !f.input.read(cx).is_composing()
                }) else {
                    return;
                };
                if let Op::SelectCards(kind) = op {
                    cx.stop_propagation();
                    if let Err(message) = s.select_canvas_matches(kind, w, cx) {
                        s.status = message.into();
                        cx.notify();
                    }
                    return;
                }
                let input = f.input.clone();
                s.canvas_find_action(op, w, cx);
                input.update(cx, |field, cx| field.focus(w, cx));
                cx.stop_propagation();
            }))
            .into_any_element()
    }
}
