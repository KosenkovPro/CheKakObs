use super::*;
use serde_json::{Value, json};

#[derive(PartialEq)]
pub(crate) struct TabButton {
    label: String,
    active: bool,
    query: String,
    recent: bool,
    action: &'static str,
}

impl TabButton {
    pub(crate) fn describe(&self, index: usize) -> Value {
        json!({"index":index,"label":self.label,"active":self.active,
            "query":self.query,"recent":self.recent,"action":self.action})
    }
}

impl Picker {
    fn tab_hit(&self) -> Option<&tab_search::Hit> {
        match self.rows.get(self.index) {
            Some((_, Cmd::TabHit(hit))) => Some(hit),
            _ => None,
        }
    }

    // Search relevance and visit order can interleave groups. Cycle in order
    // of first appearance so that no matching window becomes unreachable.
    pub(crate) fn tab_locations(&self) -> Option<(usize, usize)> {
        let active = self.tab_hit()?.picker_location();
        let mut seen = std::collections::HashSet::new();
        let mut first = Vec::new();
        let mut current = None;
        for (index, (_, cmd)) in self.rows.iter().enumerate() {
            let Cmd::TabHit(hit) = cmd else { continue };
            let location = hit.picker_location();
            if seen.insert(location) {
                if active == location {
                    current = Some(first.len());
                }
                first.push(index);
            }
        }
        let current = current?;
        let n = first.len();
        if n < 2 {
            return None;
        }
        Some((first[(current + n - 1) % n], first[(current + 1) % n]))
    }

    pub(crate) fn tab_viewport(&self) -> Value {
        let mut viewport = self.picker_viewport().describe();
        let locations = self.tab_locations();
        viewport["previousGroup"] = json!(locations.map(|(i, _)| i));
        viewport["nextGroup"] = json!(locations.map(|(_, i)| i));
        viewport
    }

    pub(crate) fn tab_destination(&self, direction: &str) -> Result<usize, &'static str> {
        match direction {
            "previousGroup" | "nextGroup" => {
                let (previous, next) = self
                    .tab_locations()
                    .ok_or("No other matching group or window")?;
                Ok(if direction == "nextGroup" {
                    next
                } else {
                    previous
                })
            }
            _ => self.picker_viewport().destination(direction),
        }
    }

    fn restore_tab_highlight(&mut self, old: &tab_search::Hit) {
        let mut fallback = None;
        let mut ambiguous = false;
        for (i, (_, cmd)) in self.rows.iter().enumerate() {
            let Cmd::TabHit(hit) = cmd else { continue };
            if hit.same(old) {
                self.highlight(i);
                return;
            }
            if hit.same_content(old) && fallback.replace(i).is_some() {
                ambiguous = true;
            }
        }
        if !ambiguous && let Some(i) = fallback {
            self.highlight(i);
        }
    }

    pub(crate) fn tab_input_pending(&self, cx: &App) -> bool {
        matches!(
            self.mode,
            Mode::Destination { .. }
                | Mode::OpenTabs(_)
                | Mode::Palette
                | Mode::Slash(_)
                | Mode::Links { .. }
                | Mode::GoTo(_)
                | Mode::Daily(..)
                | Mode::Templates { .. }
        ) && self.input.read(cx).value().as_ref() != self.query
    }
}

impl Desk {
    pub(crate) fn cancel_picker_from_origin(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self
            .picker
            .as_ref()
            .is_some_and(Picker::choosing_creation_folder)
        {
            let _ = self.return_to_creation(None, w, cx);
            return;
        }
        if let Some(Mode::FileMenu(menu)) = self.picker.as_ref().map(|p| &p.mode)
            && let Some(previous) = menu.previous.clone()
            && self.workspace.quick_switcher
        {
            self.start_picker_at(Mode::Quick, None, Some(previous), w, cx);
            return;
        }
        if let Some(Mode::Daily(_, Some(source))) = self.picker.as_ref().map(|p| &p.mode) {
            let source = source.clone();
            self.dismiss_picker(w, cx);
            source.restore_focus(self, cx);
            return;
        }
        let origin = self.picker.as_ref().and_then(|p| p.tab_origin);
        self.dismiss_picker(w, cx);
        if let Some(h) = origin
            && (self.has_window(h)
                || self.files_out.values().any(|link| link.window == h)
                || self.media_out.values().any(|slot| slot.window == Some(h))
                || self.web.items.iter().any(|page| page.host == Some(h)))
        {
            let _ = h.update(cx, |_, child, _| child.activate_window());
        }
    }

    pub(crate) fn tab_buttons(&self, p: &Picker) -> Vec<TabButton> {
        let Mode::OpenTabs(recent) = p.mode else {
            return vec![];
        };
        let lang = self.appearance.language;
        let groups = if self.split.is_some() {
            self.grid.group_order().len()
        } else {
            1
        };
        let mut buttons = vec![
            TabButton {
                label: if recent {
                    lang.text("Открытые вкладки", "Open tabs")
                } else {
                    lang.text("Недавние вкладки", "Recent tabs")
                }
                .into(),
                active: false,
                query: p.query.clone(),
                recent: !recent,
                action: "switchOrder",
            },
            TabButton {
                label: lang.text("Обновить · F5", "Refresh · F5").into(),
                active: false,
                query: p.query.clone(),
                recent,
                action: "refresh",
            },
        ];
        if self.workspace.files_enabled
            && p.tab_hit()
                .and_then(|hit| hit.reference_path(self))
                .is_some()
        {
            buttons.push(TabButton {
                label: lang
                    .text("В дереве файлов · F4", "Reveal in files · F4")
                    .into(),
                active: false,
                query: p.query.clone(),
                recent,
                action: "revealFile",
            });
        }
        buttons.extend(
            tab_search::TabQuery::parse(&p.query)
                .controls(
                    lang,
                    &p.tab_types,
                    groups,
                    self.tab_window_numbers().len(),
                    p.tab_hit(),
                )
                .into_iter()
                .map(|(label, active, query)| TabButton {
                    label,
                    active,
                    query,
                    recent,
                    action: "filter",
                }),
        );
        buttons
    }

    pub(super) fn reveal_picker_file(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &self.picker
            && let Some(button) = self
                .tab_buttons(p)
                .into_iter()
                .find(|b| b.action == "revealFile")
        {
            let _ = self.apply_tab_button(&button, w, cx);
        }
    }

    pub(super) fn refresh_tab_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.picker else { return };
        if let Some(button) = self
            .tab_buttons(p)
            .into_iter()
            .find(|b| b.action == "refresh")
        {
            let _ = self.apply_tab_button(&button, w, cx);
        }
    }

    pub(crate) fn apply_tab_button(
        &mut self,
        button: &TabButton,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let p = self.picker.as_mut().ok_or("Picker closed")?;
        if !matches!(p.mode, Mode::OpenTabs(_))
            || p.input.read(cx).is_composing()
            || p.tab_input_pending(cx)
            || cx.has_active_drag()
            || p.pending
        {
            return Err("Finish tab search input first");
        }
        let previous = p.tab_hit().cloned();
        p.cancel_enter();
        if button.action == "revealFile" {
            let hit = previous.ok_or("Select a document tab")?;
            let mut picker = self.picker.take().ok_or("Picker closed")?;
            if !self.tab_still_open(&hit) || self.reveal_tab_file(&hit, w, cx).is_err() {
                picker.error = self
                    .appearance
                    .language
                    .text(
                        "Не удалось показать файл. Обновите список вкладок клавишей F5.",
                        "Cannot reveal file. Refresh tabs with F5.",
                    )
                    .into();
                self.picker = Some(picker);
                cx.notify();
                return Err("Cannot reveal file. Refresh the tab list");
            }
            return Ok(());
        }
        p.mode = Mode::OpenTabs(button.recent);
        p.input.update(cx, |field, cx| {
            if field.value().as_ref() != button.query {
                field.set_value(button.query.clone(), w, cx);
                let end = button.query.len();
                field.set_selected_range(end..end, cx);
            }
            field.focus(w, cx);
        });
        self.filter_picker(button.query.clone(), 0, cx);
        if let Some(old) = previous
            && let Some(p) = self.picker.as_mut()
        {
            p.restore_tab_highlight(&old);
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn tab_filter_buttons(&self, p: &Picker, cx: &Context<Self>) -> Div {
        let selected = self.selected();
        let accent = self.accent();
        let lang = self.appearance.language;
        let mut bar = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .text_xs()
            .max_h(px(92.))
            .id("tab-filters")
            .overflow_y_scroll();
        for (i, button) in self.tab_buttons(p).into_iter().enumerate() {
            let request = p.cancel.clone();
            let index = p.index;
            let hint = if button.active {
                format!(
                    "{} · {}",
                    lang.text("Снять фильтр", "Remove filter"),
                    button.label
                )
            } else {
                button.label.clone()
            };
            bar = bar.child(
                div()
                    .id(("tab-filter", i))
                    .tab_index(0)
                    .role(Role::Button)
                    .aria_label(hint.clone())
                    .focus_visible(|el| el.underline())
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .when(button.active, |d| d.bg(selected).text_color(accent))
                    .when(button.action != "filter", |d| d.text_color(accent))
                    .hover(move |d| d.bg(selected))
                    .max_w(px(280.))
                    .truncate()
                    .child(button.label.clone())
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                    })
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(p) = &s.picker
                            && Arc::ptr_eq(&request, &p.cancel)
                            && (button.action != "revealFile" || index == p.index)
                            && s.tab_buttons(p).get(i) == Some(&button)
                        {
                            let _ = s.apply_tab_button(&button, w, cx);
                        }
                    })),
            );
        }
        div().track_focus(&p.filter_focus).child(bar)
    }
}
