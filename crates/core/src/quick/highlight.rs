use super::{Score, fold, rank_marked};
use std::ops::Range;

/// Non-overlapping byte spans in the original path (including directories)
/// or the winning alias. Never use offsets in the folded search string as editor offsets.
#[derive(Debug)]
pub struct Match {
    pub field: &'static str,
    pub kind: &'static str,
    pub spans: Vec<Range<usize>>,
}

impl Match {
    pub(super) fn capture(
        path: &str,
        alias: Option<&str>,
        query: &str,
        score: Score,
    ) -> Option<Self> {
        if query.is_empty() {
            return None;
        }
        let (field, source, base) = match score.1 {
            0 => {
                let name = path.rsplit('/').next()?;
                let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
                ("name", stem, path.len() - name.len())
            }
            1 => ("alias", alias?, 0),
            _ => ("path", path, 0),
        };
        // Re-run the same scorer only for the visible result page.
        let mut marks = Vec::new();
        let (rank, _) = rank_marked(&fold(source), query, |range| marks.push(range))?;
        let kind = ["exact", "prefix", "substring", "subsequence"][rank as usize];
        let mut spans: Vec<Range<usize>> = Vec::new();
        let mut folded = 0;
        let mut pending = marks.into_iter().peekable();
        for (i, c) in source.char_indices() {
            while pending.peek().is_some_and(|r| r.end <= folded) {
                pending.next();
            }
            let Some(mark) = pending.peek() else { break };
            // Lowercasing can expand one scalar into multiple characters.
            // Slash normalization and ё/е folding preserve the byte width.
            folded += c.to_lowercase().map(char::len_utf8).sum::<usize>();
            if mark.start < folded {
                let start = base + i;
                let end = start + c.len_utf8();
                if let Some(last) = spans.last_mut()
                    && last.end == start
                {
                    last.end = end;
                } else {
                    spans.push(start..end);
                }
            }
        }
        Some(Self { field, kind, spans })
    }
}
