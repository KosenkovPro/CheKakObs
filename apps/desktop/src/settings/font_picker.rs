use super::*;
use crate::fonts::{self, Family};

pub(super) const PAGE: usize = 8;

#[derive(Clone, PartialEq)]
pub(crate) struct Order {
    slot: Family,
    names: Vec<String>,
    mono: bool,
    edit: Edit,
}

#[derive(Clone, PartialEq)]
enum Edit {
    Append(String),
    Up(usize),
    Down(usize),
    Remove(usize),
}

impl Order {
    fn names(slot: Family, a: &vault::Appearance) -> Vec<String> {
        if !slot.order(a).is_empty() {
            return slot.order(a).to_vec();
        }
        let current = slot.current(a);
        if current.is_empty() {
            Vec::new()
        } else {
            vec![current.to_owned()]
        }
    }

    fn new(slot: Family, a: &vault::Appearance, edit: Edit) -> Self {
        Self {
            slot,
            names: Self::names(slot, a),
            mono: a.mono,
            edit,
        }
    }

    fn updated(&self) -> Option<Vec<String>> {
        let mut next = self.names.clone();
        match &self.edit {
            Edit::Append(name) => {
                let font = fonts::resolve(name)?;
                if font.is_empty() || next.iter().any(|n| n.to_lowercase() == font.to_lowercase()) {
                    return None;
                }
                next.push(font.to_owned());
            }
            Edit::Up(i) if *i > 0 && *i < next.len() => next.swap(*i, *i - 1),
            Edit::Down(i) if *i < next.len().saturating_sub(1) => next.swap(*i, *i + 1),
            Edit::Remove(i) if *i < next.len() => {
                next.remove(*i);
            }
            _ => return None,
        }
        (next != self.names && vault::Appearance::valid_font_order(&next)).then_some(next)
    }

    pub(super) fn apply(&self, a: &mut vault::Appearance) -> vault::Result<()> {
        if self.names != Self::names(self.slot, a) || self.mono != a.mono {
            return Err(a
                .language
                .text("Список шрифтов изменился.", "Font list changed.")
                .into());
        }
        let names = self.updated().ok_or("Invalid font order")?;
        // Imported names from another OS may all be unavailable. Keep them
        // intact and let the existing system fallback handle this machine.
        let current = names
            .iter()
            .find_map(|n| fonts::resolve(n))
            .or_else(|| names.first().map(String::as_str))
            .unwrap_or("");
        self.slot
            .import(a, current, if names.len() > 1 { &names } else { &[] });
        Ok(())
    }
}

impl Preferences {
    fn edit_order(&mut self, order: Order, cx: &mut Context<Self>) {
        if self.font_slot != Some(order.slot)
            || self.font_query.read(cx).is_composing()
            || !self
                .desk
                .upgrade()
                .is_some_and(|d| Arc::ptr_eq(&self.vault_session, &d.read(cx).vault_session))
        {
            return;
        }
        self.apply(Setting::FontOrder(Box::new(order)), cx);
    }

    fn order_panel(
        &self,
        slot: Family,
        a: &vault::Appearance,
        muted: Rgba,
        cx: &Context<Self>,
    ) -> Div {
        let l = self.language;
        let mut panel = div().flex().flex_col().gap_1().flex_none();
        let names = Order::names(slot, a);
        if !names.is_empty() {
            panel = panel.child(div().text_xs().text_color(muted).child(l.text(
                "Первый доступный шрифт основной, остальные дополняют недостающие символы",
                "The first available font is primary. The others supply missing characters.",
            )));
        }
        for (i, name) in names.iter().enumerate() {
            let missing = fonts::resolve(name).is_none();
            let mut row = div().flex().items_center().gap_1().child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(missing, |d| d.text_color(muted))
                    .child(format!(
                        "{}. {}{}",
                        i + 1,
                        if missing {
                            l.text("Недоступен · ", "Unavailable · ")
                        } else {
                            ""
                        },
                        name
                    )),
            );
            for (key, icon, title, edit) in [
                ("font-up", "↑", l.text("Выше", "Move up"), Edit::Up(i)),
                ("font-down", "↓", l.text("Ниже", "Move down"), Edit::Down(i)),
                (
                    "font-remove",
                    "×",
                    l.text("Удалить из списка", "Remove from list"),
                    Edit::Remove(i),
                ),
            ] {
                let order = Order::new(slot, a, edit);
                if order.updated().is_none() {
                    continue;
                }
                row = row.child(
                    div()
                        .id((key, i))
                        .role(Role::Button)
                        .aria_label(format!("{title} · {name}"))
                        .tab_index(0)
                        .cursor_pointer()
                        .focus_visible(|d| d.underline())
                        .px_2()
                        .child(icon)
                        .on_click(cx.listener(move |s, _, _, cx| s.edit_order(order.clone(), cx))),
                );
            }
            panel = panel.child(row);
        }
        panel
    }
}

pub(super) struct Matches {
    pub(super) names: Vec<&'static str>,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) cursor: usize,
}

impl Matches {
    pub(super) fn visible(&self) -> &[&'static str] {
        &self.names[self.start..self.end]
    }
}
impl Preferences {
    pub(super) fn font_matches(&self, cx: &App) -> Matches {
        let names = fonts::matching(&self.font_query.read(cx).value());
        let cursor = self.font_cursor.min(names.len().saturating_sub(1));
        let start = cursor / PAGE * PAGE;
        let end = (start + PAGE).min(names.len());
        Matches {
            names,
            start,
            end,
            cursor,
        }
    }

    pub(super) fn open_fonts(&mut self, slot: Family, w: &mut Window, cx: &mut Context<Self>) {
        self.select_page(1, w, cx);
        self.font_slot = Some(slot);
        self.search_fonts("", w, cx);
    }

    pub(super) fn search_fonts(&mut self, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.font_cursor = 0;
        self.navigation.page = None;
        self.body_scroll.set_offset(Point::default());
        self.font_query.update(cx, |q, cx| {
            q.set_value(text.to_owned(), w, cx);
            q.focus(w, cx);
        });
        cx.notify();
    }

    pub(super) fn leave_fonts(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.font_slot = None;
        self.navigation.page = None;
        self.page_focus.focus(w, cx);
        self.body_scroll.set_offset(Point::default());
        cx.notify();
    }

    fn sample_start(&self) -> usize {
        // Page title, vault name, optional error and picker header.
        3 + usize::from(!self.error.is_empty() && self.capture.is_none())
    }

    pub(super) fn reveal_font_focus(&self, w: &Window, cx: &App) -> bool {
        if self.font_slot.is_none() {
            return false;
        }
        if self.font_query.read(cx).focus_handle(cx).is_focused(w) {
            self.body_scroll.set_offset(Point::default());
        } else if let Some(i) = self
            .font_focus
            .iter()
            .position(|f| f.contains_focused(w, cx))
        {
            self.body_scroll.scroll_to_item(self.sample_start() + i);
        } else {
            return false;
        }
        true
    }

    pub(super) fn highlight_font(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.font_cursor = index;
        self.navigation.page = None;
        self.font_query.update(cx, |q, cx| q.focus(w, cx));
        let view = cx.weak_entity();
        w.on_next_frame(move |w, cx| {
            let _ = view.update(cx, |s, cx| {
                if s.font_slot.is_some()
                    && s.font_cursor == index
                    && s.font_query.read(cx).focus_handle(cx).is_focused(w)
                {
                    s.body_scroll
                        .scroll_to_item(s.sample_start() + index % PAGE);
                    cx.notify();
                }
            });
        });
        cx.notify();
    }

    pub(super) fn font_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(slot) = self.font_slot else {
            return false;
        };
        let key = &e.keystroke;
        if self.font_query.read(cx).is_composing() || self.query.read(cx).is_composing() {
            // Let the input method handle Escape without closing the picker.
            return true;
        }
        if key.key == "enter"
            && key.modifiers.shift
            && !key.modifiers.control
            && !key.modifiers.platform
            && !key.modifiers.alt
            && self.font_query.read(cx).focus_handle(cx).is_focused(w)
        {
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held {
                let m = self.font_matches(cx);
                if let Some(name) = m.names.get(m.cursor)
                    && let Some(desk) = self.desk.upgrade()
                {
                    let order = Order::new(
                        slot,
                        &desk.read(cx).appearance,
                        Edit::Append((*name).into()),
                    );
                    if order.updated().is_some() {
                        self.edit_order(order, cx);
                    }
                }
            }
            return true;
        }
        if key.modifiers.modified() {
            return false;
        }
        if key.key == "escape" {
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held {
                self.leave_fonts(w, cx)
            }
            return true;
        }
        if !self.font_query.read(cx).focus_handle(cx).is_focused(w)
            || !matches!(
                key.key.as_str(),
                "up" | "down" | "pageup" | "pagedown" | "enter"
            )
        {
            return false;
        }
        cx.stop_propagation();
        w.prevent_default();
        let m = self.font_matches(cx);
        if m.names.is_empty() {
            return true;
        }
        let last = m.names.len() - 1;
        let next = match key.key.as_str() {
            "up" => m.cursor.saturating_sub(1),
            "down" => (m.cursor + 1).min(last),
            "pageup" => m.cursor.saturating_sub(PAGE),
            "pagedown" => (m.cursor + PAGE).min(last),
            _ => {
                if !e.is_held {
                    self.choose_family(slot, m.names[m.cursor], w, cx)
                }
                return true;
            }
        };
        self.highlight_font(next, w, cx);
        true
    }

    pub(super) fn font_panel(
        &self,
        a: &vault::Appearance,
        bg: Rgba,
        muted: Rgba,
        cx: &Context<Self>,
    ) -> Div {
        let l = self.language;
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .py_2()
            .border_b_1()
            .border_color(bg);
        let button = |id: &'static str, title: String| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(title.clone())
                .focus_visible(|el| el.underline())
                .tab_index(0)
                .cursor_pointer()
                .rounded_md()
                .bg(bg)
                .px_2()
                .py_1()
                .child(title)
        };
        let Some(slot) = self.font_slot else {
            for f in Family::ALL {
                let name = f.current(a);
                let label = if name.is_empty() {
                    if let Some(face) = f.theme_faces(&a.theme_colors, a.light).next() {
                        format!("{} · {face}", l.text("Тема", "Theme"))
                    } else {
                        l.text("Системный", "System default").to_owned()
                    }
                } else if fonts::resolve(name).is_none() {
                    format!("{} · {}", name, l.text("Недоступен", "Unavailable"))
                } else {
                    name.to_owned()
                };
                let label = if f.order(a).is_empty() {
                    label
                } else {
                    format!(
                        "{label} · {} {}",
                        l.text("В списке", "In order"),
                        f.order(a).len()
                    )
                };
                panel = panel.child(
                    button(f.key(), format!("{} · {label}", f.label(l))).on_click(cx.listener(
                        move |s, _, w, cx| {
                            s.open_fonts(f, w, cx);
                        },
                    )),
                );
            }
            return panel;
        };
        let matches = self.font_matches(cx);
        let (start, end, total) = (matches.start, matches.end, matches.names.len());
        panel = panel
            .child(format!(
                "{} · {}",
                slot.label(l),
                if slot.current(a).is_empty() {
                    l.text("Системный", "System default")
                } else {
                    slot.current(a)
                }
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .when(!slot.order(a).is_empty(), |d| {
                        d.child(l.text(
                            "Выбор одного шрифта или сброс заменит весь список. ",
                            "Choosing a single font or resetting replaces the entire list. ",
                        ))
                    })
                    .child(if slot == Family::Text && a.mono {
                        l.text(
                            "Выбор отключит моноширинный режим заметок во всех хранилищах.",
                            "Choosing a font turns off monospace notes across all vaults.",
                        )
                    } else {
                        l.text(
                            "Выбор применяется ко всем хранилищам.",
                            "Selection applies to all vaults.",
                        )
                    }),
            )
            .child(
                div()
                    .id(slot.key())
                    .max_h(px(144.))
                    .flex_none()
                    .overflow_y_scroll()
                    .child(self.order_panel(slot, a, muted, cx)),
            )
            .child(Input::new(&self.font_query));
        let mut controls = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .child(
                button("font-back", l.text("Назад", "Back").into())
                    .on_click(cx.listener(|s, _, w, cx| s.leave_fonts(w, cx))),
            )
            .child(
                button("font-default", l.text("По умолчанию", "Default").into())
                    .on_click(cx.listener(move |s, _, w, cx| s.choose_family(slot, "", w, cx))),
            );
        if let Some(name) = matches.names.get(matches.cursor) {
            let order = Order::new(slot, a, Edit::Append((*name).into()));
            if order.updated().is_some() {
                controls = controls.child(
                    button(
                        "font-append",
                        format!("{} · {name}", l.text("Добавить", "Append")),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| s.edit_order(order.clone(), cx))),
                );
            }
        }
        for (id, label, offset) in [
            (
                "font-prev",
                l.text("Ранее", "Previous"),
                start.checked_sub(PAGE),
            ),
            (
                "font-next",
                l.text("Далее", "Next"),
                (end < total).then_some(end),
            ),
        ] {
            if let Some(offset) = offset {
                controls = controls.child(
                    button(id, label.into())
                        .on_click(cx.listener(move |s, _, w, cx| s.highlight_font(offset, w, cx))),
                );
            }
        }
        panel
            .child(controls)
            .child(div().text_xs().text_color(muted).child(if total == 0 {
                l.text("Шрифт не найден", "No matching fonts").to_owned()
            } else {
                format!(
                    "{}–{end} / {total}  ·  {}",
                    start + 1,
                    crate::hotkeys::display_chord(l.text(
                        "↑ ↓ Выбор · Enter Применить · Shift+Enter Добавить · Esc Назад",
                        "↑ ↓ Select · Enter Apply · Shift+Enter Append · Esc Back"
                    ))
                )
            }))
    }

    pub(super) fn font_samples(
        &self,
        slot: Family,
        a: &vault::Appearance,
        bg: Rgba,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let matches = self.font_matches(cx);
        let mut rows = Vec::new();
        for (i, &name) in matches.visible().iter().enumerate() {
            let active = matches.start + i == matches.cursor;
            let current = slot.current(a) == name;
            rows.push(
                div()
                    .track_focus(&self.font_focus[i])
                    .id(SharedString::from(format!("font-family-{name}")))
                    .role(Role::Button)
                    .aria_label(name)
                    .tab_index(0)
                    .cursor_pointer()
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .hover(move |el| el.bg(bg))
                    .focus_visible(move |el| el.bg(bg))
                    .when(active, |el| el.bg(bg))
                    .child(div().truncate().child(if current {
                        format!("✓ {name}")
                    } else {
                        name.to_owned()
                    }))
                    .child(
                        div()
                            .font_family(name)
                            .truncate()
                            .child("Аа Бб · Aa Bb 0123 { }"),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| s.choose_family(slot, name, w, cx)))
                    .into_any_element(),
            );
        }
        rows
    }

    fn choose_family(&mut self, slot: Family, name: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.font_slot != Some(slot) || self.font_query.read(cx).is_composing() {
            return;
        }
        if !self
            .desk
            .upgrade()
            .is_some_and(|desk| Arc::ptr_eq(&self.vault_session, &desk.read(cx).vault_session))
        {
            return;
        }
        self.apply(Setting::Family(slot, name.into()), cx);
        if self.error.is_empty() {
            self.leave_fonts(w, cx);
        }
        cx.notify();
    }
}

use crate::mcp_session::check_parameters;
use serde_json::{Value, json};

pub(super) type Choice = (Entity<Preferences>, Setting);

impl Desk {
    pub(crate) fn can_change_font(&self, cx: &App) -> bool {
        self.picker.is_none()
            && self.review.is_none()
            && self.move_progress.is_none()
            && !self.recovery_in_progress()
            && !self
                .tabs
                .iter()
                .chain(self.linked_sources.values())
                .any(|t| t.e.read(cx).is_composing())
            && !self
                .split
                .iter()
                .chain(self.grid.branches.iter().map(|(_, pane)| pane))
                .any(|p| p.mirror.read(cx).is_composing())
            && !self.window_rows.values().any(|row| {
                row.links.values().any(|link| {
                    link.editor()
                        .is_some_and(|editor| editor.read(cx).is_composing())
                })
            })
    }
}

impl Preferences {
    pub(super) fn font_state(
        &self,
        desk: &Desk,
        w: &Window,
        cx: &App,
        ready: bool,
        actions: &mut Vec<&'static str>,
    ) -> Value {
        let Some(slot) = self.font_slot else {
            return Value::Null;
        };
        let m = self.font_matches(cx);
        let can_apply = desk.can_change_font(cx) && !self.font_query.read(cx).is_composing();
        let priority = Order::names(slot, &desk.appearance);
        let appendable: Vec<_> = m
            .visible()
            .iter()
            .copied()
            .filter(|name| {
                Order::new(slot, &desk.appearance, Edit::Append((*name).to_owned()))
                    .updated()
                    .is_some()
            })
            .collect();
        if ready {
            actions.extend(["searchFont", "backFonts"]);
            if m.start > 0 {
                actions.push("previousFonts")
            }
            if m.end < m.names.len() {
                actions.push("nextFonts")
            }
            if !m.visible().is_empty() {
                actions.push("highlightFont")
            }
            if can_apply {
                actions.push("resetFont");
                if !appendable.is_empty() {
                    actions.push("appendFont");
                }
                if !priority.is_empty() {
                    actions.push("removeFont");
                }
                if priority.windows(2).any(|p| p[0] != p[1]) {
                    actions.extend(["raiseFont", "lowerFont"]);
                }
                if !m.visible().is_empty() {
                    actions.push("applyFont")
                }
            }
        }
        let current = slot.current(&desk.appearance);
        let focused = self
            .font_focus
            .iter()
            .position(|f| f.contains_focused(w, cx))
            .and_then(|i| m.visible().get(i));
        json!({"slot":slot.key(),"query":self.font_query.read(cx).value().to_string(),
            "offset":m.start,"total":m.names.len(),"items":m.visible(),
            "highlighted":m.names.get(m.cursor),"focused":focused,
            "fontOrder":slot.order(&desk.appearance),"priority":priority,"appendable":appendable,
            "fallbacks":slot.fallbacks().fallback_list(),
            "current":(!current.is_empty()).then_some(current),"available":fonts::resolve(current).is_some(),
            "disablesMonospace":slot==Family::Text && desk.appearance.mono})
    }

    pub(super) fn font_action(
        &mut self,
        op: &str,
        a: &Value,
        desk: &Desk,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<Choice>, &'static str> {
        if op == "openFont" {
            check_parameters(a, &["slot"])?;
            let slot = Family::ALL
                .into_iter()
                .find(|f| a["slot"] == f.key())
                .ok_or("Expected font slot")?;
            self.open_fonts(slot, w, cx);
            return Ok(None);
        }
        let slot = self.font_slot.ok_or("Open a font picker first")?;
        let m = self.font_matches(cx);
        match op {
            "searchFont" => {
                check_parameters(a, &["query"])?;
                let q = a["query"]
                    .as_str()
                    .filter(|s| s.chars().count() <= 4096 && !s.chars().any(char::is_control))
                    .ok_or("Expected a single-line query")?;
                self.search_fonts(q, w, cx);
            }
            "raiseFont" | "lowerFont" | "removeFont" | "appendFont" => {
                let edit = if op == "appendFont" {
                    check_parameters(a, &["font"])?;
                    let font = m
                        .visible()
                        .iter()
                        .find(|name| a["font"] == **name)
                        .ok_or("Expected visible font")?;
                    Edit::Append((*font).to_owned())
                } else {
                    check_parameters(a, &["row"])?;
                    let i = a["row"]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or("Expected priority row")?;
                    match op {
                        "raiseFont" => Edit::Up(i),
                        "lowerFont" => Edit::Down(i),
                        _ => Edit::Remove(i),
                    }
                };
                let order = Order::new(slot, &desk.appearance, edit);
                order.updated().ok_or("Unavailable font list change")?;
                return Ok(Some((cx.entity(), Setting::FontOrder(Box::new(order)))));
            }
            "highlightFont" | "applyFont" => {
                check_parameters(a, &["font"])?;
                let index = m
                    .visible()
                    .iter()
                    .position(|name| a["font"] == *name)
                    .ok_or("Expected exact name from visible font items")?;
                if op == "applyFont" {
                    return Ok(Some((
                        cx.entity(),
                        Setting::Family(slot, m.visible()[index].into()),
                    )));
                }
                self.highlight_font(m.start + index, w, cx);
            }
            "resetFont" => {
                check_parameters(a, &[])?;
                return Ok(Some((cx.entity(), Setting::Family(slot, String::new()))));
            }
            "nextFonts" if m.end < m.names.len() => {
                check_parameters(a, &[])?;
                self.highlight_font(m.end, w, cx);
            }
            "previousFonts" if m.start >= PAGE => {
                check_parameters(a, &[])?;
                self.highlight_font(m.start - PAGE, w, cx);
            }
            "backFonts" => {
                check_parameters(a, &[])?;
                self.leave_fonts(w, cx);
            }
            _ => return Err("Unavailable font action"),
        }
        Ok(None)
    }
}
