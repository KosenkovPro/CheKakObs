use super::*;

impl Manager {
    fn scroll_area(&self) -> &ScrollHandle {
        self.editing.as_ref().map_or(&self.list, |e| &e.review)
    }

    pub(super) fn scroll_state(&self) -> serde_json::Value {
        let handle = self.scroll_area();
        serde_json::json!({
            "area": if self.editing.is_some() { "review" } else { "list" },
            "y": -f32::from(handle.offset().y),
            "maxY": f32::from(handle.max_offset().y),
            "height": f32::from(handle.bounds().size.height)
        })
    }

    pub(super) fn scroll_page(&self, key: &str) -> bool {
        let handle = self.scroll_area();
        let mut offset = handle.offset();
        let min = -handle.max_offset().y.max(px(0.));
        let page = (handle.bounds().size.height - px(24.)).max(px(1.));
        offset.y = match key {
            "home" => px(0.),
            "end" => min,
            "pageup" => offset.y + page,
            "pagedown" => offset.y - page,
            _ => return false,
        }
        .clamp(min, px(0.));
        handle.set_offset(offset);
        true
    }

    pub(super) fn choose(&mut self, rank: usize, expanded: Option<String>) {
        self.cursor = Some(rank);
        self.expanded = expanded;
        if self.expanded.is_some() {
            self.list.scroll_to_top_of_item(rank);
        } else {
            self.list.scroll_to_item(rank);
        }
    }

    pub(super) fn focus_filter(
        &mut self,
        select_all: bool,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        self.filter.update(cx, |v, cx| {
            v.focus(w, cx);
            if select_all {
                v.select_all(w, cx);
            }
        });
        let index = *self.cursor.get_or_insert(0);
        if self.expanded.is_some() {
            self.list.scroll_to_top_of_item(index);
        } else {
            self.list.scroll_to_item(index);
        }
    }
}

impl Desk {
    pub(crate) fn manager_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &mut self.manager else { return };
        if m.composing(cx) {
            return;
        }
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        let command = crate::hotkeys::primary(mods) && !mods.alt && !mods.shift;
        let alt = mods.alt && !mods.control && !mods.platform && !mods.shift;
        let plain = !mods.alt && !mods.control && !mods.platform && !mods.shift;
        let browsing = m.editing.is_none();
        let reviewing = m.editing.as_ref().is_some_and(|e| !e.needs_name());
        if (alt && (!browsing || matches!(key, "pageup" | "pagedown"))
            || plain && (reviewing || !browsing && matches!(key, "pageup" | "pagedown")))
            && m.scroll_page(key)
        {
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return;
        }
        let finding = browsing && m.filter.read(cx).focus_handle(cx).is_focused(w);
        let focus = browsing && crate::hotkeys::chord(&e.keystroke).as_deref() == Some("Ctrl+F");
        let tab = browsing && key == "tab" && !mods.control && !mods.platform && !mods.alt;
        let step = finding && plain && matches!(key, "up" | "down" | "pageup" | "pagedown");
        let display_number = (finding && alt && m.expanded.is_some() && key.len() == 1)
            .then(|| key.parse::<usize>().ok())
            .flatten()
            .filter(|n| *n > 0);
        let action = finding
            && (display_number.is_some()
                || plain && key == "f2"
                || alt
                    && matches!(
                        key,
                        "left" | "right" | "home" | "end" | "r" | "d" | "delete"
                    ));
        if !focus && !tab && !step && !action && !matches!(key, "enter" | "escape") {
            return;
        }
        cx.stop_propagation();
        w.prevent_default();
        if e.is_held && !step {
            return;
        }
        if focus || tab && !finding {
            m.focus_filter(focus, w, cx);
        } else if tab {
            m.name.update(cx, |v, cx| v.focus(w, cx));
        } else if key == "escape" {
            if !browsing {
                self.cancel_named(w, cx);
            } else if finding && !m.filter.read(cx).value().is_empty() {
                m.filter
                    .update(cx, |v, cx| v.set_value(String::new(), w, cx));
                m.reset_filter();
            } else {
                self.manage(Cmd::DismissLayouts, w, cx);
            }
        } else if finding {
            let query = m.query(cx);
            let names = self
                .layouts
                .named
                .iter()
                .filter(|(name, data)| preview::matches(name, data, &query))
                .map(|(name, _)| name)
                .collect::<Vec<_>>();
            let Some(last) = names.len().checked_sub(1) else {
                return;
            };
            let index = m.cursor.unwrap_or(0).min(last);
            let page = m
                .list
                .bottom_item()
                .saturating_sub(m.list.top_item())
                .max(1);
            let next = match key {
                "up" => index.saturating_sub(1),
                "down" => (index + 1).min(last),
                "pageup" => index.saturating_sub(page),
                "pagedown" => (index + page).min(last),
                "home" => 0,
                "end" => last,
                _ => index,
            };
            let name = names[next].clone();
            if let Some(number) = display_number {
                if m.expanded.as_deref() != Some(name.as_str()) {
                    return;
                }
                let screens = placements::screens(w, cx);
                if let Some(screen) = screens
                    .iter()
                    .find(|s| s.number == number && s.allowed && s.uuid.is_some())
                {
                    self.load_named(&name, LoadDisplay::Selected(screen.fingerprint()), w, cx);
                } else {
                    m.message = self
                        .appearance
                        .language
                        .text("Экран недоступен", "Display unavailable")
                        .into();
                    cx.notify();
                }
                return;
            }
            match key {
                "enter" if alt => self.load_named(&name, LoadDisplay::Current, w, cx),
                "enter" if plain => self.manage(Cmd::LoadLayout(name), w, cx),
                "enter" => return,
                "f2" => self.edit_named(&name, Operation::Rename, w, cx),
                "d" => self.edit_named(&name, Operation::Copy, w, cx),
                "r" => self.edit_named(&name, Operation::Replace, w, cx),
                "delete" => self.edit_named(&name, Operation::Delete, w, cx),
                "right" => m.choose(next, Some(name)),
                "left" => m.choose(next, None),
                _ => m.choose(next, (index == next).then(|| m.expanded.clone()).flatten()),
            }
        } else if m.editing.as_ref().is_none_or(|e| e.needs_name()) {
            if plain {
                self.manage(Cmd::SaveLayout, w, cx);
            }
        } else if command {
            // Destructive actions require a separate confirmation chord in the review.
            self.manage(Cmd::SaveLayout, w, cx);
        }
        cx.notify();
    }
}
