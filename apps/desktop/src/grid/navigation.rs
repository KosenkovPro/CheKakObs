use super::*;

#[derive(Clone, Copy)]
pub(crate) enum Direction {
    Left,
    Right,
    Up,
    Down,
}

// Coordinates are fractions of the workspace. Both sides of a divider use
// exactly the same cut, even while the layout is waiting for its next paint.
#[derive(Clone, Copy)]
struct Region {
    x: [f64; 2],
    y: [f64; 2],
}
impl Region {
    fn split(&mut self, down: bool, ratio: u16) -> Self {
        let mut second = *self;
        let (a, b) = if down {
            (&mut self.y, &mut second.y)
        } else {
            (&mut self.x, &mut second.x)
        };
        let cut = a[0] + (a[1] - a[0]) * f64::from(ratio) / 1000.;
        a[1] = cut;
        b[0] = cut;
        second
    }

    fn shared_edge(self, other: Self, direction: Direction) -> Option<(f64, f64)> {
        let (edge, opposite, a, b) = match direction {
            Direction::Left => (self.x[0], other.x[1], self.y, other.y),
            Direction::Right => (self.x[1], other.x[0], self.y, other.y),
            Direction::Up => (self.y[0], other.y[1], self.x, other.x),
            Direction::Down => (self.y[1], other.y[0], self.x, other.x),
        };
        let overlap = a[1].min(b[1]) - a[0].max(b[0]);
        if edge != opposite || overlap <= 0. {
            return None;
        }
        let distance = ((a[0] + a[1]) - (b[0] + b[1])).abs();
        Some((overlap, distance))
    }
}

// Both the live grid and saved workspace previews follow the split tree.
pub(crate) fn visual_slots<T>(branches: &[(usize, T)]) -> Vec<usize> {
    vault::GroupGrid::visual_slots(branches)
}

impl Grid {
    fn id_at(&self, slot: usize) -> usize {
        if self.order.is_empty() {
            slot
        } else {
            self.order[slot]
        }
    }

    // Visit the first child before the second for every split. A branch
    // inserted into the first pane can precede the original second pane.
    pub(crate) fn group_order(&self) -> Vec<usize> {
        visual_slots(&self.branches)
            .into_iter()
            .map(|slot| self.id_at(slot))
            .collect()
    }
}

impl Desk {
    pub(crate) fn adjacent_group(&self, direction: Direction) -> Option<usize> {
        let base = &self.split.as_ref()?.state;
        let mut regions = vec![Region {
            x: [0., 1.],
            y: [0., 1.],
        }];
        let second = regions[0].split(base.down, base.ratio);
        regions.push(second);
        for (parent, pane) in &self.grid.branches {
            let next = regions[*parent].split(pane.state.down, pane.state.ratio);
            regions.push(next);
        }
        let current = base.second_active as usize;
        let origin = regions[if self.grid.order.is_empty() {
            current
        } else {
            self.grid.position(current)
        }];
        let mut best = None;
        for (slot, &region) in regions.iter().enumerate() {
            let Some((length, distance)) = origin.shared_edge(region, direction) else {
                continue;
            };
            // Prefer a long common edge, then the closer centre, then top/left.
            let score = (length, -distance, -region.y[0], -region.x[0]);
            if best.is_none_or(|(prev, _)| score > prev) {
                best = Some((score, self.grid.id_at(slot)));
            }
        }
        best.map(|(_, id)| id)
    }

    pub(super) fn focus_group_id(&mut self, id: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(split) = &self.split else { return };
        if id == usize::from(split.state.second_active)
            || id >= self.grid.branches.len() + 2
            || self.jump_busy(cx)
            || self.group_input_pending(cx)
        {
            return;
        }
        if id < 2 {
            self.action(Cmd::SwitchGroup, w, cx);
        } else {
            self.pick_branch(id - 2, Pick::Current, w, cx);
        }
    }

    pub(crate) fn focus_direction(
        &mut self,
        direction: Direction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.adjacent_group(direction) {
            self.focus_group_id(id, w, cx);
        }
    }

    pub(crate) fn next_group(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.cycle_group(true, w, cx);
    }

    pub(crate) fn cycle_group(&mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.split else { return };
        let order = self.grid.group_order();
        let Some(pos) = order
            .iter()
            .position(|&id| id == p.state.second_active as usize)
        else {
            return;
        };
        let step = if forward { 1 } else { order.len() - 1 };
        self.focus_group_id(order[(pos + step) % order.len()], w, cx);
    }
}
