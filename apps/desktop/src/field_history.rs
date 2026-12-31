use super::*;

/// Keep a single-line field's empty undo stack from falling through to a note.
pub(super) fn field_history_key(
    input: &Entity<InputState>,
    e: &KeyDownEvent,
    w: &mut Window,
    cx: &mut App,
) -> bool {
    if !input.read(cx).focus_handle(cx).is_focused(w) || input.read(cx).is_composing() {
        return false;
    }
    let undo = match hotkeys::chord(&e.keystroke).as_deref() {
        Some("Ctrl+Z") => true,
        Some("Ctrl+Y" | "Ctrl+Shift+Z") => false,
        _ => return false,
    };
    cx.stop_propagation();
    w.prevent_default();
    if !e.is_held {
        input.update(cx, |q, cx| q.replay_field_step(undo, w, cx));
    }
    true
}

pub(crate) enum FieldEdit {
    Replace(String),
    Undo,
    Redo,
}

pub(crate) enum Limit {
    VaultSearchBytes,
    FindCharacters,
}

impl FieldEdit {
    pub(crate) fn apply(
        self,
        input: &Entity<InputState>,
        limit: Limit,
        w: &mut Window,
        cx: &mut App,
    ) -> Result<(), &'static str> {
        input.update(cx, |field, cx| {
            if field.is_composing() || !field.is_editable() || field.selections().len() != 1 {
                return Err("Finish composition and use one editable field selection");
            }
            match self {
                Self::Replace(text) => {
                    let range = field.selected_range();
                    let before = field.value();
                    let selected = before
                        .get(range.clone())
                        .ok_or("Refresh the field selection")?;
                    match limit {
                        Limit::VaultSearchBytes
                            if before.len() - selected.len() + text.len() > 4096 =>
                        {
                            return Err("Search exceeds 4096 UTF-8 bytes");
                        }
                        Limit::FindCharacters
                            if before.chars().count() - selected.chars().count()
                                + text.chars().count()
                                > 4096 =>
                        {
                            return Err("Find field exceeds 4096 characters");
                        }
                        _ => {}
                    }
                    if selected != text {
                        let mut expected = before.to_string();
                        expected.replace_range(range.clone(), &text);
                        field.replace(text, w, cx);
                        if field.value().as_ref() != expected {
                            return Err("Input changed. Refresh the field");
                        }
                    }
                }
                Self::Undo | Self::Redo => {
                    if !field.replay_field_step(matches!(self, Self::Undo), w, cx) {
                        return Err("No local field history step available");
                    }
                }
            }
            field.focus(w, cx);
            Ok(())
        })
    }
}
