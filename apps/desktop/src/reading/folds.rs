use super::Viewport;

#[derive(Default)]
pub(super) struct Folds {
    indices: Vec<usize>,
    saved: Option<vault::ReadingFolds>,
}

fn bits(row: &vault::ReadingLine) -> u8 {
    u8::from(row.layout.fold_end.is_some() && row.layout.folded)
        | (u8::from(row.callout.as_ref().and_then(|c| c.fold) == Some(true)) << 1)
}

impl Viewport {
    pub(crate) fn saved_folds(&self) -> Option<vault::ReadingFolds> {
        self.folds.borrow().saved.clone()
    }

    pub(super) fn queue_folds(&self, view: &vault::View) {
        let mut state = self.folds.borrow_mut();
        state.indices.clear();
        state.saved = view.reading_folds.as_ref().filter(|f| f.valid()).cloned();
    }

    pub(crate) fn install_folds(
        &self,
        sources: &vault::ReadingSources,
        revision: &str,
        rows: &mut [vault::ReadingLine],
    ) {
        let mut state = self.folds.borrow_mut();
        let indices: Vec<_> = rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                (r.layout.fold_end.is_some() || r.callout.as_ref()?.fold.is_some()).then_some(i)
            })
            .take(vault::EditorFolds::MAX + 1)
            .collect();
        if indices.is_empty() || indices.len() > vault::EditorFolds::MAX {
            *state = Folds::default();
            return;
        }
        let digest = sources.fold_digest(revision, rows);
        if let Some(old) = &state.saved
            && old.digest == digest
            && old.states.len() == indices.len()
        {
            for (&i, &flags) in indices.iter().zip(&old.states) {
                let row = &mut rows[i];
                if row.layout.fold_end.is_some() {
                    row.layout.folded = flags & 1 != 0;
                }
                if let Some(fold) = row.callout.as_mut().and_then(|c| c.fold.as_mut()) {
                    *fold = flags & 2 != 0;
                }
            }
        }
        let states = indices.iter().map(|&i| bits(&rows[i])).collect();
        state.saved = Some(vault::ReadingFolds { digest, states });
        state.indices = indices;
    }

    pub(crate) fn remember_folds(&self, rows: &[vault::ReadingLine]) {
        let mut state = self.folds.borrow_mut();
        let Folds { indices, saved } = &mut *state;
        if let Some(s) = saved {
            for (&i, value) in indices.iter().zip(&mut s.states) {
                if let Some(row) = rows.get(i) {
                    *value = bits(row);
                }
            }
        }
    }
}
