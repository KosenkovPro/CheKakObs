//! Calendar bounds use the date written in the property. Local clocks and
//! absolute timestamps never inherit the machine's time zone during evaluation.
use jiff::{
    Timestamp,
    civil::{Date, DateTime},
};
use std::sync::LazyLock;

pub(super) enum Calendar {
    Day(Date),
    Local(DateTime),
    Instant(Timestamp, Date),
}

impl Calendar {
    pub fn parse(text: &str) -> Option<Self> {
        if !(10..=35).contains(&text.len())
            || text.as_bytes()[4] != b'-'
            || text.as_bytes()[7] != b'-'
        {
            return None;
        }
        let day = text.get(..10)?.parse::<Date>().ok()?;
        if text.len() == 10 {
            return Some(Self::Day(day));
        }
        // jiff's civil parser can discard a numeric offset. Classify first and
        // reject leap seconds instead of quietly folding them into second 59.
        static CLOCK: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(
            r"\A[Tt ][0-2][0-9]:[0-5][0-9](?::[0-5][0-9](?:\.[0-9]{1,9})?)?(?:[Zz]|[+-][0-2][0-9]:[0-5][0-9])?\z"
        ).unwrap()
        });
        let clock = &text[10..];
        if !CLOCK.is_match(clock) {
            return None;
        }
        if clock.contains(['Z', 'z', '+', '-']) {
            text.parse().ok().map(|instant| Self::Instant(instant, day))
        } else {
            text.parse().ok().map(Self::Local)
        }
    }

    pub fn accepts(&self, op: &str, value: &str) -> bool {
        let Some(actual) = Self::parse(value) else {
            return false;
        };
        match (self, actual) {
            (Self::Day(limit), actual) => {
                let written = match actual {
                    Self::Day(day) | Self::Instant(_, day) => day,
                    Self::Local(time) => time.date(),
                };
                compare(op, written, *limit)
            }
            (Self::Local(limit), Self::Local(time)) => compare(op, time, *limit),
            (Self::Instant(limit, _), Self::Instant(time, _)) => compare(op, time, *limit),
            _ => false,
        }
    }
}

pub(super) fn compare<T: PartialOrd>(op: &str, value: T, limit: T) -> bool {
    match op {
        ">" => value > limit,
        "<" => value < limit,
        ">=" => value >= limit,
        "<=" => value <= limit,
        _ => false,
    }
}
