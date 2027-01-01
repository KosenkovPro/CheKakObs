//! Text geometry uses fractions of the rotated crop box, origin at the top left.
use hayro_interpret::{
    self as h, TransformExt,
    font::{Glyph, GlyphRun},
    hayro_cmap::BfString,
    kurbo::{BezPath, Point, Rect},
};
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Default, Serialize, Deserialize, Debug)]
pub struct PdfText {
    pub text: String,
    // Source byte offsets of nonempty text runs. These are candidates, not
    // portable PDF.js item IDs. Imported anchors require independent agreement.
    #[serde(default)]
    pub runs: Vec<usize>,
    // Byte positions of one-byte separators inferred from glyph geometry.
    // These are searchable, but do not belong to either adjacent glyph.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<usize>,
    // UTF-8 start offset and normalized glyph bounds
    pub glyphs: Vec<(usize, [u16; 4])>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PdfHit {
    pub page: u32,
    pub range: Range<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PdfSearch {
    pub case_sensitive: bool,
    pub whole_words: bool,
    pub diacritics: bool,
}

// A match must map back to original UTF-8 bytes, including combining marks and
// the exact spelling used by the document. ASCII needs no offset map.
struct SearchText<'a> {
    value: std::borrow::Cow<'a, str>,
    boundaries: Vec<(usize, usize)>,
}
impl<'a> SearchText<'a> {
    fn new(source: &'a str, diacritics: bool, cancelled: &impl Fn() -> bool) -> Option<Self> {
        use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
        use unicode_segmentation::UnicodeSegmentation;
        if source.is_ascii() {
            return Some(Self {
                value: source.into(),
                boundaries: vec![],
            });
        }
        let mut value = String::with_capacity(source.len());
        let mut boundaries = vec![];
        for (i, (start, cluster)) in source.grapheme_indices(true).enumerate() {
            if i % 1024 == 0 && cancelled() {
                return None;
            }
            let before = value.len();
            if cluster.is_ascii() {
                value.push_str(cluster)
            } else if diacritics {
                value.extend(cluster.nfc())
            } else {
                value.extend(cluster.nfd().filter(|&c| !is_combining_mark(c)).nfc())
            }
            if value.len() != before {
                boundaries.push((before, start))
            }
        }
        boundaries.push((value.len(), source.len()));
        Some(Self {
            value: value.into(),
            boundaries,
        })
    }
    fn original(&self, range: Range<usize>) -> Option<Range<usize>> {
        if self.boundaries.is_empty() {
            return Some(range);
        }
        let offset = |n| {
            self.boundaries
                .binary_search_by_key(&n, |p| p.0)
                .ok()
                .map(|i| self.boundaries[i].1)
        };
        Some(offset(range.start)?..offset(range.end)?)
    }
}
impl PdfSearch {
    pub fn matches(self, pages: &[PdfText], query: &str) -> Vec<PdfHit> {
        self.matches_until(pages, query, || false)
            .unwrap_or_default()
    }

    /// Cancellation discards all partial hits. A completed search with no
    /// matches is distinct from a request superseded by a new query.
    pub fn matches_until(
        self,
        pages: &[PdfText],
        query: &str,
        cancelled: impl Fn() -> bool,
    ) -> Option<Vec<PdfHit>> {
        if cancelled() {
            return None;
        }
        if query.len() > 4096 {
            return Some(vec![]);
        }
        let mut pattern = SearchText::new(query, self.diacritics, &cancelled)?
            .value
            .split_whitespace()
            .map(regex::escape)
            .collect::<Vec<_>>()
            .join(r"\s+");
        if pattern.is_empty() {
            return Some(vec![]);
        }
        if self.whole_words {
            pattern = format!(r"\b{{start-half}}{pattern}\b{{end-half}}")
        }
        let Ok(re) = regex::RegexBuilder::new(&pattern)
            .case_insensitive(!self.case_sensitive)
            .build()
        else {
            return Some(vec![]);
        };
        let mut hits = vec![];
        for (i, p) in pages.iter().enumerate() {
            if cancelled() {
                return None;
            }
            let text = SearchText::new(&p.text, self.diacritics, &cancelled)?;
            for (index, m) in re.find_iter(&text.value).enumerate() {
                if index % 256 == 0 && cancelled() {
                    return None;
                }
                if let Some(range) = text.original(m.range()) {
                    hits.push(PdfHit {
                        page: i as u32 + 1,
                        range,
                    });
                    if hits.len() >= 10000 {
                        return (!cancelled()).then_some(hits);
                    }
                }
            }
        }
        (!cancelled()).then_some(hits)
    }
}
#[test]
fn superseded_pdf_search_discards_partial_hits() {
    let calls = std::cell::Cell::new(0);
    let pages = [PdfText {
        text: "word ".repeat(600),
        ..Default::default()
    }];
    let result = PdfSearch::default().matches_until(&pages, "word", || {
        calls.set(calls.get() + 1);
        calls.get() == 4
    });
    assert!(result.is_none());
    assert_eq!(
        PdfSearch::default().matches_until(&pages, "absent", || false),
        Some(vec![])
    );
}

pub fn pdf_matches(pages: &[PdfText], query: &str) -> Vec<PdfHit> {
    PdfSearch::default().matches(pages, query)
}
impl PdfText {
    /// Incoming text-layer links count UTF-16 code units within items.
    /// Keep a conservative fallback for simple PDFs. Different segmentation
    /// (columns, font changes, ligatures) must never be treated as glyph indices.
    pub fn imported_selection(&self, [i, a, j, b]: [u32; 4]) -> Option<Range<usize>> {
        fn offset(s: &str, mut units: u32) -> Option<usize> {
            for (at, ch) in s.char_indices() {
                if units == 0 {
                    return Some(at);
                }
                units = units.checked_sub(ch.len_utf16() as u32)?;
            }
            (units == 0).then_some(s.len())
        }
        let last = j as usize;
        let runs = self.runs.get(..=last)?;
        let mut lines = self.text.split('\n');
        let mut start = 0;
        for (index, &at) in runs.iter().enumerate() {
            let line = lines.next()?;
            let next = self.runs.get(index + 1).copied().unwrap_or(self.text.len());
            if start != at || self.text.get(at..next)?.trim_end_matches('\n') != line {
                return None;
            }
            start += line.len() + 1;
        }
        let locate = |idx: u32, units: u32| {
            let at = *runs.get(idx as usize)?;
            let item = self.text.get(at..)?.split('\n').next()?;
            Some(at + offset(item, units)?)
        };
        let range = locate(i, a)?..locate(j, b)?;
        let selected = self.text.get(range.clone())?;
        if selected.trim().is_empty() {
            return None;
        }
        // UTF-16 boundaries alone do not rule out splitting a combining
        // sequence or a joined emoji. Never round a link to a different word.
        for at in [range.start, range.end] {
            let mut cursor = unicode_segmentation::GraphemeCursor::new(at, self.text.len(), true);
            if !cursor.is_boundary(&self.text, 0).ok()? {
                return None;
            }
        }
        Some(range)
    }
    /// Only export ranges that the same layer can resolve exactly. Other
    /// readers may split the page into different text items.
    pub fn selection_points(&self, range: Range<usize>) -> Option<[u32; 4]> {
        let locate = |at| {
            let item = self
                .runs
                .partition_point(|&start| start <= at)
                .checked_sub(1)?;
            let prefix = self.text.get(self.runs[item]..at)?;
            Some((
                u32::try_from(item).ok()?,
                u32::try_from(prefix.encode_utf16().count()).ok()?,
            ))
        };
        let (i, a) = locate(range.start)?;
        let (j, b) = locate(range.end)?;
        let points = [i, a, j, b];
        (self.imported_selection(points)? == range).then_some(points)
    }

    pub fn rects(&self, range: Range<usize>) -> Vec<[u16; 4]> {
        let mut lines: Vec<[u16; 4]> = Vec::new();
        if range.is_empty() || self.text.get(range.clone()).is_none() {
            return lines;
        }
        let mut start = self
            .glyphs
            .partition_point(|g| g.0 <= range.start)
            .saturating_sub(1);
        if self.gaps.binary_search(&range.start).is_ok() {
            start = (start + 1).min(self.glyphs.len());
        }
        for &(_, b) in self.glyphs[start..].iter().take_while(|g| g.0 < range.end) {
            if let Some(last) = lines.last_mut()
                && last[1] == b[1]
                && last[3] == b[3]
                && b[0] >= last[0]
                && b[0] <= last[2].saturating_add(900)
            {
                last[2] = last[2].max(b[2])
            } else {
                lines.push(b)
            }
        }
        lines
    }
    pub fn at(&self, x: u16, y: u16) -> Option<Range<usize>> {
        let i = self
            .glyphs
            .iter()
            .position(|&(_, [l, t, r, b])| l <= x && x <= r && t <= y && y <= b)?;
        let start = self.glyphs[i].0;
        let mut end = self.glyphs.get(i + 1).map_or(self.text.len(), |g| g.0);
        if end > start && self.gaps.binary_search(&(end - 1)).is_ok() {
            end -= 1;
        }
        (end > start && self.text.get(start..end).is_some()).then_some(start..end)
    }
}
struct Layer {
    width: f64,
    height: f64,
    prev: Option<(Point, f64)>,
    page: PdfText,
    remaining: usize,
    overflow: bool,
}
impl h::Device<'_> for Layer {
    fn draw_path(&mut self, _: &BezPath, _: h::DrawProps<'_>, _: &h::DrawMode) {}
    fn push_clip_path(&mut self, _: &h::ClipPath) {}
    fn pop_clip(&mut self) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<h::SoftMask<'_>>,
        _: h::BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn pop_transparency_group(&mut self) {}
    fn draw_image(&mut self, _: h::Image<'_, '_>, _: h::ImageDrawProps<'_>) {}
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, '_>, props: h::DrawProps<'_>, _: &h::DrawMode) {
        let mut first = true;
        for g in run.glyphs() {
            let Some(s) = g.as_unicode() else { continue };
            let advance = match &**g {
                Glyph::Outline(v) => v.advance_width(),
                Glyph::Type3(v) => v.advance_width(),
            }
            .unwrap_or(500.);
            let matrix = props.transform * g.transform();
            let area = matrix.transform_rect_bbox(Rect::new(0., -210., advance as f64, 800.));
            if !area.is_finite()
                || area.x1 <= 0.
                || area.y1 <= 0.
                || area.x0 >= self.width
                || area.y0 >= self.height
            {
                continue;
            }
            if self.remaining == 0 || self.page.text.len() >= 1 << 20 {
                self.overflow = true;
                return;
            }
            self.remaining -= 1;
            let p = &mut self.page;
            // Project the gap onto the baseline and its normal. Page rotation
            // must not turn a single word into one line per character.
            let origin = matrix * Point::ZERO;
            let axis = matrix * Point::new(1000., 0.) - origin;
            let height = (matrix * Point::new(0., 1000.) - origin).hypot();
            if let Some((last, prev_height)) = self.prev
                && axis.hypot() > 0.
            {
                let h = height.max(prev_height);
                let delta = origin - last;
                let unit = axis.normalize();
                let separator = if delta.cross(unit).abs() > h * 0.55 {
                    Some('\n')
                } else if delta.dot(unit) > h * 0.18 && !p.text.ends_with(' ') {
                    Some(' ')
                } else {
                    None
                };
                if let Some(separator) = separator {
                    p.gaps.push(p.text.len());
                    p.text.push(separator);
                }
            }
            if first || p.text.ends_with('\n') {
                p.runs.push(p.text.len());
                first = false;
            }
            self.prev = Some((matrix * Point::new(advance as f64, 0.), height));
            let xy = |v: f64, dim: f64| (v / dim * 65535.).round() as u16;
            p.glyphs.push((
                p.text.len(),
                [
                    xy(area.x0, self.width),
                    xy(area.y0, self.height),
                    xy(area.x1, self.width),
                    xy(area.y1, self.height),
                ],
            ));
            match s {
                BfString::Char(c) => p.text.push(c),
                BfString::String(s) => p.text.push_str(&s),
            }
        }
    }
}
/// Run in the PDF worker only. Never fetch external fonts or other resources.
pub fn pdf_text(bytes: Vec<u8>) -> crate::Result<Vec<PdfText>> {
    extract(bytes, None).map(|(layers, _)| layers)
}
pub fn pdf_text_page(bytes: Vec<u8>, number: u32) -> crate::Result<(Vec<PdfText>, u32)> {
    extract(bytes, Some(number))
}
fn extract(bytes: Vec<u8>, number: Option<u32>) -> crate::Result<(Vec<PdfText>, u32)> {
    let doc =
        h::hayro_syntax::Pdf::new(bytes).map_err(|_| "Не удалось открыть текстовый слой PDF")?;
    let pages = doc.pages();
    if pages.is_empty() || pages.len() > 5000 {
        return Err("Ожидается от 1 до 5000 страниц".into());
    }
    let cache = h::InterpreterCache::new();
    let mut remaining = 500_000;
    let mut out = Vec::new();
    let count = pages.len() as u32;
    if number.is_some_and(|n| n == 0 || n > count) {
        return Err("Страница PDF не найдена".into());
    }
    for page in pages
        .iter()
        .skip((number.unwrap_or(1) - 1) as usize)
        .take(if number.is_some() { 1 } else { pages.len() })
    {
        let (w, h) = page.render_dimensions();
        let mut layer = Layer {
            width: w.into(),
            height: h.into(),
            prev: None,
            page: Default::default(),
            remaining,
            overflow: false,
        };
        let mut ctx = h::Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0., 0., layer.width, layer.height),
            &cache,
            page.xref(),
            Default::default(),
        );
        h::interpret_page(page, &mut ctx, &mut layer);
        if layer.overflow {
            return Err("Слишком большой текстовый слой PDF".into());
        }
        remaining = layer.remaining;
        out.push(layer.page)
    }
    Ok((out, count))
}

#[test]
fn pdf_inferred_gaps_do_not_extend_clicked_glyphs() {
    let a = [10, 10, 20, 20];
    let b = [40, 10, 50, 20];
    let c = [10, 40, 20, 50];
    let p = PdfText {
        text: "🧭 B\nC".into(),
        runs: vec![0, 7],
        gaps: vec![4, 6],
        glyphs: vec![(0, a), (5, b), (7, c)],
    };
    assert_eq!(p.at(15, 15), Some(0..4));
    assert_eq!(p.at(45, 15), Some(5..6));
    assert_eq!(p.selection_points(5..6), Some([0, 3, 0, 4]));
    assert_eq!(p.imported_selection([0, 3, 1, 1]), Some(5..8));
    assert_eq!(p.imported_selection([0, 1, 0, 2]), None);
    assert!(p.rects(4..5).is_empty());
    assert_eq!(p.rects(6..8), vec![c]);
    let combined = PdfText {
        text: "e\u{301}x".into(),
        runs: vec![0],
        ..Default::default()
    };
    assert_eq!(combined.imported_selection([0, 0, 0, 1]), None);
    assert_eq!(combined.imported_selection([0, 0, 0, 2]), Some(0..3));
}

#[test]
fn literal_unicode_pdf_search() {
    let p = PdfText {
        text: "Ёж\n[тест] ёж [ТЕСТ]".into(),
        ..Default::default()
    };
    let hits = pdf_matches(std::slice::from_ref(&p), "ёж [тест]");
    assert_eq!(hits.len(), 2);
    assert_eq!(&p.text[hits[0].range.clone()], "Ёж\n[тест]");
    assert!(pdf_matches(&[p], ".*").is_empty());
}

#[test]
fn pdf_filters_preserve_source_bytes() {
    let pages = [PdfText {
        text: "🧭 Café Cafe\u{301} CAFÉ cafe cafes _cafe cafe2\nЁж Еж ёжик".into(),
        ..Default::default()
    }];
    let search = |opts: PdfSearch, q: &str| {
        opts.matches(&pages, q)
            .into_iter()
            .map(|h| &pages[0].text[h.range])
            .collect::<Vec<_>>()
    };
    let mut opts = PdfSearch {
        whole_words: true,
        ..Default::default()
    };
    assert_eq!(
        search(opts, "cafe"),
        ["Café", "Cafe\u{301}", "CAFÉ", "cafe"]
    );
    assert_eq!(search(opts, "еж"), ["Ёж", "Еж"]);
    opts.diacritics = true;
    assert_eq!(search(opts, "ёж"), ["Ёж"]);
    assert_eq!(search(opts, "cafe"), ["cafe"]);
    assert_eq!(search(opts, "café"), ["Café", "Cafe\u{301}", "CAFÉ"]);
    opts.case_sensitive = true;
    assert_eq!(search(opts, "Café"), ["Café", "Cafe\u{301}"]);
    assert_eq!(search(opts, "café"), Vec::<&str>::new());
    opts.whole_words = false;
    assert_eq!(search(opts, "cafe"), ["cafe", "cafe", "cafe", "cafe"]);
    assert!(search(Default::default(), "\u{301}").is_empty());
}
#[test]
fn pdf_whole_word_handles_punctuation_and_lines() {
    let pages = [PdfText {
        text: "C++ C++17 aC++ [one]\ntwo. [one] twofold".into(),
        ..Default::default()
    }];
    let opts = PdfSearch {
        whole_words: true,
        ..Default::default()
    };
    assert_eq!(opts.matches(&pages, "C++").len(), 1);
    let hits = opts.matches(&pages, "[one] two");
    assert_eq!(hits.len(), 1);
    assert_eq!(&pages[0].text[hits[0].range.clone()], "[one]\ntwo");
}
