use super::{routes::breaks, *};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Document {
    targets: BTreeMap<String, (Range<usize>, usize)>,
    duplicates: BTreeMap<String, usize>,
    unresolved: BTreeSet<String>,
}

impl Document {
    fn index<'a>(&mut self, text: &'a str) -> Vec<references::BlockTarget<'a>> {
        let mut counts = Default::default();
        let targets = references::indexed_blocks(text, None, &mut counts);
        self.duplicates = counts
            .into_iter()
            .filter(|(_, n)| *n > 1)
            .map(|(id, n)| (id.to_owned(), n))
            .collect();
        targets
    }

    fn expect(
        &mut self,
        block: &references::BlockTarget<'_>,
        offset: usize,
        base: usize,
    ) -> Result<()> {
        let id = block.id;
        let start = block
            .rows
            .start
            .checked_sub(offset)
            .ok_or_else(|| format!("Не удалось сохранить границы блока {id}"))?
            + base;
        let position = (
            start..start + block.rows.len(),
            block.marker - offset + base,
        );
        if self.targets.insert(id.to_owned(), position).is_some() {
            return Err(format!(
                "В обеих заметках есть блок {id}. Задайте разные идентификаторы"
            ));
        }
        Ok(())
    }

    fn verify(&self, text: &str) -> Result<()> {
        let mut actual = Self::default();
        let targets = actual.index(text);
        if let Some(id) = actual
            .duplicates
            .keys()
            .chain(self.duplicates.keys())
            .find(|id| actual.duplicates.get(*id) != self.duplicates.get(*id))
        {
            return Err(format!(
                "После переноса изменятся повторы {id}. Задайте разные идентификаторы"
            ));
        }
        let positions = targets
            .into_iter()
            .map(|b| (b.id, (b.rows, b.marker)))
            .collect::<BTreeMap<_, _>>();
        for (id, expected) in &self.targets {
            if positions.get(id.as_str()) != Some(expected) {
                return Err(format!(
                    "После переноса изменятся границы блока {id}. Проверьте разделители и шаблон"
                ));
            }
        }
        for id in &self.unresolved {
            if positions.contains_key(id.as_str()) {
                return Err(format!(
                    "Ранее неразрешимая ссылка #{id} станет указывать на другой блок. Уточните ссылку"
                ));
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Blocks {
    source: Document,
    dest: Document,
    moved: BTreeSet<String>,
    merge: bool,
}

impl Blocks {
    #[expect(
        clippy::too_many_arguments,
        reason = "The source and destination coordinate systems have separate offsets during note composition"
    )]
    pub(super) fn new(
        source: &str,
        dest: &str,
        span: &Range<usize>,
        result: &str,
        moved: usize,
        base: usize,
        replacement: &str,
        merge: bool,
    ) -> Result<Self> {
        let mut plan = Self {
            merge,
            ..Self::default()
        };
        let front = dest.len() - properties::body(dest).len();
        let dest_skip = breaks(&dest[..front]);
        let dest_base = breaks(&result[..base]);
        for block in plan.dest.index(dest) {
            plan.dest.expect(&block, dest_skip, dest_base)?;
        }
        let blocks = plan.source.index(source);
        if blocks.is_empty() {
            return Ok(plan);
        }
        let prefix = breaks(&source[..span.start]);
        let moved_base = breaks(&result[..moved]);
        let removed = breaks(&source[span.clone()]);
        let inserted = breaks(replacement);
        let lines = std::iter::once(0)
            .chain(source.match_indices('\n').map(|(i, _)| i + 1))
            .collect::<Vec<_>>();
        for block in blocks {
            let start = lines[block.rows.start];
            let end = lines.get(block.marker + 1).map_or(source.len(), |i| i - 1);
            let start = start + (source[start..end].len() - source[start..end].trim_start().len());
            let end = start + source[start..end].trim_end().len();
            if end <= span.start {
                plan.source.expect(&block, 0, 0)?;
            } else if start >= span.end {
                plan.source.expect(&block, removed, inserted)?;
            } else if span.start <= start && end <= span.end {
                plan.dest.expect(&block, prefix, moved_base)?;
                plan.moved.insert(block.id.to_owned());
            } else {
                return Err(format!(
                    "Выделите блок {} целиком вместе с идентификатором",
                    block.id
                ));
            }
        }
        Ok(plan)
    }

    pub(super) fn moved(&self, id: &str) -> bool {
        self.moved.contains(id)
    }

    pub(super) fn route(&mut self, from_source: bool, id: &str) -> Option<bool> {
        if from_source && self.moved.contains(id) {
            return Some(true);
        }
        let doc = if from_source {
            &mut self.source
        } else {
            &mut self.dest
        };
        if !doc.targets.contains_key(id) || !from_source && self.moved.contains(id) {
            if from_source && self.merge {
                self.dest.unresolved.insert(id.to_owned());
            } else {
                doc.unresolved.insert(id.to_owned());
            }
            return None;
        }
        Some(!from_source)
    }

    pub(super) fn verify(&self, result: &str, remaining: &str) -> Result<()> {
        self.dest.verify(result)?;
        self.source.verify(remaining)
    }
}
