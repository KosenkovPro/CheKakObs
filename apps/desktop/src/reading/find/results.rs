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

impl Index {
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
    ) -> Option<Vec<Value>> {
        let mut items = Vec::with_capacity(page.len());
        let properties = self.properties.count.get();
        for index in page.start..page.end.min(properties) {
            items.push(json!({"matchNumber":index+1,"propertyMatch":self.properties.at(index)?}));
        }
        let start = properties.max(page.start);
        if start >= page.end {
            return Some(items);
        }
        let pattern = self.pattern.as_ref()?;
        let runs = self.results.runs.borrow();
        let first = runs.partition_point(|r| r.first <= start).checked_sub(1)?;
        let mut bytes = 0;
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
                let item = json!({"matchNumber":number+1,"row":run.row,"folded":run.folded,"codeIndex":run.code_index,
                    "startByte":range.start,"endByte":range.end,"depth":line.depth,
                    "origin":line.origin.as_ref().map(|o|o.path.as_str()),
                    "sourceLine":line.source_row+1,"lastSourceLine":line.layout.last_source_row.unwrap_or(line.source_row)+1,
                    "source":source});
                bytes += item.to_string().len();
                if bytes > 32 * 1024 && !items.is_empty() {
                    return Some(items);
                }
                items.push(item);
            }
        }
        (items.len() == page.len()).then_some(items)
    }
}
