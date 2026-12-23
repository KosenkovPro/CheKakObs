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
        static WORD: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"[\pL\pN][\pL\pN\pM]*(?:[-'’][\pL\pN][\pL\pN\pM]*)*").unwrap()
        });
        Self {
            words: WORD.find_iter(text).count(),
            utf16: text.encode_utf16().count(),
            graphemes: text.graphemes(true).count(),
        }
    }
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
