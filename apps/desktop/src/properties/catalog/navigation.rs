use super::*;
pub(super) enum Anchor {
    Key(String, Option<Arc<str>>),
    Unused(String),
}
impl CatalogPanel {
    pub(super) fn count_mismatches(&mut self, workspace: &vault::Workspace) {
        self.mismatches = 0;
        if workspace.property_types.is_empty() {
            return;
        }
        let Some(Ok(data)) = &self.data else { return };
        self.mismatches = self
            .indices
            .iter()
            .map(|&i| {
                let k = &data.keys[i];
                k.mismatches(workspace.property_types.get(&k.folded).map(|p| p.1))
            })
            .sum();
    }

    pub(super) fn jump_mismatch(
        &mut self,
        data: &Catalog,
        workspace: &vault::Workspace,
        back: bool,
    ) -> bool {
        let n = self.indices.len();
        if n == 0 {
            return false;
        }
        let anchor = self
            .cursor
            .selected
            .and_then(|(i, j)| self.indices.iter().position(|&id| id == i).map(|r| (r, j)));
        let (start, selected) = anchor.unwrap_or((if back { n - 1 } else { 0 }, None));
        // Revisit the starting property last, to wrap within that property's files.
        for step in 0..=n {
            let rank = if back {
                (start + n - step) % n
            } else {
                (start + step) % n
            };
            let key = &data.keys[self.indices[rank]];
            let Some((_, kind)) = workspace.property_types.get(&key.folded) else {
                continue;
            };
            if key.mismatches(Some(*kind)) == 0 {
                continue;
            }
            let mut range = 0..key.files.len();
            if step == 0
                && let Some(file) = selected
            {
                if back {
                    range.end = file;
                } else {
                    range.start = file + 1;
                }
            }
            let matches = |&j: &usize| key.file_mismatch(j, Some(*kind));
            let hit = if back {
                range.rev().find(matches)
            } else {
                range.find(matches)
            };
            if let Some(file) = hit {
                self.select_key(rank, Some(file));
                return true;
            }
        }
        false
    }

    pub(super) fn anchor(&self) -> Option<Anchor> {
        let (i, file) = self.cursor.selected?;
        let data = self.data.as_ref()?.as_ref().ok()?;
        if let Some(key) = data.keys.get(i) {
            let path = match file {
                Some(j) => Some(key.files.get(j)?.clone()),
                None => None,
            };
            Some(Anchor::Key(key.folded.clone(), path))
        } else {
            Some(Anchor::Unused(
                self.unused.get(i - data.keys.len())?.clone(),
            ))
        }
    }
    pub(super) fn restore_choice(&mut self, anchor: Anchor) {
        let Some(Ok(data)) = &self.data else { return };
        match anchor {
            Anchor::Unused(name) => {
                if let Some(index) = self.unused.iter().position(|k| k == &name) {
                    self.select_unused(data.keys.len(), index)
                }
            }
            Anchor::Key(key, path) => {
                let Some(rank) = self
                    .indices
                    .iter()
                    .position(|&i| data.keys[i].folded == key)
                else {
                    return;
                };
                let file = match path {
                    Some(path) => {
                        let Ok(j) = data.keys[self.indices[rank]].files.binary_search(&path) else {
                            return;
                        };
                        Some(j)
                    }
                    None => None,
                };
                self.select_key(rank, file);
            }
        }
    }
    pub(super) fn toggle(&mut self, i: usize) {
        self.expanded = if self.expanded.is_some_and(|(id, _)| id == i) {
            None
        } else {
            Some((i, 0))
        };
        self.cursor.select(Some((i, None)));
    }
    pub(super) fn select_key(&mut self, rank: usize, file: Option<usize>) {
        let i = self.indices[rank];
        let page = rank / PAGE * PAGE;
        if page != self.page {
            self.page = page;
            self.expanded = None;
            self.scroll = ScrollHandle::new();
        }
        if let Some(j) = file {
            self.expanded = Some((i, j / FILES * FILES));
        }
        self.cursor.select(Some((i, file)));
    }
    pub(super) fn select_unused(&mut self, base: usize, index: usize) {
        if self.page != 0 {
            self.expanded = None;
            self.page = 0;
            self.scroll = ScrollHandle::new();
        }
        self.unused_limit = self.unused_limit.max((index / PAGE + 1) * PAGE);
        self.cursor.select(Some((base + index, None)));
    }
    pub(super) fn navigate(&mut self, data: &Catalog, direction: &str) -> bool {
        if direction == "clear" {
            self.cursor.select(None);
            return true;
        }
        let base = data.keys.len();
        let selected = self.cursor.selected;
        if !self.unused.is_empty() {
            let unused = selected.and_then(|(i, _)| i.checked_sub(base));
            let height = (f32::from(self.scroll.bounds().size.height) / 28.).floor() as usize;
            let step = height.clamp(1, PAGE);
            let last = self.unused.len() - 1;
            let target = match direction {
                "first" => Some(0),
                "last" if self.indices.is_empty() => Some(last),
                "up" | "pageUp" if unused.is_some() => Some(
                    unused
                        .unwrap()
                        .saturating_sub(if direction == "up" { 1 } else { step }),
                ),
                "down" | "pageDown" if unused.is_some() => {
                    let next = unused.unwrap() + if direction == "down" { 1 } else { step };
                    if next > last && !self.indices.is_empty() {
                        self.select_key(0, None);
                        return true;
                    }
                    Some(next.min(last))
                }
                "left" | "right" if unused.is_some() => return true,
                "up" | "pageUp"
                    if selected
                        .is_some_and(|(i, j)| j.is_none() && self.indices.first() == Some(&i)) =>
                {
                    Some(last)
                }
                "down" | "up" | "pageDown" | "pageUp"
                    if selected.is_none()
                        && (self.indices.is_empty()
                            || self.page == 0 && self.expanded.is_none()) =>
                {
                    Some(0)
                }
                _ => None,
            };
            if let Some(index) = target {
                self.select_unused(base, index);
                return true;
            }
        }
        let Some(step) = self.cursor.tree_step(
            &self.indices,
            self.page,
            PAGE,
            self.expanded,
            &self.scroll,
            direction,
            |i| Some(data.keys.get(i)?.files.len()),
        ) else {
            return false;
        };
        if self.page != step.start {
            self.scroll = ScrollHandle::new();
        }
        self.page = step.start;
        self.expanded = step.expanded;
        self.cursor.select(step.selected);
        true
    }
}
