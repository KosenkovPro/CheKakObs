use regex::Regex;
use std::sync::LazyLock;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub words: usize,
    pub utf16: usize,
    pub graphemes: usize,
}

impl Counts {
    /// Input is normalized by Vault or the editor (LF, no BOM).
    pub fn note(text: &str) -> Self {
        Self::fragment(crate::properties::body(text))
    }

    pub fn fragment(text: &str) -> Self {
        Self {
            words: word_count(text),
            utf16: text.encode_utf16().count(),
            graphemes: text.graphemes(true).count(),
        }
    }
}

// Keep Markdown punctuation as boundaries (notably '_' and the dots in
// file names). Only run dictionary segmentation where spaces are optional.
fn word_count(text: &str) -> usize {
    static RUN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[[\pL\pN]--[ʼ]][[\pL\pN\pM\x{200C}\x{200D}]--[ʼ]]*").unwrap()
    });
    static COMPLEX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[\p{Han}\p{Hiragana}\p{Katakana}\p{Thai}\p{Lao}\p{Khmer}\p{Myanmar}]").unwrap()
    });
    let mut dictionary = None;
    let mut total = 0;
    let mut previous = 0;
    for run in RUN.find_iter(text) {
        let word = run.as_str();
        let gap = &text[previous..run.start()];
        let joined = previous != 0
            && match gap {
                "-" | "‐" | "‑" | "\u{ad}" | "'" | "’" | "ʼ" => true,
                "." | "," | "٫" | "٬" | "\u{202f}" | "\u{2009}" | "\u{a0}" => {
                    text[..previous].ends_with(char::is_numeric)
                        && word.starts_with(char::is_numeric)
                }
                _ => false,
            };
        previous = run.end();
        let parts = if !word.is_ascii() && COMPLEX.is_match(word) {
            let segmenter = dictionary.get_or_insert_with(|| {
                icu_segmenter::WordSegmenter::new_dictionary(Default::default())
            });
            let mut start = 0;
            let mut count = 0;
            for end in segmenter.segment_str(word) {
                if word[start..end].contains(char::is_alphanumeric) {
                    count += 1;
                }
                start = end;
            }
            count.max(1)
        } else {
            1
        };
        total += parts - usize::from(joined);
    }
    total
}

#[test]
fn count_fragments_and_incomplete_frontmatter() {
    assert_eq!(Counts::note("---\nkey: 007\n...\n"), Counts::default());
    assert_eq!(Counts::note("---\nслово").words, 1);
    assert_eq!(Counts::fragment("---\nkey: 007\n---").words, 2);
    assert_eq!(
        Counts::fragment("ё е\u{301} 🧭 👩‍💻"),
        Counts {
            words: 2,
            utf16: 13,
            graphemes: 7
        }
    );
    assert_eq!(Counts::fragment("по-русски don't #метка 42").words, 4);
}
