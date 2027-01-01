use super::*;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone)]
pub(crate) struct CardState {
    revision: String,
    folds: markdown::CardFolds,
    positions: HashMap<String, ([u8; 32], card_scroll::Position)>,
    sources: HashMap<String, BTreeMap<usize, vault::Figure>>,
    unwrapped: card_code::Unwrapped,
    base_sources: card_code::BaseSources,
    base_views: Option<documents::SavedViews>,
}

use super::super::card_scroll::scroll_source;

impl View {
    pub(super) fn park_cards(&self) -> Option<Box<CardState>> {
        if self.pending.is_some() {
            return self.parked_cards.clone();
        }
        if self.error.is_some() {
            return None;
        }
        let positions: HashMap<_, _> = card_scroll::offsets(&self.card_scroll)
            .into_iter()
            .filter_map(|(id, offset)| {
                let card = self.previews.get(&id)?;
                Some((id, (scroll_source(card), offset)))
            })
            .collect();
        let base_views = self.base_tiles.save_views();
        if positions.is_empty()
            && base_views.is_none()
            && self.card_folds.is_empty()
            && self.figure_sources.is_empty()
            && self.unwrapped.is_empty()
            && self.base_sources.is_empty()
        {
            return None;
        }
        Some(Box::new(CardState {
            revision: self.data.file_revision().to_owned(),
            folds: self.card_folds.clone(),
            positions,
            sources: self.figure_sources.clone(),
            unwrapped: self.unwrapped.clone(),
            base_sources: self.base_sources.clone(),
            base_views,
        }))
    }

    pub(in crate::board) fn restore_parked_cards(&mut self) {
        let Some(mut saved) = self.parked_cards.take() else {
            return;
        };
        // Never attach a parked offset to a reused ID in a different Canvas.
        // Markdown fold hashes, formulas and code are checked again by restore_card_folds.
        if self.data.file_revision() != saved.revision {
            return;
        }
        // An explicit hit must stay visible even when its old card had
        // collapsed blocks or was scrolled to another occurrence.
        if let Some(vault::CanvasMatch::Node(id)) = &self.marked {
            saved.folds.remove(id);
            saved.positions.remove(id);
            saved.sources.remove(id);
            saved.unwrapped.remove(id);
            saved.base_sources.remove(id);
        }
        self.card_folds = saved.folds;
        self.figure_sources = saved.sources;
        self.unwrapped = saved.unwrapped;
        self.base_sources = saved.base_sources;
        self.base_tiles.restore_views(saved.base_views);
        for (id, (source, position)) in saved.positions {
            if self
                .previews
                .get(&id)
                .is_some_and(|card| scroll_source(card) == source)
            {
                self.card_scroll
                    .get_mut()
                    .entry(id)
                    .or_default()
                    .set(position);
            }
        }
    }
}
