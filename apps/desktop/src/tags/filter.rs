use super::*;

#[derive(Default)]
pub(super) struct Filter {
    pub(super) input: Option<Entity<InputState>>,
    pub(super) query: String,
    pub(super) saved: Option<(BTreeSet<String>, usize)>,
}

impl Panel {
    fn filter_view_mut(&mut self, window: Option<WindowId>) -> Option<&mut View> {
        match window {
            Some(id) => self.windows.get_mut(&id),
            None => self.main.then_some(&mut self.primary),
        }
    }
}

impl Desk {
    pub(crate) fn sync_tag_filter(
        &mut self,
        window: Option<WindowId>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.tags.as_mut().and_then(|p| p.filter_view_mut(window)) else {
            return;
        };
        if view.filter.input.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("Найти тег"));
        cx.subscribe(
            &input,
            move |d, q, event: &gpui_component::input::InputEvent, cx| {
                if matches!(event, gpui_component::input::InputEvent::Change) {
                    d.apply_tag_filter(window, &q, cx)
                }
            },
        )
        .detach();
        view.filter.input = Some(input);
    }

    pub(super) fn apply_tag_filter(
        &mut self,
        window: Option<WindowId>,
        q: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.tags.as_mut() else {
            return;
        };
        let view = match window {
            Some(id) => panel.windows.get_mut(&id),
            None => panel.main.then_some(&mut panel.primary),
        };
        let Some(p) = view.filter(|p| p.filter.input.as_ref() == Some(q)) else {
            return;
        };
        let input = q.read(cx);
        if input.is_composing() {
            return;
        }
        let query = input.value();
        if p.filter.query == query.as_ref() {
            return;
        }
        p.filter.query = query.to_string();
        if query.trim().trim_start_matches('#').is_empty() {
            if let Some((branches, limit)) = p.filter.saved.take() {
                p.collapsed = branches;
                p.limit = limit;
            }
        } else {
            if p.filter.saved.is_none() {
                p.filter.saved = Some((std::mem::take(&mut p.collapsed), p.limit));
            }
            p.collapsed.clear();
            p.limit = 150;
        }
        p.rebuild(&panel.catalog);
        cx.notify();
    }

    pub(crate) fn tag_filter_composing(&self, window: Option<WindowId>, cx: &App) -> bool {
        self.tags.as_ref()
            .and_then(|p| p.view(window))
            .and_then(|v| v.filter.input.as_ref())
            .is_some_and(|q| q.read(cx).is_composing())
    }

    pub(crate) fn tag_filter_focused(
        &self,
        window: Option<WindowId>,
        w: &Window,
        cx: &App,
    ) -> bool {
        self.tags
            .as_ref()
            .and_then(|p| p.view(window))
            .is_some_and(|p| {
                self.tag_current(window, &p.stamp)
                    && p.filter
                        .input
                        .as_ref()
                        .is_some_and(|q| q.read(cx).focus_handle(cx).is_focused(w))
            })
    }

    pub(crate) fn tag_filter_key(
        &mut self,
        window: Option<WindowId>,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.tag_filter_focused(window, w, cx) {
            return false;
        }
        let Some(p) = self.tags.as_ref().and_then(|p| p.view(window)) else {
            return false;
        };
        let Some(q) = p.filter.input.clone() else {
            return false;
        };
        if q.read(cx).is_composing() || !matches!(e.keystroke.key.as_str(), "escape" | "enter") {
            return true;
        }
        w.prevent_default();
        cx.stop_propagation();
        if e.is_held {
            return true;
        }
        if e.keystroke.key == "escape" {
            if !q.read(cx).value().is_empty() {
                q.update(cx, |field, cx| field.set_value("", w, cx));
                self.apply_tag_filter(window, &q, cx);
            } else if window.is_some() {
                self.focus_window_note(w, cx)
            } else {
                self.focus_document(w, cx)
            }
        } else if !self.tags.as_ref().is_some_and(|panel| panel.loading)
            && q.read(cx).value().as_ref() == p.filter.query
        {
            let needle = p.filter.query.trim().trim_start_matches('#').to_lowercase();
            let mut matching = p
                .rows
                .iter()
                .take(p.limit)
                .filter(|r| r.key.contains(&needle));
            let exact = matching.clone().find(|r| r.key == needle);
            if let Some(row) = exact.or_else(|| matching.next()) {
                let toggle = e.keystroke.modifiers.control || e.keystroke.modifiers.platform;
                let name = row.name.clone();
                if window.is_some() {
                    self.defer_tag_search(&name, toggle, p.stamp.clone(), w, cx)
                } else {
                    self.select_tag(&name, toggle, w, cx)
                }
            }
        }
        true
    }
}
