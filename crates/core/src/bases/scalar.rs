//! Keep the type alongside the sort key. Display text may hide a time zone,
//! a repeated local time or the distinction between seconds and numbers.
use super::{Result, Row, Value, temporal};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug)]
pub(super) enum Scalar {
    Number(f64),
    Instant(i64),
    Span { months: i32, elapsed: i64 },
    Text,
    Empty,
    Other,
}

impl Scalar {
    pub(super) fn read(value: &Value) -> Self {
        if let Some(n) = value.as_f64() {
            Self::Number(if n == 0. { 0. } else { n })
        } else if let Some(ms) = temporal::millis(value) {
            Self::Instant(ms)
        } else if let Some((months, elapsed)) = temporal::span_key(value) {
            Self::Span { months, elapsed }
        } else if super::expr::is_empty(value) {
            Self::Empty
        } else if value.is_string() {
            Self::Text
        } else {
            Self::Other
        }
    }

    pub(super) fn is_empty(self) -> bool {
        matches!(self, Self::Empty)
    }

    fn class(self) -> u8 {
        match self {
            Self::Number(_) => 0,
            Self::Instant(_) => 1,
            Self::Span { .. } => 2,
            Self::Text | Self::Empty | Self::Other => 3,
        }
    }

    pub(super) fn compare(self, a: &str, other: Self, b: &str) -> Ordering {
        match (self, other) {
            (Self::Number(x), Self::Number(y)) => x.total_cmp(&y),
            (Self::Instant(x), Self::Instant(y)) => x.cmp(&y),
            // Calendar spans are grouped by their month component. Within
            // each bucket, compare actual elapsed time instead of the label.
            (
                Self::Span {
                    months: m,
                    elapsed: x,
                },
                Self::Span {
                    months: n,
                    elapsed: y,
                },
            ) => (m, x).cmp(&(n, y)),
            _ => self.class().cmp(&other.class()).then_with(|| a.cmp(b)),
        }
    }

    pub(super) fn number(self) -> Option<f64> {
        if let Self::Number(n) = self {
            Some(n)
        } else {
            None
        }
    }

    pub(super) fn date(self, cell: &str) -> Option<i64> {
        match self {
            Self::Instant(ms) => Some(ms),
            Self::Text => temporal::millis(&temporal::parse(cell).ok()?),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Instant,
    Span(i32),
}

struct Bounds {
    unit: Unit,
    low: (i64, usize),
    high: (i64, usize),
}

// Retain the winning indices: a formula may need the original date-only
// marker or calendar components for a subsequent operation.
fn bounds(items: impl Iterator<Item = (usize, Scalar)>) -> Result<Option<Bounds>> {
    let mut result: Option<Bounds> = None;
    let mut mixed = false;
    for (index, key) in items {
        let (unit, ms) = match key {
            Scalar::Instant(ms) => (Unit::Instant, ms),
            Scalar::Span { months, elapsed } => (Unit::Span(months), elapsed),
            _ => {
                mixed = true;
                continue;
            }
        };
        let pair = (ms, index);
        let b = result.get_or_insert(Bounds {
            unit,
            low: pair,
            high: pair,
        });
        if unit != b.unit {
            return Err(match (unit, b.unit) {
                (Unit::Span(_), Unit::Span(_)) => {
                    "Для разных календарных месяцев укажите опорную дату в формуле"
                }
                _ => "В одном диапазоне нельзя смешивать даты и длительности",
            }
            .into());
        }
        if ms < b.low.0 {
            b.low = pair;
        }
        if ms > b.high.0 {
            b.high = pair;
        }
    }
    if mixed && result.is_some() {
        return Err("Для диапазона времени нужны только даты или только длительности".into());
    }
    Ok(result)
}

pub(super) fn temporal_extreme(values: &[Value], maximum: bool) -> Result<Option<Value>> {
    let items = values
        .iter()
        .enumerate()
        .filter(|(_, v)| !super::expr::is_empty(v))
        .map(|(i, v)| (i, Scalar::read(v)));
    Ok(bounds(items)?.map(|b| values[if maximum { b.high.1 } else { b.low.1 }].clone()))
}

/// None delegates to the numeric aggregate. Never treat a duration as a date.
pub(super) fn temporal_range(rows: &[Row], col: usize) -> Result<Option<String>> {
    let items = rows.iter().enumerate().filter_map(|(i, row)| {
        let cell = &row.cells[col];
        if row.scalars[col].is_empty() {
            return None;
        }
        let key = row.scalars[col];
        Some((
            i,
            match key {
                Scalar::Text => key.date(cell).map(Scalar::Instant).unwrap_or(key),
                _ => key,
            },
        ))
    });
    let Some(b) = bounds(items)? else {
        return Ok(None);
    };
    temporal::elapsed_text(
        b.high
            .0
            .checked_sub(b.low.0)
            .ok_or("Слишком большой диапазон времени")?,
    )
    .map(Some)
}
