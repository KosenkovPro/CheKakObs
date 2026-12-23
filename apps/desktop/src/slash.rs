use super::*;
use gpui_component::input::Rope;

pub(super) struct Target {
    pub anchor: Point<Pixels>,
    editor: EntityId,
    source: Rope,
    at: usize,
}

fn slash_key(k: &Keystroke) -> bool {
    let m = k.modifiers;
    !m.control
        && !m.alt
        && !m.platform
        && match k.key_char.as_deref() {
            Some(s) => s == "/",
            None => !m.shift && k.key == "/",
        }
}

impl Desk {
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
        let editor = t.e.read(cx);
        if !editor.focus_handle(cx).is_focused(w)
            || editor.is_composing()
            || t.conflict.is_some()
            || editor.selections().len() != 1
        {
            return false;
        }
        let r = editor.selected_range();
        if !r.is_empty() || !vault::slash_position(&editor.value(), r.start) {
            return false;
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
        let target = Target {
            editor: t.e.entity_id(),
            at: r.start,
            source: editor.text().clone(),
            anchor,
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
        let e = t.e.read(cx);
        t.e.entity_id() == target.editor
            && t.conflict.is_none()
            && !e.is_composing()
            && e.selections().len() == 1
            && e.selected_range() == (target.at..target.at)
            && ropey::extra::esoterica::ropes_are_instances(e.text(), &target.source)
            && !self.v.changed(&t.n.path, &t.n.rev)
    }
    pub(super) fn slash_literal(&mut self, suffix: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.picker else { return };
        let picker::Mode::Slash(target) = &p.mode else {
            return;
        };
        if !self.slash_valid(target, cx) {
            self.picker.as_mut().unwrap().error =
                "Текст или позиция изменились. Скопируйте запрос и нажмите Esc".into();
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
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.platform || k.modifiers.alt {
            return false;
        }
        match k.key.as_str() {
            "backspace" if p.input.read(cx).value().is_empty() => self.dismiss_picker(w, cx),
            "space" | " " => self.slash_literal(" ", w, cx),
            "enter" if p.rows.is_empty() => self.slash_literal("\n", w, cx),
            _ if slash_key(k) => self.slash_literal("/", w, cx),
            _ => return false,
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
