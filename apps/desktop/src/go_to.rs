use super::*;
use gpui_component::input::{Position, Rope};
use ropey::{LineType, extra::esoterica::ropes_are_instances};

// Coordinates use the same one-based UTF-16 columns as the status bar.
// Take a persistent rope snapshot rather than copying the whole note.
pub(crate) struct Target {
    id: EntityId,
    source: Rope,
    row: usize,
}

pub(crate) struct Location {
    pub(crate) line: usize,
    pub(crate) column: usize,
    byte: usize,
    end: usize,
}

impl Target {
    pub(crate) fn new(editor: &Entity<EditorState>, cx: &App) -> Self {
        let state = editor.read(cx);
        let source = state.text().clone();
        let row = source.byte_to_line_idx(state.cursor(), LineType::LF) + 1;
        Self {
            id: editor.entity_id(),
            source,
            row,
        }
    }
    fn lines(&self) -> usize {
        self.source
            .byte_to_line_idx(self.source.len(), LineType::LF)
            + 1
    }
    fn resolve(&self, input: &str) -> Result<Location, String> {
        let input = input.trim();
        let total = self.lines();
        if input.is_empty() {
            return Err(format!(
                "Текущая строка {} из {total} · Введите номер строки или смещение",
                self.row
            ));
        }
        let (raw, col) = input.split_once(':').unwrap_or((input, "1"));
        let number = |s: &str| {
            s.parse::<usize>()
                .ok()
                .filter(|_| s.bytes().all(|b| b.is_ascii_digit()))
        };
        let line = if let Some(offset) = raw.strip_prefix('+') {
            number(offset).and_then(|n| self.row.checked_add(n))
        } else if let Some(offset) = raw.strip_prefix('-') {
            number(offset).and_then(|n| self.row.checked_sub(n))
        } else {
            number(raw)
        }
        .filter(|i| (1..=total).contains(i))
        .ok_or_else(|| format!("Укажите строку от 1 до {total}"))?;
        let source = &self.source;
        let start = source.line_to_byte_idx(line - 1, LineType::LF);
        let mut end = if line == total {
            source.len()
        } else {
            source.line_to_byte_idx(line, LineType::LF) - 1
        };
        if end > start && source.try_slice(end - 1..end).is_ok_and(|s| s == "\r") {
            end -= 1;
        }
        let first = source.byte_to_utf16_idx(start);
        let max = source.byte_to_utf16_idx(end) - first + 1;
        let column = number(col)
            .filter(|n| (1..=max).contains(n))
            .ok_or_else(|| format!("Строка {line} · Укажите столбец от 1 до {max}"))?;
        let offset = first + column - 1;
        let byte = source.utf16_to_byte_idx(offset);
        if source.byte_to_utf16_idx(byte) != offset {
            return Err("Столбец внутри символа UTF-16. Выберите соседний столбец".into());
        }
        Ok(Location {
            line,
            column,
            byte,
            end,
        })
    }

    pub(crate) fn rows(&self, input: &str) -> Vec<(String, Cmd)> {
        let Ok(at) = self.resolve(input) else {
            return vec![];
        };
        let start = self.source.line_to_byte_idx(at.line - 1, LineType::LF);
        let first = self.source.byte_to_char_idx(start);
        let last = self.source.byte_to_char_idx(at.end);
        let cursor = self.source.byte_to_char_idx(at.byte);
        let left = first.max(cursor.saturating_sub(60).min(last.saturating_sub(140)));
        let right = last.min(left + 140);
        let snippet = self
            .source
            .slice(self.source.char_to_byte_idx(left)..self.source.char_to_byte_idx(right));
        let text = if first == last {
            "Пустая строка".to_string()
        } else {
            format!(
                "{}{}{}",
                if left > first { "…" } else { "" },
                snippet,
                if right < last { "…" } else { "" }
            )
        };
        vec![(
            format!("Стр. {} · Стлб. {}   {text}", at.line, at.column),
            Cmd::GoToLine,
        )]
    }
    pub(crate) fn hint(&self, input: &str) -> String {
        self.resolve(input)
            .err()
            .unwrap_or_else(|| format!("Всего строк · {}", self.lines()))
    }
    pub(crate) fn prepare(
        &self,
        editor: &Entity<EditorState>,
        input: &str,
        cx: &App,
    ) -> Result<Location, String> {
        let state = editor.read(cx);
        if editor.entity_id() != self.id
            || state.is_composing()
            || !ropes_are_instances(&self.source, state.text())
        {
            return Err("Заметка изменилась. Откройте переход заново".into());
        }
        self.resolve(input)
    }
}

impl Location {
    pub(crate) fn apply(&self, editor: &Entity<EditorState>, w: &mut Window, cx: &mut App) {
        editor.update(cx, |field, cx| {
            field.unfold_at(Position::new((self.line - 1) as u32, 0), cx);
            field.set_selected_range(self.byte..self.byte, cx);
            field.focus(w, cx);
        });
        w.refresh();
    }
}

impl Desk {
    pub(super) fn navigation_editor(&self, cx: &App) -> Option<Entity<EditorState>> {
        if self.graph.is_some() || self.review.is_some() || self.move_progress.is_some() {
            return None;
        }
        if let Some(link) = self.selected_link(false) {
            return self.linked_input(link, cx).ok().map(|(_, editor)| editor);
        }
        let t = self.visible_note()?;
        (!self.preview() && !t.opening && !t.e.read(cx).is_composing()).then(|| t.e.clone())
    }
    pub(super) fn start_line_jump(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.navigation_editor(cx) {
            self.start_picker(picker::Mode::GoTo(Target::new(&editor, cx)), w, cx);
        }
    }
    pub(super) fn choose_line_jump(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.navigation_editor(cx) else {
            return;
        };
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        let picker::Mode::GoTo(target) = &p.mode else {
            return;
        };
        match target.prepare(&editor, &p.input.read(cx).value(), cx) {
            Ok(location) => {
                self.dismiss_picker(w, cx);
                location.apply(&editor, w, cx);
            }
            Err(error) => {
                p.error = error;
                cx.notify();
            }
        }
    }
}
