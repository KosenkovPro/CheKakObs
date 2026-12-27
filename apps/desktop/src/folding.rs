use super::*;
use ropey::LineType;

impl Desk {
    pub(super) fn fold_document(&mut self, command: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled(&command) {
            return;
        }
        if self.selected_link(false).is_none() && self.preview() {
            if let Cmd::FoldAll(closed) = command {
                self.fold_reading(closed, cx);
            }
            self.focus_document(w, cx);
        } else if let Some(editor) = self.navigation_editor(cx) {
            if !apply(&editor, command, w, cx) {
                self.status = "Нет блока для сворачивания".into();
            }
        }
        cx.notify();
    }
}

pub(super) fn apply(
    field: &Entity<EditorState>,
    command: Cmd,
    w: &mut Window,
    cx: &mut App,
) -> bool {
    field.update(cx, |editor, cx| {
        if editor.is_composing() {
            return false;
        }
        editor.focus(w, cx);
        match command {
            Cmd::FoldAll(false) => editor.unfold_all(cx),
            Cmd::FoldAll(true) => {
                if editor.fold_candidates().is_empty() {
                    return false;
                }
                editor.fold_all(cx);
            }
            Cmd::FoldLevel(level) => {
                if editor.fold_candidates().is_empty() {
                    return false;
                }
                editor.fold_at_level(level, cx);
            }
            Cmd::ToggleFold => {
                let row = editor.cursor_position().line as usize;
                // Prefer the innermost block, including its own header.
                let Some(range) = editor
                    .fold_candidates()
                    .iter()
                    .rev()
                    .find(|r| r.start_line <= row && row < r.end_line)
                    .copied()
                else {
                    return false;
                };
                let closed = editor.display_map().is_folded_at(range.start_line);
                editor.set_folded(range.start_line, !closed, cx);
            }
            _ => return false,
        }
        move_hidden_carets(editor, cx);
        true
    })
}

pub(super) fn set(
    field: &Entity<EditorState>,
    line: usize,
    closed: bool,
    w: &mut Window,
    cx: &mut App,
) -> bool {
    field.update(cx, |editor, cx| {
        if editor.is_composing() || !editor.set_folded(line, closed, cx) {
            return false;
        }
        move_hidden_carets(editor, cx);
        editor.focus(w, cx);
        true
    })
}

// Collapse a selection with a hidden endpoint to a visible caret. Extending it
// to the header instead could silently include additional text in the next edit.
fn move_hidden_carets(editor: &mut EditorState, cx: &mut Context<EditorState>) {
    let folds = editor.display_map().folded_ranges();
    if folds.is_empty() {
        return;
    }
    let text = editor.text();
    let mut selections = editor.selections();
    let mut moved = false;
    for (range, reversed) in &mut selections {
        let header = |offset| {
            let line = text.byte_to_line_idx(offset, LineType::LF);
            folds
                .iter()
                .filter(|r| r.start_line < line && line < r.end_line)
                .map(|r| r.start_line)
                .min()
        };
        let (caret, anchor) = if *reversed {
            (range.start, range.end)
        } else {
            (range.end, range.start)
        };
        let visible = if let Some(row) = header(caret) {
            text.line_to_byte_idx(row, LineType::LF)
        } else if header(anchor).is_some() {
            caret
        } else {
            continue;
        };
        *range = visible..visible;
        *reversed = false;
        moved = true;
    }
    if moved {
        editor.set_selections(selections, cx);
    }
}
