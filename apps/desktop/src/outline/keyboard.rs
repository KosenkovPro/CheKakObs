use super::*;
use std::cell::Cell;

#[derive(Default)]
pub(super) struct Navigation {
    selected: Cell<Option<usize>>,
    pending: Cell<Option<usize>>,
    filtered_start: Cell<usize>,
    visible: Option<(String, Vec<usize>)>,
}

// Other sidebars share direction(), but recursive folds belong to Outline.
pub(crate) fn outline_direction(event: &KeyDownEvent, empty: bool) -> Option<&'static str> {
    let m = event.keystroke.modifiers;
    if empty && m.shift && !m.control && !m.platform && !m.alt {
        match event.keystroke.key.as_str() {
            "left" => return Some("foldBranch"),
            "right" => return Some("unfoldBranch"),
            _ => {}
        }
    }
    direction(event, empty)
}

pub(crate) fn direction(event: &KeyDownEvent, empty: bool) -> Option<&'static str> {
    let k = &event.keystroke;
    let m = k.modifiers;
    if m.control || m.platform || m.shift {
        return None;
    }
    match k.key.as_str() {
        "up" if !m.alt => Some("up"),
        "down" if !m.alt => Some("down"),
        "pageup" if !m.alt => Some("pageUp"),
        "pagedown" if !m.alt => Some("pageDown"),
        "home" if empty || m.alt => Some("first"),
        "end" if empty || m.alt => Some("last"),
        "left" if empty && !m.alt => Some("left"),
        "right" if empty && !m.alt => Some("right"),
        _ => None,
    }
}

impl Tree {
    pub(crate) fn reset_navigation(&mut self) {
        self.navigation = Navigation::default();
    }
    pub(crate) fn clear_choice(&self) {
        self.navigation.selected.set(None);
        self.navigation.pending.set(None);
    }
    pub(crate) fn choice(&self) -> Option<usize> {
        self.navigation.selected.get()
    }
    pub(super) fn take_reveal(&self) -> Option<usize> {
        self.navigation.pending.take()
    }
    pub(crate) fn display_start(&self, query: &str) -> usize {
        if query.is_empty() {
            self.page_start()
        } else {
            self.navigation.filtered_start.get()
        }
    }
    pub(crate) fn earlier_matches(&self, limit: usize, scroll: &ScrollHandle) {
        self.clear_choice();
        self.navigation
            .filtered_start
            .set(self.navigation.filtered_start.get().saturating_sub(limit));
        scroll.set_offset(point(px(0.), px(0.)));
    }
    pub(crate) fn navigate(
        &mut self,
        query: &str,
        direction: &str,
        limit: usize,
        scroll: &ScrollHandle,
        current: Option<usize>,
    ) -> Result<usize, &'static str> {
        if !query.is_empty()
            && matches!(direction, "left" | "right" | "foldBranch" | "unfoldBranch")
        {
            return Err("Clear the heading filter before navigating branches");
        }
        let direct = query.is_empty() && self.folded.is_empty();
        if !direct
            && self
                .navigation
                .visible
                .as_ref()
                .is_none_or(|(q, _)| q != query)
        {
            let rows = self.visible(query).map(|(i, _)| i).collect();
            self.navigation.visible = Some((query.to_owned(), rows));
        }
        let rows = if direct {
            None
        } else {
            self.navigation.visible.as_ref().map(|(_, rows)| rows)
        };
        let count = rows.map_or(self.headings.len(), Vec::len);
        if count == 0 {
            return Err("No visible headings");
        }
        let at = |rank: usize| rows.map_or(rank, |items| items[rank]);
        let rank_of = |index: usize| match rows {
            Some(items) => items.binary_search(&index).ok(),
            None => (index < count).then_some(index),
        };
        let start = self.display_start(query).min(count - 1);
        let base = self.choice().and_then(rank_of).or_else(|| {
            current
                .filter(|_| query.is_empty())
                .and_then(rank_of)
                .filter(|&i| i >= start && i < start.saturating_add(limit))
        });
        let page = ((f32::from(scroll.bounds().size.height) / 28.).floor() as usize)
            .max(1)
            .min(limit.max(1));
        let mut branch = None;
        let rank = match direction {
            "first" => 0,
            "last" => count - 1,
            "up" => base.map_or(start, |i| i.saturating_sub(1)),
            "down" => base.map_or(start, |i| (i + 1).min(count - 1)),
            "pageUp" => base.unwrap_or(start).saturating_sub(page),
            "pageDown" => (base.unwrap_or(start) + page).min(count - 1),
            "foldBranch" | "unfoldBranch" => base.unwrap_or(start),
            "left" | "right" => {
                let rank = base.unwrap_or(start);
                let i = at(rank);
                let right = direction == "right";
                if self.parent(i) && self.folded.contains(&i) == right {
                    branch = Some(i);
                    rank
                } else if right && self.parent(i) {
                    rank + 1
                } else if !right {
                    (0..rank)
                        .rev()
                        .find(|&j| self.headings[at(j)].depth < self.headings[i].depth)
                        .unwrap_or(rank)
                } else {
                    rank
                }
            }
            _ => return Err("Unknown outline direction"),
        };
        let index = at(rank);
        if matches!(direction, "foldBranch" | "unfoldBranch") {
            self.set_subtree(index, direction == "foldBranch");
        } else if let Some(i) = branch {
            self.toggle(Some(i));
        }
        let limit = limit.max(1);
        if rank < start || rank >= start + limit {
            let first = rank
                .saturating_sub(limit / 2)
                .min(count.saturating_sub(limit));
            if query.is_empty() {
                self.keyboard_start(first);
            } else {
                self.navigation.filtered_start.set(first);
            }
        }
        self.navigation.selected.set(Some(index));
        self.navigation.pending.set(Some(index));
        Ok(self.headings[index].row + 1)
    }
}

impl Desk {
    pub(crate) fn navigate_outline(
        &mut self,
        direction: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_outline(w, cx);
        let Some(t) = self.panel_note(RightTab::Outline) else {
            return;
        };
        if self.live_outline(t.e.entity_id(), cx).is_none() || cx.has_active_drag() {
            return;
        }
        let Some(t) = self.panel_note_mut(RightTab::Outline) else {
            return;
        };
        let tree = &mut t.outline;
        let query = tree.filter_text.trim().to_lowercase();
        let scroll = tree.list_scroll().clone();
        let _ = tree.navigate(&query, direction, tree.limit, &scroll, tree.current);
        cx.notify();
    }
}
