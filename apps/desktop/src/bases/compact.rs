//! Read-only Kanban layout shared by hover previews and Canvas nodes.
use super::*;
use std::collections::BTreeMap;

// Keys stay absolute so page boundaries never change link or row identities.
#[derive(Default, serde::Serialize)]
pub(crate) struct EmptyLanes {
    labels: BTreeMap<usize, Vec<String>>,
    omitted: BTreeMap<usize, usize>,
}

impl EmptyLanes {
    pub(crate) fn capture(table: &vault::bases::Table, start: usize, end: usize) -> Self {
        let mut result = Self::default();
        if !table.kanban || table.empty_group_count() == 0 {
            return result;
        }
        let mut remaining = 128;
        for i in start..end + usize::from(end == table.rows.len()) {
            let groups = table.empty_groups_before(i);
            let take = groups.len().min(remaining);
            if groups.len() > take {
                result.omitted.insert(i, groups.len() - take);
            }
            if take == 0 {
                continue;
            }
            let labels = groups
                .take(take)
                .map(|name| {
                    let mut chars = name.chars();
                    let mut label = chars
                        .by_ref()
                        .take(80)
                        .collect::<String>()
                        .replace(['\n', '\r', '\t'], " ");
                    if chars.next().is_some() {
                        label.push('…');
                    }
                    label
                })
                .collect();
            remaining -= take;
            result.labels.insert(i, labels);
        }
        result
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.labels.is_empty() && self.omitted.is_empty()
    }
    pub(crate) fn page(&self, start: usize, end: usize, total: usize) -> serde_json::Value {
        let bounds = start..end + usize::from(end == total);
        let labels = self
            .labels
            .range(bounds.clone())
            .collect::<BTreeMap<_, _>>();
        let omitted = self.omitted.range(bounds).collect::<BTreeMap<_, _>>();
        serde_json::json!({"labels":labels,"omitted":omitted})
    }
}

pub(crate) struct Grid<'a> {
    root: Div,
    column: Option<Div>,
    count: usize,
    width: Option<f32>,
    gap: f32,
    empty: &'a EmptyLanes,
}
impl<'a> Grid<'a> {
    pub(crate) fn new(root: Div, width: Option<f32>, gap: f32, empty: &'a EmptyLanes) -> Self {
        Self {
            root: root.when(width.is_some(), |d| {
                d.flex().flex_row().items_start().gap(px(gap))
            }),
            column: None,
            count: 0,
            width,
            gap,
            empty,
        }
    }
    fn flush(mut self) -> Self {
        if let Some(column) = self.column.take() {
            self.root = self.root.child(column);
            self.count += 1;
        }
        self
    }
    pub(crate) fn boundary(mut self, i: usize, desk: &Desk, line: f32) -> Self {
        let Some(width) = self.width else { return self };
        self = self.flush();
        let lang = desk.appearance.language;
        let labels = self.empty.labels.get(&i).into_iter().flatten().map(|name| {
            let title = if name.is_empty() {
                lang.text("Без значения", "No value")
            } else {
                name.as_str()
            };
            format!("{title} (0)")
        });
        let extra = self
            .empty
            .omitted
            .get(&i)
            .map(|n| format!("+{n} · {}", lang.text("Пустые колонки", "Empty columns")));
        for label in labels.chain(extra) {
            self.root = self.root.child(
                div()
                    .flex_none()
                    .w(px(width))
                    .h(px(line))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .px_1()
                    .bg(desk.selected())
                    .child(label),
            );
            self.count += 1;
        }
        self
    }
    pub(crate) fn child(mut self, item: impl IntoElement) -> Self {
        if let Some(width) = self.width {
            let col = self.column.take().unwrap_or_else(|| {
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(width))
                    .gap(px(self.gap))
            });
            self.column = Some(col.child(item));
        } else {
            self.root = self.root.child(item);
        }
        self
    }
    pub(crate) fn finish(self) -> (Div, Option<f32>) {
        let grid = self.flush();
        let width = grid
            .width
            .map(|w| grid.count as f32 * w + grid.count.saturating_sub(1) as f32 * grid.gap);
        (
            grid.root.when_some(width, |d, w| d.w(px(w)).flex_none()),
            width,
        )
    }
}
