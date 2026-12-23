//! CheKakObs: accelerate fit comparisons for common short Windows prose.
//! Only answers separated fit comparisons. Native shaping handles close calls.
use gpui::{App, Font, Global, Pixels, px};
use std::{collections::HashMap, rc::Rc};

#[derive(Default)]
struct Cache(HashMap<(Font, u32, Alphabet), Option<Rc<Prose>>>);
impl Global for Cache {}

pub(super) struct Prose {
    bounds: [(f32, f32); 0x452],
    stable: bool,
}

// Mixed-script pairs are expensive on Windows. Only calibrate sets used by
// enough distinct rows in this pass. Never mix bounds across alphabets.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Alphabet {
    Latin,
    Cyrillic,
    Mixed,
}

#[derive(Default)]
struct Profile {
    seen: u8,
    table: Option<Rc<Prose>>,
}

#[derive(Default)]
pub(super) struct Calibration([Profile; 3]);

impl Calibration {
    pub(super) fn for_line(
        &mut self,
        text: &str,
        font: &Font,
        size: Pixels,
        starts: impl Fn(&str) -> Vec<Pixels>,
        cx: &mut App,
    ) -> Option<&Prose> {
        if !(16..=512).contains(&text.len()) {
            return None;
        }
        let alphabet = if text.is_ascii() {
            Alphabet::Latin
        } else if !text.as_bytes().iter().any(u8::is_ascii_alphabetic) {
            Alphabet::Cyrillic
        } else {
            Alphabet::Mixed
        };
        let profile = &mut self.0[alphabet as usize];
        if profile.seen < 16 {
            if !text
                .chars()
                .all(|c| matches!(c, ' '..='~' | 'А'..='я' | 'ё' | 'Ё'))
            {
                return None;
            }
            profile.seen += 1;
            if profile.seen == 16 {
                profile.table = Prose::cached(alphabet, font, size, starts, cx);
            }
        }
        profile.table.as_deref()
    }
}

impl Prose {
    fn cached(
        alphabet: Alphabet,
        font: &Font,
        size: Pixels,
        starts: impl Fn(&str) -> Vec<Pixels>,
        cx: &mut App,
    ) -> Option<Rc<Self>> {
        // Restrict the optimization to the standard Windows editor face. Other
        // shapers, faces and OpenType settings can introduce contextual changes.
        if !cfg!(windows) || font != &gpui::font("Segoe UI") {
            return None;
        }
        let cache = cx.default_global::<Cache>();
        cache
            .0
            .entry((font.clone(), f32::from(size).to_bits(), alphabet))
            .or_insert_with(|| Self::measure(alphabet, &starts).map(Rc::new))
            .clone()
    }

    fn check_runs(&self, alphabet: Alphabet, starts: impl Fn(&str) -> Vec<Pixels>) -> bool {
        let unit = match alphabet {
            Alphabet::Latin => "AVATAR office WA To ffi 123.45 (2026) www ",
            Alphabet::Cyrillic => "Статья об озёрах. Ёж и ёлка, чаща 123.45 (2026) ",
            Alphabet::Mixed => "AVATAR офис и office. Тест WA To ffi Ёж 123.45 (2026) ",
        };
        let text = unit.repeat(512 / unit.len());
        let positions = starts(&text);
        if positions.len() != text.chars().count() + 1 {
            return false;
        }
        let (mut low, mut high) = (0_f64, 0_f64);
        text.chars().zip(positions.iter().skip(1)).all(|(c, &x)| {
            let (lo, hi) = self.bounds[c as usize];
            low += f64::from(lo);
            high += f64::from(hi);
            let actual = f64::from(f32::from(x));
            actual >= low - 0.01 && actual <= high + 0.01
        })
    }

    fn measure(alphabet: Alphabet, starts: impl Fn(&str) -> Vec<Pixels>) -> Option<Self> {
        // Plain left-to-right letters, digits and punctuation. No controls,
        // marks, joining scripts, tabs or glyph sequences with substitutions.
        let chars: Vec<char> = (' '..='~')
            .filter(|c| alphabet != Alphabet::Cyrillic || !c.is_ascii_alphabetic())
            .chain(
                ('А'..='я')
                    .chain(['Ё', 'ё'])
                    .filter(|_| alphabet != Alphabet::Latin),
            )
            .collect();
        let mut table = Self {
            bounds: [(f32::INFINITY, 0.); 0x452],
            stable: false,
        };
        for &a in &chars {
            let row = chars.iter().flat_map(|&b| [a, b]).collect::<String>();
            let positions = starts(&row);
            if positions.len() != row.chars().count() + 1 {
                return None;
            }
            for (c, pair) in row.chars().zip(positions.windows(2)) {
                let advance = f32::from(pair[1] - pair[0]);
                if !advance.is_finite() || advance <= 0. {
                    return None;
                }
                let entry = &mut table.bounds[c as usize];
                entry.0 = entry.0.min(advance);
                entry.1 = entry.1.max(advance);
            }
        }
        // Include advances at line boundaries, not only between neighbours.
        for c in chars {
            let single = starts(&c.to_string());
            if single.len() != 2 {
                return None;
            }
            let entry = &mut table.bounds[c as usize];
            entry.0 = entry.0.min(f32::from(single[1]));
            entry.1 = entry.1.max(f32::from(single[1]));
        }
        // Only use the tighter rounding allowance if every measured advance
        // is stable in isolation and across all calibrated neighbours. Also
        // check longer runs for contextual substitutions and accumulated drift.
        table.stable = table
            .bounds
            .iter()
            .all(|&(lo, hi)| hi == 0. || hi - lo <= 0.001)
            && table.check_runs(alphabet, &starts);
        // ASCII digits have identical grapheme and Unicode line-break classes.
        // Bound every digit by the whole set, even in proportional fonts.
        let digits = &mut table.bounds[b'0' as usize..=b'9' as usize];
        let bounds = digits
            .iter()
            .fold((f32::INFINITY, 0_f32), |(lo, hi), &(a, b)| {
                (lo.min(a), hi.max(b))
            });
        digits.fill(bounds);
        Some(table)
    }
}

// Reused across comparisons and rows, never retained by the editor. Only
// printable ASCII and basic Russian letters can have entries in Prose, so
// every scalar is one complete grapheme. Fall back for the entire row when
// encountering a combining mark or any other uncalibrated character.
#[derive(Default)]
pub(super) struct Line {
    pub ends: Vec<usize>,
    prefix: Vec<(f64, f64)>,
    stable: bool,
}

impl Line {
    pub(super) fn prepare(&mut self, table: &Prose, text: &str) -> bool {
        if !(16..=512).contains(&text.len()) {
            return false;
        }
        self.stable = table.stable;
        self.ends.clear();
        self.prefix.resize(text.len() + 1, (0., 0.));
        let (mut lo, mut hi) = (0., 0.);
        for (start, c) in text.char_indices() {
            let Some(&(min, max)) = table.bounds.get(c as usize) else {
                return false;
            };
            if max == 0. {
                return false;
            }
            lo += f64::from(min);
            hi += f64::from(max);
            let end = start + c.len_utf8();
            self.ends.push(end);
            self.prefix[end] = (lo, hi);
        }
        true
    }

    // Only byte offsets from ends (and zero) are queried. Use the nearest
    // edge, forcing new measurements before a resize crosses a possible break.
    pub(super) fn compare(
        &self,
        range: std::ops::Range<usize>,
        available: Pixels,
    ) -> Option<Pixels> {
        let start = self.prefix[range.start];
        let end = self.prefix[range.end];
        let (lo, hi) = ((end.0 - start.0) as f32, (end.1 - start.1) as f32);
        // The prefix sums include the measured spread of each scalar. For
        // stable runs reserve an additional quarter pixel plus a relative
        // allowance larger than 512 single-precision accumulation steps.
        let margin = if self.stable {
            0.25 + hi * 0.0001
        } else {
            2. + hi * 0.01
        };
        if px(hi + margin) <= available {
            Some(px(hi + margin))
        } else if px(lo - margin) > available {
            Some(px(lo - margin))
        } else {
            None
        }
    }
}

/// A pass has one font, indent policy and tab width. A cached layout can be
/// shared by dates, numbered entries, etc. only if no exact fit probe depended
/// on a digit. Indent and all byte offsets are invariant under substitution.
#[derive(Default)]
pub(super) struct Numbered {
    key: Vec<u8>,
    rows: HashMap<Box<[u8]>, super::MeasuredWrap>,
}

impl Numbered {
    pub(super) fn lookup(&mut self, text: &str) -> Option<super::MeasuredWrap> {
        self.key.clear();
        if !(16..=512).contains(&text.len()) || !text.as_bytes().iter().any(u8::is_ascii_digit) {
            return None;
        }
        self.key.extend_from_slice(text.as_bytes());
        for b in &mut self.key {
            if b.is_ascii_digit() {
                *b = b'0';
            }
        }
        self.rows.get(self.key.as_slice()).cloned()
    }

    pub(super) fn remember(&mut self, row: &super::MeasuredWrap) {
        if self.key.is_empty() || row.boundaries.len() > 16 {
            return;
        }
        if self.rows.len() == 128 {
            self.rows.clear();
        }
        self.rows.insert(self.key.as_slice().into(), row.clone());
    }
}
