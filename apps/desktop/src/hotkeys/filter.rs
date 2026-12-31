use super::{Command, CommandView, Workspace, display_chord, match_score};
use vault::UiLanguage;

mod caption;
pub(crate) use caption::PalettePage;

const OPTIONS: [(&str, &str, &str); 6] = [
    ("is:pinned", "Закреплённые", "Pinned"),
    ("is:recent", "Недавние", "Recent"),
    ("has:key", "С клавишами", "With shortcut"),
    ("is:unbound", "Без клавиш", "No shortcut"),
    ("is:custom", "Изменённые", "Customized"),
    ("is:conflict", "Конфликты", "Conflicts"),
];

#[derive(Default, Clone)]
pub(crate) struct CommandQuery {
    flags: [bool; OPTIONS.len()],
    conflicts: std::collections::BTreeSet<String>,
    key: Option<String>,
    id: Option<String>,
    module: Option<String>,
    text: String,
}

type Score = (u8, usize, usize);

impl CommandQuery {
    pub(crate) fn parse(input: &str) -> Self {
        let mut result = Self::default();
        let mut input = input.trim_start();
        while !input.is_empty() {
            let (word, rest) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
            let lower = word.to_lowercase();
            if let Some(i) = OPTIONS.iter().position(|(key, ..)| *key == lower) {
                result.flags[i] = true;
            } else if let Some(key) = lower.strip_prefix("key:").filter(|s| !s.is_empty()) {
                result.key = Some(key.into());
            } else if let Some(module) = lower.strip_prefix("module:").filter(|s| !s.is_empty()) {
                result.module = Some(module.into());
            } else if let Some(id) = lower.strip_prefix("id:").filter(|s| !s.is_empty()) {
                result.id = Some(id.into());
            } else {
                break;
            }
            input = rest.trim_start();
        }
        result.text = input.to_owned();
        result
    }

    pub(super) fn resolve_conflicts(&mut self, p: &Workspace, layouts: &vault::Layouts) {
        if self.flags[5] {
            self.conflicts = super::conflicts(p, layouts)
                .into_iter()
                .map(str::to_owned)
                .collect();
        }
    }

    pub(super) fn accepts_module(
        &self,
        owner: impl FnOnce() -> Option<crate::command_modules::Owner>,
    ) -> bool {
        self.module.as_deref().is_none_or(|key| {
            owner().is_some_and(|module| module.setting().eq_ignore_ascii_case(key))
        })
    }

    pub(super) fn has_id(&self) -> bool {
        self.id.is_some()
    }

    pub(crate) fn normalized(&self) -> String {
        self.text.trim().to_lowercase().replace('ё', "е")
    }

    fn render(&self) -> String {
        let mut result = String::new();
        for ((key, ..), enabled) in OPTIONS.iter().zip(self.flags) {
            if enabled {
                result.push_str(key);
                result.push(' ');
            }
        }
        if let Some(module) = &self.module {
            result.push_str(&format!("module:{module} "));
        }
        if let Some(id) = &self.id {
            result.push_str(&format!("id:{id} "));
        }
        if let Some(key) = &self.key {
            result.push_str(&format!("key:{key} "));
        }
        result.push_str(&self.text);
        result
    }

    pub(crate) fn controls(&self, lang: UiLanguage) -> Vec<(&'static str, bool, String)> {
        let mut buttons = Vec::new();
        for (i, &(_, ru, en)) in OPTIONS.iter().enumerate() {
            let mut next = self.clone();
            next.flags[i] = !next.flags[i];
            if next.flags[i] && matches!(i, 2 | 3) {
                next.flags[5 - i] = false;
                if i == 3 {
                    next.key = None;
                    next.flags[5] = false;
                }
            }
            if next.flags[i] && i == 5 {
                next.flags[3] = false;
            }
            buttons.push((lang.text(ru, en), self.flags[i], next.render()));
        }
        if self.id.is_some() {
            let mut next = self.clone();
            next.id = None;
            buttons.push((lang.text("ID команды", "Command ID"), true, next.render()));
        }
        if self.key.is_some() {
            let mut next = self.clone();
            next.key = None;
            buttons.push((lang.text("Сочетание", "Shortcut"), true, next.render()));
        }
        if self.module.is_some() {
            let mut next = self.clone();
            next.module = None;
            buttons.push((lang.text("Модуль", "Module"), true, next.render()));
        }
        if self.flags.contains(&true)
            || self.id.is_some()
            || self.key.is_some()
            || self.module.is_some()
        {
            buttons.push((lang.text("Сбросить", "Reset"), false, self.text.clone()));
        }
        buttons.retain(|(_, _, next)| {
            !next.chars().any(char::is_control) && next.chars().count() <= 4096
        });
        buttons
    }

    pub(crate) fn button(&self, lang: UiLanguage, index: usize) -> Result<String, &'static str> {
        self.controls(lang)
            .into_iter()
            .nth(index)
            .map(|(_, _, next)| next)
            .ok_or("Unknown palette button")
    }

    pub(super) fn accepts(
        &self,
        p: &Workspace,
        id: Option<&str>,
        keys: &[impl AsRef<str>],
        custom: bool,
    ) -> bool {
        let [pinned, recent, bound, unbound, changed, conflict] = self.flags;
        (!pinned || p.pinned_commands.iter().any(|s| Some(s.as_str()) == id))
            && (!recent || p.recent_commands.iter().any(|s| Some(s.as_str()) == id))
            && (!bound || !keys.is_empty())
            && (!unbound || keys.is_empty())
            && (!changed || custom)
            && self.id.as_deref().is_none_or(|wanted| {
                Some(wanted) == id
                    || id.is_some_and(|id| super::import::matches_source(id, wanted, true))
            })
            && ((!conflict && self.key.is_none())
                || keys.iter().any(|k| {
                    let key = k.as_ref();
                    (!conflict || self.conflicts.contains(key))
                        && self.key.as_ref().is_none_or(|wanted| {
                            key.to_lowercase() == *wanted
                                || display_chord(key).to_lowercase() == *wanted
                        })
                }))
    }

    pub(crate) fn score(
        &self,
        c: Command,
        p: &Workspace,
        lang: UiLanguage,
        view: CommandView,
        query: &str,
        label: &str,
    ) -> Option<Score> {
        if !self.accepts(p, Some(c.id), &c.keys(p), p.hotkeys.contains_key(c.id)) {
            return None;
        }
        if query.is_empty() || query == c.id || super::import::matches_source(c.id, query, true) {
            return Some((0, 0, 0));
        }
        let alternate = c.view_title(lang.other(), view);
        let generic = (c.view_title(lang, view) != c.title_in(lang)
            || alternate != c.title_in(lang.other()))
        .then(|| [c.title_in(lang), c.title_in(lang.other())]);
        let canonical = cfg!(target_os = "macos")
            .then(|| format!("{}   {}", c.title_in(lang), c.keys(p).join(" · ")));
        match_score(label, query)
            .into_iter()
            .chain(match_score(alternate, query))
            .chain(
                generic
                    .into_iter()
                    .flatten()
                    .filter_map(|s| match_score(s, query)),
            )
            .chain(canonical.as_deref().and_then(|s| match_score(s, query)))
            .chain(super::import::matches_source(c.id, query, false).then_some((2, c.id.len(), 0)))
            .chain(
                c.id.find(query)
                    .map(|pos| (if pos == 0 { 1 } else { 2 }, c.id.len(), pos)),
            )
            .min()
    }
}

pub(crate) fn command_priority(p: &Workspace, key: &str, fallback: u8) -> (u8, usize) {
    if let Some(i) = p.pinned_commands.iter().position(|id| id == key) {
        (0, i)
    } else if let Some(i) = p.recent_commands.iter().position(|id| id == key) {
        (1, i)
    } else {
        (fallback, 0)
    }
}

pub(crate) fn filter_bar(
    desk: &super::Desk,
    input: &str,
    focus: &gpui::FocusHandle,
    apply: impl Fn(String, &mut gpui::Window, &mut gpui::App) + Clone + 'static,
) -> gpui::Div {
    use gpui::{MouseButton, Role, div, prelude::*};
    let lang = desk.appearance.language;
    let selected = desk.selected();
    let accent = desk.accent();
    let mut bar = div()
        .track_focus(focus)
        .flex()
        .flex_wrap()
        .gap_1()
        .text_xs();
    let buttons = CommandQuery::parse(input).controls(lang);
    for (i, (name, active, next)) in buttons.into_iter().enumerate() {
        let apply = apply.clone();
        let hint = if active {
            format!("{} · {name}", lang.text("Снять фильтр", "Remove filter"))
        } else {
            name.into()
        };
        bar = bar.child(
            div()
                .id(("command-filter", i))
                .role(Role::Button)
                .aria_label(hint)
                .tab_index(0)
                .focus_visible(move |d| d.border_color(accent).bg(selected))
                .rounded_sm()
                .px_2()
                .py_1()
                .cursor_pointer()
                .border_1()
                .border_color(if active { accent } else { desk.chrome_line() })
                .when(active, |d| d.bg(selected).text_color(accent))
                .hover(move |d| d.bg(selected))
                .child(name)
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .on_click(move |_, w, cx| apply(next.clone(), w, cx)),
        );
    }
    bar
}

/// Keep the action name readable when a command has multiple shortcuts.
/// Named workspaces and extension titles may contain runs of spaces.
pub(crate) fn command_parts(
    desk: &super::Desk,
    cmd: &crate::Cmd,
    label: &str,
    show_control: bool,
    input: &str,
    view: CommandView,
    conflicts: &std::collections::BTreeSet<&str>,
) -> (gpui::AnyElement, gpui::AnyElement, String) {
    use gpui::{div, prelude::*, px};
    let caption = caption::Caption::new(desk, cmd, label, input, view, conflicts);
    let lang = desk.appearance.language;
    let mut hint = super::palette_hint(cmd, label, lang);
    let duplicate = caption
        .keys
        .iter()
        .filter(|k| k.conflict)
        .map(|k| k.display.as_str())
        .collect::<Vec<_>>();
    if !duplicate.is_empty() {
        hint.push_str(lang.text("\nНесколько назначений · ", "\nMultiple assignments · "));
        hint.push_str(&duplicate.join(" · "));
    }
    let (title, details) = crate::picker::QuickLabel::paint_fields(
        caption.title,
        &caption.alternate,
        &caption.title_marks,
        &caption.alternate_marks,
        desk.appearance.light,
    );
    let name = div()
        .flex()
        .items_center()
        .gap_2()
        .min_w_0()
        .when(
            caption.pinned && (!show_control || desk.command_pin_state(cmd).is_none()),
            |d| d.child(desk.glyph(crate::Icon::PinView, 14.)),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .child(div().truncate().child(title))
                .when(!caption.alternate.is_empty(), |d| {
                    d.child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(desk.muted_text())
                            .child(details),
                    )
                }),
        );
    let mut shortcuts = div()
        .flex()
        .gap_1()
        .items_center()
        .text_xs()
        .text_color(desk.muted_text());
    for key in caption.keys {
        shortcuts = shortcuts.child(
            div()
                .flex_none()
                .px_1()
                .py(px(1.))
                .rounded_sm()
                .border_1()
                .border_color(desk.chrome_line())
                .bg(desk.panel())
                .whitespace_nowrap()
                .when(key.matched, |d| {
                    d.bg(desk.selected()).text_color(desk.accent())
                })
                .when(key.conflict, |d| d.border_color(gpui::rgb(0xdf647b)))
                .child(if key.conflict {
                    format!("! {}", key.display)
                } else {
                    key.display
                }),
        );
    }
    (name.into_any_element(), shortcuts.into_any_element(), hint)
}

impl super::Desk {
    pub(crate) fn palette_hotkey_button(&self, i: usize) -> gpui::Stateful<gpui::Div> {
        use gpui::{MouseButton, Role, div, prelude::*, px, rgba};
        let title = self
            .appearance
            .language
            .text("Настроить сочетание клавиш", "Customize hotkey");
        div()
            .id(("hotkey-palette-row", i))
            .role(Role::Button)
            .aria_label(title)
            .size(px(22.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .opacity(0.55)
            .hover(|d| d.opacity(1.).bg(rgba(0x98989a44)))
            .child(self.glyph(crate::Icon::Settings, 14.))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(title).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, w, cx| {
                w.prevent_default();
                cx.stop_propagation()
            })
    }

    pub(crate) fn palette_pin_button(&self, i: usize, pinned: bool) -> gpui::Stateful<gpui::Div> {
        use gpui::{MouseButton, Role, div, prelude::*, px, rgba};
        let lang = self.appearance.language;
        let title = if pinned {
            lang.text("Открепить команду", "Unpin command")
        } else {
            lang.text("Закрепить команду", "Pin command")
        };
        div()
            .id(("pin-palette-row", i))
            .role(Role::Button)
            .aria_label(title)
            .size(px(22.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .opacity(if pinned { 1. } else { 0.45 })
            .when(pinned, |d| d.text_color(self.accent()))
            .hover(|d| d.opacity(1.).bg(rgba(0x98989a44)))
            .child(self.glyph(crate::Icon::PinView, 14.))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(title).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, w, cx| {
                w.prevent_default();
                cx.stop_propagation()
            })
    }
}
