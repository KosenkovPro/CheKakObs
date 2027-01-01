use super::{Note, ReadingPage, Result, Vault, delimiters, markup, properties, references};
use std::ops::Range;

/// Clean a whole embedded document before resolving any heading, block,
/// footnote or nested embed. A child never supplies slide boundaries.
pub(crate) fn embedded_source(text: String) -> String {
    if !text.contains("%%") && !text.contains("<!--") {
        return text;
    }
    presentation_source(text, false).0
}

fn presentation_source(draft: String, split: bool) -> (String, Vec<Range<usize>>) {
    let body = properties::body(&draft);
    let body_start = draft.len() - body.len();
    let mut start = if split { body_start } else { 0 };
    // A slide is rendered independently. Resolve comments over the whole
    // note first so neither a page break nor an overview can expose them.
    let (projected, mut comments) = delimiters::project(&draft);
    let hidden = references::mask_code(&projected);
    let html = references::html_comments(&hidden, body_start);
    let mut ranges = Vec::new();
    if split {
        let mut pos = start;
        let mut blocks = html.iter().peekable();
        for line in hidden[start..].split_inclusive('\n') {
            while blocks.peek().is_some_and(|r| r.end <= pos) {
                blocks.next();
            }
            if line.trim_end() == "---"
                && draft[pos..pos + line.len()].trim_end() == "---"
                && !blocks.peek().is_some_and(|r| r.contains(&pos))
            {
                ranges.push(start..pos);
                start = pos + line.len();
            }
            pos += line.len();
        }
    }
    ranges.push(start..draft.len());
    comments.extend(html);
    let draft = if comments.is_empty() {
        draft
    } else {
        comments.sort_unstable_by_key(|r| r.start);
        let mut clean = String::with_capacity(draft.len());
        let mut spans = comments.into_iter().peekable();
        for range in &mut ranges {
            let mut cursor = range.start;
            let begin = clean.len();
            while let Some(span) = spans.next_if(|r| r.start < range.end) {
                if span.end <= cursor {
                    continue;
                }
                if span.start > cursor {
                    clean.push_str(&draft[cursor..span.start]);
                }
                // Retain line boundaries and keep adjacent Markdown tokens
                // apart. Never join two pieces into an executable embed.
                let removed = &draft[span.start.max(cursor)..span.end];
                clean.push(' ');
                clean.extend(removed.chars().filter(|&ch| ch == '\n'));
                cursor = span.end;
            }
            clean.push_str(&draft[cursor..range.end]);
            *range = begin..clean.len();
        }
        clean
    };
    (draft, ranges)
}

/// Snapshot of the editor. Only the current slide resolves embeds.
pub struct Slides {
    note: Note,
    draft: String,
    ranges: Vec<Range<usize>>,
    language: crate::UiLanguage,
    strict_line_breaks: bool,
}
impl Slides {
    pub fn new(mut note: Note, draft: String) -> Self {
        note.text = String::new();
        note.links = Vec::new();
        let draft = draft.replace("\r\n", "\n");
        let (draft, ranges) = presentation_source(draft, true);
        Self {
            note,
            draft,
            ranges,
            language: crate::UiLanguage::default(),
            strict_line_breaks: false,
        }
    }

    pub fn with_reading_options(
        mut self,
        language: crate::UiLanguage,
        strict_line_breaks: bool,
    ) -> Self {
        self.language = language;
        self.strict_line_breaks = strict_line_breaks;
        self
    }

    pub fn strict_line_breaks(&self) -> bool {
        self.strict_line_breaks
    }

    pub fn path(&self) -> &str {
        &self.note.path
    }

    pub fn local_link(&self, v: &Vault, from: &str, target: &str) -> bool {
        let Some((path, fragment)) = references::address(target).split_once('#') else {
            return false;
        };
        !fragment.is_empty()
            && if path.is_empty() {
                from == self.path()
            } else {
                matches!(v.link_targets(from, target).as_slice(), [p] if p == self.path())
            }
    }

    /// Resolve only on activation, against the snapshot used for rendering.
    /// Returns the zero-based slide and source row within that slide.
    pub fn destination(&self, target: &str) -> Result<(usize, usize)> {
        use references::FragmentResolution;
        let fragment = references::address(target)
            .split_once('#')
            .map_or("", |(_, f)| f);
        if percent_encoding::percent_decode_str(fragment).next() == Some(b'^') {
            // A standalone block ID cannot refer to content on a previous slide.
            let mut found = None;
            for (index, range) in self.ranges.iter().enumerate() {
                let page = &self.draft[range.clone()];
                if !page.contains('^') {
                    continue;
                }
                let resolution = references::resolve_fragment(page, target);
                if matches!(resolution, FragmentResolution::Missing) {
                    continue;
                }
                let row = resolution.into_range(self.language)?.start;
                if found.replace((index, row)).is_some() {
                    return Err(self
                        .language
                        .text(
                            "Идентификатор блока повторяется на нескольких слайдах",
                            "Block ID occurs on multiple slides",
                        )
                        .into());
                }
            }
            return found.ok_or_else(|| {
                self.language
                    .text("Блок не найден", "Block not found")
                    .into()
            });
        }
        // Keep heading ancestry across slides without treating a separator
        // as a Setext underline for the preceding paragraph.
        let mut text = String::with_capacity(self.draft.len());
        let mut starts = Vec::with_capacity(self.count());
        let mut row = 0;
        for range in &self.ranges {
            let page = &self.draft[range.clone()];
            starts.push(row);
            text.push_str(page);
            text.push('\n');
            row += page.matches('\n').count() + 1;
        }
        let rows = references::resolve_fragment(&text, target).into_range(self.language)?;
        let index = starts.partition_point(|&start| start <= rows.start) - 1;
        Ok((index, rows.start - starts[index]))
    }

    /// Find a root row, ignoring coincident line numbers in transclusions.
    pub fn rendered_row(&self, lines: &[crate::ReadingLine], source: usize) -> Result<usize> {
        lines
            .iter()
            .position(|line| {
                line.depth == 0
                    && !line.layout.truncated
                    && (line.source_row as usize
                        ..=line.layout.last_source_row.unwrap_or(line.source_row) as usize)
                        .contains(&source)
            })
            .ok_or_else(|| {
                self.language
                    .text(
                        "Фрагмент не отображается на слайде",
                        "Fragment is not displayed on this slide",
                    )
                    .into()
            })
    }

    /// Keep the overview local to the immutable presentation snapshot.
    pub fn label(&self, index: usize) -> Option<String> {
        let span = self.ranges.get(index)?;
        let first = self.draft[span.clone()]
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("");
        let body = first.trim_start_matches('#');
        let text = if (1..=6).contains(&(first.len() - body.len())) && body.starts_with([' ', '\t'])
        {
            references::atx_title(body.trim_start())
        } else {
            first
        };
        // Bound inline formatting work for a single very long source line.
        let snippet: String = text.chars().take(4096).collect();
        let caption = markup::plain_snippet(&snippet);
        let mut chars = caption.trim().chars();
        let mut label: String = chars.by_ref().take(100).collect();
        if chars.next().is_some() {
            label.push('…');
        }
        Some(label)
    }

    pub fn count(&self) -> usize {
        self.ranges.len()
    }
    pub fn page(&self, v: &Vault, index: usize) -> Result<ReadingPage> {
        let span = self.ranges.get(index).ok_or("Слайд не найден")?;
        let buffers = crate::ReadingBuffers::for_slides(self.language)
            .with_strict_line_breaks(self.strict_line_breaks);
        v.reading_with_buffers(
            self.note.clone(),
            self.draft[span.clone()].to_owned(),
            None,
            &buffers,
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn setup() -> (tempfile::TempDir, Vault, Note) {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("А.md"), "\u{feff}текст\r\n").unwrap();
        fs::write(d.path().join("Б.md"), "вложение\n\n---\n\nхвост").unwrap();
        fs::write(d.path().join("рис.png"), "stub").unwrap();
        let v = Vault::open(d.path()).unwrap();
        let note = v.read("А.md").unwrap();
        (d, v, note)
    }
    #[test]
    fn slide_links_use_visible_snapshot_and_local_blocks() {
        let (_d, v, n) = setup();
        let deck = Slides::new(n,"---\nk: v\n---\n# Раздел\n%%\n## Цель здесь\n---\n%%\n---\n^orphan\nстрока ^dup\n---\n## Цель здесь\nтекст ^here\n\nещё ^dup".into());
        assert!(deck.local_link(&v, "А.md", "#Раздел"));
        assert!(deck.local_link(&v, "Б.md", "А#^here"));
        assert!(!deck.local_link(&v, "Б.md", "#Раздел"));
        assert!(!deck.local_link(&v, "А.md", "Б#Раздел"));
        assert_eq!(
            deck.destination("А#Раздел#Цель%20здесь|перейти"),
            Ok((2, 0))
        );
        assert_eq!(deck.destination("#%5Ehere"), Ok((2, 1)));
        assert!(deck.destination("#^dup").is_err());
        assert!(deck.destination("#^orphan").is_err());
        assert!(deck.destination("#строка ^dup").is_err());
    }
    #[test]
    fn same_slide_anchor_skips_embedded_rows() {
        let (_d, v, n) = setup();
        let deck = Slides::new(n, "[[#Дальше]]\n![[Б]]\n# Дальше\nслово ^ref".into());
        let page = deck.page(&v, 0).unwrap();
        let (index, source) = deck.destination("#Дальше").unwrap();
        assert_eq!((index, source), (0, 2));
        let rendered = deck.rendered_row(&page.lines, source).unwrap();
        assert!(rendered > source);
        assert!(page.lines[rendered].heading);
        assert_eq!(deck.destination("#^ref"), Ok((0, 3)));
        assert!(deck.rendered_row(&page.lines, 99).is_err());
        let mut lines = page.lines;
        lines[rendered].layout.truncated = true;
        assert!(deck.rendered_row(&lines, source).is_err());
    }
    #[test]
    fn boundaries_and_fenced_code() {
        let (_d, v, n) = setup();
        let s=Slides::new(n,"---\r\nkey: a\r\n---\r\n# Привет 🌱\r\n---\r\n~~~rs\n---\n~~~\n---  \n> ---\n----\n   ---\n".into());
        assert_eq!(s.count(), 3);
        assert_eq!(&s.draft[s.ranges[0].clone()], "# Привет 🌱\n");
        assert!(
            s.page(&v, 1)
                .unwrap()
                .lines
                .iter()
                .any(|l| l.code.is_some() && l.text == "---")
        );
        assert!(s.page(&v, 3).is_err());
    }
    #[test]
    fn draft_embeds_and_no_writes() {
        let (d, v, n) = setup();
        let s = Slides::new(
            n,
            "# Доклад\n**слово**\n- [ ] проверить\n---\n![[Б]]\n![[рис.png]]".into(),
        );
        let a = s.page(&v, 0).unwrap();
        assert!(a.lines.iter().any(|l| l.heading && l.text == "Доклад"));
        assert!(a.lines.iter().any(|l| !l.formats.is_empty()));
        assert!(a.lines.iter().any(|l| l.task.is_some()));
        let b = s.page(&v, 1).unwrap();
        assert_eq!(s.count(), 2);
        assert!(b.lines.iter().any(|l| l.depth > 0 && l.text == "хвост"));
        assert!(b.lines.iter().any(|l| l.picture.is_some()));
        assert_eq!(
            fs::read(d.path().join("А.md")).unwrap(),
            "\u{feff}текст\r\n".as_bytes()
        );
        assert_eq!(
            fs::read_to_string(d.path().join("Б.md")).unwrap(),
            "вложение\n\n---\n\nхвост"
        );
    }
    #[test]
    fn presenter_comments_never_split_pages_or_reach_overview() {
        let (_d, v, n) = setup();
        let slides = Slides::new(
            n,
            concat!(
                "---\r\ntitle: Secret\r\n---\r\n",
                "%% Private\r\n---\r\n![[Б]] %%\r\n",
                "# **Введение** %% Private %% ###\r\n---\r\n",
                "<!-- Private\n---\n![[Б]] -->\n## Итог\n",
                "---\n~~~md\n%% пример %%\n<!-- пример -->\n---\n~~~\n",
            )
            .into(),
        );
        assert_eq!(slides.count(), 3);
        assert_eq!(slides.label(0).as_deref(), Some("Введение"));
        assert_eq!(slides.label(1).as_deref(), Some("Итог"));
        for i in 0..2 {
            let page = slides.page(&v, i).unwrap();
            assert!(
                page.lines
                    .iter()
                    .all(|l| l.depth == 0 && !l.text.contains("Private"))
            );
        }
        let code = slides.page(&v, 2).unwrap();
        assert!(code.lines.iter().any(|l| l.text == "%% пример %%"));
        assert!(code.lines.iter().any(|l| l.text == "<!-- пример -->"));
    }

    #[test]
    fn embedded_comments_are_hidden_before_fragment_resolution() {
        let (dir, _, n) = setup();
        let outer = "---\r\nkey: value\r\n---\r\n# Topic\r\n![[Inner#Part]]\r\n";
        let inner = concat!(
            "<!--\n# Part\nprivate heading\n![[рис.png]]\n-->\n",
            "# Part\nPublic\ntext\n\n",
            "%% presenter only\n---\n![[рис.png]]\n%%\n",
            "<!-- secret\n![[рис.png]]\n-->\n",
            "~~~html\n<!-- literal -->\n~~~\n",
            "# Next\nunrelated\n"
        );
        fs::write(dir.path().join("Б.md"), outer).unwrap();
        fs::write(dir.path().join("Inner.md"), inner).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let show = Slides::new(n, "![[Б#Topic]]\n---\n![[Inner#Missing]]".into())
            .with_reading_options(crate::UiLanguage::En, true);
        assert_eq!(show.count(), 2);
        let page = show.page(&vault, 0).unwrap();
        assert!(page.sources.strict_line_breaks);
        assert!(
            page.lines
                .iter()
                .any(|l| l.depth == 2 && l.text == "Public text")
        );
        assert!(
            page.lines
                .iter()
                .any(|l| l.code.is_some() && l.text == "<!-- literal -->")
        );
        for line in &page.lines {
            assert!(line.picture.is_none());
            assert!(
                line.spans
                    .iter()
                    .all(|(_, token)| !matches!(token, crate::Inline::Picture(_)))
            );
            for hidden in ["private", "presenter", "secret", "unrelated", "рис.png"] {
                assert!(!line.text.contains(hidden));
            }
        }
        let missing = show.page(&vault, 1).unwrap();
        assert!(
            missing
                .lines
                .iter()
                .any(|l| l.embed_warning && l.text.contains("Fragment not found"))
        );
        assert_eq!(fs::read_to_string(dir.path().join("Б.md")).unwrap(), outer);
        assert_eq!(
            fs::read_to_string(dir.path().join("Inner.md")).unwrap(),
            inner
        );
    }

    #[test]
    fn empty_slides_and_unclosed_fence() {
        let (_d, v, n) = setup();
        let blank = Slides::new(n.clone(), String::new());
        assert_eq!(blank.count(), 1);
        blank.page(&v, 0).unwrap();
        assert_eq!(Slides::new(n.clone(), "а\n---\n---\n".into()).count(), 3);
        assert_eq!(Slides::new(n, "а\n---\n~~~\n---\n".into()).count(), 2);
    }
}
