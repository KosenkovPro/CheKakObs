//! Explicit calendar tokens. A formatted path is never interpreted as a
//! strftime program. The same parts drive display and reverse date lookup.
use super::{Date, DateTime, Deserialize, Result, Serialize, err};
use jiff::civil::{ISOWeekDate, Weekday};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DateLocale {
    #[default]
    En,
    Ru,
}

const EN: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const RU: [&str; 12] = [
    "январь",
    "февраль",
    "март",
    "апрель",
    "май",
    "июнь",
    "июль",
    "август",
    "сентябрь",
    "октябрь",
    "ноябрь",
    "декабрь",
];
const GEN: [&str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];
const SHORT: [&str; 12] = [
    "янв.",
    "февр.",
    "март",
    "апр.",
    "май",
    "июнь",
    "июль",
    "авг.",
    "сент.",
    "окт.",
    "нояб.",
    "дек.",
];
const SHORT_GEN: [&str; 12] = [
    "янв.",
    "февр.",
    "мар.",
    "апр.",
    "мая",
    "июня",
    "июля",
    "авг.",
    "сент.",
    "окт.",
    "нояб.",
    "дек.",
];
const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const RU_DAYS: [&str; 7] = [
    "воскресенье",
    "понедельник",
    "вторник",
    "среда",
    "четверг",
    "пятница",
    "суббота",
];

impl DateLocale {
    pub(super) fn english(&self) -> bool {
        *self == Self::En
    }
    fn month(self, i: usize, short: bool, genitive: bool) -> &'static str {
        match (self, short, genitive) {
            (Self::En, true, _) => &EN[i][..3],
            (Self::En, false, _) => EN[i],
            (_, true, true) => SHORT_GEN[i],
            (_, true, false) => SHORT[i],
            (_, false, true) => GEN[i],
            (_, false, false) => RU[i],
        }
    }
    fn weekday(self, i: usize, token: &str) -> &'static str {
        if self.english() {
            match token {
                "dd" => &DAYS[i][..2],
                "ddd" => &DAYS[i][..3],
                _ => DAYS[i],
            }
        } else if token == "dddd" {
            RU_DAYS[i]
        } else {
            ["вс", "пн", "вт", "ср", "чт", "пт", "сб"][i]
        }
    }
    fn ordinal(self, n: i16, token: &str) -> String {
        let suffix = if !self.english() {
            if token == "Do" {
                "-го"
            } else if token == "Wo" {
                "-я"
            } else {
                "-й"
            }
        } else if (11..=13).contains(&(n % 100)) {
            "th"
        } else {
            match n % 10 {
                1 => "st",
                2 => "nd",
                3 => "rd",
                _ => "th",
            }
        };
        format!("{n}{suffix}")
    }
    fn shorthand(self, t: &str) -> Option<&'static str> {
        Some(match (self, t) {
            (_, "LTS") => {
                if self.english() {
                    "h:mm:ss A"
                } else {
                    "H:mm:ss"
                }
            }
            (_, "LT") => {
                if self.english() {
                    "h:mm A"
                } else {
                    "H:mm"
                }
            }
            (Self::En, "L") => "MM/DD/YYYY",
            (Self::En, "l") => "M/D/YYYY",
            (Self::En, "LL") => "MMMM D, YYYY",
            (Self::En, "ll") => "MMM D, YYYY",
            (Self::En, "LLL") => "MMMM D, YYYY h:mm A",
            (Self::En, "lll") => "MMM D, YYYY h:mm A",
            (Self::En, "LLLL") => "dddd, MMMM D, YYYY h:mm A",
            (Self::En, "llll") => "ddd, MMM D, YYYY h:mm A",
            (Self::Ru, "L") => "DD.MM.YYYY",
            (Self::Ru, "l") => "D.M.YYYY",
            (Self::Ru, "LL") => "D MMMM YYYY [г.]",
            (Self::Ru, "ll") => "D MMM YYYY [г.]",
            (Self::Ru, "LLL") => "D MMMM YYYY [г.], H:mm",
            (Self::Ru, "lll") => "D MMM YYYY [г.], H:mm",
            (Self::Ru, "LLLL") => "dddd, D MMMM YYYY [г.], H:mm",
            (Self::Ru, "llll") => "ddd, D MMM YYYY [г.], H:mm",
            _ => return None,
        })
    }
}

enum Part {
    Literal(String),
    Token(&'static str, bool),
}
pub(super) struct Pattern {
    parts: Vec<Part>,
    locale: DateLocale,
}
const TOKENS: &[&str] = &[
    "YYYY", "YY", "GGGG", "GG", "MMMM", "MMM", "MM", "Mo", "M", "DDDo", "DDDD", "DDD", "DD", "Do",
    "D", "dddd", "ddd", "dd", "d", "E", "WW", "Wo", "W", "Qo", "Q", "HH", "H", "hh", "h", "kk",
    "k", "mm", "m", "ss", "s", "SSS", "SS", "S", "A", "a", "LTS", "LT", "LLLL", "LLL", "LL", "L",
    "llll", "lll", "ll", "l",
];

impl Pattern {
    pub fn parse(input: &str, locale: DateLocale, daily: bool) -> Result<Self> {
        if input.trim().is_empty() || input.len() > 256 || input.chars().any(char::is_control) {
            return Err("Проверьте длину и символы формата".into());
        }
        let mut p = Self {
            parts: Vec::new(),
            locale,
        };
        p.read(input)?;
        if daily {
            if p.step_millis().is_some_and(|ms| ms < 86_400_000) || p.has(&["a", "A"]) {
                return Err("Имя ежедневной заметки не должно зависеть от времени".into());
            }
            if !(p.has(&["YYYY", "YY"])
                && (p.has(&["DDD", "DDDD", "DDDo"])
                    || (p.has(&["M", "MM", "MMM", "MMMM", "Mo"]) && p.has(&["D", "DD", "Do"])))
                || p.has(&["GG", "GGGG"])
                    && p.has(&["W", "WW", "Wo"])
                    && p.has(&["E", "d", "dd", "ddd", "dddd"]))
            {
                return Err(
                    "Укажите год, месяц и день, день года с годом или год, неделю и день ISO"
                        .into(),
                );
            }
        }
        Ok(p)
    }
    fn read(&mut self, mut input: &str) -> Result<()> {
        let mut after_day = false;
        while !input.is_empty() {
            if let Some(s) = input.strip_prefix('[') {
                let (literal, tail) = s
                    .split_once(']')
                    .ok_or("Не закрыта скобка в формате даты")?;
                self.parts.push(Part::Literal(literal.into()));
                input = tail;
            } else if let Some(&t) = TOKENS.iter().find(|t| input.starts_with(**t)) {
                if let Some(expanded) = self.locale.shorthand(t) {
                    self.read(expanded)?;
                } else {
                    self.parts.push(Part::Token(t, after_day));
                }
                after_day = matches!(t, "D" | "DD" | "Do");
                input = &input[t.len()..];
            } else {
                let c = input.chars().next().unwrap();
                if c.is_ascii_alphabetic() || c == ']' {
                    return Err(format!(
                        "Неизвестный формат · {input}. Текст заключайте в [скобки]"
                    ));
                }
                if !c.is_whitespace() {
                    after_day = false;
                }
                self.parts.push(Part::Literal(c.to_string()));
                input = &input[c.len_utf8()..];
            }
        }
        Ok(())
    }
    fn has(&self, set: &[&str]) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p,Part::Token(t,_) if set.contains(t)))
    }
    pub fn step_millis(&self) -> Option<i64> {
        if self.has(&["SSS"]) {
            Some(1)
        } else if self.has(&["SS"]) {
            Some(10)
        } else if self.has(&["S"]) {
            Some(100)
        } else if self.has(&["s", "ss"]) {
            Some(1000)
        } else if self.has(&["m", "mm"]) {
            Some(60_000)
        } else if self.has(&["H", "HH", "h", "hh", "k", "kk"]) {
            Some(3_600_000)
        } else if self.has(&[
            "D", "DD", "Do", "DDD", "DDDD", "DDDo", "d", "dd", "ddd", "dddd", "E",
        ]) {
            Some(86_400_000)
        } else {
            None
        }
    }
    pub fn format(&self, at: DateTime) -> String {
        let mut out = String::new();
        let loc = self.locale;
        let iso = at.iso_week_date();
        let dow = at.weekday().to_sunday_zero_offset() as usize;
        let h = at.hour();
        for part in &self.parts {
            let (t, genitive) = match part {
                Part::Literal(s) => {
                    out.push_str(s);
                    continue;
                }
                Part::Token(t, g) => (*t, *g),
            };
            let n: i16 = match t {
                "YYYY" | "YY" => at.year(),
                "GGGG" | "GG" => iso.year(),
                "M" | "MM" | "Mo" => at.month().into(),
                "MMM" | "MMMM" => {
                    out.push_str(loc.month(at.month() as usize - 1, t == "MMM", genitive));
                    continue;
                }
                "D" | "DD" | "Do" => at.day().into(),
                "DDD" | "DDDD" | "DDDo" => at.day_of_year(),
                "Q" | "Qo" => ((at.month() - 1) / 3 + 1).into(),
                "W" | "WW" | "Wo" => iso.week().into(),
                "E" => at.weekday().to_monday_one_offset().into(),
                "d" => dow as i16,
                "dd" | "ddd" | "dddd" => {
                    out.push_str(loc.weekday(dow, t));
                    continue;
                }
                "H" | "HH" => h.into(),
                "h" | "hh" => ((h + 11) % 12 + 1).into(),
                "k" | "kk" => {
                    if h == 0 {
                        24
                    } else {
                        h.into()
                    }
                }
                "m" | "mm" => at.minute().into(),
                "s" | "ss" => at.second().into(),
                "S" | "SS" | "SSS" => {
                    out.push_str(&format!("{:03}", at.millisecond())[..t.len()]);
                    continue;
                }
                "A" | "a" => {
                    out.push_str(if !loc.english() {
                        match h {
                            0..=3 => "ночи",
                            4..=11 => "утра",
                            12..=16 => "дня",
                            _ => "вечера",
                        }
                    } else {
                        match (h < 12, t) {
                            (true, "A") => "AM",
                            (true, _) => "am",
                            (false, "A") => "PM",
                            _ => "pm",
                        }
                    });
                    continue;
                }
                _ => unreachable!(),
            };
            match t {
                "YYYY" | "GGGG" => write!(out, "{n:04}").unwrap(),
                "YY" | "GG" => write!(out, "{:02}", n.rem_euclid(100)).unwrap(),
                "DDDD" => write!(out, "{n:03}").unwrap(),
                _ if t.ends_with('o') => out.push_str(&loc.ordinal(n, t)),
                "DDD" => write!(out, "{n}").unwrap(),
                _ if t.len() == 2 => write!(out, "{n:02}").unwrap(),
                _ => write!(out, "{n}").unwrap(),
            }
        }
        out
    }
}

pub(super) struct Daily {
    pattern: Pattern,
    matcher: regex::Regex,
}
impl Daily {
    pub fn new(input: &str, locale: DateLocale) -> Result<Self> {
        let pattern = Pattern::parse(input, locale, true)?;
        let mut re = String::from(r"\A");
        for part in &pattern.parts {
            match part {
                Part::Literal(s) => re.push_str(&regex::escape(s)),
                Part::Token(t, _) => {
                    let value = match *t {
                        "YYYY" | "GGGG" => r"[0-9]{4}",
                        "YY" | "GG" | "MM" | "DD" | "WW" => r"[0-9]{2}",
                        "DDDD" => r"[0-9]{3}",
                        "DDD" => r"[0-9]{1,3}",
                        "M" | "D" | "W" => r"[0-9]{1,2}",
                        "d" | "E" | "Q" => r"[0-9]",
                        "MMM" | "MMMM" | "dd" | "ddd" | "dddd" => r"[a-zA-Zа-яё]+\.?",
                        "Mo" | "Do" | "DDDo" | "Wo" | "Qo" => {
                            r"[0-9]{1,3}(?:st|nd|rd|th|-го|-й|-я)"
                        }
                        _ => return Err("Проверьте формат ежедневной заметки".into()),
                    };
                    re.push('(');
                    re.push_str(value);
                    re.push(')');
                }
            }
        }
        re.push_str(r"\z");
        Ok(Self {
            pattern,
            matcher: regex::Regex::new(&re).map_err(err)?,
        })
    }
    pub fn date(&self, file: &str) -> Option<Date> {
        let caps = self.matcher.captures(file)?;
        let mut fields = caps.iter().skip(1);
        let (mut year, mut month, mut day, mut ordinal) = (None, None, None, None);
        let (mut iso, mut week, mut weekday) = (None, None, None);
        for part in &self.pattern.parts {
            let Part::Token(t, g) = part else { continue };
            let v = fields.next()??.as_str();
            let number = || {
                v.trim_end_matches(|c: char| !c.is_ascii_digit())
                    .parse::<i16>()
                    .ok()
            };
            let short = || number().map(|n| if n <= 68 { 2000 + n } else { 1900 + n });
            match *t {
                "YYYY" => year = number(),
                "YY" if year.is_none() => year = short(),
                "GGGG" => iso = number(),
                "GG" if iso.is_none() => iso = short(),
                "M" | "MM" | "Mo" => month = Some(number()? as i8),
                "MMM" | "MMMM" => {
                    month = Some(
                        (0..12).find(|&i| self.pattern.locale.month(i, *t == "MMM", *g) == v)?
                            as i8
                            + 1,
                    )
                }
                "D" | "DD" | "Do" => day = Some(number()? as i8),
                "DDD" | "DDDD" | "DDDo" => ordinal = number(),
                "W" | "WW" | "Wo" => week = Some(number()? as i8),
                "E" => weekday = Weekday::from_monday_one_offset(number()? as i8).ok(),
                "d" => weekday = Weekday::from_sunday_zero_offset(number()? as i8).ok(),
                "dd" | "ddd" | "dddd" => {
                    weekday = Weekday::from_sunday_zero_offset(
                        (0..7).find(|&i| self.pattern.locale.weekday(i, t) == v)? as i8,
                    )
                    .ok()
                }
                _ => {}
            }
        }
        let date = if let (Some(y), Some(m), Some(d)) = (year, month, day) {
            Date::new(y, m, d).ok()?
        } else if let (Some(y), Some(d)) = (year, ordinal) {
            Date::new(y, 1, 1)
                .ok()?
                .with()
                .day_of_year(d)
                .build()
                .ok()?
        } else {
            ISOWeekDate::new(iso?, week?, weekday?).ok()?.date()
        };
        // Repeated fields, folder names, ordinal suffixes and weekdays must
        // all describe the same calendar day.
        (self.pattern.format(date.at(0, 0, 0, 0)) == file).then_some(date)
    }
}
