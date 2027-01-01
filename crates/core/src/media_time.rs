//! Time fragments for local media. Only normalized decimal numbers reach HTML.
use super::Result;

#[derive(Clone, Copy, Debug, Default, Eq)]
pub struct MediaTime {
    start: u64,
    end: Option<u64>,
    explicit: bool,
}

// Playback bounds are identical for the whole file and #t=0. Only links,
// tabs and saved selections need to retain the distinction.
impl PartialEq for MediaTime {
    fn eq(&self, other: &Self) -> bool {
        self.milliseconds() == other.milliseconds()
    }
}

fn millis(text: &str) -> Option<u64> {
    let number = |s: &str| {
        (!s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
            .then(|| s.parse::<u64>().ok())
            .flatten()
    };
    let (whole, frac) = text.split_once('.').unwrap_or((text, ""));
    let mut parts = whole.rsplit(':');
    let seconds = number(parts.next()?)?;
    let minutes = parts.next().map(number);
    let hours = parts.next().map(number);
    if parts.next().is_some() || (minutes.is_some() && seconds >= 60) {
        return None;
    }
    let minutes = minutes.unwrap_or(Some(0))?;
    if hours.is_some() && minutes >= 60 {
        return None;
    }
    let hours = hours.unwrap_or(Some(0))?;
    let sec = hours
        .checked_mul(3600)?
        .checked_add(minutes.checked_mul(60)?)?
        .checked_add(seconds)?;
    if frac.len() > 9 || !frac.bytes().all(|b| b.is_ascii_digit()) || text.ends_with('.') {
        return None;
    }
    let mut decimal = 0;
    for digit in frac.bytes().chain(std::iter::repeat(b'0')).take(3) {
        decimal = decimal * 10 + u64::from(digit - b'0');
    }
    sec.checked_mul(1000)?.checked_add(decimal)
}
impl MediaTime {
    fn time_field(link: &str) -> Option<&str> {
        let (_, fragment) = crate::references::address(link).split_once('#')?;
        fragment.split('&').find_map(|s| s.strip_prefix("t="))
    }

    /// A link starting at zero explicitly selects a segment, even though its
    /// normalized bounds are identical to the whole file.
    pub fn has_fragment(link: &str) -> bool {
        Self::time_field(link).is_some()
    }

    pub fn parse(link: &str) -> Result<Self> {
        let Some(t) = Self::time_field(link) else {
            return Ok(Self::default());
        };
        let t = t.strip_prefix("npt:").unwrap_or(t);
        let (first, last) = t.split_once(',').unwrap_or((t, ""));
        let invalid = "Некорректная временная метка";
        if first.is_empty() && last.is_empty() {
            return Err(invalid.into());
        }
        let start = if first.is_empty() {
            0
        } else {
            millis(first).ok_or(invalid)?
        };
        let end = if last.is_empty() {
            None
        } else {
            Some(millis(last).filter(|n| *n > start).ok_or(invalid)?)
        };
        Ok(Self {
            start,
            end,
            explicit: true,
        })
    }

    pub fn is_explicit(self) -> bool {
        self.explicit
    }

    /// Older audio windows stored an explicit zero as Some("").
    pub fn with_explicit_start(self) -> Self {
        Self {
            explicit: true,
            ..self
        }
    }

    pub fn same_selection(self, other: Self) -> bool {
        self == other && self.explicit == other.explicit
    }

    pub fn selection(self) -> Option<Self> {
        self.explicit.then_some(self)
    }
    pub fn milliseconds(self) -> (u64, Option<u64>) {
        (self.start, self.end)
    }
    /// Locale-neutral, explicit start even for an open-ended range at zero.
    pub fn segment_label(self) -> String {
        let stamp = |ms: u64| format!("{}:{:02}.{:03}", ms / 60000, ms / 1000 % 60, ms % 1000);
        match self.end {
            Some(end) => format!("{} – {}", stamp(self.start), stamp(end)),
            None => format!("{} →", stamp(self.start)),
        }
    }

    pub fn range_label(self) -> String {
        self.localized_range_label(crate::UiLanguage::Ru)
    }

    pub fn localized_range_label(self, lang: crate::UiLanguage) -> String {
        fn stamp(ms: u64) -> String {
            let sec = ms / 1000;
            let mut s = if sec >= 3600 {
                format!("{}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60)
            } else {
                format!("{}:{:02}", sec / 60, sec % 60)
            };
            if !ms.is_multiple_of(1000) {
                s.push_str(format!(".{:03}", ms % 1000).trim_end_matches('0'))
            }
            s
        }
        match self.end {
            Some(end) => format!("{} – {}", stamp(self.start), stamp(end)),
            None if self.explicit => format!("{} {}", lang.text("с", "from"), stamp(self.start)),
            _ => String::new(),
        }
    }
    pub fn fragment(self) -> String {
        let decimal = |n: u64| format!("{}.{:03}", n / 1000, n % 1000);
        if !self.explicit {
            return String::new();
        }
        let mut text = format!("#t={}", decimal(self.start));
        if let Some(end) = self.end {
            text.push(',');
            text.push_str(&decimal(end));
        }
        text
    }
    pub fn frames(self, rate: u32, length: u32) -> Result<(u32, u32)> {
        let at = |ms: u64| (ms.saturating_mul(rate as u64) / 1000).min(length as u64) as u32;
        let start = at(self.start);
        let end = self.end.map(at).unwrap_or(length);
        if start >= end {
            return Err("Фрагмент вне аудиозаписи".into());
        }
        Ok((start, end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_start_keeps_the_link_selection_without_changing_sample_bounds() {
        let whole = MediaTime::parse("clip.wav").unwrap();
        assert_eq!(whole.selection(), None);
        assert!(whole.fragment().is_empty());
        for link in ["clip.wav#t=0", "#t=npt:00:00:00.000", "clip.wav#t=0,|intro"] {
            let time = MediaTime::parse(link).unwrap();
            assert_eq!(time, whole);
            assert!(!time.same_selection(whole));
            assert!(time.same_selection(whole.with_explicit_start()));
            assert_eq!(time.frames(44_100, 100).unwrap(), (0, 100));
            assert_eq!(time.fragment(), "#t=0.000");
            assert_eq!(
                time.localized_range_label(crate::UiLanguage::En),
                "from 0:00"
            );
            assert!(
                MediaTime::parse(&time.fragment())
                    .unwrap()
                    .same_selection(time)
            );
        }
    }
}
