use super::*;
use gpui_component::input::Rope;

pub(super) struct Target {
    pub anchor: Point<Pixels>,
    editor: EntityId,
    source: Rope,
    revision: String,
    path: String,
    at: usize,
}

pub(super) fn stale_message(lang: vault::UiLanguage) -> String {
    lang.text(
        "Текст или позиция изменились. Скопируйте запрос и нажмите Esc",
        "Text or cursor changed. Copy your query and press Esc",
    )
    .into()
}

pub(super) fn slash_key(k: &Keystroke) -> bool {
    let m = k.modifiers;
    !m.control
        && !m.alt
        && !m.platform
        && match k.key_char.as_deref() {
            Some(s) => s == "/",
            None => !m.shift && k.key == "/",
        }
}

pub(super) fn literal_suffix(
    args: &serde_json::Value,
    no_matches: bool,
) -> Result<&'static str, &'static str> {
    match args["suffix"].as_str() {
        Some("space") => Ok(" "),
        Some("slash") => Ok("/"),
        Some("newline") if no_matches => Ok("\n"),
        _ => Err("Choose space or slash, or newline when there are no matches"),
    }
}

pub(super) enum Special {
    Dismiss,
    Literal(&'static str),
}
pub(super) fn special(k: &Keystroke, empty: bool, no_matches: bool) -> Option<Special> {
    if k.modifiers.control || k.modifiers.platform || k.modifiers.alt {
        return None;
    }
    match k.key.as_str() {
        "backspace" if empty => Some(Special::Dismiss),
        "space" | " " => Some(Special::Literal(" ")),
        "enter" if no_matches => Some(Special::Literal("\n")),
        _ if slash_key(k) => Some(Special::Literal("/")),
        _ => None,
    }
}

impl Target {
    pub(super) fn capture(t: &Tab, w: &Window, cx: &App) -> Option<Self> {
        let editor = t.e.read(cx);
        if t.opening
            || !editor.is_editable()
            || !editor.focus_handle(cx).is_focused(w)
            || editor.is_composing()
            || t.conflict.is_some()
            || editor.selections().len() != 1
        {
            return None;
        }
        let r = editor.selected_range();
        if !r.is_empty() || !vault::slash_position(&editor.value(), r.start) {
            return None;
        }
        let anchor = editor.range_to_bounds(&r).map_or_else(
            || {
                point(
                    w.viewport_size().width * 0.4,
                    w.viewport_size().height * 0.4,
                )
            },
            |b| b.bottom_left(),
        );
        Some(Self {
            editor: t.e.entity_id(),
            at: r.start,
            source: editor.text().clone(),
            revision: t.n.rev.clone(),
            anchor,
            path: t.n.path.clone(),
        })
    }
    pub(super) fn valid(&self, d: &Desk, t: &Tab, cx: &App) -> bool {
        let e = t.e.read(cx);
        d.workspace.slash
            && d.move_progress.is_none()
            && !t.opening
            && e.is_editable()
            && t.n.path == self.path
            && (t.n.rev == self.revision || t.local_saves.connects(&self.revision, &t.n.rev))
            && t.e.entity_id() == self.editor
            && t.conflict.is_none()
            && !e.is_composing()
            && e.selections().len() == 1
            && e.selected_range() == (self.at..self.at)
            && ropey::extra::esoterica::ropes_are_instances(e.text(), &self.source)
            && !d.v.changed(&t.n.path, &t.n.rev)
    }
}

impl Desk {
    pub(super) fn slash_popup(
        &self,
        target: &Target,
        input: &Entity<InputState>,
        error: &str,
        list: Stateful<Div>,
        backdrop: Div,
        no_matches: bool,
    ) -> Div {
        let lang = self.appearance.language;
        let enter = if no_matches {
            lang.text("Вставить с переносом строки", "Insert with newline")
        } else {
            lang.text("Выполнить", "Run")
        };
        let selected = self.selected();
        let accent = self.accent();
        let popup = div()
            .id("slash-picker")
            .occlude()
            .flex()
            .flex_col()
            .gap_1()
            .w(px(388.))
            .max_h(px(320.))
            .bg(self.panel())
            .border_1()
            .border_color(selected)
            .shadow_lg()
            .rounded_lg()
            .p_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_1()
                    .child(div().text_lg().text_color(accent).child("/"))
                    .child(div().min_w_0().flex_1().child(Input::new(input))),
            )
            .when(!error.is_empty(), |d| {
                d.child(div().text_color(rgb(0xdf647b)).child(error.to_owned()))
            })
            .child(list)
            .child(
                div()
                    .text_xs()
                    .text_color(accent)
                    .p_1()
                    .child(format!(
                        "Enter  {enter}    Esc  {}",
                        lang.text("Отмена", "Cancel")
                    ))
                    .child(div().child(
                        lang.text("Пробел или /  Вставить текст", "Space or /  Insert text"),
                    ))
                    .when(!no_matches, |d| {
                        d.child(div().child(format!(
                            "{}  {}",
                            hotkeys::display_chord("Ctrl+Enter"),
                            lang.text("Закрепить / открепить", "Pin / unpin")
                        )))
                    }),
            );
        div().absolute().inset_0().child(backdrop).child(
            anchored()
                .position(target.anchor + point(px(0.), px(3.)))
                .snap_to_window_with_margin(px(6.))
                .child(popup),
        )
    }

    pub(super) fn start_slash(
        &mut self,
        ev: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.workspace.slash
            || !slash_key(&ev.keystroke)
            || ev.is_held
            || self.preview()
            || self.graph.is_some()
            || self.special_view()
        {
            return false;
        }
        let Some(t) = self.tabs.get(self.active) else {
            return false;
        };
        let Some(target) = Target::capture(t, w, cx) else {
            return false;
        };
        self.dismiss_hover(cx);
        self.start_picker(picker::Mode::Slash(target), w, cx);
        cx.stop_propagation();
        w.prevent_default();
        true
    }

    pub(super) fn slash_valid(&self, target: &Target, cx: &App) -> bool {
        if !self.workspace.slash || self.preview() || self.graph.is_some() || self.special_view() {
            return false;
        }
        let Some(t) = self.tabs.get(self.active) else {
            return false;
        };
        target.valid(self, t, cx)
    }
    pub(super) fn slash_literal(&mut self, suffix: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.picker else { return };
        let picker::Mode::Slash(target) = &p.mode else {
            return;
        };
        if !self.slash_valid(target, cx) {
            self.picker.as_mut().unwrap().error = stale_message(self.appearance.language);
            cx.notify();
            return;
        }
        let query = p.input.read(cx).value();
        let text = format!("/{query}{suffix}");
        self.dismiss_picker(w, cx);
        let editor = self.tabs[self.active].e.clone();
        editor.update(cx, |e, cx| {
            e.focus(w, cx);
            e.replace(&text, w, cx)
        });
        self.preview_draft(&editor, cx);
        self.checkpoint(cx);
    }
    pub(super) fn slash_special_key(
        &mut self,
        ev: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = &self.picker else { return false };
        if !matches!(p.mode, picker::Mode::Slash(_)) || p.input.read(cx).is_composing() {
            return false;
        }
        match special(
            &ev.keystroke,
            p.input.read(cx).value().is_empty(),
            p.rows.is_empty(),
        ) {
            Some(Special::Dismiss) => self.dismiss_picker(w, cx),
            Some(Special::Literal(suffix)) => self.slash_literal(suffix, w, cx),
            None => return false,
        }
        cx.stop_propagation();
        w.prevent_default();
        true
    }
}
#[cfg(test)]
mod tests {
    use super::{Keystroke, slash_key};
    #[test]
    fn use_typed_character_across_keyboard_layouts() {
        let mut key = Keystroke::parse("/").unwrap();
        assert!(slash_key(&key));
        key.key_char = Some(".".into());
        assert!(!slash_key(&key));
        key.key = ".".into();
        key.key_char = Some("/".into());
        key.modifiers.shift = true;
        assert!(slash_key(&key));
        key.modifiers.control = true;
        assert!(!slash_key(&key));
    }
}
