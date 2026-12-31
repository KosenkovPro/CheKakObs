use super::*;

fn matches(doc: &Document, query: &str) -> Vec<usize> {
    find::Query::new(query).views(doc)
}

impl Desk {
    pub(super) fn search_close_button(
        &self,
        view: &View,
        edit: &Edit,
        cx: &Context<Self>,
    ) -> AnyElement {
        if edit.inline_focus.is_none() {
            return self
                .rename_button(view, Step::Cancel, cx)
                .into_any_element();
        }
        let field = edit.input.entity_id();
        let tint = self.selected();
        div()
            .id("close-inline-search")
            .role(Role::Button)
            .cursor_pointer()
            .rounded_md()
            .px_2()
            .py_1()
            .hover(move |d| d.bg(tint))
            .child(self.appearance.language.text("Закрыть", "Close"))
            .on_click(cx.listener(move |desk, _, w, cx| {
                cx.stop_propagation();
                desk.close_inline_search(field, w, cx);
            }))
            .into_any_element()
    }

    pub(in crate::bases) fn pick_view_result(
        &mut self,
        at: Option<(Host, usize)>,
        field: EntityId,
        index: usize,
        commit: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let view = if let Some((host, row)) = at {
            let generation = self
                .range_blocks(host)
                .and_then(|b| b.get(row))
                .map(|v| Arc::downgrade(&v.generation))
                .ok_or("Block moved")?;
            self.panel_mut(at, &generation)
        } else {
            self.base.as_mut()
        }
        .ok_or("Base unavailable")?;
        let edit = view
            .edit
            .as_mut()
            .filter(|e| e.input.entity_id() == field && e.inline_focus.is_some() == at.is_some())
            .ok_or("Search changed")?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Base unavailable")?;
        let query = edit.input.read(cx).value();
        if edit.view_filter.as_ref() != Some(&query)
            || edit.composing(cx)
            || view.external.is_some()
        {
            return Err("Search changed or composing");
        }
        let pos = matches(doc, &query)
            .binary_search(&index)
            .map_err(|_| "View does not match the current search")?;
        if !commit {
            edit.choice = pos;
            edit.scroll.scroll_to_item(pos);
            edit.input.focus_handle(cx).focus(w, cx);
            cx.notify();
            return Ok(());
        }
        let changed = view.index != index;
        let generation = Arc::downgrade(&view.generation);
        if let Some(location) = at {
            if !self.close_inline_search(field, w, cx) {
                return Err("Search changed");
            }
            if changed {
                self.inline_reload(location, &generation, Some(index), cx)
            }
        } else {
            let path = view.path.clone();
            view.edit = None;
            self.view_focus.focus(w, cx);
            if changed {
                self.show_base(path, Some(index), w, cx)
            }
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn base_search_key(
        &mut self,
        at: Option<(Host, usize)>,
        field: EntityId,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.search_session(field) else {
            return false;
        };
        let Some(edit) = &mut view.edit else {
            return false;
        };
        let Some(Ok(doc)) = &view.data else {
            return true;
        };
        let key = e.keystroke.key.as_str();
        if !matches!(key, "up" | "down" | "pageup" | "pagedown" | "enter") {
            return true;
        }
        w.prevent_default();
        cx.stop_propagation();
        let indices = matches(doc, &edit.input.read(cx).value());
        if indices.is_empty() {
            return true;
        }
        if key == "enter" {
            if !e.is_held
                && let Some(&index) = indices.get(edit.choice)
            {
                let field = edit.input.entity_id();
                let _ = self.pick_view_result(at, field, index, true, w, cx);
            }
        } else {
            let count = if key.starts_with("page") { 8 } else { 1 };
            edit.choice = if key.ends_with("up") {
                edit.choice.saturating_sub(count)
            } else {
                (edit.choice + count).min(indices.len() - 1)
            };
            edit.scroll.scroll_to_item(edit.choice);
            cx.notify();
        }
        true
    }

    pub(super) fn base_search_form(
        &self,
        mut area: Div,
        view: &View,
        edit: &Edit,
        at: Option<(Host, usize)>,
        cx: &Context<Self>,
    ) -> Div {
        let Some(Ok(doc)) = &view.data else {
            return area;
        };
        let lang = self.appearance.language;
        let query = find::Query::new(&edit.input.read(cx).value());
        let rows = query.views(doc);
        let mut list = div()
            .id("base-search-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&edit.scroll);
        let tint = self.selected();
        let field = edit.input.entity_id();
        area = area
            .child(div().truncate().child(format!(
                "{} · {} {} {} · {}",
                lang.text("Представления", "Views"),
                rows.len(),
                lang.text("из", "of"),
                doc.views.len(),
                view.path
            )))
            .child(Input::new(&edit.input));
        if let Some(message) = &view.external {
            area = area.child(div().text_color(self.accent()).child(message.clone()));
        }
        if rows.is_empty() {
            list = list.child(lang.text("Нет совпадений", "No matches"));
        }
        let repeated = repeated_views(doc);
        for (pos, i) in rows.into_iter().enumerate() {
            let (icon, kind) = view_label(doc, i, lang);
            let name = &doc.views[i];
            let number = repeated
                .contains(name.as_str())
                .then(|| format!("#{}", i + 1));
            let title = match &number {
                Some(n) => format!("{name} · {kind} · {n}"),
                None => format!("{name} · {kind}"),
            };
            list = list.child(
                div()
                    .id(("base-search-result", i))
                    .role(Role::Button)
                    .aria_label(title.clone())
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(title.clone()).build(w, cx)
                    })
                    .cursor_pointer()
                    .rounded_md()
                    .py_2()
                    .px_3()
                    .flex()
                    .gap_2()
                    .items_center()
                    .when(pos == edit.choice, |d| d.bg(tint))
                    .hover(move |d| d.bg(tint))
                    .child(if i == view.index { "✓" } else { "　" })
                    .child(self.glyph(icon, 16.))
                    .when(doc.view_issue(i).is_some(), |d| {
                        d.child(div().flex_none().text_color(self.accent()).child("!"))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .child(query.label(name, self.accent().opacity(0.38))),
                    )
                    .when_some(number, |d, n| {
                        d.child(div().flex_shrink_0().text_xs().child(n))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        let _ = s.pick_view_result(at, field, i, true, w, cx);
                    })),
            );
        }
        let mut footer = div()
            .flex()
            .gap_2()
            .child(self.search_close_button(view, edit, cx));
        if at.is_none() && doc.table.is_ok() && view.external.is_none() {
            footer = footer
                .flex_wrap()
                .child(self.rename_button(view, Step::Add, cx))
                .child(self.rename_button(view, Step::Duplicate, cx));
        }
        area.child(list).child(footer)
    }
}
