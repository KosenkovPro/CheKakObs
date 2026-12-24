use super::*;

fn matches(doc: &Document, query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase().replace('ё', "е");
    doc.views
        .iter()
        .enumerate()
        .filter_map(|(i, name)| {
            let name = name.to_lowercase().replace('ё', "е");
            q.split_whitespace()
                .all(|word| name.contains(word))
                .then_some(i)
        })
        .collect()
}

impl Desk {
    fn choose_view(
        &mut self,
        field: EntityId,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.base.as_mut() else {
            return;
        };
        let Some(edit) = &view.edit else { return };
        let Some(Ok(doc)) = &view.data else { return };
        if !edit.search
            || edit.input.entity_id() != field
            || edit.input.read(cx).is_composing()
            || view.external.is_some()
            || !matches(doc, &edit.input.read(cx).value()).contains(&index)
        {
            return;
        }
        let path = view.path.clone();
        view.edit = None;
        self.view_focus.focus(w, cx);
        if view.index != index {
            self.show_base(path, Some(index), w, cx);
        }
        cx.notify();
    }

    pub(super) fn base_search_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.base.as_mut() else {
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
                self.choose_view(field, index, w, cx);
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
        cx: &Context<Self>,
    ) -> Div {
        let Some(Ok(doc)) = &view.data else {
            return area;
        };
        let rows = matches(doc, &edit.input.read(cx).value());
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
                "Представления · {} из {} · {}",
                rows.len(),
                doc.views.len(),
                view.path
            )))
            .child(Input::new(&edit.input));
        if let Some(message) = &view.external {
            area = area.child(div().text_color(self.accent()).child(message.clone()));
        }
        if rows.is_empty() {
            list = list.child("Нет совпадений");
        }
        for (pos, i) in rows.into_iter().enumerate() {
            list = list.child(
                div()
                    .id(("base-search-result", i))
                    .role(Role::Button)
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
                    .child(div().truncate().child(doc.views[i].clone()))
                    .on_click(cx.listener(move |s, _, w, cx| s.choose_view(field, i, w, cx))),
            );
        }
        let mut footer = div()
            .flex()
            .gap_2()
            .child(self.rename_button(view, Step::Cancel, cx));
        if doc.table.is_ok() && view.external.is_none() {
            footer = footer
                .flex_wrap()
                .child(self.rename_button(view, Step::Add, cx))
                .child(self.rename_button(view, Step::Duplicate, cx));
        }
        area.child(list).child(footer)
    }
}
