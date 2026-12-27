use super::*;
use std::collections::BTreeSet;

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
    Front,
    Forward,
    Backward,
    Back,
}

enum Change {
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
        roots.sort_by_key(|&i| (start(i), i));
        let min = start(roots[0]);
        let max = roots.iter().map(|&i| start(i) + size(i)).max().unwrap();
        let gaps = roots.len() as i64 - 1;
        let free = max - min - roots.iter().map(|&i| size(i)).sum::<i64>();
        // Keep the outside bounds when possible, otherwise extend with a visible gap.
        let space = if free < 0 { 24 * gaps } else { free };
        let mut offset = min;
        let mut shifts = vec![None; rects.len()];
        for (rank, &root) in roots.iter().enumerate() {
            let target = match mode {
                Left | Top => min,
                CenterX | CenterY => (min + max - size(root)).div_euclid(2),
                Right | Bottom => max - size(root),
                SpaceX | SpaceY => offset + (space * rank as i64 + gaps / 2) / gaps,
                _ => return Err("Неверный режим выравнивания".into()),
            };
            offset += size(root);
            let shift = target - start(root);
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
            let Some(delta) = shift.filter(|&d| d != 0) else {
                continue;
            };
            let original = rects[index];
            let (dx, dy) = if horizontal { (delta, 0) } else { (0, delta) };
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
            Change::Layers(order) => return plan_layers(&raw, d, order),
            Change::Positions(moves) => moves,
        };
        let targets = moves.iter().map(|(m, _)| m.index).collect();
        let (mut cursor, mut expected) = Cursor::parse(&raw, "nodes", targets)?;
        let mut token = d.summary.clone();
        let mut edits = Vec::new();
        for (member, next) in moves {
            cursor.move_member(member, *next, &mut expected, &mut edits, &mut token)?;
        }
        cursor.finish(&d.path, &d.rev, edits, expected, token)
    }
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
