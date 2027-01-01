//! Internal tagged values never enter the YAML writer. User formulas cannot
//! construct objects, so a plain string cannot be mistaken for an instant.
use super::{Result, Value, err};
use jiff::{
    Span, Timestamp, Zoned,
    civil::{Date, DateTime},
    tz::TimeZone,
};
use serde_json::json;
use std::time::SystemTime;

const DAY: i64 = 86_400_000;
const INVALID: &str = "Недопустимая длительность";
const LIMIT: i64 = 700_000_000_000_000;

pub(super) fn clock() -> Zoned {
    Timestamp::now().to_zoned(TimeZone::system())
}
fn at(ms: i64) -> Result<Zoned> {
    Ok(Timestamp::from_millisecond(ms)
        .map_err(err)?
        .to_zoned(TimeZone::system()))
}
fn instant(t: &Zoned, date_only: bool) -> Value {
    json!({"$date":t.timestamp().as_millisecond(),"day":date_only})
}
pub(super) fn metadata(t: Option<SystemTime>) -> Value {
    t.and_then(|t| Timestamp::try_from(t).ok())
        .map(|t| json!({"$date":t.as_millisecond(),"day":false}))
        .unwrap_or_default()
}
pub(super) fn parse(text: &str) -> Result<Value> {
    let s = text.trim();
    let date_only = s.len() == 10;
    let dt = if date_only {
        s.parse::<Date>().map_err(err)?.at(0, 0, 0, 0)
    } else if let Ok(timestamp) = s.parse::<Timestamp>() {
        return Ok(instant(&timestamp.to_zoned(TimeZone::system()), false));
    } else {
        s.parse::<DateTime>().map_err(err)?
    };
    let t = dt.to_zoned(TimeZone::system()).map_err(err)?;
    Ok(instant(&t, date_only))
}
pub(super) fn millis(v: &Value) -> Option<i64> {
    v.get("$date")?.as_i64()
}
pub(super) fn kind(v: &Value) -> Option<&'static str> {
    if millis(v).is_some() {
        Some("date")
    } else if v.get("$duration").is_some() {
        Some("duration")
    } else {
        None
    }
}
/// Print nested YAML objects without exposing the evaluator's date tags.
pub(super) fn json_text(value: &Value) -> String {
    use serde::Serialize;

    struct Plain<'a>(&'a Value);
    impl Serialize for Plain<'_> {
        fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
            match self.0 {
                Value::Array(values) => s.collect_seq(values.iter().map(Plain)),
                Value::Object(fields) => {
                    if let Some(source) = super::computed::regexp(self.0) {
                        s.serialize_str(source)
                    } else if let Some(text) = formula_text(self.0) {
                        s.serialize_str(&text)
                    } else {
                        s.collect_map(fields.iter().map(|(key, value)| (key, Plain(value))))
                    }
                }
                scalar => scalar.serialize(s),
            }
        }
    }
    serde_json::to_string(&Plain(value)).unwrap_or_default()
}

pub(super) fn display(v: &Value) -> Option<String> {
    format_value(v, false)
}

// Preserve elapsed hours in duration(...).toString() so parsing the result
// cannot turn a 24-hour offset into a calendar day on a date-only value.
pub(super) fn formula_text(v: &Value) -> Option<String> {
    format_value(v, true)
}

fn format_value(v: &Value, exact: bool) -> Option<String> {
    if let Some(ms) = millis(v) {
        let t = at(ms).ok()?;
        return Some(if v["day"] == true {
            t.date().to_string()
        } else {
            t.datetime().to_string()
        });
    }
    let SpanParts(m, d, ms) = SpanParts::read(v)?;
    let mut parts = vec![];
    if m != 0 {
        parts.push(format!("{m}M"))
    }
    if d != 0 {
        parts.push(format!("{d}d"))
    }
    if ms != 0 || parts.is_empty() {
        for (unit, suffix) in [
            (DAY, "d"),
            (3600000, "h"),
            (60000, "m"),
            (1000, "s"),
            (1, "ms"),
        ] {
            if ms % unit == 0 && !(exact && unit == DAY && ms != 0) {
                parts.push(format!("{}{suffix}", ms / unit));
                break;
            }
        }
    }
    Some(parts.join(" "))
}
#[derive(Clone, Copy)]
struct SpanParts(i64, i64, i64);
impl SpanParts {
    fn read(v: &Value) -> Option<Self> {
        let a = v.get("$duration")?.as_array()?;
        Some(Self(
            a.first()?.as_i64()?,
            a.get(1)?.as_i64()?,
            a.get(2)?.as_i64()?,
        ))
    }
    fn checked(self) -> Result<Self> {
        if self.0.unsigned_abs() > 239_976
            || self.1.unsigned_abs() > 7_304_484
            || self.2.unsigned_abs() > LIMIT as u64
        {
            return Err(INVALID.into());
        }
        Ok(self)
    }
    fn value(self) -> Result<Value> {
        self.checked()?;
        Ok(json!({"$duration":[self.0,self.1,self.2]}))
    }
    fn scale(self, x: f64) -> Result<Self> {
        let m = self.0 as f64 * x;
        let days = self.1 as f64 * x;
        let ms = self.2 as f64 * x + days.fract() * DAY as f64;
        if !x.is_finite()
            || m.fract() != 0.
            || m.abs() > 239976.
            || days.abs() > 7304484.
            || ms.abs() > LIMIT as f64
        {
            return Err(INVALID.into());
        }
        Ok(Self(m as i64, days as i64, ms.round() as i64))
    }
    fn parse(s: &str) -> Result<Self> {
        // display() can emit independently signed calendar and elapsed parts.
        // Consume complete number/unit pairs without allocating tokens for large cell values.
        let mut rest = s.trim();
        let mut total = Self(0, 0, 0);
        if rest.is_empty() {
            return Err(INVALID.into());
        }
        while !rest.is_empty() {
            let i = rest.find(char::is_alphabetic).ok_or(INVALID)?;
            let x = rest[..i].trim_end().parse::<f64>().map_err(|_| INVALID)?;
            let tail = &rest[i..];
            let end = tail
                .find(|c: char| !c.is_ascii_alphabetic())
                .unwrap_or(tail.len());
            let unit = match &tail[..end] {
                "y" | "year" | "years" => Self(12, 0, 0),
                "M" | "month" | "months" => Self(1, 0, 0),
                "w" | "week" | "weeks" => Self(0, 7, 0),
                "d" | "day" | "days" => Self(0, 1, 0),
                "h" | "hour" | "hours" => Self(0, 0, 3600000),
                "m" | "minute" | "minutes" => Self(0, 0, 60000),
                "s" | "second" | "seconds" => Self(0, 0, 1000),
                "ms" | "millisecond" | "milliseconds" => Self(0, 0, 1),
                _ => return Err(INVALID.into()),
            };
            let part = unit.scale(x)?;
            total = total.add(part)?;
            rest = tail[end..].trim_start();
        }
        Ok(total)
    }
    fn add(self, other: Self) -> Result<Self> {
        let sum = Self(self.0 + other.0, self.1 + other.1, self.2 + other.2);
        sum.checked()
    }
    fn elapsed(self) -> i64 {
        self.1 * DAY + self.2
    }
    fn shift(self, t: Zoned, only: bool) -> Result<Value> {
        // A date has a calendar day. A datetime has 24 elapsed hours per
        // day, including across clock changes. Apply calendar months first.
        let Self(months, days, mut milliseconds) = self;
        let mut shifted = t;
        if months != 0 {
            let span = Span::new().try_months(months).map_err(err)?;
            shifted = shifted.checked_add(span).map_err(err)?;
        }
        if only && days != 0 {
            let span = Span::new().try_days(days).map_err(err)?;
            shifted = shifted.checked_add(span).map_err(err)?;
        } else if !only {
            milliseconds = self.elapsed();
        }
        if milliseconds != 0 {
            shifted = shifted
                .checked_add(jiff::SignedDuration::from_millis(milliseconds))
                .map_err(err)?;
        }
        Ok(instant(&shifted, only && milliseconds == 0))
    }
}

pub(super) fn span_key(v: &Value) -> Option<(i32, i64)> {
    let span = SpanParts::read(v)?;
    Some((span.0.try_into().ok()?, span.elapsed()))
}

pub(super) fn elapsed_text(ms: i64) -> Result<String> {
    display(&SpanParts(0, 0, ms).value()?).ok_or_else(|| INVALID.into())
}

pub(super) fn equal(a: &Value, b: &Value) -> Option<bool> {
    if let Some(x) = millis(a) {
        return Some(Some(x) == millis(b));
    }
    let x = SpanParts::read(a)?;
    Some(SpanParts::read(b).is_some_and(|y| x.0 == y.0 && x.elapsed() == y.elapsed()))
}

fn relative(delta: i64, language: crate::UiLanguage) -> String {
    let seconds = delta.unsigned_abs() / 1000;
    if language == crate::UiLanguage::En {
        let (n, unit) = match seconds {
            0..=59 => return "now".into(),
            60..=3599 => (seconds / 60, "minute"),
            3600..=86399 => (seconds / 3600, "hour"),
            _ => (seconds / 86400, "day"),
        };
        let suffix = if n == 1 { "" } else { "s" };
        return if delta < 0 {
            format!("{n} {unit}{suffix} ago")
        } else {
            format!("in {n} {unit}{suffix}")
        };
    }
    let (n, forms) = match seconds {
        0..=59 => return "сейчас".into(),
        60..=3599 => (seconds / 60, ["минуту", "минуты", "минут"]),
        3600..=86399 => (seconds / 3600, ["час", "часа", "часов"]),
        _ => (seconds / 86400, ["день", "дня", "дней"]),
    };
    let unit = if (11..=14).contains(&(n % 100)) {
        forms[2]
    } else {
        match n % 10 {
            1 => forms[0],
            2..=4 => forms[1],
            _ => forms[2],
        }
    };
    if delta < 0 {
        format!("{n} {unit} назад")
    } else {
        format!("через {n} {unit}")
    }
}

pub(super) fn apply(
    op: &str,
    a: &Value,
    b: &Value,
    now: &Zoned,
    language: crate::UiLanguage,
) -> Result<Value> {
    let bad = || format!("Недопустимые аргументы даты или длительности · {op}");
    match op {
        "now" => return Ok(instant(now, false)),
        "today" => return Ok(instant(&now.start_of_day().map_err(err)?, true)),
        "date" if a.is_string() => return parse(a.as_str().unwrap()),
        "duration" => return SpanParts::parse(a.as_str().ok_or_else(bad)?)?.value(),
        "number" => {
            let x = match a {
                Value::String(s) => s.trim().parse::<f64>().map_err(|_| bad())?,
                Value::Bool(v) => i32::from(*v) as f64,
                Value::Number(_) => return Ok(a.clone()),
                _ => millis(a).ok_or_else(bad)? as f64,
            };
            return super::expr::number(x);
        }
        _ => {}
    }
    if matches!(op, "<" | "<=" | ">" | ">=") {
        let (x, y) = if let (Some(x), Some(y)) = (millis(a), millis(b)) {
            (x, y)
        } else if let (Some(x), Some(y)) = (SpanParts::read(a), SpanParts::read(b)) {
            if x.0 != y.0 {
                return Err("Сравните календарные месяцы относительно даты".into());
            }
            (x.elapsed(), y.elapsed())
        } else {
            return Err(bad());
        };
        return Ok(match op {
            "<" => x < y,
            "<=" => x <= y,
            ">" => x > y,
            _ => x >= y,
        }
        .into());
    }
    if let Some(ms) = millis(a) {
        let t = Timestamp::from_millisecond(ms)
            .map_err(err)?
            .to_zoned(now.time_zone().clone());
        let dt = t.datetime();
        return Ok(match op {
            "date" => a.clone(),
            "midnight" => instant(&t.start_of_day().map_err(err)?, true),
            "time" => format!("{:02}:{:02}:{:02}", dt.hour(), dt.minute(), dt.second()).into(),
            "format" => crate::templates::format_instant(
                &t,
                b.as_str().ok_or_else(bad)?,
                match language {
                    crate::UiLanguage::Ru => crate::DateLocale::Ru,
                    crate::UiLanguage::En => crate::DateLocale::En,
                },
            )?
            .into(),
            "relative" => relative(ms - now.timestamp().as_millisecond(), language).into(),
            "year" => dt.year().into(),
            "month" => dt.month().into(),
            "day" => dt.day().into(),
            "hour" => dt.hour().into(),
            "minute" => dt.minute().into(),
            "second" => dt.second().into(),
            "millisecond" => dt.millisecond().into(),
            "-" if millis(b).is_some() => return SpanParts(0, 0, ms - millis(b).unwrap()).value(),
            "+" | "-" => {
                let span = if let Some(s) = b.as_str() {
                    SpanParts::parse(s)?
                } else {
                    SpanParts::read(b).ok_or_else(bad)?
                };
                return span
                    .scale(if op == "+" { 1. } else { -1. })?
                    .shift(t, a["day"] == true);
            }
            _ => return Err(bad()),
        });
    }
    if op == "*"
        && let Some(n) = a.as_f64()
        && let Some(span) = SpanParts::read(b)
    {
        return span.scale(n)?.value();
    }
    let span = SpanParts::read(a).ok_or_else(bad)?;
    match op {
        "neg" => span.scale(-1.)?.value(),
        "*" | "/" => {
            let factor = b.as_f64().ok_or_else(bad)?;
            span.scale(if op == "*" { factor } else { 1. / factor })?
                .value()
        }
        "+" | "-" => {
            let other =
                SpanParts::read(b)
                    .ok_or_else(bad)?
                    .scale(if op == "+" { 1. } else { -1. })?;
            span.add(other)?.value()
        }
        _ => Err(bad()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_uses_the_captured_language_and_direction() {
        use crate::UiLanguage::{En, Ru};
        assert_eq!(relative(0, En), "now");
        assert_eq!(relative(60_000, En), "in 1 minute");
        assert_eq!(relative(-3_600_000, En), "1 hour ago");
        assert_eq!(relative(-3 * 86_400_000, En), "3 days ago");
        assert_eq!(relative(60_000, Ru), "через 1 минуту");
        assert_eq!(relative(-12 * 3_600_000, Ru), "12 часов назад");
        assert_eq!(relative(22 * 86_400_000, Ru), "через 22 дня");
    }

    #[test]
    fn mixed_duration_preserves_signs_and_calendar_order() {
        let start: Zoned = "2024-01-31T12:00:00+00:00[UTC]".parse().unwrap();
        let duration = |text: &str| {
            apply(
                "duration",
                &json!(text),
                &Value::Null,
                &start,
                crate::UiLanguage::Ru,
            )
            .unwrap()
        };
        let delta = apply(
            "-",
            &duration("1M"),
            &duration("1d"),
            &start,
            crate::UiLanguage::Ru,
        )
        .unwrap();
        let shifted = SpanParts::read(&delta)
            .unwrap()
            .shift(start.clone(), true)
            .unwrap();
        let expected: Zoned = "2024-02-28T12:00:00+00:00[UTC]".parse().unwrap();
        assert_eq!(shifted, instant(&expected, true));

        let reverse = apply("neg", &delta, &Value::Null, &start, crate::UiLanguage::Ru).unwrap();
        let shifted = SpanParts::read(&reverse)
            .unwrap()
            .shift(start, false)
            .unwrap();
        let expected: Zoned = "2024-01-01T12:00:00+00:00[UTC]".parse().unwrap();
        assert_eq!(shifted, instant(&expected, false));
    }

    #[test]
    fn composite_duration_roundtrips_and_rejects_partial_values() {
        for text in [
            "1M -2d 24h",
            "1 year 3 months -1 week 30m",
            "1h15m",
            "-2.5 days",
            "0s",
        ] {
            let value = SpanParts::parse(text).unwrap().value().unwrap();
            let rendered = formula_text(&value).unwrap();
            assert_eq!(SpanParts::parse(&rendered).unwrap().value().unwrap(), value);
        }
        for text in [
            "",
            "3",
            "1M -",
            "1d2",
            "1.5M",
            "2h + 3m",
            "1h junk",
            "239976M 1M",
            "7304484d 1d",
            "700000000000000ms 1ms",
        ] {
            assert!(SpanParts::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn datetime_days_are_elapsed_but_date_days_stay_at_midnight() {
        for (start, expected, hours) in [
            (
                "2024-03-10T00:00:00-05:00[America/New_York]",
                "2024-03-11T00:00:00-04:00[America/New_York]",
                23,
            ),
            (
                "2024-11-03T00:00:00-04:00[America/New_York]",
                "2024-11-04T00:00:00-05:00[America/New_York]",
                25,
            ),
        ] {
            let now: Zoned = start.parse().unwrap();
            let run =
                |op, a: &Value, b: &Value| apply(op, a, b, &now, crate::UiLanguage::En).unwrap();
            let timed = run("now", &Value::Null, &Value::Null);
            let day = run("today", &Value::Null, &Value::Null);
            let offset = json!("1 day");
            let later = run("+", &timed, &offset);
            assert_eq!(millis(&later).unwrap() - millis(&timed).unwrap(), DAY);
            assert_eq!(run("-", &later, &offset), timed);
            let tomorrow = run("+", &day, &offset);
            assert_eq!(tomorrow, instant(&expected.parse().unwrap(), true));
            assert_eq!(
                millis(&tomorrow).unwrap() - millis(&day).unwrap(),
                hours * 3_600_000
            );
            let half = run("duration", &json!("12h"), &Value::Null);
            let full = run("*", &json!(2), &half);
            assert_eq!(full, run("*", &half, &json!(2)));
            assert_eq!(run("+", &day, &full), later);
        }
    }

    #[test]
    fn calendar_day_minus_hours_across_clock_changes() {
        for (start, expected) in [
            (
                "2024-03-09T12:00:00-05:00[America/New_York]",
                "2024-03-10T10:00:00-04:00[America/New_York]",
            ),
            (
                "2024-11-02T12:00:00-04:00[America/New_York]",
                "2024-11-03T10:00:00-05:00[America/New_York]",
            ),
        ] {
            let start: Zoned = start.parse().unwrap();
            let offset = SpanParts(0, 1, -7_200_000);
            let shifted = offset.shift(start.clone(), true).unwrap();
            assert_eq!(shifted, instant(&expected.parse().unwrap(), false));
            let elapsed = offset.shift(start.clone(), false).unwrap();
            assert_eq!(
                millis(&elapsed).unwrap() - start.timestamp().as_millisecond(),
                22 * 3_600_000
            );
        }
    }
}
