//! Time fragments for local media. Only normalized decimal numbers reach HTML.
use super::Result;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MediaTime {
    start: u64,
    end: Option<u64>,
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
        Ok(Self { start, end })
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
            None if self.start > 0 => format!("с {}", stamp(self.start)),
            _ => String::new(),
        }
    }
    pub fn fragment(self) -> String {
        let decimal = |n: u64| format!("{}.{:03}", n / 1000, n % 1000);
        if self == Self::default() {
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
