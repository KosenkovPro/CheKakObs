use super::*;

#[derive(Default)]
pub(super) struct Filter {
    pub(super) input: Option<Entity<InputState>>,
    pub(super) query: String,
    pub(super) saved: Option<layout::SavedList>,
    label: Option<&'static str>,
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
        let label = self.appearance.language.text("Найти тег", "Find tag");
        let changed = view.filter.label.replace(label) != Some(label);
        if let Some(q) = &view.filter.input {
            if changed {
                q.update(cx, |field, cx| field.set_placeholder(label, w, cx));
            }
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(label)
                .default_value(view.filter.query.clone())
        });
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
        let filtering = !query.trim().trim_start_matches('#').is_empty();
        if filtering && p.filter.saved.is_none() {
            p.filter.saved = Some(layout::SavedList {
                position: p.position(),
                branches: std::mem::take(&mut p.collapsed),
                limit: p.limit,
            });
        }
        p.filter.query = query.to_string();
        if filtering || p.filter.saved.is_some() {
            p.cursor = None;
            p.pending_position = None;
            p.scroll.set_offset(point(px(0.), px(0.)));
        }
        if filtering {
            p.collapsed.clear();
            p.limit = 150;
        } else if let Some(saved) = p.filter.saved.take() {
            p.collapsed = saved.branches;
            p.limit = saved.limit;
            p.pending_position = saved.position;
        }
        p.rebuild(&panel.catalog, panel.watch.is_some());
        cx.notify();
    }

    pub(crate) fn tag_filter_composing(&self, window: Option<WindowId>, cx: &App) -> bool {
        self.tag_edit
            .as_ref()
            .is_some_and(|e| e.window == window && e.input.read(cx).is_composing())
            || self
                .tags
                .as_ref()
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
        self.tag_edit
            .as_ref()
            .is_some_and(|e| e.window == window && e.input.read(cx).focus_handle(cx).is_focused(w))
            || self
                .tags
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
        if let Some(edit) = self.tag_edit.as_ref().filter(|edit| {
            edit.window == window && edit.input.read(cx).focus_handle(cx).is_focused(w)
        }) {
            if !edit.input.read(cx).is_composing() && !edit.writing {
                match e.keystroke.key.as_str() {
                    "escape" => {
                        self.tag_edit = None;
                        if window.is_some() {
                            self.focus_window_note(w, cx)
                        } else {
                            self.focus_document(w, cx)
                        }
                        cx.notify();
                    }
                    "enter" => self.preview_tag_edit(cx),
                    _ => return true,
                }
                w.prevent_default();
                cx.stop_propagation();
            }
            return true;
        }
        if !self.tag_filter_focused(window, w, cx) {
            return false;
        }
        let Some(p) = self.tags.as_ref().and_then(|p| p.view(window)) else {
            return false;
        };
        let Some(q) = p.filter.input.clone() else {
            return false;
        };
        if q.read(cx).is_composing() {
            return true;
        }
        let empty = q.read(cx).value().is_empty();
        let k = &e.keystroke;
        let direction = match k.key.as_str() {
            "left" | "right"
                if k.modifiers.alt
                    && !k.modifiers.shift
                    && !k.modifiers.control
                    && !k.modifiers.platform =>
            {
                Some(k.key.as_str())
            }
            _ => outline::direction(e, empty),
        };
        if let Some(direction) = direction {
            w.prevent_default();
            cx.stop_propagation();
            if !self.tags.as_ref().is_some_and(|panel| panel.loading)
                && !self.jump_busy(cx)
                && !cx.has_active_drag()
                && q.read(cx).value().as_ref() == p.filter.query
                && let Some(tool) =
                    p.navigate(direction, p.page_step(crate::tree_style::Style::new(self)))
            {
                self.tag_tool(window, &p.stamp.clone(), tool, cx);
            }
            return true;
        }
        if !matches!(e.keystroke.key.as_str(), "escape" | "enter") {
            return true;
        }
        w.prevent_default();
        cx.stop_propagation();
        if e.is_held {
            return true;
        }
        if e.keystroke.key == "escape" {
            if p.cursor.is_some() {
                self.tag_tool(window, &p.stamp.clone(), Tool::Select(None), cx);
            } else if !q.read(cx).value().is_empty() {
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
            if let Some(row) = p
                .cursor
                .and_then(|i| p.rows.get(i))
                .or(exact)
                .or_else(|| matching.next())
            {
                let toggle = e.keystroke.modifiers.control || e.keystroke.modifiers.platform;
                let name = row.name.clone();
                if window.is_some() {
                    self.defer_tag_search(&name, toggle, k.modifiers.shift, p.stamp.clone(), w, cx)
                } else {
                    self.select_panel_tag(&name, toggle, k.modifiers.shift, w, cx)
                }
            }
        }
        true
    }
}
