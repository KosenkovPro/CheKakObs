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
}

pub struct ArrangementDraft {
    path: String,
    rev: String,
    moves: Vec<(Member, Geometry)>,
    summary: String,
}

impl Board {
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
            moves,
        })
    }
}
impl Vault {
    pub fn plan_arrangement(&self, d: &ArrangementDraft) -> Result<CardPlan> {
        let raw = self.read_canvas_revision(&d.path, &d.rev)?;
        let targets = d.moves.iter().map(|(m, _)| m.index).collect();
        let (mut cursor, mut expected) = Cursor::parse(&raw, "nodes", targets)?;
        let mut token = d.summary.clone();
        let mut edits = Vec::new();
        for (member, next) in &d.moves {
            cursor.move_member(member, *next, &mut expected, &mut edits, &mut token)?;
        }
        cursor.finish(&d.path, &d.rev, edits, expected, token)
    }
}
