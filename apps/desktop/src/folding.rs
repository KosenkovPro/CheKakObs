use super::*;
use ropey::LineType;
pub(crate) mod branches;

impl Desk {
    pub(super) fn fold_document(&mut self, command: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled(&command) {
            return;
        }
        if self.selected_link(false).is_none() && self.preview() {
            crate::reading::lists::apply_command(&mut self.page, &command);
            self.remember_reader_folds(PaneTarget::Active);
            if let Some(find) = self.reader_find.as_ref() {
                find.invalidate_layout();
            }
            w.refresh();
            self.focus_document(w, cx);
        } else if let Some(editor) = self.navigation_editor(cx) {
            let sections = self.editor_sections(&editor, cx);
            if !apply(
                &editor,
                command,
                self.yaml_fold_end(&editor, cx),
                sections.as_deref().map(Vec::as_slice),
                Some(w),
                cx,
            ) {
                self.status = "Нет блока для сворачивания".into();
            }
        }
        cx.notify();
    }
}

pub(super) fn apply(
    field: &Entity<EditorState>,
    command: Cmd,
    yaml_end: Option<usize>,
    sections: Option<&[vault::SectionFold]>,
    w: Option<&mut Window>,
    cx: &mut App,
) -> bool {
    field.update(cx, |editor, cx| {
        if editor.is_composing() {
            return false;
        }
        if let Some(w) = w {
            editor.focus(w, cx);
        }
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
            Cmd::FoldBranch(closed) => {
                if !branches::at_cursors(editor, sections, closed, cx) {
                    return false;
                }
            }
            Cmd::ToggleFold | Cmd::FoldCursor(_) => {
                let desired = match command {
                    Cmd::FoldCursor(value) => Some(value),
                    _ => None,
                };
                let mut row = editor.cursor_position().line as usize;
                if let Some(sections) = sections {
                    let i = sections.partition_point(|h| h.body_row <= row);
                    if let Some(h) = sections.get(i).filter(|h| h.row <= row) {
                        if h.body_row >= h.end && desired.is_none() {
                            return false;
                        }
                        row = h.header_row;
                    }
                }
                // Prefer the innermost block, including its own header.
                let Some(range) = editor
                    .fold_candidates()
                    .iter()
                    .rev()
                    .find(|r| {
                        r.start_line <= row
                            && row < r.end_line
                            && desired.is_none_or(|value| {
                                editor.display_map().is_folded_at(r.start_line) != value
                            })
                    })
                    .copied()
                else {
                    return false;
                };
                let closed = editor.display_map().is_folded_at(range.start_line);
                editor.set_folded(range.start_line, !closed, cx);
            }
            _ => return false,
        }
        move_hidden_carets(editor, yaml_end, cx);
        true
    })
}

pub(super) fn set_current(
    editor: &mut EditorState,
    line: usize,
    closed: bool,
    nested: bool,
    yaml_end: Option<usize>,
    cx: &mut Context<EditorState>,
) -> bool {
    if editor.is_composing() {
        return false;
    }
    let changed = if nested {
        editor.set_folded_branch(line, closed, cx)
    } else {
        editor.set_folded(line, closed, cx)
    };
    if changed {
        move_hidden_carets(editor, yaml_end, cx);
    }
    changed
}

pub(super) fn set(
    field: &Entity<EditorState>,
    line: usize,
    closed: bool,
    nested: bool,
    yaml_end: Option<usize>,
    w: &mut Window,
    cx: &mut App,
) -> bool {
    field.update(cx, |editor, cx| {
        if !set_current(editor, line, closed, nested, yaml_end, cx) {
            return false;
        }
        editor.focus(w, cx);
        true
    })
}

// Collapse a selection with a hidden endpoint to a visible caret. Extending it
// to the header instead could silently include additional text in the next edit.
pub(super) fn move_hidden_carets(
    editor: &mut EditorState,
    yaml_end: Option<usize>,
    cx: &mut Context<EditorState>,
) {
    let folds = editor.display_map().folded_ranges();
    if folds.is_empty() {
        return;
    }
    // Live Preview reveals YAML whenever a selection starts on its opening
    // delimiter. Put those carets on the first body line, like the fold arrow.
    let yaml_end =
        yaml_end.filter(|&end| folds.iter().any(|r| r.start_line == 0 && r.end_line == end));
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
        let visible = if let Some(end) = yaml_end
            && text.byte_to_line_idx(range.start, LineType::LF) < end
        {
            if text.byte_to_line_idx(caret, LineType::LF) < end {
                text.line_to_byte_idx(end, LineType::LF)
            } else {
                header(caret).map_or(caret, |row| text.line_to_byte_idx(row, LineType::LF))
            }
        } else if let Some(row) = header(caret) {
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
