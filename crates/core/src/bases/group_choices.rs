//! Manual grouping edits need the values hidden by the saved order and limit.
use super::{Document, Result, Value, views};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct GroupChoices {
    pub values: Vec<(Value, usize)>,
    pub incomplete: bool,
    #[serde(skip)]
    visible_limit: Option<usize>,
    #[serde(skip)]
    positions: BTreeMap<String, usize>,
    #[serde(skip)]
    bytes: usize,
}

impl Document {
    pub fn group_choices(&self) -> Option<&GroupChoices> {
        self.table
            .as_ref()
            .ok()
            .filter(|t| t.group_label.is_some())
            .map(|t| &t.group_choices)
    }
}

impl GroupChoices {
    pub(super) fn from_order(order: Option<&[Value]>) -> Self {
        let mut choices = Self::default();
        for value in order.unwrap_or_default() {
            choices.record(value, &views::rank_key(value), 0);
        }
        choices.visible_limit = order.map(|_| choices.values.len());
        choices
    }

    pub(super) fn visible(&self, index: usize) -> bool {
        index < self.visible_limit.unwrap_or(self.values.len())
    }

    pub(super) fn observe(&mut self, value: &Value, key: &Result<String>) -> Option<usize> {
        self.record(value, key, 1);
        self.positions.get(key.as_ref().ok()?).copied()
    }

    /// Keep the order seen by the user when switching from automatic grouping.
    pub(super) fn match_rows(&mut self, rows: &mut [super::Row]) {
        let mut positions = vec![usize::MAX; self.values.len()];
        for (i, row) in rows.iter().enumerate() {
            if let Some(first) = positions.get_mut(row.group_choice) {
                *first = (*first).min(i);
            }
        }
        let mut ordered: Vec<_> = std::mem::take(&mut self.values)
            .into_iter()
            .enumerate()
            .collect();
        ordered.sort_by_key(|(i, _)| positions[*i]);
        for (new, (old, value)) in ordered.into_iter().enumerate() {
            positions[old] = new;
            self.values.push(value);
        }
        for row in rows {
            if let Some(&next) = positions.get(row.group_choice) {
                row.group_choice = next;
            }
        }
        for index in self.positions.values_mut() {
            *index = positions[*index];
        }
    }

    /// Report the first invalid or repeated entry using the YAML planner's keys.
    pub fn invalid_entry(values: &[Value]) -> Option<usize> {
        let mut seen = std::collections::BTreeSet::new();
        values
            .iter()
            .position(|v| !views::rank_key(v).is_ok_and(|key| seen.insert(key)))
    }

    fn record(&mut self, value: &Value, key: &Result<String>, count: usize) {
        let Ok(key) = key else {
            self.incomplete = true;
            return;
        };
        if let Some(&i) = self.positions.get(key) {
            self.values[i].1 += count;
        } else if self.values.len() >= 1024 || self.bytes + key.len() > 32768 {
            self.incomplete = true;
        } else {
            self.bytes += key.len();
            self.positions.insert(key.clone(), self.values.len());
            self.values.push((value.clone(), count));
        }
    }

    pub fn index(&self, value: &Value) -> Option<usize> {
        self.positions.get(&views::rank_key(value).ok()?).copied()
    }

    /// Retain explicit empty groups and manual priorities when revealing hidden values.
    pub fn reveal_all(&self, order: &[Value]) -> Option<Vec<Value>> {
        if self.incomplete {
            return None;
        }
        let mut present = vec![false; self.values.len()];
        for value in order {
            if let Some(i) = self.index(value) {
                present[i] = true;
            }
        }
        let mut result = order.to_vec();
        result.extend(
            self.values
                .iter()
                .zip(present)
                .filter_map(
                    |((value, _), seen)| {
                        if seen { None } else { Some(value.clone()) }
                    },
                ),
        );
        Some(result)
    }
}

// Keep the absent-value caption for null alone. A quoted empty string
// and an empty array can be separate manual Kanban destinations.
pub(super) fn empty_caption(value: &Value) -> Option<&'static str> {
    match value {
        Value::String(s) if s.is_empty() => Some("\"\""),
        Value::Array(a) if a.is_empty() => Some("[]"),
        Value::Array(a) if a.len() == 1 && a[0].as_str() == Some("") => Some("[\"\"]"),
        Value::Array(a) if a.len() == 1 && a[0].is_null() => Some("[null]"),
        _ => None,
    }
}

#[derive(Debug)]
pub(super) struct EmptyGroup {
    choice: Option<usize>,
    before: usize,
    label: String,
}

impl super::Table {
    // Sort has already put matching rows in manual rank order. Detect
    // absent ranks before truncation, independently of the editor catalog.
    pub(super) fn place_empty_groups(&mut self, order: &[Value], limit: Option<usize>) {
        let visible = limit.unwrap_or(self.rows.len()).min(self.rows.len());
        let mut row = 0;
        for (rank, item) in order.iter().enumerate() {
            let start = row;
            while self.rows.get(row).is_some_and(|r| r.rank == Some(rank)) {
                row += 1;
            }
            if row == start {
                self.empty_groups.push(EmptyGroup {
                    choice: self.group_choices.index(item),
                    before: start.min(visible),
                    label: match item {
                        Value::String(label) if !label.is_empty() => label.clone(),
                        Value::Null => String::new(),
                        value => value.to_string(),
                    },
                });
            }
        }
    }

    pub fn empty_group_choice(&self, boundary: usize, offset: usize) -> Option<usize> {
        let start = self.empty_groups.partition_point(|g| g.before < boundary);
        let item = self.empty_groups.get(start.checked_add(offset)?)?;
        (item.before == boundary).then_some(item.choice)?
    }

    pub fn row_group_choice(&self, row: usize) -> Option<usize> {
        let choice = self.rows.get(row)?.group_choice;
        self.group_choices.values.get(choice).map(|_| choice)
    }

    /// The boundary at rows.len() holds trailing groups, including the
    /// case where a view contains only manually created empty groups.
    pub fn empty_groups_before(&self, boundary: usize) -> impl ExactSizeIterator<Item = &str> {
        let start = self.empty_groups.partition_point(|g| g.before < boundary);
        let rest = &self.empty_groups[start..];
        let count = rest.partition_point(|g| g.before == boundary);
        rest[..count].iter().map(|g| g.label.as_str())
    }

    /// Boundary of a manual group in the sorted, limited row set. Callers
    /// use the pre-limit count to distinguish empty groups from clipped rows.
    pub fn manual_group_boundary(&self, rank: usize) -> usize {
        self.rows
            .partition_point(|row| row.rank.is_some_and(|r| r < rank))
    }

    pub fn empty_group_count(&self) -> usize {
        self.empty_groups.len()
    }
}
