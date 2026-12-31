use super::structure;
use crate::{FormatEdit, Result, properties, reading, references};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TaskAction {
    Complete,
    Reopen,
    Toggle,
    NextOpen,
    PreviousOpen,
    SelectOpen,
    NextDone,
    PreviousDone,
    SelectDone,
    NextCustom,
    PreviousCustom,
    SelectCustom,
    SelectStatuses,
}

impl TaskAction {
    pub fn is_jump(self) -> bool {
        matches!(
            self,
            Self::NextOpen
                | Self::PreviousOpen
                | Self::NextDone
                | Self::PreviousDone
                | Self::NextCustom
                | Self::PreviousCustom
        )
    }

    pub fn changes_text(self) -> bool {
        matches!(self, Self::Complete | Self::Reopen | Self::Toggle)
    }
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskSummary {
    open: usize,
    done: usize,
    custom: usize,
    selected_custom: usize,
    next_custom_line: Option<usize>,
    previous_custom_line: Option<usize>,
    selected_open: usize,
    selected_done: usize,
    next_open_line: Option<usize>,
    previous_open_line: Option<usize>,
    next_done_line: Option<usize>,
    previous_done_line: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Open,
    Done,
    Custom,
}

struct Marker {
    row: usize,
    at: usize,
    kind: Kind,
    width: usize,
    selected: bool,
}

struct Inventory {
    markers: Vec<Marker>,
    head: usize,
}

impl Inventory {
    fn new(src: &str, selections: &[(Range<usize>, bool)]) -> Result<Self> {
        let (primary, backwards) = selections.first().ok_or("Нет курсора")?;
        let starts: Vec<_> = std::iter::once(0)
            .chain(src.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let row_at = |pos| starts.partition_point(|&s| s <= pos) - 1;
        let mut spans = Vec::with_capacity(selections.len());
        for (r, _) in selections {
            src.get(r.clone()).ok_or("Выделение изменилось")?;
            spans.push((row_at(r.start), row_at(r.end - usize::from(!r.is_empty()))));
        }
        spans.sort_unstable();
        let head = row_at(if *backwards {
            primary.start
        } else {
            primary.end
        });
        let base = src.len() - properties::body(src).len();
        let line = |row: usize| {
            src[starts[row]..starts.get(row + 1).copied().unwrap_or(src.len())]
                .trim_end_matches(['\r', '\n'])
        };
        let parsed = structure(src, base, &starts, line).ok_or("Проверьте структуру списка")?;
        let visible = references::mask_code(src);
        let mut markers = Vec::new();
        let mut span = 0;
        for (row, _, offset, status) in reading::task_rows(src, &visible) {
            if !parsed
                .items
                .get(&row)
                .is_some_and(|item| item.task.is_some())
            {
                continue;
            }
            let at = starts[row] + offset;
            while spans.get(span).is_some_and(|(_, end)| *end < row) {
                span += 1;
            }
            let selected = spans.get(span).is_some_and(|(start, _)| *start <= row);
            markers.push(Marker {
                row,
                at,
                kind: match status {
                    ' ' => Kind::Open,
                    'x' | 'X' => Kind::Done,
                    _ => Kind::Custom,
                },
                width: status.len_utf8(),
                selected,
            });
        }
        Ok(Self { markers, head })
    }

    fn adjacent(&self, forward: bool, kind: Kind) -> Option<&Marker> {
        let i = self
            .markers
            .partition_point(|m| m.row < self.head || (forward && m.row == self.head));
        let (left, right) = self.markers.split_at(i);
        if forward {
            right.iter().chain(left).find(|m| m.kind == kind)
        } else {
            left.iter()
                .rev()
                .chain(right.iter().rev())
                .find(|m| m.kind == kind)
        }
    }
}

pub fn task_summary(src: &str, selections: &[(Range<usize>, bool)]) -> Result<TaskSummary> {
    let list = Inventory::new(src, selections)?;
    let mut result = TaskSummary {
        next_open_line: list.adjacent(true, Kind::Open).map(|m| m.row + 1),
        previous_open_line: list.adjacent(false, Kind::Open).map(|m| m.row + 1),
        next_done_line: list.adjacent(true, Kind::Done).map(|m| m.row + 1),
        previous_done_line: list.adjacent(false, Kind::Done).map(|m| m.row + 1),
        next_custom_line: list.adjacent(true, Kind::Custom).map(|m| m.row + 1),
        previous_custom_line: list.adjacent(false, Kind::Custom).map(|m| m.row + 1),
        ..Default::default()
    };
    for m in list.markers {
        if m.kind == Kind::Custom {
            result.custom += 1;
            result.selected_custom += usize::from(m.selected);
        } else if m.kind == Kind::Done {
            result.done += 1;
            result.selected_done += usize::from(m.selected);
        } else {
            result.open += 1;
            result.selected_open += usize::from(m.selected);
        }
    }
    Ok(result)
}

pub fn edit_tasks(
    src: &str,
    selections: &[(Range<usize>, bool)],
    action: TaskAction,
) -> Result<FormatEdit> {
    use TaskAction::*;
    let list = Inventory::new(src, selections)?;
    let unchanged = |selections| FormatEdit {
        range: 0..0,
        text: String::new(),
        selections,
    };
    if !action.changes_text() {
        let (kind, missing) = match action {
            NextDone | PreviousDone | SelectDone => {
                (Some(Kind::Done), "В заметке нет выполненных задач")
            }
            NextCustom | PreviousCustom | SelectCustom => {
                (Some(Kind::Custom), "В заметке нет задач с особым статусом")
            }
            SelectStatuses => (None, "Выберите строки с задачами"),
            _ => (Some(Kind::Open), "В заметке нет незавершённых задач"),
        };
        if !action.is_jump() {
            let targets: Vec<_> = list
                .markers
                .iter()
                .filter_map(|m| {
                    let end = m.at + m.width;
                    match kind {
                        Some(k) => (m.kind == k).then_some((m.at - 1..end + 1, false)),
                        None => m.selected.then_some((m.at..end, false)),
                    }
                })
                .take(4097)
                .collect();
            if targets.is_empty() {
                return Err(missing.into());
            }
            if targets.len() > 4096 {
                return Err("Выбор превышает 4096 задач".into());
            }
            return Ok(unchanged(targets));
        }
        let at = list
            .adjacent(
                matches!(action, NextOpen | NextDone | NextCustom),
                kind.ok_or(missing)?,
            )
            .ok_or(missing)?
            .at;
        return Ok(unchanged(vec![(at..at, false)]));
    }
    let mut seen = false;
    let mut start = None;
    let mut cursor = 0;
    let mut text = String::new();
    for m in list
        .markers
        .into_iter()
        .filter(|m| m.selected && m.kind != Kind::Custom)
    {
        seen = true;
        let done = if action == Toggle {
            m.kind == Kind::Open
        } else {
            action == Complete
        };
        if (m.kind == Kind::Done) == done {
            continue;
        }
        if start.is_some() {
            text.push_str(&src[cursor..m.at]);
        } else {
            start = Some(m.at);
        }
        text.push(if done { 'x' } else { ' ' });
        cursor = m.at + 1;
    }
    if !seen {
        return Err("Выберите строки с обычными флажками задач".into());
    }
    let Some(start) = start else {
        return Ok(unchanged(selections.to_vec()));
    };
    let edit = FormatEdit {
        range: start..cursor,
        text,
        selections: selections.to_vec(),
    };
    if !edit.body_only(src) {
        return Err("Изменение затрагивает свойства заметки".into());
    }
    Ok(edit)
}
