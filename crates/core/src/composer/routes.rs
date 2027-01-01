use super::*;
use references::{NavigationHeading, navigation_outline, navigation_range};

pub(super) fn breaks(s: &str) -> usize {
    s.bytes().filter(|&b| b == b'\n').count()
}

// Link rewrites do not add lines. Track the physical row rather than the
// title, since several sections can share both their title and level.
pub(super) struct Routes {
    blocks: blocks::Blocks,
    cache: std::collections::HashMap<(bool, bool, String), Option<(bool, String)>>,
    source: Vec<NavigationHeading>,
    dest: Vec<NavigationHeading>,
    remaining: Vec<NavigationHeading>,
    result: Vec<NavigationHeading>,
    first: usize,
    last: usize,
    moved: usize,
    base: usize,
    base_first: usize,
    suffix: usize,
    merge: bool,
    checks: std::collections::BTreeSet<(bool, String, Option<usize>)>,
}

fn heading_at(headings: &[NavigationHeading], row: usize) -> Option<&NavigationHeading> {
    let i = headings.binary_search_by_key(&row, |h| h.row).ok()?;
    Some(&headings[i])
}

impl Routes {
    #[expect(
        clippy::too_many_arguments,
        reason = "The source and destination coordinate systems have separate offsets during note composition"
    )]
    pub(super) fn new(
        source: &str,
        dest: &str,
        span: Range<usize>,
        result: &str,
        moved: usize,
        base: usize,
        replacement: &str,
        merge: bool,
    ) -> Result<Self> {
        let prefix = breaks(&source[..span.start]);
        let first = prefix + usize::from(span.start > 0 && !source[..span.start].ends_with('\n'));
        let complete = usize::from(
            !source[..span.end].ends_with('\n')
                && (span.end == source.len() || source[span.end..].starts_with('\n')),
        );
        let last = breaks(&source[..span.end]) + complete;
        let remaining = if span == (0..source.len()) {
            vec![]
        } else {
            navigation_outline(&format!(
                "{}{}{}",
                &source[..span.start],
                replacement,
                &source[span.end..]
            ))
        };
        Ok(Self {
            blocks: blocks::Blocks::new(
                source,
                dest,
                &span,
                result,
                moved,
                base,
                replacement,
                merge,
            )?,
            source: navigation_outline(source),
            dest: navigation_outline(dest),
            result: navigation_outline(result),
            remaining,
            first,
            last,
            moved: breaks(&result[..moved]) + (first - prefix),
            base: breaks(&result[..base]),
            base_first: breaks(&dest[..dest.len() - properties::body(dest).len()]),
            suffix: prefix + breaks(replacement) + complete,
            cache: Default::default(),
            merge,
            checks: Default::default(),
        })
    }

    fn position(&self, from_source: bool, row: usize) -> (bool, usize) {
        if !from_source {
            (true, self.base + (row - self.base_first))
        } else if row < self.first {
            (false, row)
        } else if row < self.last {
            (true, self.moved + (row - self.first))
        } else {
            (false, self.suffix + (row - self.last))
        }
    }

    // Canvas and Bases are read-only here. Inspect actual final headings without adding
    // requirements to the Markdown rewrite or mutating its route cache.
    pub(super) fn reference_changed(
        &self,
        source: bool,
        fragment: &str,
        final_headings: &[NavigationHeading],
    ) -> bool {
        if let Ok(id) = percent_encoding::percent_decode_str(fragment).decode_utf8()
            && id.starts_with('^')
        {
            return self.blocks.moved(&id);
        }
        let old = if source { &self.source } else { &self.dest };
        let before = navigation_range(old, fragment);
        let after = navigation_range(final_headings, fragment);
        match (before, after) {
            (Some(a), Some(b)) => self.position(source, a.start) != (!source, b.start),
            (None, None) => false,
            _ => true,
        }
    }

    pub(super) fn route(
        &mut self,
        from_source: bool,
        raw: &str,
        wiki: bool,
    ) -> Result<Option<(bool, String)>> {
        let Some((_, fragment)) = references::address(raw).split_once('#') else {
            return Ok(None);
        };
        let key = (from_source, wiki, fragment.to_owned());
        if let Some(saved) = self.cache.get(&key) {
            return Ok(saved.clone());
        }
        let route = self.resolve(from_source, wiki, raw, fragment)?;
        self.cache.insert(key, route.clone());
        Ok(route)
    }

    fn resolve(
        &mut self,
        from_source: bool,
        wiki: bool,
        raw: &str,
        fragment: &str,
    ) -> Result<Option<(bool, String)>> {
        let Ok(needle) = percent_encoding::percent_decode_str(fragment).decode_utf8() else {
            return Ok(None);
        };
        if needle.starts_with('^') {
            return Ok(self
                .blocks
                .route(from_source, &needle)
                .map(|dest| (dest, fragment.to_owned())));
        }
        let old = if from_source {
            &self.source
        } else {
            &self.dest
        };
        let Some(section) = navigation_range(old, fragment) else {
            // An unresolved fragment must not start pointing at unrelated
            // content introduced by an extraction or a merge.
            if !needle.trim().is_empty() {
                self.checks
                    .insert((!from_source || self.merge, fragment.to_owned(), None));
            }
            return Ok(None);
        };
        let row = section.start;
        let (to_dest, target) = self.position(from_source, row);
        let headings = if to_dest {
            &self.result
        } else {
            &self.remaining
        };
        let matches = |s: &str| navigation_range(headings, s).is_some_and(|r| r.start == target);
        let fail = || {
            format!(
                "Нельзя сохранить ссылку «{raw}». Уточните заголовок или добавьте отдельный родительский раздел"
            )
        };
        let index = headings
            .binary_search_by_key(&target, |h| h.row)
            .map_err(|_| fail())?;
        let original = old
            .binary_search_by_key(&row, |h| h.row)
            .map_err(|_| fail())?;
        if old[original].title != headings[index].title {
            return Err(fail());
        }
        let mut encoded = fragment.to_owned();
        if !matches(&encoded) {
            let mut chain = Vec::new();
            for h in headings[..=index].iter().rev() {
                if h.depth + chain.len() != headings[index].depth {
                    continue;
                }
                if chain.len() == 64
                    || h.title.is_empty()
                    || h.title.contains(['|', '[', ']', '\r', '\n'])
                {
                    break;
                }
                chain.push(h.title.as_str());
                encoded = crate::link_format::encode_trail(chain.iter().rev().copied(), !wiki);
                if !encoded.starts_with('^') && matches(&encoded) {
                    break;
                }
            }
            if encoded.starts_with('^') || !matches(&encoded) {
                return Err(fail());
            }
        }
        self.checks.insert((to_dest, encoded.clone(), Some(target)));
        Ok(Some((to_dest, encoded)))
    }

    pub(super) fn verify(&self, result: &str, remaining: &str) -> Result<()> {
        self.blocks.verify(result, remaining)?;
        if self.checks.is_empty() {
            return Ok(());
        }
        let result = navigation_outline(result);
        let remaining = navigation_outline(remaining);
        for (dest, name, row) in &self.checks {
            let headings = if *dest { &result } else { &remaining };
            let resolved = navigation_range(headings, name);
            if let Some(target) = row {
                let planned = if *dest { &self.result } else { &self.remaining };
                let before = heading_at(planned, *target);
                let after = heading_at(headings, *target);
                if !before.zip(after).is_some_and(|(a, b)| {
                    a.title == b.title
                        && a.nested == b.nested
                        && a.end == b.end
                        && a.level == b.level
                        && a.depth == b.depth
                        && a.underline == b.underline
                }) {
                    return Err(format!("Изменились границы или название раздела «{name}»"));
                }
            }
            if row.is_none() && resolved.is_some() {
                return Err(format!(
                    "Перенос перехватывает ранее неразрешённую ссылку «{name}»"
                ));
            }
            if resolved.as_ref().map(|r| r.start) != *row {
                return Err(format!(
                    "После пересчёта ссылок изменился заголовок «{name}»"
                ));
            }
        }
        Ok(())
    }
}
