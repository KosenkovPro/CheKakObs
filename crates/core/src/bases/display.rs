//! Presentation only. Formatting must never change a sort key, source value or edit.
type SavedCsvDisplay<'a> = (CsvSeparator, bool, &'a [(usize, CellFormat)]);

use super::{Row, scalar::Scalar};
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CellFormat {
    #[default]
    Original,
    Grouped,
    Integer,
    #[serde(rename = "decimal2")]
    Decimal,
    Percent,
    Date,
    DateTime,
    Checkbox,
}

impl CellFormat {
    pub const ALL: [Self; 8] = [
        Self::Original,
        Self::Grouped,
        Self::Integer,
        Self::Decimal,
        Self::Percent,
        Self::Date,
        Self::DateTime,
        Self::Checkbox,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Grouped => "grouped",
            Self::Integer => "integer",
            Self::Decimal => "decimal2",
            Self::Percent => "percent",
            Self::Date => "date",
            Self::DateTime => "dateTime",
            Self::Checkbox => "checkbox",
        }
    }

    pub fn display(self, row: &Row, column: usize) -> Option<String> {
        let raw = row.cells.get(column)?;
        match self {
            Self::Original => None,
            Self::Checkbox => Some(if row.checkbox(column)? { "☑" } else { "☐" }.to_owned()),
            Self::Date | Self::DateTime => {
                if raw.len() > 128 || row.link_cells.contains_key(&column) {
                    return None;
                }
                let ms = row.scalars.get(column)?.date(raw)?;
                let local = jiff::Timestamp::from_millisecond(ms)
                    .ok()?
                    .to_zoned(jiff::tz::TimeZone::system());
                let pattern = if self == Self::Date || raw.trim().len() == 10 {
                    "%d.%m.%Y"
                } else {
                    "%d.%m.%Y %H:%M:%S"
                };
                Some(local.strftime(pattern).to_string())
            }
            Self::Grouped => {
                // Preserve digits even when the JSON integer is wider than f64 precision.
                let Scalar::Number(_) = row.scalars.get(column)? else {
                    return None;
                };
                let digits = raw.strip_prefix('-').unwrap_or(raw);
                let end = digits.find(['.', 'e', 'E']).unwrap_or(digits.len());
                if end <= 3 || !digits[..end].bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let mut out = String::with_capacity(raw.len() + end);
                if raw.starts_with('-') {
                    out.push('-')
                }
                for (i, c) in digits[..end].chars().enumerate() {
                    if i != 0 && (end - i) % 3 == 0 {
                        out.push('\u{202f}')
                    }
                    out.push(c);
                }
                out.push_str(&digits[end..]);
                Some(out)
            }
            Self::Integer | Self::Decimal | Self::Percent => {
                let n = row.cell_number(column)?;
                let value = if self == Self::Percent { n * 100. } else { n };
                if !value.is_finite() || value.abs() >= 9_007_199_254_740_992. {
                    return None;
                }
                Some(match self {
                    Self::Integer => format!("{value:.0}"),
                    Self::Percent => format!("{value:.2}%"),
                    _ => format!("{value:.2}"),
                })
            }
        }
    }

    pub fn text(self, row: &Row, column: usize) -> Cow<'_, str> {
        self.display(row, column)
            .map(Cow::Owned)
            .unwrap_or_else(|| Cow::Borrowed(row.cells.get(column).map_or("", String::as_str)))
    }
}

// Workspace data only. Bind numeric slots to the complete definition, including
// the order of its views. Never store cell values or property names in layouts.
use super::{CsvSeparator, Document, Presentation};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedDisplay {
    pub(super) revision: String,
    pub(super) views: Vec<ViewDisplay>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ViewDisplay {
    pub index: usize,
    pub separator: CsvSeparator,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub formatted: bool,
    pub columns: Vec<(usize, CellFormat)>,
}

impl ViewDisplay {
    pub(super) fn changed(&self) -> bool {
        self.formatted || !self.columns.is_empty() || self.separator != CsvSeparator::Comma
    }
}

impl SavedDisplay {
    pub(crate) fn valid(&self) -> bool {
        self.revision.len() == 64
            && self.revision.bytes().all(|b| b.is_ascii_hexdigit())
            && (1..=128).contains(&self.views.len())
            && self
                .views
                .windows(2)
                .all(|pair| pair[0].index < pair[1].index)
            && self.views.iter().all(|v| {
                v.index < 128
                    && v.changed()
                    && v.columns.len() <= 64
                    && v.columns.windows(2).all(|pair| pair[0].0 < pair[1].0)
                    && v.columns
                        .iter()
                        .all(|&(i, format)| i < 64 && format != CellFormat::Original)
            })
    }
}

impl Document {
    /// Content identity shared by every view of the same Base definition.
    pub fn display_revision(&self) -> &str {
        &self.display_revision
    }

    pub fn capture_display(
        &self,
        state: &mut crate::BaseState,
        separator: CsvSeparator,
        format: impl Fn(usize) -> CellFormat,
    ) {
        self.capture_csv_display(state, separator, false, format);
    }

    pub fn capture_csv_display(
        &self,
        state: &mut crate::BaseState,
        separator: CsvSeparator,
        formatted: bool,
        format: impl Fn(usize) -> CellFormat,
    ) {
        let Some((_, index)) = self.origin.as_ref() else {
            return;
        };
        let Ok(table) = self.table.as_ref() else {
            return;
        };
        if *index != state.view || *index >= 128 {
            return;
        }
        let mut views = state
            .display
            .take()
            .filter(|saved| saved.revision == self.display_revision)
            .map(|saved| saved.views)
            .unwrap_or_default();
        views.retain(|v| v.index != *index);
        let mut current = ViewDisplay {
            index: *index,
            separator,
            formatted: formatted && table.presentation == Presentation::Table,
            columns: Vec::new(),
        };
        if table.presentation == Presentation::Table {
            for i in 0..table.headers.len() {
                let mode = format(i);
                if mode != CellFormat::Original {
                    current.columns.push((i, mode))
                }
            }
        }
        if current.changed() {
            views.push(current);
            views.sort_unstable_by_key(|v| v.index);
        }
        if !views.is_empty() {
            state.display = Some(SavedDisplay {
                revision: self.display_revision.clone(),
                views,
            });
        }
    }

    pub fn restored_display<'a>(
        &self,
        saved: &'a SavedDisplay,
    ) -> Option<(CsvSeparator, &'a [(usize, CellFormat)])> {
        self.restored_csv_display(saved)
            .map(|(separator, _, columns)| (separator, columns))
    }

    pub fn restored_csv_display<'a>(&self, saved: &'a SavedDisplay) -> Option<SavedCsvDisplay<'a>> {
        let (_, index) = self.origin.as_ref()?;
        let table = self.table.as_ref().ok()?;
        if saved.revision != self.display_revision || !saved.valid() {
            return None;
        }
        let view = saved.views.iter().find(|v| v.index == *index)?;
        if view
            .columns
            .iter()
            .any(|&(i, _)| table.column_key(i).is_none())
            || ((view.formatted || !view.columns.is_empty())
                && table.presentation != Presentation::Table)
        {
            return None;
        }
        Some((view.separator, view.formatted, &view.columns))
    }
}
