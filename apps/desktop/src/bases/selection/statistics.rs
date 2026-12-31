use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct Stats {
    cells: usize,
    empty: usize,
    numbers: usize,
    sum: f64,
    correction: f64,
    min: Option<f64>,
    max: Option<f64>,
}

impl Stats {
    fn add(&mut self, n: f64) {
        self.numbers += 1;
        self.min = Some(self.min.map_or(n, |v| v.min(n)));
        self.max = Some(self.max.map_or(n, |v| v.max(n)));
        // Neumaier summation keeps small terms across large cancellations.
        let next = self.sum + n;
        self.correction += if self.sum.abs() >= n.abs() {
            (self.sum - next) + n
        } else {
            (n - next) + self.sum
        };
        self.sum = next;
    }

    fn total(&self) -> Option<f64> {
        let value = self.sum + self.correction;
        (self.numbers > 0 && value.is_finite()).then_some(value)
    }

    pub(super) fn json(&self) -> Value {
        let sum = self.total();
        json!({
            "cells": self.cells, "empty": self.empty, "numbers": self.numbers,
            "sum": sum, "average": sum.map(|v| v / self.numbers as f64),
            "min": self.min, "max": self.max,
            "overflow": self.numbers > 0 && sum.is_none()
        })
    }

    pub(super) fn labels(&self, lang: vault::UiLanguage) -> Vec<String> {
        let mut labels = vec![
            format!("{} {}", lang.text("Ячеек", "Cells"), self.cells),
            format!("{} {}", lang.text("Пустых", "Empty"), self.empty),
            format!("{} {}", lang.text("Чисел", "Numbers"), self.numbers),
        ];
        let display = |n: f64| {
            let text = n.to_string();
            if text.len() > 16 {
                format!("{n:.8e}")
            } else {
                text
            }
        };
        if let Some(sum) = self.total() {
            labels.push(format!("{} {}", lang.text("Сумма", "Sum"), display(sum)));
            labels.push(format!(
                "{} {}",
                lang.text("Среднее", "Average"),
                display(sum / self.numbers as f64)
            ));
        } else if self.numbers > 0 {
            labels.push(lang.text("Переполнение суммы", "Sum overflow").into());
        }
        if let (Some(min), Some(max)) = (self.min, self.max) {
            labels.push(format!("{} {}", lang.text("Мин.", "Min"), display(min)));
            labels.push(format!("{} {}", lang.text("Макс.", "Max"), display(max)));
        }
        labels
    }
}

impl View {
    pub(super) fn compute_statistics(&self) -> Result<Stats, &'static str> {
        if self.source || self.checking || !self.mcp_idle() {
            return Err("Finish editing or refreshing the table first");
        }
        let s = self.selection.as_ref().ok_or("Select a cell first")?;
        let table = self
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.table.as_ref().ok())
            .ok_or("Table unavailable")?;
        if table.presentation != Presentation::Table
            || !s.visible.contains(s.anchor.0)
            || !s.visible.contains(s.head.0)
            || *s.columns().end() >= table.headers.len()
        {
            return Err("Selection changed");
        }
        let mut stats = Stats::default();
        for rank in s.visible.ranks(s.rows()) {
            let row = s
                .visible
                .get(rank)
                .and_then(|index| table.rows.get(index))
                .ok_or("Selection changed")?;
            for col in s.columns() {
                let cell = row.cells.get(col).ok_or("Selection changed")?;
                stats.cells += 1;
                stats.empty += usize::from(cell.is_empty());
                if let Some(number) = row.cell_number(col) {
                    stats.add(number);
                }
            }
        }
        Ok(stats)
    }

    pub(super) fn selection_statistics(&mut self, show: bool) -> Result<(), &'static str> {
        let result = show.then(|| self.compute_statistics()).transpose()?;
        self.selection
            .as_mut()
            .ok_or("Select a cell first")?
            .statistics = result;
        Ok(())
    }
}
