use super::{Board, Geometry, Kind};
use crate::board::Node;
use std::collections::BTreeSet;

impl Board {
    /// All unselected nodes enclosed by at least one selected group. Nested
    /// frames are ordinary members, and coincident edges count as inside.
    pub fn group_contents(&self, selected: &BTreeSet<usize>) -> Option<BTreeSet<usize>> {
        let mut frames = Vec::new();
        for &index in selected {
            let node = self.nodes.get(index)?;
            if matches!(node.kind, Kind::Group { .. }) {
                frames.push(Geometry::from(node));
            }
        }
        let mut members = BTreeSet::new();
        if !frames.is_empty() && selected.len() < self.nodes.len() {
            for (i, node) in self.nodes.iter().enumerate() {
                if !selected.contains(&i) && frames.iter().any(|frame| frame.contains(node.into()))
                {
                    members.insert(i);
                }
            }
        }
        Some(members)
    }

    /// The smallest enclosing group, preferring the frontmost on equal area.
    /// A frame of identical dimensions is a peer of another frame, so repeated
    /// upward navigation cannot cycle between coincident groups.
    pub fn enclosing_group(&self, selected: &BTreeSet<usize>) -> Option<usize> {
        let mut nodes = selected.iter().map(|&i| self.nodes.get(i));
        let first = nodes.next()??;
        let mut left = first.x;
        let mut top = first.y;
        let right = |n: &Node| i64::from(n.x) + i64::from(n.width);
        let bottom = |n: &Node| i64::from(n.y) + i64::from(n.height);
        let mut x_end = right(first);
        let mut y_end = bottom(first);
        let area = |n: &Node| u64::from(n.width) * u64::from(n.height);
        let frame_area = |n: &Node| matches!(n.kind, Kind::Group { .. }).then(|| area(n));
        let mut largest = frame_area(first);
        for node in nodes {
            let n = node?;
            left = left.min(n.x);
            top = top.min(n.y);
            x_end = x_end.max(right(n));
            y_end = y_end.max(bottom(n));
            largest = largest.max(frame_area(n));
        }
        self.nodes
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, n)| {
                matches!(n.kind, Kind::Group { .. })
                    && n.x <= left
                    && n.y <= top
                    && right(n) >= x_end
                    && bottom(n) >= y_end
                    && largest.is_none_or(|a| area(n) > a)
            })
            .min_by_key(|(_, n)| area(n))
            .map(|(i, _)| i)
    }
}
