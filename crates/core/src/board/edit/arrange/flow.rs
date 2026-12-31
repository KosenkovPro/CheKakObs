use super::*;
use crate::board::End;

/// Collapse strongly connected components, then assign each component the
/// longest distance from a source. Explicit stacks also handle long chains.
fn levels(out: &[Vec<usize>], incoming: &[Vec<usize>]) -> Vec<usize> {
    let n = out.len();
    let mut seen = vec![false; n];
    let mut finish = Vec::with_capacity(n);
    let mut stack = Vec::new();
    for root in 0..n {
        if seen[root] {
            continue;
        }
        seen[root] = true;
        stack.push((root, 0));
        while let Some((u, j)) = stack.pop() {
            if let Some(&v) = out[u].get(j) {
                stack.push((u, j + 1));
                if !seen[v] {
                    seen[v] = true;
                    stack.push((v, 0));
                }
            } else {
                finish.push(u);
            }
        }
    }

    // In reverse finishing order all external predecessors have already
    // received their final level. Internal arcs contribute no extra depth.
    let mut component = vec![usize::MAX; n];
    let mut depth = vec![0; n];
    let mut members = Vec::new();
    for root in finish.into_iter().rev() {
        if component[root] != usize::MAX {
            continue;
        }
        component[root] = root;
        members.clear();
        members.push(root);
        let mut next = 0;
        let mut level = 0;
        while next < members.len() {
            let u = members[next];
            next += 1;
            for &v in &incoming[u] {
                if component[v] == usize::MAX {
                    component[v] = root;
                    members.push(v);
                } else if component[v] != root {
                    level = level.max(depth[v] + 1);
                }
            }
        }
        for &u in &members {
            depth[u] = level;
        }
    }
    depth
}

pub(super) fn plan(
    board: &Board,
    rects: &[Geometry],
    roots: &[usize],
    down: bool,
) -> Result<Packing> {
    let mut owner = vec![None; rects.len()];
    for (slot, &root) in roots.iter().enumerate() {
        if matches!(board.nodes[root].kind, Kind::Group { .. }) {
            for (i, &rect) in rects.iter().enumerate() {
                if rects[root].contains(rect) && owner[i].replace(slot).is_some() {
                    return Err("Карточка входит в две группы с разным смещением. Выделите группы по отдельности".into());
                }
            }
        } else {
            owner[root] = Some(slot);
        }
    }
    let slot = |id: &str| owner[*board.index.get(id)?];
    let mut out = vec![vec![]; roots.len()];
    let mut incoming = vec![vec![]; roots.len()];
    for e in &board.edges {
        let (Some(a), Some(b)) = (slot(&e.from_node), slot(&e.to_node)) else {
            continue;
        };
        if a == b {
            continue;
        }
        if e.to_end == End::Arrow {
            out[a].push(b);
            incoming[b].push(a);
        }
        if e.from_end == End::Arrow {
            out[b].push(a);
            incoming[a].push(b);
        }
    }
    if out.iter().all(Vec::is_empty) {
        return Err("Между выбранными объектами нет стрелок".into());
    }
    let depth = levels(&out, &incoming);
    let mut lanes = vec![Vec::new(); depth.iter().max().copied().unwrap_or(0) + 1];
    for (slot, level) in depth.into_iter().enumerate() {
        lanes[level].push(slot);
    }

    // Transpose axes for top-down flow, keeping the same anchor and spacing.
    let axes = |slot: usize| {
        let r = rects[roots[slot]];
        if down {
            (r.y as i64, r.x as i64, r.height as i64, r.width as i64)
        } else {
            (r.x as i64, r.y as i64, r.width as i64, r.height as i64)
        }
    };
    let mut along = (0..roots.len()).map(|i| axes(i).0).min().unwrap();
    let origin = (0..roots.len()).map(|i| axes(i).1).min().unwrap();
    let mut shifts = vec![(0, 0); roots.len()];
    let widest = lanes.iter().map(Vec::len).max().unwrap_or(0);
    for lane in &mut lanes {
        lane.sort_by_key(|&i| (axes(i).1, axes(i).0, roots[i]));
        let mut across = origin;
        let mut extent = 0;
        for &slot in lane.iter() {
            let (x, y, w, h) = axes(slot);
            shifts[slot] = if down {
                (across - y, along - x)
            } else {
                (along - x, across - y)
            };
            extent = extent.max(w);
            across += h + PACK_GAP;
        }
        along += extent + PACK_GAP;
    }
    let (columns, rows) = if down {
        (widest, lanes.len())
    } else {
        (lanes.len(), widest)
    };
    Ok(Packing {
        columns,
        rows,
        shifts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longest_paths_cross_cycles_and_skip_shortcuts() {
        let out = vec![vec![1, 3], vec![2], vec![1, 3], vec![4], vec![], vec![]];
        let incoming = vec![vec![], vec![0, 2], vec![1], vec![0, 2], vec![3], vec![]];
        assert_eq!(levels(&out, &incoming), [0, 1, 1, 2, 3, 0]);
    }

    #[test]
    fn reversed_arrow_from_nested_card_moves_the_whole_group() {
        let dir = tempfile::tempdir().unwrap();
        let data = r#"{"nodes":[
            {"id":"g","type":"group","x":400,"y":300,"width":200,"height":180},
            {"id":"child","type":"text","text":"nested","x":420,"y":320,"width":100,"height":90},
            {"id":"b","type":"text","text":"end","x":10,"y":10,"width":80,"height":65}
        ],"edges":[{"id":"e","fromNode":"b","toNode":"child","fromEnd":"arrow","toEnd":"none"}]}"#;
        std::fs::write(dir.path().join("Flow.canvas"), data).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let board = v.board("Flow.canvas").unwrap();
        for (mode, expected) in [
            (Arrangement::FlowRight, (234, 10)),
            (Arrangement::FlowDown, (10, 214)),
        ] {
            let draft = board
                .arrange_selection("Flow.canvas", &[0, 2].into(), mode)
                .unwrap();
            let Change::Positions(moves) = &draft.change else {
                panic!()
            };
            let at = |i| {
                moves
                    .iter()
                    .find(|(member, _)| member.index == i)
                    .map(|(_, r)| (r.x, r.y))
            };
            assert_eq!(at(0), Some((10, 10)));
            assert_eq!(at(1), Some((30, 30)));
            assert_eq!(at(2), Some(expected));
            let _preview = v.plan_arrangement(&draft).unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join("Flow.canvas")).unwrap(),
            data
        );
    }
}
