//! Fold commands share the editor's live candidates and selection safeguards.
use super::*;
use crate::folding::{self, branches};
use gpui_component::input::FoldRange;

#[derive(Clone, Copy)]
pub(super) enum Request {
    Cursor(char, usize),
    Lines {
        first: usize,
        last: usize,
        closed: bool,
        nested: bool,
    },
}

impl State {
    pub(super) fn fold_jump(&mut self, s: &Source, down: bool, count: usize) -> Action {
        let head = self
            .visual
            .map_or(s.0.cursor().max(s.first()), |(_, h, _)| h);
        let row = s.row(head);
        let map = s.0.display_map();
        if !ropes_are_instances(map.text(), s.rope()) && map.text() != s.rope() {
            return Action::None;
        }
        let candidates = s.0.fold_candidates();
        let first = s.row(s.first());
        let target = if down {
            candidates
                .iter()
                .map(|f| f.start_line)
                .filter(|&line| line > row && !map.is_buffer_line_hidden(line))
                .take(count)
                .last()
        } else {
            // End lines are exclusive and need not be sorted for nested folds.
            let ends = candidates
                .iter()
                .filter_map(|f| {
                    let end = if map.is_folded_at(f.start_line) {
                        f.start_line
                    } else {
                        f.end_line.checked_sub(1)?
                    };
                    (end >= first && end < row && !map.is_buffer_line_hidden(end)).then_some(end)
                })
                .collect::<std::collections::BTreeSet<_>>();
            ends.into_iter().rev().take(count).next_back()
        };
        let Some(target) = target else {
            return Action::None;
        };
        let at = s.indent(target).min(s.line_end(target));
        if let Some((a, _, lines)) = self.visual {
            self.select(s, a, at, lines)
        } else {
            self.marks.set(s.0, '\'', head);
            cursor(at)
        }
    }

    pub(super) fn after_fold(&mut self, field: &EditorState) {
        if field.selected_range().is_empty() {
            self.visual = None;
        }
        self.column = None;
    }
}

// Operate on structural levels, preserving manually changed folds at other
// depths. A crossing syntax range starts a sibling, not a nested branch.
fn levels(
    candidates: &[FoldRange],
    closed: impl Fn(usize) -> bool,
    more: bool,
    count: usize,
) -> branches::Changes {
    let mut stack = Vec::new();
    let mut rows = Vec::new();
    let mut boundary = if more { 0 } else { usize::MAX };
    for f in candidates {
        while stack
            .last()
            .is_some_and(|&end| end < f.end_line || end <= f.start_line)
        {
            stack.pop();
        }
        stack.push(f.end_line);
        if closed(f.start_line) == more {
            continue;
        }
        let depth = stack.len();
        boundary = if more {
            boundary.max(depth)
        } else {
            boundary.min(depth)
        };
        rows.push((f.start_line, depth));
    }
    rows.into_iter()
        .filter(|&(_, depth)| depth.abs_diff(boundary) < count)
        .map(|(row, _)| (row, (more, false)))
        .collect()
}

fn headers(
    candidates: &[FoldRange],
    first: usize,
    last: usize,
    key: char,
    closed: impl Fn(usize) -> bool,
) -> branches::Changes {
    let mut changes = branches::Changes::new();
    let mut enclosing = None;
    for f in candidates.iter().take_while(|f| f.start_line <= last) {
        if f.start_line < first {
            if f.end_line > first {
                enclosing = Some(f.start_line);
            }
            continue;
        }
        changes.insert(f.start_line, (false, false));
    }
    if changes.is_empty()
        && let Some(row) = enclosing
    {
        changes.insert(row, (false, false));
    }
    for (&line, value) in &mut changes {
        *value = (
            match key {
                'a' | 'A' => !closed(line),
                'c' | 'C' => true,
                _ => false,
            },
            key.is_ascii_uppercase(),
        );
    }
    changes
}

fn changes(
    editor: &EditorState,
    sections: Option<&[vault::SectionFold]>,
    request: Request,
) -> branches::Changes {
    let candidates = editor.fold_candidates();
    let closed = |line| editor.display_map().is_folded_at(line);
    let (key, count) = match request {
        Request::Cursor(key, count) => (key, count),
        Request::Lines {
            first,
            last,
            closed: close,
            nested,
        } => {
            let key = match (close, nested) {
                (true, false) => 'c',
                (true, true) => 'C',
                (false, false) => 'o',
                (false, true) => 'O',
            };
            return headers(candidates, first, last, key, closed);
        }
    };
    if matches!(key, 'm' | 'r') {
        return levels(candidates, closed, key == 'm', count);
    }
    let text = editor.text();
    let selected = editor.selected_range();
    let mut changes = branches::Changes::new();
    if !selected.is_empty() && key != 'v' {
        let first = text.byte_to_line_idx(selected.start, LF);
        let last = text.byte_to_line_idx(editor.source_grapheme_step(selected.end, false), LF);
        return headers(candidates, first, last, key, closed);
    }
    let mut row = text.byte_to_line_idx(editor.cursor(), LF);
    if key != 'v'
        && let Some(sections) = sections
    {
        let i = sections.partition_point(|h| h.body_row <= row);
        if let Some(h) = sections
            .get(i)
            .filter(|h| h.row <= row && h.body_row < h.end)
        {
            row = h.header_row;
        }
    }
    let at = candidates.partition_point(|f| f.start_line <= row);
    let containing = candidates[..at].iter().rev().filter(|f| row < f.end_line);
    for f in containing {
        let line = f.start_line;
        let folded = closed(line);
        let (desired, recursive) = match key {
            'a' | 'A' => (!folded, key == 'A'),
            'o' if folded => (false, false),
            'c' if !folded => (true, false),
            'C' => (true, true),
            'O' => (false, true),
            'v' if folded && line < row => (false, false),
            _ => continue,
        };
        changes.insert(line, (desired, recursive));
        if !matches!(key, 'C' | 'v') && changes.len() >= count {
            break;
        }
    }
    changes
}

impl Desk {
    pub(super) fn apply_vim_fold(
        &self,
        field: &Entity<EditorState>,
        request: Request,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.restoring_editor_folds(field) || field.read(cx).is_composing() {
            return false;
        }
        let yaml = self.yaml_fold_end(field, cx);
        let sections = self.editor_sections(field, cx);
        if let Request::Cursor(key @ ('M' | 'R'), _) = request {
            return folding::apply(
                field,
                Cmd::FoldAll(key == 'M'),
                yaml,
                sections.as_deref().map(Vec::as_slice),
                Some(w),
                cx,
            );
        }
        let editor = field.read(cx);
        let desired = changes(editor, sections.as_deref().map(Vec::as_slice), request);
        if desired.is_empty() {
            return matches!(request, Request::Cursor('v', _));
        }
        let folded = branches::resolve(editor.fold_candidates(), &desired, |line| {
            editor.display_map().is_folded_at(line)
        });
        field.update(cx, |field, cx| {
            field.update_known_folds(folded, cx);
            folding::move_hidden_carets(field, yaml, cx);
            field.focus(w, cx);
        });
        w.refresh();
        true
    }
}
