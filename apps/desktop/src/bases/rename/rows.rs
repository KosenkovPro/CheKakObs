use super::*;

pub(super) struct Found {
    query: String,
    indices: Vec<usize>,
}
fn fold(s: &str) -> String {
    s.to_lowercase().replace('ё', "е")
}
impl Found {
    pub(super) fn new(doc: &Document, query: &str) -> Self {
        let q = fold(query);
        let terms = q.split_whitespace().collect::<Vec<_>>();
        let mut indices = vec![];
        if let Ok(table) = &doc.table {
            for (i, row) in table.rows.iter().enumerate() {
                if terms.is_empty() {
                    indices.push(i);
                    continue;
                }
                let mut haystack = fold(&row.path);
                for text in row.group.iter().chain(&row.cells) {
                    haystack.push('\n');
                    haystack.push_str(&fold(text));
                }
                if terms.iter().all(|word| haystack.contains(word)) {
                    indices.push(i)
                }
            }
        }
        Self {
            query: query.into(),
            indices,
        }
    }
}
impl Desk {
    fn choose_row(
        &mut self,
        field: EntityId,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = &mut self.base else { return };
        let Some(edit) = &view.edit else { return };
        let Some(found) = &edit.rows else { return };
        if edit.input.entity_id() != field
            || edit.input.read(cx).is_composing()
            || view.external.is_some()
            || edit.input.read(cx).value().as_ref() != found.query
            || found.indices.binary_search(&index).is_err()
        {
            return;
        }
        let Some(Ok(doc)) = &view.data else { return };
        let Ok(table) = &doc.table else { return };
        let Some(row) = table.rows.get(index) else {
            return;
        };
        let offset = index / PAGE * PAGE;
        let mut child = usize::from(table.presentation == Presentation::Table) + index - offset;
        for i in offset..=index {
            let item = &table.rows[i];
            if item.group.is_some() && (i == offset || !table.rows[i - 1].same_group(item)) {
                child += 1;
                if table
                    .summaries
                    .range(..=i)
                    .next_back()
                    .is_some_and(|(start, _)| table.rows[*start].same_group(item))
                {
                    child += 1;
                }
            }
        }
        view.found = Some(row.path.clone());
        view.source = false;
        view.offset = offset;
        view.scroll = ScrollHandle::default();
        view.scroll.scroll_to_item(child);
        view.edit = None;
        view.refresh_images();
        self.view_focus.focus(w, cx);
        cx.notify();
    }
    fn move_row_choice(&mut self, field: EntityId, delta: isize, cx: &mut Context<Self>) {
        let Some(edit) = self.base.as_mut().and_then(|v| v.edit.as_mut()) else {
            return;
        };
        let Some(found) = &edit.rows else { return };
        if field != edit.input.entity_id() || found.indices.is_empty() {
            return;
        }
        edit.choice = edit
            .choice
            .saturating_add_signed(delta)
            .min(found.indices.len() - 1);
        edit.scroll.scroll_to_item(edit.choice % PAGE);
        cx.notify();
    }
    pub(super) fn row_search_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = self.base.as_ref().and_then(|v| v.edit.as_ref()) else {
            return false;
        };
        let Some(found) = &edit.rows else {
            return false;
        };
        let field = edit.input.entity_id();
        let delta = match e.keystroke.key.as_str() {
            "up" => -1,
            "down" => 1,
            "pageup" => -(PAGE as isize),
            "pagedown" => PAGE as isize,
            "enter" => 0,
            _ => return true,
        };
        w.prevent_default();
        cx.stop_propagation();
        if delta != 0 {
            self.move_row_choice(field, delta, cx)
        } else if !e.is_held
            && let Some(&index) = found.indices.get(edit.choice)
        {
            self.choose_row(field, index, w, cx);
        }
        true
    }
    pub(super) fn row_search_form(
        &self,
        mut area: Div,
        view: &View,
        edit: &Edit,
        found: &Found,
        cx: &Context<Self>,
    ) -> Div {
        let Some(Ok(doc)) = &view.data else {
            return area;
        };
        let Ok(table) = &doc.table else { return area };
        let field = edit.input.entity_id();
        let start = edit.choice / PAGE * PAGE;
        let total = found.indices.len();
        let tint = self.selected();
        area = area
            .child(format!(
                "Найти строку · совпадений {total} из {}",
                table.rows.len()
            ))
            .child(Input::new(&edit.input));
        if let Some(message) = &view.external {
            area = area.child(div().text_color(self.accent()).child(message.clone()))
        }
        let mut list = div()
            .id(("base-row-results", start))
            .track_scroll(&edit.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if total == 0 {
            list = list.child("Нет совпадений")
        }
        for (pos, &i) in found.indices.iter().enumerate().skip(start).take(PAGE) {
            let item = &table.rows[i];
            let line = item
                .group
                .iter()
                .chain(&item.cells)
                .filter(|v| !v.is_empty())
                .map(|v| v.as_str())
                .collect::<Vec<_>>()
                .join(" · ");
            list = list.child(
                div()
                    .id(("base-row-result", i))
                    .role(Role::Button)
                    .cursor_pointer()
                    .rounded_md()
                    .py_1()
                    .px_2()
                    .when(pos == edit.choice, |d| d.bg(tint))
                    .hover(move |d| d.bg(tint))
                    .child(div().truncate().child(format!("{}   {}", i + 1, item.path)))
                    .child(div().truncate().text_sm().child(line))
                    .on_click(cx.listener(move |s, _, w, cx| s.choose_row(field, i, w, cx))),
            );
        }
        let mut footer = div()
            .flex()
            .gap_2()
            .items_center()
            .child(self.rename_button(view, Step::Cancel, cx));
        if total > PAGE {
            footer = footer.child(format!(
                "{}–{} из {total}",
                start + 1,
                (start + PAGE).min(total)
            ));
            for (label, delta) in [("← Назад", -(PAGE as isize)), ("Далее →", PAGE as isize)]
            {
                if (delta < 0 && start > 0) || (delta > 0 && start + PAGE < total) {
                    footer = footer.child(
                        div()
                            .id(label)
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(move |d| d.bg(tint))
                            .child(label)
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.move_row_choice(field, delta, cx)),
                            ),
                    );
                }
            }
        }
        area.child(list).child(footer)
    }
}
