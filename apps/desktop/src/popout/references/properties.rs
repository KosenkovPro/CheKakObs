use super::*;
use std::rc::Rc;
use vault::properties::Action as Op;

use crate::properties::rows::Event;
impl Desk {
    pub(super) fn property_position(
        &self,
        h: AnyWindowHandle,
        s: &Source,
        row: usize,
        opening: crate::search_panel::SearchOpen,
        cx: &mut Context<Self>,
    ) {
        let at = s.text.line_to_byte_idx(row, LineType::LF);
        if opening != crate::search_panel::SearchOpen::Current {
            self.rail_occurrence(h, s.token.clone(), row as u32, at..at, opening, cx);
        } else {
            self.note_position(h, s.token.clone(), row as u32, at..at, true, cx);
        }
    }

    pub(super) fn edit_window_property(
        &self,
        h: AnyWindowHandle,
        src: Rc<fields::Snapshot>,
        key: String,
        op: Op,
        check: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        // The form belongs to the child. Release the Desk borrow before it
        // checks the active editor and the rail snapshot again.
        cx.defer(move |cx| {
            let _ = h.update(cx, |_, w, cx| {
                if !w.is_window_active() {
                    return;
                }
                let Ok(view) = Root::read(w, cx).view().clone().downcast::<Popout>() else {
                    return;
                };
                view.update(cx, |p, cx| p.edit_rail_property(src, key, op, check, w, cx));
            });
        });
    }

    pub(crate) fn defer_rail_property_navigation(
        &self,
        h: AnyWindowHandle,
        token: Arc<()>,
        route: crate::properties::rows::Navigation,
        cx: &mut Context<Self>,
    ) {
        // Release Desk before the child reads workspace settings.
        let desk = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = h.update(cx, |_, w, cx| {
                use crate::properties::rows::Navigation;
                if !w.is_window_active() {
                    return;
                }
                let Ok(Some(path)) = desk.read_with(cx, |d, cx| {
                    let t = d.rail_source(h, &token, cx)?;
                    (!d.mcp_dialog_open()
                        && !d.jump_busy(cx)
                        && t.conflict.is_none()
                        && route.available(d, &t.n.path)
                        && d.window_mentions
                            .get(&h.window_id())
                            .is_some_and(|r| !r.catalog.active))
                    .then(|| t.n.path.clone())
                }) else {
                    return;
                };
                let Ok(view) = Root::read(w, cx).view().clone().downcast::<Popout>() else {
                    return;
                };
                view.update(cx, |p, cx| match route {
                    Navigation::Query(query) => {
                        p.try_property_or_tag_search("", false, Some(query), w, cx);
                    }
                    Navigation::Tag {
                        name,
                        toggle,
                        exact,
                    } => {
                        p.try_panel_tag(&name, toggle, exact, w, cx);
                    }
                    Navigation::Web(url) => {
                        p.route_from(Cmd::Link(path, url), None, Some(token), w, cx);
                    }
                    Navigation::Below(link) => {
                        p.route_from(Cmd::property_below(path, link), None, Some(token), w, cx);
                    }
                    Navigation::Link(link, modifiers) => {
                        p.route_from(
                            Cmd::property_link(path, link, modifiers),
                            None,
                            Some(token),
                            w,
                            cx,
                        );
                    }
                });
            });
        });
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn property_rows(
        &self,
        h: AnyWindowHandle,
        index: &Index,
        s: &Source,
        t: &Tab,
        editing: bool,
        q: &str,
        cx: &Context<Self>,
    ) -> (Div, Vec<Div>, usize) {
        let header = div().flex().flex_wrap().gap_1().items_center();
        let rows = Vec::new();
        let Some(src) = &index.fields else {
            return (header, rows, 0);
        };
        let writable = editing
            && t.in_window(h)
            && t.conflict.is_none()
            && !t.opening
            && t.e.read(cx).is_editable()
            && !t.e.read(cx).is_composing()
            && Target::current(self, h) == Some(Target::Editor(s.id));
        let source = src.clone();
        let token = s.token.clone();
        let position = (index.link_start, index.limit, index.expanded);
        let filter = index.input.read(cx).value();
        self.render_properties(
            &src.fields,
            &s.path,
            writable.then_some((src.id, &src.text)),
            false,
            &index.link_cursor,
            &index.scroll,
            index.link_start,
            q,
            index.limit,
            index.expanded,
            move |d, event, w, cx| {
                let Some(rail) = d.window_mentions.get(&h.window_id()) else {
                    return;
                };
                let idx = &rail.index[RightTab::Properties];
                if d.mcp_dialog_open()
                    || d.jump_busy(cx)
                    || rail.catalog.active
                    || d.rail_source(h, &token, cx).is_none()
                    || idx.input.read(cx).value() != filter
                    || (idx.link_start, idx.limit, idx.expanded) != position
                {
                    return;
                }
                match event {
                    Event::Navigate(route) => {
                        d.defer_rail_property_navigation(h, token.clone(), route, cx)
                    }
                    Event::Inspect(request) => {
                        let intent = source
                            .fields
                            .as_ref()
                            .ok()
                            .and_then(|fs| request.resolve(fs));
                        let _ = d.inspect_panel_property(intent, Some((h, token.clone())), w, cx);
                    }
                    Event::Edit(key, op, check) => {
                        d.edit_window_property(h, source.clone(), key, op, check, cx)
                    }
                    Event::Source(row, opening) => {
                        if let Some(s) = d
                            .window_mentions
                            .get(&h.window_id())
                            .and_then(|r| r.index[RightTab::Properties].source.as_ref())
                        {
                            d.property_position(h, s, row, opening, cx);
                        }
                    }
                    Event::Page(i, to) => d.index_action(h, &token, cx, |index| {
                        index.link_cursor.select(None);
                        index.expanded = Some((i, to))
                    }),
                }
            },
            cx,
        )
    }
}
