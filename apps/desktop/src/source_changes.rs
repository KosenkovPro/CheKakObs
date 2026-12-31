use super::*;
use std::collections::BTreeSet;

#[derive(Clone)]
pub(crate) enum SourceChanges {
    Paths(Arc<BTreeSet<String>>),
    All,
}

impl SourceChanges {
    pub(crate) fn enqueue(&self, pending: &mut Arc<vault::bases::RowWrites>) {
        // Detach even if the existing queue already includes this path.
        // An in-flight probe may have read the file before this event.
        let writes = Arc::make_mut(pending);
        match self {
            Self::Paths(paths) => writes.record(paths),
            Self::All => writes.invalidate_all(),
        }
    }

    pub(crate) fn affects(&self, cards: &vault::board::CardWatch) -> bool {
        match self {
            Self::Paths(paths) => cards.affected_by(paths),
            Self::All => true,
        }
    }
}

impl Desk {
    pub(super) fn update_source_views(&mut self, changed: SourceChanges, cx: &mut Context<Self>) {
        self.poll_base_inputs(Some(changed.clone()), cx);
        self.poll_board_sources(Some(changed), cx);
        self.sidebar.catalog.invalidate();
    }
}
