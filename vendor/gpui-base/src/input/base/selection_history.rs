use super::{InputBaseState, InputModeKind};
use std::{collections::VecDeque, ops::Range};

type Frame = Vec<(Range<usize>, bool)>;
const MAX_STEPS: usize = 100;
const MAX_RANGES: usize = 8192;

#[derive(Default)]
pub(super) struct History {
    revision: u64,
    frames: VecDeque<Frame>,
    at: usize,
    ranges: usize,
}

impl History {
    fn record(&mut self, revision: u64, frame: Frame) {
        if self.revision != revision {
            *self = Self {
                revision,
                ..Default::default()
            };
        }
        if self.frames.get(self.at) == Some(&frame) {
            return;
        }
        while self.frames.len() > self.at + 1 {
            self.ranges -= self.frames.pop_back().unwrap().len();
        }
        self.ranges += frame.len();
        self.frames.push_back(frame);
        while self.frames.len() > MAX_STEPS + 1 || self.ranges > MAX_RANGES {
            self.ranges -= self.frames.pop_front().unwrap().len();
        }
        self.at = self.frames.len().saturating_sub(1);
    }

    fn depths(&self) -> (usize, usize) {
        (self.at, self.frames.len().saturating_sub(self.at + 1))
    }

    fn step(&mut self, redo: bool) -> Option<Frame> {
        let next = if redo {
            self.at + 1
        } else {
            self.at.checked_sub(1)?
        };
        let target = self.frames.get(next)?.clone();
        self.at = next;
        Some(target)
    }
}

impl<M: InputModeKind> InputBaseState<M> {
    /// Opt in per editor. Observe settled selection changes, never intermediate drag positions.
    pub fn record_selection_step(&mut self) {
        if self.masked || self.is_composing() || self.selections.len() > 4096 {
            if self.selection_history.take().is_some() {
                self.selection_epoch = self.selection_epoch.wrapping_add(1);
            }
            return;
        }
        if self.selecting {
            return;
        }
        let revision = self.document_revision;
        if self.selections.len() == 1
            && self.selection_history.as_ref().is_some_and(|h| {
                h.revision == revision
                    && h.frames.get(h.at).is_some_and(|frame| {
                        frame.len() == 1
                            && frame[0] == (self.selected_range(), self.is_selection_reversed())
                    })
            })
        {
            return;
        }
        let frame = self.selections();
        if self
            .selection_history
            .as_ref()
            .is_some_and(|h| h.revision == revision && h.frames.get(h.at) == Some(&frame))
        {
            return;
        }
        self.selection_epoch = self.selection_epoch.wrapping_add(1);
        self.selection_history
            .get_or_insert_with(Default::default)
            .record(revision, frame);
    }

    /// Identifies changes even when a branch returns to identical selections.
    pub fn selection_epoch(&self) -> u64 {
        self.selection_epoch
    }

    /// The two depths are independent of text undo/redo.
    pub fn selection_history_steps(&self) -> (usize, usize) {
        self.selection_history
            .as_ref()
            .filter(|h| {
                h.revision == self.document_revision
                    && !self.selecting
                    && !self.masked
                    && !self.is_composing()
            })
            .map_or((0, 0), |h| h.depths())
    }

    /// Callers reveal any folded target rows before applying these ranges.
    pub fn take_selection_step(&mut self, redo: bool) -> Option<Frame> {
        if self.selecting || self.is_composing() || self.masked {
            return None;
        }
        self.record_selection_step();
        let frame = self.selection_history.as_mut()?.step(redo)?;
        self.selection_epoch = self.selection_epoch.wrapping_add(1);
        Some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_steps_restore_primary_and_direction_and_discard_branches() {
        let mut history = History::default();
        let initial = vec![(8..12, true), (0..0, false)];
        let next = vec![(0..0, false), (8..12, true)];
        history.record(1, initial.clone());
        history.record(1, next.clone());
        assert_eq!(history.step(false), Some(initial.clone()));
        history.record(1, initial.clone());
        assert_eq!(history.step(true), Some(next));
        assert_eq!(history.step(false), Some(initial.clone()));
        history.record(1, vec![(5..5, false)]);
        assert_eq!(history.step(true), None);
        assert_eq!(history.step(false), Some(initial.clone()));
        history.record(2, initial);
        assert_eq!(history.depths(), (0, 0));
        assert_eq!(history.step(true), None);
        assert_eq!(history.step(false), None);
    }

    #[test]
    fn selection_steps_limit_both_positions_and_frames() {
        let mut history = History::default();
        for offset in 0..=MAX_STEPS + 10 {
            history.record(1, vec![(offset..offset, false)]);
        }
        assert_eq!(history.depths(), (MAX_STEPS, 0));
        for n in 0..3 {
            history.record(
                1,
                (0..4096)
                    .map(|i| {
                        let at = i * 4 + n;
                        (at..at, false)
                    })
                    .collect(),
            );
        }
        assert_eq!(history.depths(), (1, 0));
        assert_eq!(history.ranges, MAX_RANGES);
        assert_eq!(history.step(false).unwrap()[0], (1..1, false));
    }
}
