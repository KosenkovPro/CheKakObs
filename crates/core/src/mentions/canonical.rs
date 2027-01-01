//! Search in NFC but publish only byte ranges in the unmodified Markdown.
use std::{borrow::Cow, ops::Range};
use unicode_normalization::{UnicodeNormalization, is_nfc};
use unicode_segmentation::UnicodeSegmentation;

pub(super) fn nfc(text: &str) -> Cow<'_, str> {
    if text.is_ascii() || is_nfc(text) {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.nfc().collect())
    }
}

struct Change {
    normalized: Range<usize>,
    original_end: usize,
}

pub(super) struct Mapped {
    pub text: String,
    changes: Vec<Change>,
}

impl Mapped {
    pub fn new(source: &str) -> Option<Self> {
        if source.is_ascii() || is_nfc(source) {
            return None;
        }
        let mut text = String::with_capacity(source.len());
        let mut changes = Vec::new();
        for (start, cluster) in source.grapheme_indices(true) {
            let from = text.len();
            if cluster.is_ascii() {
                text.push_str(cluster);
                continue;
            }
            text.extend(cluster.nfc());
            if &text[from..] != cluster {
                changes.push(Change {
                    normalized: from..text.len(),
                    original_end: start + cluster.len(),
                });
            }
        }
        Some(Self { text, changes })
    }

    fn boundary(&self, at: usize) -> Option<usize> {
        let last = self.changes.partition_point(|c| c.normalized.start < at);
        if last == 0 {
            return Some(at);
        }
        let change = &self.changes[last - 1];
        // Never guess a byte boundary inside a recomposed cluster.
        Some(change.original_end + at.checked_sub(change.normalized.end)?)
    }

    pub fn original(&self, matched: Range<usize>) -> Option<Range<usize>> {
        Some(self.boundary(matched.start)?..self.boundary(matched.end)?)
    }
}
