use super::*;
use std::rc::Rc;
use vault::properties::Action as Op;

use crate::properties::rows::{Event, matches_field};
impl Index {
    pub(super) fn first_property(&self, q: &str) -> Option<usize> {
        self.fields
            .as_ref()?
            .fields
            .as_ref()
            .ok()?
            .iter()
            .find(|f| matches_field(f, q))
            .map(|f| f.row)
    }
}

impl Desk {
    pub(super) fn property_position(
        &self,
        h: AnyWindowHandle,
        s: &Source,
        row: usize,
        duplicate: bool,
        cx: &mut Context<Self>,
    ) {
        let at = s.text.line_to_byte_idx(row, LineType::LF);
        if duplicate {
            self.rail_position(h, s.token.clone(), row as u32, at..at, true, cx);
        } else {
            self.note_position(h, s.token.clone(), row as u32, at..at, true, cx);
        }
    }

    fn edit_window_property(
        &self,
        h: AnyWindowHandle,
        src: Rc<fields::Snapshot>,
        key: String,
        op: Op,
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
                view.update(cx, |p, cx| p.edit_rail_property(src, key, op, w, cx));
            });
        });
    }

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
        self.render_properties(
            &src.fields,
            writable.then_some((src.id, &src.text)),
            false,
            q,
            index.limit,
            index.expanded,
            move |d, event, _, cx| {
                if d.rail_source(h, &token, cx).is_none() {
                    return;
                }
                match event {
                    Event::Edit(key, op) => d.edit_window_property(h, source.clone(), key, op, cx),
                    Event::Source(row, duplicate) => {
                        if let Some(s) = d
                            .window_mentions
                            .get(&h.window_id())
                            .and_then(|r| r.index.source.as_ref())
                        {
                            d.property_position(h, s, row, duplicate, cx);
                        }
                    }
                    Event::Page(i, to) => {
                        d.index_action(h, &token, cx, |index| index.expanded = Some((i, to)))
                    }
                }
            },
            cx,
        )
    }
}
