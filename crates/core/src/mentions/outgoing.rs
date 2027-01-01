use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TargetIssue {
    AliasHeader,
    ReadNote,
    MatchNames,
}

impl TargetIssue {
    pub fn code(self) -> &'static str {
        match self {
            Self::AliasHeader => "aliasHeader",
            Self::ReadNote => "readNote",
            Self::MatchNames => "matchNames",
        }
    }
}

#[derive(Default)]
pub struct Suggestions {
    pub items: Vec<(String, Mention)>,
    pub skipped: usize,
    pub incomplete_headers: usize,
    /// One reason per target. A failed full read takes precedence over a
    /// failed header probe, which is still counted in incomplete_headers.
    pub incomplete_targets: Vec<(String, TargetIssue)>,
    pub first_incomplete: Option<String>,
    pub truncated: bool,
}

const LIMIT: usize = 2000;

// A Base is structured data with a separate review workflow.
pub(super) fn example_block(kind: &pulldown_cmark::CodeBlockKind<'_>) -> bool {
    match kind {
        pulldown_cmark::CodeBlockKind::Indented => true,
        pulldown_cmark::CodeBlockKind::Fenced(info) => !info
            .split_whitespace()
            .next()
            .is_some_and(|lang| lang.eq_ignore_ascii_case("base")),
    }
}

pub(super) fn protect_markup(text: &str, offset: usize, blocked: &mut Vec<Range<usize>>) {
    // The global link index intentionally masks code. Do not offer to
    // wrap the label or path of a literal link example a second time.
    static MARKUP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)\[\[[^\r\n]*?\]\]|\[(?:\\.|[^\]\\\r\n])*\]\((?:\\.|[^\)\\\r\n])*\)")
            .unwrap()
    });
    blocked.extend(
        MARKUP
            .find_iter(text)
            .map(|m| offset + m.start()..offset + m.end()),
    );
}

// Parse the replacement alone to validate the destination, and the final
// document separately to verify that the example remains literal.
pub(super) fn literal_address(text: &str, range: Range<usize>, value: &str) -> Result<String> {
    let invalid = "Не удалось проверить пример ссылки в блоке кода";
    if value.contains(['\n', '\r']) || text.get(range.clone()) != Some(value) {
        return Err(invalid.into());
    }
    let body = properties::body(text);
    let offset = text.len() - body.len();
    let mut example = false;
    let literal = Parser::new(body).into_offset_iter().any(|(event, span)| {
        match event {
            Event::Start(Tag::CodeBlock(kind)) => example = example_block(&kind),
            Event::End(pulldown_cmark::TagEnd::CodeBlock) => example = false,
            Event::Text(content) if example => {
                return offset + span.start <= range.start
                    && offset + span.end >= range.end
                    && body[span] == *content;
            }
            _ => {}
        }
        false
    });
    if !literal
        || crate::defined_links::occurrences(text)
            .any(|(r, ..)| r.start < range.end && range.start < r.end)
    {
        return Err(invalid.into());
    }
    let (_, _, raw) = crate::defined_links::occurrences(value)
        .find(|(r, ..)| r.start == 0 && r.end == value.len())
        .ok_or(invalid)?;
    Ok(crate::references::address(raw).to_owned())
}

impl Suggestions {
    fn record_incomplete(&mut self, issues: BTreeMap<&str, TargetIssue>) {
        self.incomplete_targets.extend(
            issues
                .into_iter()
                .map(|(path, issue)| (path.to_owned(), issue)),
        );
        self.skipped = self.incomplete_targets.len();
        if self.first_incomplete.is_none() {
            self.first_incomplete = self
                .incomplete_targets
                .first()
                .map(|(path, _)| path.clone());
        }
    }

    /// Items are sorted by start and then decreasing length. Exclude every
    /// overlapping occurrence, including alternatives spanning a page boundary.
    pub fn repeated(&self, index: usize) -> Option<Vec<usize>> {
        if self.truncated || self.skipped != 0 {
            return None;
        }
        let (target, hit) = self.items.get(index)?;
        let spelling = hit.spelling();
        let mut matches = Vec::new();
        for (i, (path, item)) in self.items.iter().enumerate() {
            if !item.individual_only()
                && item.can_link()
                && path == target
                && item.spelling() == spelling
            {
                matches.push(i);
            }
        }
        (matches.len() > 1 && matches.contains(&index)).then_some(matches)
    }

    /// Other spellings crossing this range, excluding exact-span target choices.
    pub fn overlapping_occurrence(&self, index: usize) -> bool {
        let Some(group) = self.alternatives(index) else {
            return false;
        };
        let span = &self.items[index].1.span;
        self.items
            .get(group.end)
            .is_some_and(|(_, next)| next.span.start < span.end)
            || self.items[..group.start]
                .iter()
                .any(|(_, earlier)| earlier.span.end > span.start)
    }

    /// All alternatives for the same source occurrence, including adjacent pages.
    pub fn alternatives(&self, index: usize) -> Option<Range<usize>> {
        let span = &self.items.get(index)?.1.span;
        let key = |m: &Mention| (m.span.start, std::cmp::Reverse(m.span.len()));
        let target = (span.start, std::cmp::Reverse(span.len()));
        let first = self.items.partition_point(|(_, m)| key(m) < target);
        let end = self.items.partition_point(|(_, m)| key(m) <= target);
        Some(first..end)
    }

    pub fn occurrences(&self) -> usize {
        usize::from(!self.items.is_empty())
            + self
                .items
                .windows(2)
                .filter(|pair| pair[0].1.span != pair[1].1.span)
                .count()
    }
}

impl Vault {
    /// Return one undoable editor replacement. This operation never saves the source.
    pub fn draft_mention_edit(
        &self,
        source: &Note,
        buffer: &str,
        hit: &Mention,
        format: crate::LinkFormat,
    ) -> Result<crate::FormatEdit> {
        let stale = "Обновите упоминания в черновике";
        let e = hit.edit.as_ref().filter(|e| e.draft_only).ok_or(stale)?;
        if e.source != source.path
            || e.rev != source.rev
            || buffer.get(e.range.clone()) != Some(hit.spelling())
            || hit.revision != blake3::hash(buffer.as_bytes())
        {
            return Err(stale.into());
        }
        let text = self.mention_markup(hit, format)?;
        hit.check_cell(buffer, &e.range, &text)?;
        let mut candidate = buffer.to_owned();
        candidate.replace_range(e.range.clone(), &text);
        source.encoded(&candidate)?;
        let inserted = e.range.start..e.range.start + text.len();
        let address = if hit.in_code_block() {
            literal_address(&candidate, inserted.clone(), &text)?
        } else {
            crate::defined_links::occurrences(&candidate)
                .find(|(range, ..)| *range == inserted)
                .map(|(_, _, raw)| crate::references::address(raw).to_owned())
                .ok_or("Не удалось проверить ссылку в черновике")?
        };
        let claim = self.pin_mention_target(&e.target, &e.target_rev)?;
        claim.verify(self, &e.source, [address.as_str()])?;
        if self.changed(&e.source, &e.rev) {
            return Err(stale.into());
        }
        Ok(crate::FormatEdit {
            range: e.range.clone(),
            text,
            selections: vec![(inserted, false)],
        })
    }

    /// Candidate aliases come from bounded headers. Only
    /// authoritative names from the full, revision-bound note allow an edit.
    pub fn outgoing_mentions(
        &self,
        path: &str,
        rev: &str,
        rules: &str,
        cancel: impl Fn() -> bool,
    ) -> Result<Suggestions> {
        self.outgoing_mentions_in(path, rev, rules, None, cancel)
    }

    /// Search an immutable editor snapshot. A draft can be navigated but
    /// cannot authorize a change to the revision currently stored on disk.
    pub fn outgoing_mentions_in(
        &self,
        path: &str,
        rev: &str,
        rules: &str,
        draft: Option<String>,
        cancel: impl Fn() -> bool,
    ) -> Result<Suggestions> {
        let excluded = Exclusions::parse(rules)?;
        let mut note = self.read(path)?;
        if note.rev != rev {
            return Err("Исходная заметка изменилась".into());
        }
        let draft_only = draft.is_some();
        if let Some(text) = draft {
            if text.len() > 16 * 1024 * 1024 {
                return Err("Черновик для поиска упоминаний превышает 16 МиБ".into());
            }
            note.text = text;
        }
        let mut result = Suggestions::default();
        if excluded.matches(path) || note.text.is_empty() {
            return Ok(result);
        }
        let blocked: Vec<_> = crate::defined_links::occurrences(&note.text)
            .map(|(r, ..)| r)
            .collect();
        let mut fold = crate::index::Fold::default();
        let haystack = fold.text(&canonical::nfc(properties::body(&note.text)));
        let plain = PlainText::parse(&note.text, blocked, true);
        if plain.spans.is_empty() {
            if self.changed(path, rev) {
                return Err("Исходная заметка изменилась".into());
            }
            return Ok(result);
        }
        // Keep the first LIMIT choices in document order. A common alias
        // encountered early in filename order must not crowd out earlier text.
        let mut choices = BTreeMap::new();
        let mut paths = self
            .paths
            .iter()
            .filter(|p| p.as_str() != path && !excluded.matches(p))
            .peekable();
        while paths.peek().is_some() {
            let mut candidates = BTreeMap::<String, Vec<&str>>::new();
            let mut incomplete = BTreeMap::new();
            let mut bytes = 0;
            for p in paths.by_ref().take(2048) {
                if cancel() {
                    return Err("Поиск отменён".into());
                }
                let filename = p.rsplit('/').next().unwrap();
                let stem = filename.rsplit_once('.').map_or(filename, |(s, _)| s);
                let aliases = self
                    .open_indexed_input(p)
                    .ok()
                    .and_then(|file| {
                        properties::read_mention_aliases(&mut std::io::BufReader::new(file))
                    })
                    .unwrap_or_else(|| {
                        incomplete.insert(p.as_str(), TargetIssue::AliasHeader);
                        result.incomplete_headers += 1;
                        Vec::new()
                    });
                for name in std::iter::once(stem.to_owned()).chain(aliases) {
                    let key = fold.text(&canonical::nfc(name.trim()));
                    if key.is_empty() {
                        continue;
                    }
                    bytes += key.len();
                    candidates.entry(key).or_default().push(p);
                }
                if bytes >= 512 * 1024 {
                    break;
                }
            }
            if candidates.is_empty() {
                result.record_incomplete(incomplete);
                continue;
            }
            let matcher = aho_corasick::AhoCorasick::new(candidates.keys()).map_err(err)?;
            let groups: Vec<_> = candidates.into_values().collect();
            let mut seen = BTreeSet::new();
            let mut found = BTreeSet::new();
            for m in matcher.find_overlapping_iter(&haystack) {
                if cancel() {
                    return Err("Поиск отменён".into());
                }
                if seen.insert(m.pattern()) {
                    found.extend(groups[m.pattern().as_usize()].iter().copied());
                    if seen.len() == groups.len() {
                        break;
                    }
                }
            }
            for p in found {
                if cancel() {
                    return Err("Поиск отменён".into());
                }
                let Ok(target) = self.read(p) else {
                    incomplete.insert(p, TargetIssue::ReadNote);
                    continue;
                };
                let Ok(re) = names(&target) else {
                    incomplete.insert(p, TargetIssue::MatchNames);
                    continue;
                };
                let revision: std::sync::Arc<str> = target.rev.into();
                for range in plain.matches(&re, LIMIT + 1) {
                    let key = (range.start, std::cmp::Reverse(range.len()), p);
                    if choices.len() == LIMIT {
                        result.truncated = true;
                        if choices
                            .last_key_value()
                            .is_some_and(|(last, _)| &key >= last)
                        {
                            break;
                        }
                        choices.pop_last();
                    }
                    choices.insert(key, revision.clone());
                }
            }
            result.record_incomplete(incomplete);
        }
        if cancel() {
            return Err("Поиск отменён".into());
        }
        if !choices.is_empty() {
            let ranges = choices
                .iter()
                .map(|(&(start, std::cmp::Reverse(len), path), rev)| {
                    (start..start + len, path, rev.as_ref())
                });
            let mut hits = excerpts(
                &note,
                blake3::hash(note.text.as_bytes()),
                ranges,
                Some(&mut LongNames::new()),
                false,
            );
            for hit in &mut hits {
                if let Some(edit) = &mut hit.edit {
                    edit.draft_only = draft_only;
                }
                let i = plain
                    .code_blocks
                    .partition_point(|r| r.end <= hit.span.start);
                hit.code_block = plain
                    .code_blocks
                    .get(i)
                    .is_some_and(|r| r.start <= hit.span.start && hit.span.end <= r.end);
            }
            let spans: Vec<_> = hits.iter().map(Mention::source_span).collect();
            restrict_batch(
                &mut hits,
                &spans,
                0,
                result.truncated || result.skipped != 0,
            );
            result.items = choices
                .into_keys()
                .zip(hits)
                .map(|((_, _, path), hit)| (path.to_owned(), hit))
                .collect();
        }
        if self.changed(path, rev) {
            return Err("Исходная заметка изменилась".into());
        }
        Ok(result)
    }
}
