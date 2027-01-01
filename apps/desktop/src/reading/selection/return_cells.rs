//! One-shot hints for table corners, selections inside embeds and visible
//! ranges that cross hidden Markdown delimiters.
//! Never retain the note, page or any selected text.
use super::*;
use std::{cell::RefCell, collections::HashMap};

#[derive(Default)]
pub(crate) struct ReadingReturns(RefCell<HashMap<EntityId, ReadingReturn>>);

pub(crate) struct ReadingReturn {
    owner: WeakEntity<EditorState>,
    history: u64,
    cursors: Vec<(Range<usize>, bool)>,
    display: Arc<MovedSelection>,
}

impl ReadingReturns {
    pub(crate) fn take(&self, editor: &Entity<EditorState>) -> Option<ReadingReturn> {
        self.0.borrow_mut().remove(&editor.entity_id())
    }
}

impl ReadingReturn {
    pub(super) fn restore(
        self,
        selection: &mut Selection,
        editor: &EditorState,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
    ) -> Option<()> {
        if editor.is_composing()
            || self.history != editor.editor_history().0
            || self.cursors != editor.selections()
        {
            return None;
        }
        let mut next = self.display.restore_visible(page, rows, hidden)?;
        next.layouts = selection.layouts.clone();
        *selection = next;
        Some(())
    }
}

impl Selection {
    pub(crate) fn apply_to_editor(
        &self,
        returns: &ReadingReturns,
        editor: &Entity<EditorState>,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
        cx: &mut App,
    ) -> bool {
        if self.dragging || !self.active(page) || editor.read(cx).is_composing() {
            return false;
        }
        let state = editor.read(cx);
        if state.selection_summary().0 == 1
            && let Some(ranges) =
                self.requested_editor_ranges(state.committed_text(), page, rows, hidden)
        {
            editor.update(cx, |field, cx| {
                crate::groups::reveal_selections(field, ranges.iter().map(|(r, _)| r), cx);
                field.set_selections(ranges, cx);
            });
            return true;
        }
        let source = self.source(page, rows, hidden);
        // The entire Markdown selection can project onto just one literal
        // caption. Returning unchanged must not select only that caption.
        let moved = source.is_some_and(|s| {
            let field = editor.read(cx);
            if self.cells.is_none()
                && let Some(original) = source::Source::from_editor(field)
                && original != s
                && Self::formatted_bounds(field, rows, hidden) == Some((self.anchor, self.head))
            {
                return false;
            }
            s.apply(editor, cx)
        });
        let state = editor.read(cx);
        // Keep all editor cursors intact if the reading selection changed.
        if (self.multiple.is_empty() || self.requested_ranges.is_some())
            && (source.is_none() || self.cells.is_some() || state.selection_summary().0 > 1)
            && let Some(display) = self.capture_visible(page, rows, hidden)
        {
            let mut saved = returns.0.borrow_mut();
            saved.retain(|_, entry| entry.owner.upgrade().is_some());
            saved.insert(
                editor.entity_id(),
                ReadingReturn {
                    owner: editor.downgrade(),
                    history: state.editor_history().0,
                    cursors: state.selections(),
                    display,
                },
            );
        }
        moved
    }
}
