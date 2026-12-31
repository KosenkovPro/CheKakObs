use super::*;

// Use the same footprint and gap for serialization and the preview controls.
pub(super) const GAP: i64 = 28;

impl ObjectDraft {
    pub fn file_origin(&self) -> Option<Geometry> {
        match self.op {
            Operation::Files(g, ..) => Some(g),
            _ => None,
        }
    }

    pub fn shifted_files(&self, dx: i32, dy: i32) -> Option<Self> {
        self.relayout_files(dx, dy, None)
    }

    pub fn reflow_files(&self, columns: usize) -> Option<Self> {
        self.relayout_files(0, 0, Some(columns))
    }

    fn relayout_files(&self, dx: i32, dy: i32, requested: Option<usize>) -> Option<Self> {
        let Operation::Files(g, paths, neighbors, current) = &self.op else {
            return None;
        };
        let next = g.translated(dx.into(), dy.into())?;
        let columns = requested.unwrap_or(*current);
        let (min, max) = column_limits(next, paths.len())?;
        if !(min..=max).contains(&columns) {
            return None;
        }
        Some(Self {
            path: self.path.clone(),
            rev: self.rev.clone(),
            id: self.id.clone(),
            incoming: None,
            removal: Default::default(),
            op: Operation::Files(next, paths.clone(), neighbors.clone(), columns),
        })
    }

    /// Sweep forbidden grid offsets, retaining every enclosing group.
    pub fn clear_file_shift(&self, step: i32) -> Option<(i32, i32)> {
        let Operation::Files(g, paths, neighbors, columns) = &self.op else {
            return None;
        };
        let (width, height) = footprint(*g, paths.len(), *columns);
        let (x, y) = (i64::from(g.x), i64::from(g.y));
        let (w, h) = (i64::from(g.width), i64::from(g.height));
        let pitch = i64::from(step.max(1));
        let mut left = -8_000_000 - x;
        let mut right = 8_000_000 - x - width + w;
        let mut top = -8_000_000 - y;
        let mut bottom = 8_000_000 - y - height + h;
        let tail = paths.len() % *columns;
        let mut pieces = vec![(y, width, height)];
        if tail != 0 {
            pieces[0].2 -= h + GAP;
            pieces.push((y + height - h, tail as i64 * (w + GAP) - GAP, h));
        }
        let mut blocked = Vec::new();
        for (other, group, _) in neighbors {
            let (a, b) = (i64::from(other.x), i64::from(other.y));
            let (c, d) = (a + i64::from(other.width), b + i64::from(other.height));
            if *group && a <= x && b <= y && c >= x + width && d >= y + height {
                left = left.max(a - x);
                right = right.min(c - x - width);
                top = top.max(b - y);
                bottom = bottom.min(d - y - height);
                continue;
            }
            // Strict overlap permits touching edges, even at negative offsets.
            for &(row, span, depth) in &pieces {
                blocked.push((
                    (a - x - span).div_euclid(pitch) + 1,
                    (c - x - 1).div_euclid(pitch),
                    (b - row - depth).div_euclid(pitch) + 1,
                    (d - row - 1).div_euclid(pitch),
                ));
            }
        }
        let ceil = |n: i64| -(-n).div_euclid(pitch);
        let (xmin, xmax) = (ceil(left), right.div_euclid(pitch));
        let (ymin, ymax) = (ceil(top), bottom.div_euclid(pitch));
        if xmin > xmax || ymin > ymax {
            return None;
        }
        let mut events = std::collections::BTreeMap::<i64, Vec<(i64, i64, i32)>>::new();
        events.entry(xmax + 1).or_default();
        // The nearest free ordinate is zero or adjacent to a blocked interval.
        let mut ys = vec![ymin, ymax, 0i64.clamp(ymin, ymax)];
        for (a, c, b, d) in blocked {
            let (a, c, b, d) = (a.max(xmin), c.min(xmax), b.max(ymin), d.min(ymax));
            if a > c || b > d {
                continue;
            }
            if b > ymin {
                ys.push(b - 1)
            }
            if d < ymax {
                ys.push(d + 1)
            }
            events.entry(a).or_default().push((b, d, 1));
            events.entry(c + 1).or_default().push((b, d, -1));
        }
        ys.sort_unstable();
        ys.dedup();
        let mut free = FreeRows::new(&ys);
        let mut start = xmin;
        let mut best = None;
        for (end, changes) in events {
            if start < end
                && let Some(dy) = free.nearest
            {
                let dx = 0i64.clamp(start, end - 1);
                let candidate = (dx * dx + dy * dy, dy.abs(), dx < 0, dy < 0, dx, dy);
                if best.is_none_or(|old| candidate < old) {
                    best = Some(candidate)
                }
            }
            for (lo, hi, delta) in changes {
                free.update(lo, hi, delta)
            }
            start = end;
        }
        let (distance, _, _, _, dx, dy) = best?;
        (distance != 0).then_some(((dx * pitch) as i32, (dy * pitch) as i32))
    }
}

// Range updates on compressed ordinates keep the sweep O(n log n).
struct FreeRows {
    lo: i64,
    hi: i64,
    cover: i32,
    nearest: Option<i64>,
    children: Option<Box<[Self; 2]>>,
}
impl FreeRows {
    fn new(rows: &[i64]) -> Self {
        let mid = rows.len() / 2;
        let children =
            (mid != 0).then(|| Box::new([Self::new(&rows[..mid]), Self::new(&rows[mid..])]));
        let mut node = Self {
            lo: rows[0],
            hi: rows[rows.len() - 1],
            cover: 0,
            nearest: None,
            children,
        };
        node.refresh();
        node
    }
    fn refresh(&mut self) {
        self.nearest = if self.cover > 0 {
            None
        } else if let Some(children) = &self.children {
            children
                .iter()
                .filter_map(|child| child.nearest)
                .min_by_key(|&y| (y.abs(), y < 0))
        } else {
            Some(self.lo)
        };
    }
    fn update(&mut self, lo: i64, hi: i64, delta: i32) {
        if lo > self.hi || hi < self.lo {
            return;
        }
        if lo <= self.lo && hi >= self.hi {
            self.cover += delta
        } else if let Some(children) = &mut self.children {
            for child in children.iter_mut() {
                child.update(lo, hi, delta)
            }
        }
        self.refresh();
    }
}

fn footprint(g: Geometry, count: usize, columns: usize) -> (i64, i64) {
    let rows = count.div_ceil(columns);
    (
        (i64::from(g.width) + GAP) * columns as i64 - GAP,
        (i64::from(g.height) + GAP) * rows as i64 - GAP,
    )
}
