use super::*;
use std::collections::BTreeSet;
use std::sync::Weak;
use vault::bases::Table;

/// The default covers every page. Exceptions are keyed by absolute group
/// start, which is stable across sorts within groups but not data reloads.
#[derive(Default)]
pub(super) struct Folds {
    default_closed: bool,
    exceptions: BTreeSet<usize>,
    pub(super) hidden_rows: usize,
    pub(super) version: u64,
}

impl Folds {
    pub(super) fn capture(&self, doc: &Document) -> Option<vault::bases::FoldSnapshot> {
        doc.table
            .as_ref()
            .ok()?
            .capture_folds(self.default_closed, &self.exceptions)
    }

    pub(super) fn restore(doc: &Document, saved: Option<&vault::bases::FoldSnapshot>) -> Self {
        let Some((default_closed, exceptions, hidden_rows)) =
            saved.and_then(|s| doc.table.as_ref().ok()?.resolve_folds(s))
        else {
            return Self::default();
        };
        Self {
            default_closed,
            exceptions,
            hidden_rows,
            version: 0,
        }
    }

    pub(super) fn any(&self) -> bool {
        self.hidden_rows > 0
    }

    pub(super) fn hidden(&self, table: &Table, index: usize) -> bool {
        self.any()
            && table
                .group_range(index)
                .is_some_and(|group| self.default_closed != self.exceptions.contains(&group.start))
    }

    pub(super) fn set(&mut self, table: &Table, index: Option<usize>, closed: bool) -> bool {
        if table.group_label.is_none() || table.rows.is_empty() {
            return false;
        }
        if let Some(i) = index {
            let Some(group) = table.group_range(i) else {
                return false;
            };
            if self.hidden(table, i) == closed {
                return true;
            }
            if self.default_closed == closed {
                self.exceptions.remove(&group.start);
            } else {
                self.exceptions.insert(group.start);
            }
            if closed {
                self.hidden_rows += group.len();
            } else {
                self.hidden_rows -= group.len();
            }
        } else {
            self.default_closed = closed;
            self.exceptions.clear();
            self.hidden_rows = if closed { table.rows.len() } else { 0 };
        }
        self.version = self.version.wrapping_add(1);
        true
    }
}

impl View {
    pub(super) fn set_fold(
        &mut self,
        index: Option<usize>,
        closed: bool,
    ) -> Result<(), &'static str> {
        if self.source || !self.mcp_idle() {
            return Err("Switch to a rendered base and finish edits first");
        }
        let table = self
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.table.as_ref().ok())
            .ok_or("Table unavailable")?;
        if !self.folds.set(table, index, closed) {
            return Err("Unknown or unavailable group");
        }
        if closed
            && let Some(path) = self.found.as_ref()
            && table
                .rows
                .iter()
                .enumerate()
                .skip(self.offset)
                .take(PAGE)
                .any(|(i, row)| &row.path == path && self.folds.hidden(table, i))
        {
            self.found = None;
        }
        self.refresh_images();
        Ok(())
    }
}

impl Desk {
    pub(super) fn fold_base(
        &mut self,
        at: Option<(Host, usize)>,
        id: &Weak<()>,
        version: u64,
        index: Option<usize>,
        closed: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = self.panel_mut(at, id)
            && id.ptr_eq(&Arc::downgrade(&view.generation))
            && view.folds.version == version
            && view.set_fold(index, closed).is_ok()
        {
            cx.notify();
        }
    }
}
