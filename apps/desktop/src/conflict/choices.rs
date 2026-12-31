use super::*;
use std::collections::{BTreeMap, HashMap};

// Only the cursor and explicit decisions survive switching files. Do not retain local text,
// output previews, link rewrites, or authorizations to save a copy.
#[derive(Default)]
pub(super) struct Choices {
    saved: HashMap<(EntityId, Mode, Option<String>), Selection>,
    last: HashMap<EntityId, (Mode, Option<String>)>,
}
struct Selection {
    identity: [u8; 32],
    decisions: BTreeMap<usize, bool>,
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

    pub(super) fn take_choices(&mut self, reset: bool) -> Choices {
        let key = self.choice_key();
        self.choices
            .last
            .insert(self.id, (self.mode, self.alternate.clone()));
        if reset || self.written {
            self.choices.saved.remove(&key);
        } else if let Some(data) = self.data.as_mut()
            && let Some(identity) = data.identity
            && (!data.decisions.is_empty() || self.selected_block.is_some())
        {
            self.choices.saved.insert(
                key,
                Selection {
                    identity,
                    selected_block: self.selected_block,
                    decisions: std::mem::take(&mut data.decisions),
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
        if Some(saved.identity) != data.identity {
            if saved.decisions.is_empty() {
                return;
            }
            self.notice.push_str(lang.text(
                " Выбор блоков сброшен, версии или границы блоков изменились.",
                " Choices cleared because versions or blocks changed.",
            ));
            return;
        }
        for (&i, &disk) in &saved.decisions {
            if !disk {
                data.diff.keep_local(i)
            } else if !data.diff.from_disk(i) || data.diff.pending(i) {
                data.diff.keep_local(i);
                data.diff.toggle(i);
            }
        }
        data.decisions = saved.decisions;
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
