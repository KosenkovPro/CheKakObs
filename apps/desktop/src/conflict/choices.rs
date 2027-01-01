use super::*;
use std::collections::{BTreeMap, HashMap, VecDeque};

type Decisions = BTreeMap<usize, BlockChoice>;
type Step = Vec<(usize, Option<BlockChoice>)>;

// A step stores only the side to restore. Swapping with the current
// selection turns an undo step into a redo step without retaining text.
#[derive(Default)]
pub(super) struct Trail {
    undo: VecDeque<Step>,
    redo: Vec<Step>,
    entries: usize,
}

impl Trail {
    pub(super) fn available(&self, redo: bool) -> bool {
        if redo {
            !self.redo.is_empty()
        } else {
            !self.undo.is_empty()
        }
    }

    fn record(&mut self, step: Step) {
        if step.is_empty() {
            return;
        }
        self.redo.clear();
        self.entries += step.len();
        self.undo.push_back(step);
        // Keep even a large reset reversible as one indivisible step.
        while self.undo.len() > 1 && (self.undo.len() > 128 || self.entries > 32768) {
            self.entries -= self.undo.pop_front().unwrap().len();
        }
    }

    fn replay(
        &mut self,
        redo: bool,
        diff: &mut Comparison,
        decisions: &mut Decisions,
    ) -> Option<usize> {
        let mut step = if redo {
            self.redo.pop()?
        } else {
            let step = self.undo.pop_back()?;
            self.entries -= step.len();
            step
        };
        let index = step.first()?.0;
        for (i, pick) in &mut step {
            *pick = if let Some(side) = *pick {
                diff.choose(*i, side);
                decisions.insert(*i, side)
            } else {
                diff.reset_block(*i);
                decisions.remove(i)
            };
        }
        if redo {
            self.entries += step.len();
            self.undo.push_back(step);
        } else {
            self.redo.push(step);
        }
        Some(index)
    }
}

impl Snapshot {
    pub(super) fn edit_choice(&mut self, i: usize, action: Action) -> bool {
        let before = self.decisions.get(&i).copied();
        match action {
            Action::ResetBlock(_) if before.is_some() => {
                self.diff.reset_block(i);
                self.decisions.remove(&i);
            }
            Action::Choose(_, choice) if before != Some(choice) && self.diff.choose(i, choice) => {
                self.decisions.insert(i, choice);
            }
            Action::Toggle(_) => {
                self.diff.toggle(i);
                let Some(choice) = self.diff.choice(i) else {
                    return false;
                };
                self.decisions.insert(i, choice);
            }
            _ => return false,
        }
        self.trail.record(vec![(i, before)]);
        true
    }

    fn reset_choices(&mut self) -> Option<usize> {
        let index = *self.decisions.keys().next()?;
        let mut step = Vec::with_capacity(self.decisions.len());
        for (i, choice) in std::mem::take(&mut self.decisions) {
            self.diff.reset_block(i);
            step.push((i, Some(choice)));
        }
        self.trail.record(step);
        Some(index)
    }
}

// Only the cursor, choices and their deltas survive switching files. Do not retain local text,
// output previews, link rewrites, or authorizations to save a copy.
#[derive(Default)]
pub(super) struct Choices {
    saved: HashMap<(EntityId, Mode, Option<String>), Selection>,
    last: HashMap<EntityId, (Mode, Option<String>)>,
}
struct Selection {
    source_path: String,
    identity: [u8; 32],
    decisions: Decisions,
    trail: Trail,
    page: usize,
    selected_block: Option<usize>,
}

impl Review {
    pub(super) fn choice_count(&self, owner: Option<EntityId>) -> usize {
        let parked: usize = self
            .choices
            .saved
            .iter()
            .filter(|((id, _, _), _)| owner.is_none_or(|target| *id == target))
            .map(|(_, selection)| selection.decisions.len())
            .sum();
        parked
            + if !self.written && owner.is_none_or(|id| id == self.id) {
                self.data.as_ref().map_or(0, |d| d.decisions.len())
            } else {
                0
            }
    }

    fn choice_key(&self) -> (EntityId, Mode, Option<String>) {
        (self.id, self.mode, self.alternate.clone())
    }

    pub(super) fn last_comparison(&self, id: EntityId) -> Option<(Mode, Option<String>)> {
        self.choices.last.get(&id).cloned()
    }

    pub(super) fn can_replay(&self, redo: bool) -> bool {
        !self.preparing
            && !self.saving
            && !self.written
            && self.preview.is_none()
            && self.history.is_none()
            && self.picker.is_none()
            && matches!(self.mode, Mode::DiskLocal | Mode::ThreeWay)
            && self.data.as_ref().is_some_and(|d| d.trail.available(redo))
    }

    pub(super) fn replay_choices(&mut self, action: Action) {
        if self.preparing
            || self.saving
            || self.written
            || self.preview.is_some()
            || self.history.is_some()
            || self.picker.is_some()
            || !matches!(self.mode, Mode::DiskLocal | Mode::ThreeWay)
        {
            return;
        }
        let Some(data) = &mut self.data else { return };
        let index = match action {
            Action::ReplayChoice(redo) => {
                data.trail.replay(redo, &mut data.diff, &mut data.decisions)
            }
            Action::ResetChoices => data.reset_choices(),
            _ => None,
        };
        let Some(i) = index else { return };
        self.request = Arc::new(());
        self.selected_block = Some(i);
        if let Some(anchor) = data.anchors.get(i) {
            self.page = anchor.page;
            self.comparison_scroll = ScrollHandle::new();
            if let Some((_, child)) = data.block_position(self.page, i) {
                self.comparison_scroll.scroll_to_top_of_item(child);
            }
        }
    }

    pub(super) fn take_choices(&mut self) -> Choices {
        let key = self.choice_key();
        self.choices
            .last
            .insert(self.id, (self.mode, self.alternate.clone()));
        if self.written {
            self.choices
                .saved
                .retain(|(owner, _, _), _| *owner != self.id);
        } else if let Some(data) = self.data.as_mut()
            && let Some(identity) = data.identity
            && (!data.decisions.is_empty()
                || self.selected_block.is_some()
                || data.trail.available(true)
                || data.trail.available(false))
        {
            self.choices.saved.insert(
                key,
                Selection {
                    source_path: data.base.path.clone(),
                    identity,
                    selected_block: self.selected_block,
                    decisions: std::mem::take(&mut data.decisions),
                    trail: std::mem::take(&mut data.trail),
                    page: if self.preview.is_some() {
                        self.previous_page
                    } else {
                        self.page
                    },
                },
            );
        }
        std::mem::take(&mut self.choices)
    }

    pub(super) fn restore_choices(&mut self, data: &mut Snapshot, lang: vault::UiLanguage) {
        let key = self.choice_key();
        let Some(saved) = self.choices.saved.remove(&key) else {
            return;
        };
        if saved.source_path != data.base.path || Some(saved.identity) != data.identity {
            if saved.decisions.is_empty()
                && !saved.trail.available(true)
                && !saved.trail.available(false)
            {
                return;
            }
            self.notice.push_str(lang.text(
                " Выбор блоков сброшен. Изменились путь, версии или границы блоков.",
                " Choices cleared because the path, versions or blocks changed.",
            ));
            return;
        }
        for (&i, &choice) in &saved.decisions {
            data.diff.choose(i, choice);
        }
        data.decisions = saved.decisions;
        data.trail = saved.trail;
        self.page = saved.page.min(data.pages.len().saturating_sub(1));
        if let Some(index) = saved.selected_block
            && let Some((_, child)) = data.block_position(self.page, index)
        {
            self.selected_block = Some(index);
            self.comparison_scroll.scroll_to_top_of_item(child);
        }
        if !data.decisions.is_empty() {
            self.notice
                .push_str(lang.text(" Выбор блоков восстановлен.", " Block choices restored."));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vault::comparison::three_way;

    #[test]
    fn replay_restores_automatic_and_pending_blocks_as_one_step() {
        let local = "blue and green\nkeep\nend\n";
        let mut diff = three_way(
            "red and green\nkeep\nend\n",
            "red and gold\nkeep\nlast\n",
            local,
        );
        let mut trail = Trail::default();
        let mut decisions = Decisions::new();
        assert_eq!(diff.remaining(), 1);
        assert!(diff.from_disk(1));
        assert!(diff.choose(0, BlockChoice::Inline));
        assert!(diff.choose(1, BlockChoice::Local));
        decisions.insert(0, BlockChoice::Inline);
        decisions.insert(1, BlockChoice::Local);
        trail.record(vec![(0, None), (1, None)]);
        assert_eq!(trail.replay(false, &mut diff, &mut decisions), Some(0));
        assert!(decisions.is_empty());
        assert_eq!(diff.remaining(), 1);
        assert!(diff.from_disk(1));
        assert_eq!(trail.replay(true, &mut diff, &mut decisions), Some(0));
        assert_eq!(diff.preview(local).unwrap(), "blue and gold\nkeep\nend\n");
        assert_eq!(decisions.len(), 2);
        trail.replay(false, &mut diff, &mut decisions);
        diff.keep_local(0);
        decisions.insert(0, BlockChoice::Local);
        trail.record(vec![(0, None)]);
        assert!(!trail.available(true));
        assert_eq!(diff.preview(local).unwrap(), "blue and green\nkeep\nlast\n");
    }
}
