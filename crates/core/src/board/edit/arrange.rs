use super::*;
use std::collections::BTreeSet;
mod flow;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Arrangement {
    Left,
    CenterX,
    Right,
    Top,
    CenterY,
    Bottom,
    SpaceX,
    SpaceY,
    PackRow,
    PackColumn,
    PackGrid,
    FlowRight,
    FlowDown,
    AutoInternal,
    AutoSelectedEnds,
    EqualWidth,
    EqualHeight,
    EqualSize,
    FitGroup,
    Front,
    Forward,
    Backward,
    Back,
}

const PACK_GAP: i64 = 24;

struct Packing {
    columns: usize,
    rows: usize,
    shifts: Vec<(i64, i64)>,
}

fn packing(rects: &[Geometry], roots: &mut [usize], mode: Arrangement) -> Option<Packing> {
    use Arrangement::*;
    let columns = match mode {
        PackRow => roots.len(),
        PackColumn => 1,
        PackGrid => (roots.len() - 1).isqrt() + 1,
        _ => return None,
    };
    // Form rows by vertical position, then preserve left-to-right order within each row.
    roots.sort_by_key(|&i| (rects[i].y, rects[i].x, i));
    for row in roots.chunks_mut(columns) {
        row.sort_by_key(|&i| (rects[i].x, rects[i].y, i));
    }
    let mut xs = vec![0i64; columns];
    let mut ys = vec![0i64; roots.len().div_ceil(columns)];
    let mut left = i64::MAX;
    let mut top = i64::MAX;
    for (rank, &i) in roots.iter().enumerate() {
        let r = rects[i];
        left = left.min(i64::from(r.x));
        top = top.min(i64::from(r.y));
        xs[rank % columns] = xs[rank % columns].max(i64::from(r.width));
        ys[rank / columns] = ys[rank / columns].max(i64::from(r.height));
    }
    for (sizes, mut at) in [(&mut xs, left), (&mut ys, top)] {
        for size in sizes {
            at += std::mem::replace(size, at) + PACK_GAP;
        }
    }
    let shifts = roots
        .iter()
        .enumerate()
        .map(|(rank, &i)| {
            (
                xs[rank % columns] - i64::from(rects[i].x),
                ys[rank / columns] - i64::from(rects[i].y),
            )
        })
        .collect();
    Some(Packing {
        columns,
        rows: roots.len().div_ceil(columns),
        shifts,
    })
}

struct AnchorReset {
    index: usize,
    id: String,
    from: bool,
    to: bool,
}

enum Change {
    Anchors(Vec<AnchorReset>),
    Positions(Vec<(Member, Geometry)>),
    Layers(Vec<usize>),
}

pub struct ArrangementDraft {
    path: String,
    rev: String,
    change: Change,
    summary: String,
}

impl ArrangementDraft {
    pub fn changes_size(&self) -> bool {
        matches!(&self.change, Change::Positions(items) if items.iter().any(|(m, next)|
            m.original.width != next.width || m.original.height != next.height))
    }

    /// Number of connections and individual fixed sides in this preview.
    pub fn anchor_counts(&self) -> Option<(usize, usize)> {
        let Change::Anchors(resets) = &self.change else {
            return None;
        };
        Some((
            resets.len(),
            resets
                .iter()
                .map(|r| usize::from(r.from) + usize::from(r.to))
                .sum(),
        ))
    }

    pub fn changes_layers(&self) -> bool {
        matches!(self.change, Change::Layers(_))
    }
}

impl Board {
    fn arrange_layers(
        &self,
        path: &str,
        selected: &BTreeSet<usize>,
        mode: Arrangement,
    ) -> Result<ArrangementDraft> {
        use Arrangement::*;
        if selected.is_empty() {
            return Err("Выберите карточку или группу".into());
        }
        // Groups are spatial. Carry their members once, including nested groups.
        let mut included = vec![false; self.nodes.len()];
        for &i in selected {
            let node = &self.nodes[i];
            included[i] = true;
            if matches!(node.kind, Kind::Group { .. }) {
                let bounds = Geometry::from(node);
                for (j, other) in self.nodes.iter().enumerate() {
                    if bounds.contains(other.into()) {
                        included[j] = true;
                    }
                }
            }
        }
        let mut order: Vec<_> = (0..self.nodes.len()).collect();
        let label = match mode {
            Front => {
                order.sort_by_key(|&i| included[i]);
                "На передний план"
            }
            Back => {
                order.sort_by_key(|&i| !included[i]);
                "На задний план"
            }
            Forward => {
                for i in (1..order.len()).rev() {
                    if included[order[i - 1]] && !included[order[i]] {
                        order.swap(i - 1, i);
                    }
                }
                "На слой выше"
            }
            Backward => {
                for i in 1..order.len() {
                    if !included[order[i - 1]] && included[order[i]] {
                        order.swap(i - 1, i);
                    }
                }
                "На слой ниже"
            }
            _ => return Err("Неизвестный порядок слоёв".into()),
        };
        if order.iter().copied().eq(0..order.len()) {
            return Err("Выделение уже на этом уровне".into());
        }
        let carried = included.iter().filter(|&&b| b).count() - selected.len();
        let mut summary = format!(
            "{label} · Выбрано {} · Дополнительно внутри групп {carried}\nПорядок от заднего плана к переднему",
            selected.len()
        );
        for (new, &old) in order.iter().enumerate() {
            if old != new {
                let kind = if selected.contains(&old) {
                    "Выбрано"
                } else if included[old] {
                    "В группе"
                } else {
                    "Соседняя карточка"
                };
                summary.push_str(&format!(
                    "\n{kind} · {} → {} · {:?}",
                    old + 1,
                    new + 1,
                    self.nodes[old].id
                ));
            }
        }
        Ok(ArrangementDraft {
            path: path.to_owned(),
            rev: self.revision.clone(),
            change: Change::Layers(order),
            summary,
        })
    }

    // Resize only explicit targets. Spatial group membership is recomputed by
    // the same impact planner as movement, without stretching group contents.
    fn equalize_dimensions(
        &self,
        path: &str,
        selected: &BTreeSet<usize>,
        mode: Arrangement,
    ) -> Result<ArrangementDraft> {
        use Arrangement::*;
        if selected.len() < 2 {
            return Err("Выберите хотя бы два объекта для изменения размера".into());
        }
        let (width, height) = selected.iter().fold((0, 0), |(w, h), &i| {
            let node = &self.nodes[i];
            (w.max(node.width), h.max(node.height))
        });
        let mut edits = Vec::new();
        for &index in selected {
            let node = &self.nodes[index];
            let original = Geometry::from(node);
            let mut next = original;
            if matches!(mode, EqualWidth | EqualSize) {
                next.width = width;
            }
            if matches!(mode, EqualHeight | EqualSize) {
                next.height = height;
            }
            if next != original {
                edits.push((
                    Member {
                        index,
                        id: node.id.clone(),
                        original,
                    },
                    next,
                ));
            }
        }
        if edits.is_empty() {
            return Err("Выбранные размеры уже совпадают".into());
        }
        let target = match mode {
            EqualWidth => format!("Ширина · {width}"),
            EqualHeight => format!("Высота · {height}"),
            EqualSize => format!("Размер · {width} × {height}"),
            _ => return Err("Неверный режим выравнивания".into()),
        };
        Ok(ArrangementDraft {
            path: path.to_owned(),
            rev: self.revision.clone(),
            summary: format!(
                "{target} · Изменится {} из {} · Левый верхний угол сохраняется",
                edits.len(),
                selected.len()
            ),
            change: Change::Positions(edits),
        })
    }

    fn fit_group(&self, path: &str, selected: &BTreeSet<usize>) -> Result<ArrangementDraft> {
        let index = selected
            .first()
            .copied()
            .filter(|&i| selected.len() == 1 && matches!(self.nodes[i].kind, Kind::Group { .. }))
            .ok_or("Выберите одну группу")?;
        let original = Geometry::from(&self.nodes[index]);
        let contents: BTreeSet<_> = self
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| (i != index && original.contains(n.into())).then_some(i))
            .collect();
        if contents.is_empty() {
            return Err("В группе нет целиком вложенных объектов".into());
        }
        let next = self.group_bounds(&contents)?;
        if next == original {
            return Err("Рамка уже соответствует содержимому".into());
        }
        let member = Member {
            index,
            id: self.nodes[index].id.clone(),
            original,
        };
        Ok(ArrangementDraft {
            path: path.to_owned(),
            rev: self.revision.clone(),
            summary: format!(
                "Объектов внутри · {} · Изменится только рамка группы",
                contents.len()
            ),
            change: Change::Positions(vec![(member, next)]),
        })
    }

    fn reset_anchors(
        &self,
        path: &str,
        selected: &BTreeSet<usize>,
        internal: bool,
    ) -> Result<ArrangementDraft> {
        if selected.is_empty() {
            return Err("Выберите карточку или группу".into());
        }
        let mut members = self
            .group_contents(selected)
            .ok_or("Выделение изменилось")?;
        let nested = members.len();
        members.extend(selected.iter().copied());
        let included = |id: &str| self.index.get(id).is_some_and(|i| members.contains(i));
        let mut changes = Vec::new();
        let mut sides = 0;
        for (index, edge) in self.edges.iter().enumerate() {
            let from = included(&edge.from_node);
            let to = included(&edge.to_node);
            if internal && !(from && to) {
                continue;
            }
            let from = from && edge.from_side.is_some();
            let to = to && edge.to_side.is_some();
            if from || to {
                sides += usize::from(from) + usize::from(to);
                changes.push(AnchorReset {
                    index,
                    id: edge.id.clone(),
                    from,
                    to,
                });
            }
        }
        if changes.is_empty() {
            return Err("Нет заданных вручную сторон для этих связей".into());
        }
        let scope = if internal {
            "Внутренние связи"
        } else {
            "Концы связей на выделенных объектах"
        };
        Ok(ArrangementDraft {
            path: path.into(),
            rev: self.revision.clone(),
            summary: format!(
                "{scope} · {} связей · {sides} креплений\nВложенных объектов вне выделения · {nested}",
                changes.len()
            ),
            change: Change::Anchors(changes),
        })
    }

    pub fn arrange_selection(
        &self,
        path: &str,
        selected: &BTreeSet<usize>,
        mode: Arrangement,
    ) -> Result<ArrangementDraft> {
        use Arrangement::*;
        let horizontal = matches!(mode, Left | CenterX | Right | SpaceX);
        let distribute = matches!(mode, SpaceX | SpaceY);
        if selected.iter().any(|&i| i >= self.nodes.len()) {
            return Err("Выделение изменилось".into());
        }
        if matches!(mode, AutoInternal | AutoSelectedEnds) {
            return self.reset_anchors(path, selected, mode == AutoInternal);
        }
        if mode == FitGroup {
            return self.fit_group(path, selected);
        }
        if matches!(mode, EqualWidth | EqualHeight | EqualSize) {
            return self.equalize_dimensions(path, selected, mode);
        }
        if matches!(mode, Front | Forward | Backward | Back) {
            return self.arrange_layers(path, selected, mode);
        }
        let rects: Vec<_> = self.nodes.iter().map(Geometry::from).collect();
        let groups: Vec<_> = selected
            .iter()
            .copied()
            .filter(|&i| matches!(self.nodes[i].kind, Kind::Group { .. }))
            .collect();
        // Only outer selected groups participate in the layout. Their contents move rigidly.
        let mut roots: Vec<_> = selected
            .iter()
            .copied()
            .filter(|&i| {
                !groups.iter().any(|&g| {
                    g != i
                        && rects[g].contains(rects[i])
                        && (rects[g] != rects[i]
                            || !matches!(self.nodes[i].kind, Kind::Group { .. })
                            || g < i)
                })
            })
            .collect();
        if roots.len() < 2 {
            return Err("Нужны хотя бы две независимые карточки или группы".into());
        }
        if distribute && roots.len() < 3 {
            return Err("Для равных интервалов нужны три независимые карточки или группы".into());
        }
        let start = |i: usize| i64::from(if horizontal { rects[i].x } else { rects[i].y });
        let size = |i: usize| {
            i64::from(if horizontal {
                rects[i].width
            } else {
                rects[i].height
            })
        };
        let packed = match mode {
            FlowRight | FlowDown => Some(flow::plan(self, &rects, &roots, mode == FlowDown)?),
            _ => packing(&rects, &mut roots, mode),
        };
        if packed.is_none() {
            roots.sort_by_key(|&i| (start(i), i));
        }
        let min = start(roots[0]);
        let max = roots.iter().map(|&i| start(i) + size(i)).max().unwrap();
        let gaps = roots.len() as i64 - 1;
        let free = max - min - roots.iter().map(|&i| size(i)).sum::<i64>();
        // Keep the outside bounds when possible, otherwise extend with a visible gap.
        let space = if free < 0 { 24 * gaps } else { free };
        let mut offset = min;
        let mut shifts = vec![None; rects.len()];
        for (rank, &root) in roots.iter().enumerate() {
            let shift = if let Some(layout) = &packed {
                layout.shifts[rank]
            } else {
                let target = match mode {
                    Left | Top => min,
                    CenterX | CenterY => (min + max - size(root)).div_euclid(2),
                    Right | Bottom => max - size(root),
                    SpaceX | SpaceY => offset + (space * rank as i64 + gaps / 2) / gaps,
                    _ => return Err("Неверный режим выравнивания".into()),
                };
                offset += size(root);
                let shift = target - start(root);
                if horizontal { (shift, 0) } else { (0, shift) }
            };
            let group = matches!(self.nodes[root].kind, Kind::Group { .. });
            let mut assign = |i: usize| -> Result<()> {
                if shifts[i].replace(shift).is_some_and(|prev| prev != shift) {
                    return Err("Карточка входит в две группы с разным смещением. Выделите группы по отдельности".into());
                }
                Ok(())
            };
            if group {
                for (i, &rect) in rects.iter().enumerate() {
                    if rects[root].contains(rect) {
                        assign(i)?
                    }
                }
            } else {
                assign(root)?
            }
        }
        let mut moves = Vec::new();
        for (index, shift) in shifts.into_iter().enumerate() {
            let Some((dx, dy)) = shift.filter(|&d| d != (0, 0)) else {
                continue;
            };
            let original = rects[index];
            let next = original
                .translated(dx, dy)
                .ok_or("Результат выходит за границы холста")?;
            moves.push((
                Member {
                    index,
                    id: self.nodes[index].id.clone(),
                    original,
                },
                next,
            ));
        }
        if moves.is_empty() {
            return Err("Карточки уже расположены так".into());
        }
        let extra = moves
            .iter()
            .filter(|(member, _)| !selected.contains(&member.index))
            .count();
        let mut summary = format!("Переместятся · {}", moves.len());
        if let Some(layout) = packed {
            summary.push_str(&format!(
                "\nСтолбцов · {} · Строк · {} · Интервал · {PACK_GAP} ед.",
                layout.columns, layout.rows
            ));
        }
        if extra > 0 {
            summary.push_str(&format!("\nИз них внутри групп вне выделения · {extra}"));
        }
        if distribute && free < 0 {
            let direction = if horizontal {
                "вправо"
            } else {
                "вниз"
            };
            summary.push_str(&format!("\nВ исходных границах места не хватает. Область расширится {direction} на {} ед. Интервал составит 24 ед.",space-free));
        }
        Ok(ArrangementDraft {
            summary,
            path: path.to_owned(),
            rev: self.revision.clone(),
            change: Change::Positions(moves),
        })
    }
}
impl Vault {
    pub fn plan_arrangement(&self, d: &ArrangementDraft) -> Result<CardPlan> {
        let raw = self.read_canvas_revision(&d.path, &d.rev)?;
        let moves = match &d.change {
            Change::Anchors(resets) => {
                let targets = resets.iter().map(|r| r.index).collect();
                let (cursor, mut expected) = Cursor::parse(&raw, "edges", targets)?;
                let mut edits = Vec::new();
                let mut token = d.summary.clone();
                for r in resets {
                    let edge = expected["edges"]
                        .get_mut(r.index)
                        .filter(|e| e["id"] == r.id)
                        .ok_or("Связь изменилась")?;
                    let before = connection::endpoints(edge);
                    cursor.clear_sides(r.index, edge, r.from, r.to, &mut edits)?;
                    token.push_str(&format!(
                        "\n{:?} · {} ⇒ {}",
                        r.id,
                        before,
                        connection::endpoints(edge)
                    ));
                }
                return cursor.finish(&d.path, &d.rev, edits, expected, token);
            }
            Change::Layers(order) => return plan_layers(&raw, d, order),
            Change::Positions(moves) => moves,
        };
        let targets = moves.iter().map(|(m, _)| m.index).collect();
        let (mut cursor, mut expected) = Cursor::parse(&raw, "nodes", targets)?;
        let original = geometry_snapshot(&expected)?;
        let mut token = d.summary.clone();
        let mut edits = Vec::new();
        for (member, next) in moves {
            cursor.move_member(member, *next, &mut expected, &mut edits, &mut token)?;
        }
        let impact = arrangement_impact(&original, &expected)?;
        let mut plan = cursor.finish(&d.path, &d.rev, edits, expected, token)?;
        plan.arrangement = Some(Box::new(impact));
        Ok(plan)
    }
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArrangementImpact {
    pub new_overlaps: usize,
    pub stationary_overlaps: usize,
    pub entries: usize,
    pub exits: usize,
    pub overlap_examples: Vec<[String; 2]>,
    pub entry_examples: Vec<[String; 2]>,
    pub exit_examples: Vec<[String; 2]>,
}

pub(super) fn sample_pair(out: &mut Vec<[String; 2]>, a: &str, b: &str) {
    if out.len() < 3 && [a, b].iter().all(|id| !id.is_empty() && id.len() <= 256) {
        out.push([a.to_owned(), b.to_owned()]);
    }
}

pub(super) fn geometry_snapshot(canvas: &Value) -> Result<Vec<Geometry>> {
    use serde::Deserialize;
    canvas["nodes"]
        .as_array()
        .ok_or("Нет массива карточек")?
        .iter()
        .map(|node| Geometry::deserialize(node).map_err(err))
        .collect()
}

pub(super) fn arrangement_impact(
    original: &[Geometry],
    expected: &Value,
) -> Result<ArrangementImpact> {
    compare_geometry(expected, Some(original), 0..0)
}

/// Compare a contiguous block of inserted nodes only against the destination.
/// Relationships inside a pasted fragment are inherited, not newly created.
pub(super) fn insertion_impact(
    expected: &Value,
    first: usize,
    count: usize,
) -> Result<ArrangementImpact> {
    compare_geometry(expected, None, first..first + count)
}

fn compare_geometry(
    expected: &Value,
    original: Option<&[Geometry]>,
    inserted: std::ops::Range<usize>,
) -> Result<ArrangementImpact> {
    let after = geometry_snapshot(expected)?;
    if original.is_some_and(|old| old.len() != after.len()) || inserted.end > after.len() {
        return Err("Изменился набор карточек".into());
    }
    let groups: Vec<_> = (0..after.len())
        .map(|i| expected["nodes"][i]["type"] == "group")
        .collect();
    let sample = |out: &mut Vec<[String; 2]>, a: usize, b: usize| {
        if out.len() < 3 {
            let ids = [a, b].map(|i| expected["nodes"][i]["id"].as_str().unwrap_or_default());
            sample_pair(out, ids[0], ids[1]);
        }
    };
    let mut report = ArrangementImpact::default();
    let mut compare = |i: usize, j: usize| {
        let stationary = original.is_none_or(|old| old[j] == after[j]);
        let was = original.is_some_and(|old| old[i].overlaps(old[j]));
        let now = after[i].overlaps(after[j]);
        if !was && !now {
            return;
        }
        let mut old_collision = was;
        let mut new_collision = now;
        for (group, child) in [(i, j), (j, i)] {
            if !groups[group] {
                continue;
            }
            let inside = original.is_some_and(|old| old[group].contains(old[child]));
            let stays = after[group].contains(after[child]);
            old_collision &= !inside;
            new_collision &= !stays;
            if inside && !stays {
                report.exits += 1;
                sample(&mut report.exit_examples, child, group);
            } else if !inside && stays {
                report.entries += 1;
                sample(&mut report.entry_examples, child, group);
            }
        }
        if new_collision && !old_collision {
            report.new_overlaps += 1;
            report.stationary_overlaps += usize::from(stationary);
            sample(&mut report.overlap_examples, i, j);
        }
    };
    let Some(original) = original else {
        for i in inserted.clone() {
            for j in (0..inserted.start).chain(inserted.end..after.len()) {
                compare(i, j);
            }
        }
        return Ok(report);
    };
    // Members translated together keep their spatial relations. A resize always
    // gets its own bucket, even if its origin followed the same translation.
    let mut translations = std::collections::BTreeMap::new();
    let mut prior = Vec::new();
    for (i, (&old, &new)) in original.iter().zip(&after).enumerate() {
        if old == new {
            prior.push(i);
            continue;
        }
        let resized = (old.width, old.height) != (new.width, new.height);
        let key = (
            i64::from(new.x) - i64::from(old.x),
            i64::from(new.y) - i64::from(old.y),
            resized.then_some(i),
        );
        translations.entry(key).or_insert_with(Vec::new).push(i);
    }
    for bucket in translations.into_values() {
        for &i in &bucket {
            for &j in &prior {
                compare(i, j);
            }
        }
        prior.extend(bucket);
    }
    Ok(report)
}

fn plan_layers(raw: &str, d: &ArrangementDraft, order: &[usize]) -> Result<CardPlan> {
    let (mut cursor, mut expected) = Cursor::parse(raw, "objects", HashSet::new())?;
    let spans = &cursor.objects[0];
    let nodes = expected["nodes"]
        .as_array_mut()
        .ok_or("Нет массива карточек")?;
    if nodes.len() != order.len() || spans.len() != order.len() {
        return Err("Изменился набор карточек".into());
    }
    let mut rank = vec![usize::MAX; order.len()];
    let mut original = std::mem::take(nodes);
    let mut edits = Vec::new();
    for (new, &old) in order.iter().enumerate() {
        if old >= order.len() || rank[old] != usize::MAX {
            return Err("Неверный порядок карточек".into());
        }
        rank[old] = new;
        nodes.push(original[old].take());
        // Move exact JSON values, leaving commas, whitespace and BOM in place.
        if new != old {
            edits.push((spans[new].clone(), raw[spans[old].clone()].to_owned()));
        }
    }
    // Only the nodes array was permuted. Match opaque members in the new
    // owner order, preserving their original order and bytes within each node.
    let is_node = |field: &super::fields::Field<'_>| matches!(field.owner, Some((0, _)));
    if let Some(first) = cursor.extra.iter().position(is_node) {
        let count = cursor.extra[first..]
            .iter()
            .take_while(|f| is_node(f))
            .count();
        cursor.extra[first..first + count].sort_by_key(|f| f.owner.map(|(_, index)| rank[index]));
    }
    cursor.finish(&d.path, &d.rev, edits, expected, d.summary.clone())
}

#[cfg(test)]
mod anchor_tests {
    use super::*;

    #[test]
    fn automatic_endpoints_respect_group_boundaries_and_extension_review() {
        let dir = tempfile::tempdir().unwrap();
        let path = "Auto.canvas";
        let file = dir.path().join(path);
        let raw = r#"{"nodes":[
{"id":"g","type":"group","x":0,"y":0,"width":200,"height":200},
{"id":"a","type":"text","text":"nested","x":30,"y":30,"width":70,"height":60},
{"id":"b","type":"text","text":"other","x":400,"y":10,"width":100,"height":100}],
"edges":[
{"id":"inside","fromNode":"g","toNode":"a","fromSide":"left","toSide":"right","extension":{"x":1}},
{"id":"out","fromNode":"a","toNode":"b","fromSide":"bottom","toSide":"left","label":"keep","toEnd":"none"},
{"id":"in","fromNode":"b","toNode":"a","fromSide":"right","toSide":"top"}]}"#;
        std::fs::write(&file, raw).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let board = v.board(path).unwrap();
        let selected = BTreeSet::from([0usize]);
        let internal = board
            .arrange_selection(path, &selected, Arrangement::AutoInternal)
            .unwrap();
        assert_eq!(internal.anchor_counts(), Some((1, 2)));
        let plan = v.plan_arrangement(&internal).unwrap();
        let expected = raw.replace(r#","fromSide":"left","toSide":"right""#, "");
        assert_eq!(plan.replacement, expected);
        assert!(!plan.extra.is_empty());
        assert!(v.apply_card(&plan, false).is_err());

        let all = board
            .arrange_selection(path, &selected, Arrangement::AutoSelectedEnds)
            .unwrap();
        assert_eq!(all.anchor_counts(), Some((3, 4)));
        let plan = v.plan_arrangement(&all).unwrap();
        let expected = expected
            .replace(r#","fromSide":"bottom""#, "")
            .replace(r#","toSide":"top""#, "");
        assert_eq!(plan.replacement, expected);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), raw);
        std::fs::write(&file, format!("{raw}\n")).unwrap();
        assert!(v.plan_arrangement(&all).is_err());
    }
}
