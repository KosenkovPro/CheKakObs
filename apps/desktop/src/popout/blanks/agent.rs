use super::*;
use crate::picker::agent::{Snapshot, row, target};
use serde_json::{Value, json};

impl Popout {
    pub(crate) fn mcp_quick_window(
        &mut self,
        slot: Option<usize>,
        source: Option<EntityId>,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let b = &self.blank;
        if b.active != slot
            || b.quick != source
            || (slot.is_none() && (self.id != source || source.is_none()))
            || self.palette.is_some()
            || self.picture.is_some()
            || self.link_choice.is_some()
            || self.field_sheet.is_some()
        {
            return Err("Focus the window start tab or open its Quick Switcher");
        }
        let h = w.window_handle();
        let reply = self
            .desk
            .read_with(cx, |d, cx| {
                if d.window_slides.contains_key(&h.window_id()) || d.mcp_dialog_open() {
                    return Err("Close other dialogs first");
                }
                if let Some(i) = slot {
                    if d.linked_tab(h, i).map(|l| l.source) != source
                        || !d
                            .window_blanks
                            .get(&h.window_id())
                            .and_then(|tabs| tabs.get(i))
                            .copied()
                            .unwrap_or(false)
                        || (source.is_none()
                            && !b.slot.as_ref().is_some_and(|saved| {
                                d.window_rows
                                    .get(&h.window_id())
                                    .and_then(|r| r.quick_tabs.get(&i))
                                    .is_some_and(|q| std::rc::Rc::ptr_eq(q, saved))
                            }))
                    {
                        return Err("Window tab changed");
                    }
                } else if d.window_tab(h).map(|t| t.e.entity_id()) != source {
                    return Err("Window editor changed");
                }
                let input = b.input.read(cx);
                let query = input.value().to_string();
                let origin = source
                    .and_then(|id| d.link_source(id))
                    .map(|t| t.n.path.as_str());
                let destination = (!d.workspace.quick_existing_only)
                    .then(|| {
                        d.v.new_note_path(&query, &d.workspace.new_note_folder, origin)
                            .ok()
                    })
                    .flatten();
                let rows = b
                    .hits
                    .iter()
                    .map(|hit| {
                        let recent = hit.recent && query.trim().is_empty();
                        row(
                            d,
                            &hit.path,
                            &picker::quick_label(&hit.path, hit.alias.as_deref(), recent),
                            recent,
                        )
                    })
                    .collect();
                let mut state = Snapshot {
                    mode: if source.is_some() {
                        "windowQuick"
                    } else {
                        "windowStart"
                    },
                    identity: format!("{:?}/{slot:?}/{source:?}", b.input.entity_id()),
                    busy: b.pending
                        || input.is_composing()
                        || query != b.query
                        || !b.context.as_ref().is_some_and(|s| s.current(d)),
                    page: b.offset / PAGE + 1,
                    more: b.more,
                    error: b.error.clone().unwrap_or_default(),
                    query,
                    destination,
                    rows,
                    selected: b.hits.get(b.selected).map(|_| b.selected),
                    selected_page: None,
                    actions: vec![
                        "open",
                        "tab",
                        "right",
                        "filter",
                        if source.is_none() { "new" } else { "dismiss" },
                    ],
                };
                state.complete(d);
                state.handle(d, name, a)
            })
            .map_err(|_| "Workspace closed")??;
        if let Some(reply) = reply {
            return Ok(reply);
        }
        let op = a["operation"].as_str().unwrap();
        let path = a["path"].as_str().unwrap_or_default();
        self.blank.cancel_enter();
        match op {
            "select" => {
                self.blank.selected = self
                    .blank
                    .hits
                    .iter()
                    .position(|h| h.path == path)
                    .ok_or("Result changed")?;
                self.blank.reveal_selection();
            }
            "filter" => {
                let query = a["query"].as_str().unwrap().to_owned();
                self.blank
                    .input
                    .update(cx, |field, cx| field.set_value(query, w, cx));
                self.search(cx);
            }
            "nextPage" | "previousPage" => self.turn_page(op == "nextPage", cx),
            "open" | "right" | "tab" => {
                self.submit_note(Some(path.into()), false, target(op), w, cx)
            }
            "create" => self.submit_note(None, true, QuickTarget::Tab, w, cx),
            "new" => self.open_from_blank(None, w, cx),
            "dismiss" => self.cancel_quick(cx),
            "forget" | "clearRecent" => {
                let stamp = Arc::downgrade(&self.blank.token);
                self.forget_recent((op == "forget").then_some(path), &stamp, cx);
            }
            _ => return Err("Unknown quick action"),
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
