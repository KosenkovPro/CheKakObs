use super::*;
use std::cell::Cell;

pub(crate) const EXCERPTS: usize = 12;
pub(crate) type Choice = (usize, Option<usize>);

#[derive(Default)]
pub(crate) struct Cursor {
    pub selected: Option<Choice>,
    reveal: Cell<bool>,
    folded_scroll: Option<u32>,
}
pub(crate) struct Step {
    pub start: usize,
    pub expanded: Option<(usize, usize)>,
    pub selected: Option<Choice>,
}

fn binding(path: &str, revision: &str, query: &str) -> String {
    crate::mcp_session::digest_hex(&format!("outgoing/v1\0{path}\0{revision}\0{query}"))
}

#[expect(
    clippy::too_many_arguments,
    reason = "Keep cursor position, filter and navigation scope explicit"
)]
pub(crate) fn snapshot(
    path: &str,
    revision: &str,
    query: &str,
    start: usize,
    limit: usize,
    expanded: Option<(usize, usize)>,
    cursor: &Cursor,
    scroll: &ScrollHandle,
) -> Option<vault::OutgoingPosition> {
    let selected = cursor.selected;
    let scroll_y = cursor.saved_scroll(scroll);
    if start == 0
        && limit == super::PAGE
        && expanded.is_none()
        && selected.is_none()
        && scroll_y == 0
    {
        return None;
    }
    let position = vault::OutgoingPosition {
        binding: binding(path, revision, query),
        start,
        limit,
        expanded,
        selected,
        scroll_y,
    };
    position.valid().then_some(position)
}

// The layout is untrusted. Check filtered membership and occurrence bounds
// after parsing the current source, before allowing Enter to use the cursor.
pub(crate) fn restore(
    saved: &vault::OutgoingPosition,
    path: &str,
    revision: &str,
    query: &str,
    rows: &[vault::Outgoing],
    indices: impl Iterator<Item = usize>,
    paged: bool,
) -> Option<Step> {
    if !saved.valid()
        || saved.binding != binding(path, revision, query)
        || !saved.limit.is_multiple_of(super::PAGE)
        || (paged && saved.limit != super::PAGE)
        || !saved.start.is_multiple_of(super::PAGE)
    {
        return None;
    }
    let page = indices
        .skip(saved.start)
        .take(saved.limit)
        .collect::<Vec<_>>();
    if page.is_empty() {
        return None;
    }
    if let Some((i, first)) = saved.expanded
        && (!page.contains(&i) || first >= rows.get(i)?.count || first % EXCERPTS != 0)
    {
        return None;
    }
    if let Some((i, occurrence)) = saved.selected {
        if !page.contains(&i) {
            return None;
        }
        if let Some(j) = occurrence
            && (j >= rows.get(i)?.count || saved.expanded != Some((i, j / EXCERPTS * EXCERPTS)))
        {
            return None;
        }
    }
    Some(Step {
        start: saved.start,
        expanded: saved.expanded,
        selected: saved.selected,
    })
}

pub(crate) fn direction(e: &KeyDownEvent, empty: bool) -> Option<&'static str> {
    match (e.keystroke.key.as_str(), e.keystroke.modifiers) {
        ("down", m) if m.alt && !m.control && !m.platform && !m.shift => Some("right"),
        ("up", m) if m.alt && !m.control && !m.platform && !m.shift => Some("left"),
        _ => outline::direction(e, empty),
    }
}

// Do not dispatch a queued jump into hidden rows. A first Enter or
// navigation toward the list just reveals it. Leave text editing to the input.
pub(crate) fn fold_key(e: &KeyDownEvent, empty: bool, folded: bool) -> Option<bool> {
    let k = &e.keystroke;
    let m = k.modifiers;
    if k.key == "enter" && m.alt && !m.control && !m.platform && !m.shift {
        return Some(!folded);
    }
    if !folded {
        return None;
    }
    if k.key == "enter" {
        return Some(false);
    }
    direction(e, empty).map(|key| matches!(key, "up" | "left" | "pageUp"))
}

impl Desk {
    pub(crate) fn outgoing_heading(&self, count: usize, folded: bool) -> Stateful<Div> {
        let title = self
            .appearance
            .language
            .text("Исходящие ссылки", "Outgoing links");
        crate::tree_style::Style::new(self).heading(
            div().id("outgoing-section"),
            format!("{title} · {count}"),
            folded,
        )
    }
}

impl Cursor {
    pub(crate) fn saved_scroll(&self, scroll: &ScrollHandle) -> u32 {
        self.folded_scroll.unwrap_or_else(|| {
            (f32::from(-scroll.offset().y).round() as u32).min(vault::OutlineState::MAX_SCROLL)
        })
    }

    // The suggestions section shares the scroll handle. While links are
    // folded its scrolling must not overwrite the position of the link list.
    pub(crate) fn fold(&mut self, folded: bool, scroll: &ScrollHandle) {
        if folded {
            self.folded_scroll = Some(self.saved_scroll(scroll));
            scroll.set_offset(point(px(0.), px(0.)));
        } else {
            let y = self.folded_scroll.take().unwrap_or_default();
            scroll.set_offset(point(px(0.), -px(y as f32)));
            self.reveal.set(self.selected.is_some());
        }
    }

    pub(crate) fn resume(
        &mut self,
        saved: &vault::OutgoingPosition,
        folded: bool,
        scroll: &ScrollHandle,
    ) {
        self.select(saved.selected);
        if folded {
            self.folded_scroll = Some(saved.scroll_y);
        } else {
            scroll.set_offset(point(px(0.), -px(saved.scroll_y as f32)));
        }
    }

    pub fn select(&mut self, choice: Option<Choice>) {
        self.folded_scroll = None;
        self.selected = choice;
        self.reveal.set(choice.is_some());
    }

    pub fn row(&self, row: Div, choice: Choice, scroll: &ScrollHandle, d: &Desk) -> Div {
        if self.selected != Some(choice) {
            return row;
        }
        let row = row
            .bg(d.panel_active())
            .border_l_2()
            .border_color(d.accent())
            .rounded_sm();
        if self.reveal.replace(false) {
            outline::reveal_row(row, scroll)
        } else {
            row
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Keep cursor position, filter and navigation scope explicit"
    )]
    pub fn step(
        &self,
        rows: &[vault::Outgoing],
        text: &str,
        query: &str,
        indices: &[usize],
        start: usize,
        limit: usize,
        expanded: Option<(usize, usize)>,
        scroll: &ScrollHandle,
        direction: &str,
    ) -> Option<Step> {
        let mut step =
            self.tree_step(indices, start, limit, expanded, scroll, direction, |id| {
                Some(rows.get(id)?.count)
            })?;
        // First Right expands the page containing the context. A second
        // Right enters that exact occurrence unless the user changed pages.
        if direction == "right"
            && let Some((id, offset)) = step.expanded
            && let Some(hit) = vault::OutgoingFilter::new(query).context_hit(rows.get(id)?, text)
        {
            let page = hit - hit % EXCERPTS;
            if expanded.is_none_or(|(old, _)| old != id) {
                step.expanded = Some((id, page));
            } else if offset == page && self.selected.is_none_or(|(_, occ)| occ.is_none()) {
                step.selected = Some((id, Some(hit)));
            }
        }
        Some(step)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Keep cursor position, filter and navigation scope explicit"
    )]
    pub(crate) fn tree_step(
        &self,
        indices: &[usize],
        start: usize,
        limit: usize,
        expanded: Option<(usize, usize)>,
        scroll: &ScrollHandle,
        direction: &str,
        child_count: impl Fn(usize) -> Option<usize>,
    ) -> Option<Step> {
        if direction == "clear" {
            return Some(Step {
                start,
                expanded,
                selected: None,
            });
        }
        if start >= indices.len() || limit == 0 {
            return None;
        }
        // A catalog can be ordered by frequency rather than source index.
        // Selection and the open branch are both confined to the rendered page.
        let rank_of = |id| {
            indices[start..]
                .iter()
                .take(limit)
                .position(|&i| i == id)
                .map(|pos| pos + start)
        };
        let mut open = expanded.and_then(|(id, offset)| {
            let rank = rank_of(id)?;
            let count = child_count(id)?;
            (offset < count).then_some((rank, count, offset))
        });
        let (rank, occ) = self
            .selected
            .and_then(|(id, occ)| {
                let rank = rank_of(id)?;
                Some((
                    rank,
                    occ.filter(|&j| open.is_some_and(|(r, n, _)| r == rank && j < n)),
                ))
            })
            .unwrap_or((start, None));
        let id = indices[rank];
        let (parent, children, first) = open.unwrap_or((indices.len(), 0, 0));
        let current = rank
            + if rank > parent {
                children
            } else {
                occ.map_or(0, |j| j + 1)
            };
        let last = indices.len() + children - 1;
        let page =
            ((f32::from(scroll.bounds().size.height) / 28.).floor() as usize).clamp(1, limit);
        let flat = match direction {
            "first" => 0,
            "last" => last,
            "up" => current.saturating_sub(usize::from(self.selected.is_some())),
            "down" => (current + usize::from(self.selected.is_some())).min(last),
            "pageUp" => current.saturating_sub(page),
            "pageDown" => (current + page).min(last),
            "left" => {
                if parent == rank && occ.is_none() {
                    open = None;
                }
                rank + if rank > parent { children } else { 0 }
            }
            "right" => {
                if rank == parent {
                    if occ.is_none() {
                        rank + 1 + first
                    } else {
                        current
                    }
                } else {
                    let n = child_count(id)?;
                    open = (n > 0).then_some((rank, n, 0));
                    rank
                }
            }
            _ => return None,
        };
        let (rank, occ) = match open {
            Some((r, n, _)) if flat > r + n => (flat - n, None),
            Some((r, _, _)) if flat > r => (r, Some(flat - r - 1)),
            _ => (flat, None),
        };
        let start = if (start..start + limit).contains(&rank) {
            start
        } else {
            rank / limit * limit
        };
        let expanded = open
            .filter(|(r, _, _)| (start..start + limit).contains(r))
            .map(|(r, _, offset)| {
                let offset = occ.map_or(offset, |j| j / EXCERPTS * EXCERPTS);
                (indices[r], offset)
            });
        Some(Step {
            start,
            expanded,
            selected: Some((*indices.get(rank)?, occ)),
        })
    }
}

impl Cursor {
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep cursor position, filter and navigation scope explicit"
    )]
    pub(crate) fn group_step(
        &self,
        total: usize,
        hits: Option<&[usize]>,
        children: impl Fn(usize) -> usize,
        start: usize,
        limit: usize,
        expanded: Option<(usize, usize)>,
        scroll: &ScrollHandle,
        direction: &str,
    ) -> Option<Step> {
        if direction == "clear" {
            return Some(Step {
                start,
                expanded,
                selected: None,
            });
        }
        let count = hits.as_ref().map_or(total, |h| h.len());
        if start >= count || limit == 0 {
            return None;
        }
        let id_at = |pos: usize| hits.as_ref().map_or(pos, |h| h[pos]);
        let selected = self.selected.and_then(|(id, occ)| {
            let rank = match &hits {
                Some(h) => h.binary_search(&id).ok()?,
                None => id,
            };
            (rank < count && (start..start + limit).contains(&rank)).then_some((rank, occ))
        });
        let (mut rank, mut occ) = selected.unwrap_or((start, None));
        let uses = |r| children(id_at(r));
        let first_use = |r| {
            expanded
                .filter(|(i, _)| *i == id_at(r))
                .map_or(0, |(_, j)| j)
        };
        let page =
            ((f32::from(scroll.bounds().size.height) / 52.).floor() as usize).clamp(1, limit);
        match direction {
            "first" => {
                rank = 0;
                occ = None
            }
            "last" => {
                rank = count - 1;
                occ = None
            }
            "pageUp" => {
                rank = rank.saturating_sub(page);
                occ = None
            }
            "pageDown" => {
                rank = (rank + page).min(count - 1);
                occ = None
            }
            "left" => occ = None,
            "right" => {
                if occ.is_none() && uses(rank) > 0 {
                    occ = Some(first_use(rank))
                }
            }
            "up" => {
                if let Some(j) = occ {
                    occ = j.checked_sub(1)
                } else if rank > 0 && selected.is_some() {
                    rank -= 1;
                    occ = uses(rank).checked_sub(1)
                }
            }
            "down" => {
                if selected.is_some() {
                    let next = occ.map_or_else(|| first_use(rank), |j| j + 1);
                    if next < uses(rank) {
                        occ = Some(next)
                    } else if rank + 1 < count {
                        rank += 1;
                        occ = None
                    }
                }
            }
            _ => return None,
        }
        let id = id_at(rank);
        let next_start = if (start..start + limit).contains(&rank) {
            start
        } else {
            rank / limit * limit
        };
        let expanded = occ
            .map(|j| (id, j / EXCERPTS * EXCERPTS))
            .or(if next_start == start { expanded } else { None });
        Some(Step {
            start: next_start,
            expanded,
            selected: Some((id, occ)),
        })
    }
}
