use super::*;
use crate::footnotes::rows::Action;

impl Desk {
    pub(crate) fn window_footnotes(
        &self,
        t: &Tab,
        cx: &App,
    ) -> Option<Arc<Vec<crate::footnotes::rows::Entry>>> {
        let r = self.window_mentions.get(&t.popout?.window_id())?;
        let index = &r.index[RightTab::Footnotes];
        (r.visible
            && r.shows(RightTab::Footnotes)
            && index.pending.is_none()
            && index.source.as_ref()?.matches(t, RightTab::Footnotes, cx))
        .then(|| index.notes.data.clone())
    }

    pub(crate) fn window_marker_ready(&self, id: EntityId, w: &Window, cx: &App) -> bool {
        let h = w.window_handle();
        if Target::current(self, h) != Some(Target::Editor(id))
            || self.window_slides.contains_key(&h.window_id())
        {
            return false;
        }
        let Ok(view) = Root::read(w, cx).view().clone().downcast::<Popout>() else {
            return false;
        };
        let p = view.read(cx);
        p.id == Some(id)
            && !p.readers.contains_key(&id)
            && p.blank.active.is_none()
            && p.blank.quick.is_none()
            && p.palette.is_none()
            && p.field_sheet.is_none()
            && p.link_choice.is_none()
            && p.picture.is_none()
    }

    pub(crate) fn window_marker_error(&self, message: String, w: &Window, cx: &mut App) {
        if let Ok(view) = Root::read(w, cx).view().clone().downcast::<Popout>() {
            view.update(cx, |p, cx| {
                p.format_error = Some(message);
                cx.notify();
            });
        }
    }

    pub(super) fn note_position(
        &self,
        h: AnyWindowHandle,
        token: Arc<()>,
        row: u32,
        range: std::ops::Range<usize>,
        edit: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(Target::Editor(id)) = Target::current(self, h).filter(|_| edit) else {
            return self.rail_position(h, token, row, range, false, cx);
        };
        if !self
            .rail_source(h, &token, cx)
            .is_some_and(|t| t.e.entity_id() == id)
        {
            return self.rail_position(h, token, row, range, false, cx);
        }
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, |d, cx| {
                if d.jump_busy(cx) || Target::current(d, h) != Some(Target::Editor(id)) {
                    return;
                }
                let Some(t) = d.rail_source(h, &token, cx) else {
                    return;
                };
                if t.e.entity_id() != id || !t.in_window(h) || t.conflict.is_some() {
                    return;
                }
                d.select_window_source(h, id, (row, range), cx);
                cx.notify();
            });
        });
    }

    fn insert_panel_note(
        &mut self,
        h: AnyWindowHandle,
        token: &Arc<()>,
        inline: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if w.window_handle() != h
            || self.jump_busy(cx)
            || self.rename.is_some()
            || self.picker.is_some()
            || self.deleting.is_some()
            || self.window_slides.contains_key(&h.window_id())
        {
            return;
        }
        let Some(t) = self.rail_source(h, token, cx) else {
            return;
        };
        let id = t.e.entity_id();
        if Target::current(self, h) != Some(Target::Editor(id))
            || !t.in_window(h)
            || t.conflict.is_some()
            || !t.e.read(cx).is_editable()
        {
            return;
        }
        let Ok(view) = Root::read(w, cx).view().clone().downcast::<Popout>() else {
            return;
        };
        let p = view.read(cx);
        if p.id != Some(id)
            || p.blank.active.is_some()
            || p.readers.contains_key(&id)
            || p.palette.is_some()
            || p.blank.quick.is_some()
            || p.field_sheet.is_some()
            || p.link_choice.is_some()
            || p.picture.is_some()
            || p.search.input.read(cx).is_composing()
        {
            return;
        }
        let result = self.format_note(id, &Cmd::InsertFootnote(inline), w, cx);
        if let Some(r) = self.window_mentions.get_mut(&h.window_id()) {
            r.error = result.err();
        }
        cx.notify();
    }

    pub(super) fn footnote_rows(
        &self,
        h: AnyWindowHandle,
        index: &Index,
        source: &Source,
        editing: bool,
        query: &str,
        cx: &Context<Self>,
    ) -> (Div, Vec<Div>, usize) {
        let accent = self.accent();
        let hover = self.selected();
        let mut header = div().flex().flex_wrap().gap_1().items_center();
        let token = source.token.clone();
        let position = (index.link_start, index.limit, index.expanded);
        let filter = index.input.read(cx).value();
        let (rows, count) = self.render_footnotes(
            &index.notes,
            &index.link_cursor,
            &index.scroll,
            index.link_start,
            index.limit,
            index.expanded,
            query,
            move |d, action, _, cx| {
                if d.mcp_dialog_open()
                    || d.jump_busy(cx)
                    || cx.has_active_drag()
                    || d.rail_source(h, &token, cx).is_none()
                {
                    return;
                }
                let Some(rail) = d.window_mentions.get(&h.window_id()) else {
                    return;
                };
                let idx = &rail.index[RightTab::Footnotes];
                if idx.input.read(cx).value() != filter
                    || (idx.link_start, idx.limit, idx.expanded) != position
                {
                    return;
                }
                match action {
                    Action::Copy(range) => {
                        let Some(source) = idx.source.as_ref() else {
                            return;
                        };
                        let text = source.text.clone();
                        let _ = d.copy_footnote_range(&text, range, cx);
                    }
                    Action::Place(row, range, place) => d.rail_occurrence(
                        h,
                        token.clone(),
                        row,
                        range,
                        crate::search_panel::SearchOpen::Place(place),
                        cx,
                    ),
                    Action::Duplicate(row, range) => {
                        d.rail_position(h, token.clone(), row, range, true, cx)
                    }
                    Action::Jump(row, range, edit) => {
                        d.note_position(h, token.clone(), row, range, edit, cx)
                    }
                    Action::Page(i, to) => d.index_action(h, &token, cx, |x| {
                        x.link_cursor.select(None);
                        x.expanded = Some((i, to))
                    }),
                }
            },
            cx,
        );
        let lang = self.appearance.language;
        header = header.child(format!("{} · {count}", lang.text("Сноски", "Footnotes")));
        header = self.footnote_filters(header, &index.notes, &index.input, cx);
        if editing
            && Target::current(self, h) == Some(Target::Editor(source.id))
            && self
                .window_tab(h)
                .is_some_and(|t| t.conflict.is_none() && t.e.read(cx).is_editable())
        {
            for (key, label, inline) in [
                ("new-footnote", lang.text("+ Сноска", "+ Footnote"), false),
                (
                    "new-inline-note",
                    lang.text("+ Встроенная", "+ Inline"),
                    true,
                ),
            ] {
                let token = source.token.clone();
                header = header.child(
                    div()
                        .id(key)
                        .role(Role::Button)
                        .px_1()
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover))
                        .text_color(accent)
                        .child(label)
                        .on_click(cx.listener(move |d, _, w, cx| {
                            d.insert_panel_note(h, &token, inline, w, cx)
                        })),
                );
            }
        }
        (header, rows, count)
    }
}
