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
pub(super) fn display(v: &Value) -> Option<String> {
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
            if ms % unit == 0 {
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
    fn value(self) -> Result<Value> {
        if self.0.abs() > 239_976 || self.1.abs() > 7_304_484 || self.2.abs() > LIMIT {
            return Err(INVALID.into());
        }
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
        let s = s.trim();
        let i = s.find(char::is_alphabetic).ok_or(INVALID)?;
        let x = s[..i].trim().parse::<f64>().map_err(|_| INVALID)?;
        let unit = match s[i..].trim() {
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
        unit.scale(x)
    }
    fn elapsed(self) -> i64 {
        self.1 * DAY + self.2
    }
    fn shift(self, t: Zoned, only: bool) -> Result<Value> {
        let span = Span::new()
            .try_months(self.0)
            .and_then(|s| s.try_days(self.1))
            .and_then(|s| s.try_milliseconds(self.2))
            .map_err(err)?;
        Ok(instant(
            &t.checked_add(span).map_err(err)?,
            only && self.2 == 0,
        ))
    }
}

pub(super) fn span_key(v: &Value) -> Option<(i32, i64)> {
    let span = SpanParts::read(v)?;
    Some((span.0.try_into().ok()?, span.elapsed()))
}

pub(super) fn elapsed_text(ms: i64) -> Result<String> {
    display(&SpanParts(0, 0, ms).value()?).ok_or_else(|| INVALID.into())
}

pub(super) fn sort_key(v: &Value) -> Option<f64> {
    if let Some(ms) = millis(v) {
        return Some(ms as f64);
    }
    SpanParts::read(v)
        .filter(|s| s.0 == 0)
        .map(|s| s.elapsed() as f64)
}

pub(super) fn equal(a: &Value, b: &Value) -> Option<bool> {
    if let Some(x) = millis(a) {
        return Some(Some(x) == millis(b));
    }
    let x = SpanParts::read(a)?;
    Some(SpanParts::read(b).is_some_and(|y| x.0 == y.0 && x.elapsed() == y.elapsed()))
}

fn relative(delta: i64) -> String {
    let seconds = delta.abs() / 1000;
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

pub(super) fn apply(op: &str, a: &Value, b: &Value, now: &Zoned) -> Result<Value> {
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
        let t = at(ms)?;
        let dt = t.datetime();
        return Ok(match op {
            "date" => a.clone(),
            "midnight" => instant(&t.start_of_day().map_err(err)?, true),
            "time" => format!("{:02}:{:02}:{:02}", dt.hour(), dt.minute(), dt.second()).into(),
            "format" => crate::templates::format_at(dt, b.as_str().ok_or_else(bad)?)?.into(),
            "relative" => relative(ms - now.timestamp().as_millisecond()).into(),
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
            SpanParts(span.0 + other.0, span.1 + other.1, span.2 + other.2).value()
        }
        _ => Err(bad()),
    }
}
