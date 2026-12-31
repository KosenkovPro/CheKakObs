use super::*;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};

// Keep the original run boundaries for whole-word checks. Long runs get a
// checkpoint every 128 matches so pagination never scans the whole prefix.
#[derive(Hash)]
struct Run {
    first: usize,
    row: usize,
    code_index: Option<usize>,
    span: Range<usize>,
    resume: usize,
    folded: bool,
}

#[derive(Default)]
pub(super) struct Index {
    pub(super) row: Cell<usize>,
    code_index: Cell<Option<usize>>,
    runs: RefCell<Vec<Run>>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Destinations {
    pub(super) total: usize,
    pub(super) previous: Option<usize>,
    pub(super) next: Option<usize>,
}

impl Index {
    // Checkpoints delimit contiguous runs of matches, including runs split
    // every 128 hits. Property matches precede these runs and are excluded.
    pub(super) fn destinations(&self, current: usize, total: usize) -> [Destinations; 2] {
        let runs = self.runs.borrow();
        let mut groups = [Destinations::default(); 2];
        let mut first = [None; 2];
        let mut last = [None; 2];
        for (i, run) in runs.iter().enumerate() {
            let end = runs.get(i + 1).map_or(total, |next| next.first).min(total);
            if run.first >= end {
                continue;
            }
            let k = usize::from(run.folded);
            let group = &mut groups[k];
            group.total += end - run.first;
            first[k].get_or_insert(run.first);
            last[k] = Some(end - 1);
            if run.first < current {
                group.previous = Some(end.min(current) - 1);
            }
            if group.next.is_none() && current.saturating_add(1) < end {
                group.next = Some(run.first.max(current + 1));
            }
        }
        for (k, group) in groups.iter_mut().enumerate() {
            group.previous = group.previous.or(last[k]);
            group.next = group.next.or(first[k]);
        }
        groups
    }

    pub(super) fn begin(&self) {
        self.runs.borrow_mut().clear();
        self.code_index.set(None);
    }
    pub(super) fn track_row(&self, index: usize, line: &vault::ReadingLine) {
        self.row.set(index);
        // Keep the occurrence in this rendered page, not the source file's
        // line number. The same code may appear in multiple transclusions.
        match &line.code {
            Some(code) if code.header.is_some() => self.code_index.set(Some(index)),
            Some(code) if !code.info.first => {}
            _ => self.code_index.set(None),
        }
    }
    pub(super) fn record(&self, first: usize, span: Range<usize>, resume: usize, folded: bool) {
        self.runs.borrow_mut().push(Run {
            first,
            row: self.row.get(),
            code_index: self.code_index.get(),
            span,
            resume,
            folded,
        });
    }
    pub(super) fn signature(&self) -> u64 {
        let mut digest = DefaultHasher::new();
        self.runs.borrow().hash(&mut digest);
        digest.finish()
    }
}

impl Find {
    pub(super) fn items(
        &self,
        rows: &[vault::ReadingLine],
        page: Range<usize>,
        map: Option<&viewport::Page>,
        width: Option<usize>,
    ) -> Option<Vec<Value>> {
        let mut result = crate::mcp_find::context::Page::default();
        let properties = self.properties.count.get();
        for index in page.start..page.end.min(properties) {
            let mut item =
                json!({"matchNumber":index+1,"propertyMatch":self.properties.at(index)?});
            if let Some(width) = width {
                self.properties
                    .attach_context(index, map?, width, &mut item)?;
            }
            if !result.push(item) {
                return Some(result.items);
            }
        }
        let start = properties.max(page.start);
        if start >= page.end {
            return Some(result.items);
        }
        let pattern = self.pattern.as_ref()?;
        let runs = self.results.runs.borrow();
        let first = runs.partition_point(|r| r.first <= start).checked_sub(1)?;
        for (index, run) in runs.iter().enumerate().skip(first) {
            if run.first >= page.end {
                break;
            }
            let line = rows.get(run.row)?;
            let text = line.text.get(run.span.clone())?;
            if !text.is_char_boundary(run.resume) {
                return None;
            }
            let end = runs
                .get(index + 1)
                .map_or(page.end, |r| r.first.min(page.end));
            let mut matches = literal_matches_from(pattern, text, self.whole, run.resume);
            for number in run.first..end {
                let m = matches.next()?;
                if number < start {
                    continue;
                }
                let range = run.span.start + m.start()..run.span.start + m.end();
                let source = if line.depth == 0 && line.origin.is_some() {
                    line.literal_source(range.clone())
                        .map(|r| json!({"startByte":r.start,"endByte":r.end}))
                } else {
                    None
                };
                let mut item = json!({"matchNumber":number+1,"row":run.row,"folded":run.folded,"codeIndex":run.code_index,
                    "startByte":range.start,"endByte":range.end,"depth":line.depth,
                    "origin":line.origin.as_ref().map(|o|o.path.as_str()),
                    "sourceLine":line.source_row+1,"lastSourceLine":line.layout.last_source_row.unwrap_or(line.source_row)+1,
                    "source":source});
                crate::mcp_find::context::attach(&mut item, &line.text, range, width)?;
                if !result.push(item) {
                    return Some(result.items);
                }
            }
        }
        (result.items.len() == page.len()).then_some(result.items)
    }
}
