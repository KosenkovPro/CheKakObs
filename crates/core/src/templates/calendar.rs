//! Explicit calendar tokens. A formatted path is never interpreted as a
//! strftime program. The same parts drive display and reverse date lookup.
use super::{Date, DateTime, Deserialize, Result, Serialize};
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
    fn weekday_index(self, day: Weekday) -> i8 {
        match self {
            Self::Ru => day.to_monday_one_offset() - 1,
            Self::En => day.to_sunday_zero_offset(),
        }
    }

    fn local_week(self, date: Date) -> (i16, i8) {
        if self == Self::Ru {
            let iso = date.iso_week_date();
            return (iso.year(), iso.week());
        }
        // In the Sunday-first calendar the week containing January 1 is
        // week one. Its Saturday determines both the year and week number.
        let saturday = date.day_of_year() + 6 - i16::from(self.weekday_index(date.weekday()));
        if saturday > date.days_in_year() {
            (date.year() + 1, 1)
        } else {
            (date.year(), ((saturday - 1) / 7 + 1) as i8)
        }
    }

    fn local_date(self, year: i16, week: i16, day: Weekday) -> Option<Date> {
        if !(1..=53).contains(&week) {
            return None;
        }
        let anchor = Date::new(year, 1, if self == Self::Ru { 4 } else { 1 }).ok()?;
        let delta = 7 * (week - 1) + i16::from(self.weekday_index(day))
            - i16::from(self.weekday_index(anchor.weekday()));
        let date = anchor.checked_add(jiff::Span::new().days(delta)).ok()?;
        (self.local_week(date) == (year, week as i8)).then_some(date)
    }

    fn ordinal(self, n: i16, token: &str) -> String {
        let suffix = if !self.english() {
            if token == "Do" {
                "-го"
            } else if matches!(token, "Wo" | "wo") {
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
    "YYYYYY",
    "YYYYY",
    "YYYY",
    "YY",
    "Y",
    "GGGGG",
    "GGGG",
    "GG",
    "ggggg",
    "gggg",
    "gg",
    "MMMM",
    "MMM",
    "MM",
    "Mo",
    "M",
    "DDDo",
    "DDDD",
    "DDD",
    "DD",
    "Do",
    "D",
    "dddd",
    "ddd",
    "dd",
    "do",
    "d",
    "E",
    "e",
    "ww",
    "wo",
    "w",
    "WW",
    "Wo",
    "W",
    "Qo",
    "Q",
    "HH",
    "H",
    "hh",
    "h",
    "kk",
    "k",
    "mm",
    "m",
    "ss",
    "s",
    "SSSSSSSSS",
    "SSSSSSSS",
    "SSSSSSS",
    "SSSSSS",
    "SSSSS",
    "SSSS",
    "SSS",
    "SS",
    "S",
    "A",
    "a",
    "LTS",
    "LT",
    "LLLL",
    "LLL",
    "LL",
    "L",
    "llll",
    "lll",
    "ll",
    "l",
];

// Only text expansion accepts instant-dependent fields. File-name patterns
// must remain reversible without knowing the original offset.
#[derive(Clone, Copy)]
pub(crate) enum DisplayTime<'a> {
    Local(DateTime),
    Exact(&'a jiff::Zoned),
}

impl From<DateTime> for DisplayTime<'_> {
    fn from(at: DateTime) -> Self {
        Self::Local(at)
    }
}

impl DisplayTime<'_> {
    pub(super) fn format(self, fmt: &str, locale: DateLocale) -> Result<String> {
        let pattern = Pattern::parse_inner(fmt, locale, false, Some(self))?;
        Ok(pattern.format(self.datetime()))
    }

    pub(super) fn datetime(self) -> DateTime {
        match self {
            Self::Local(at) => at,
            Self::Exact(at) => at.datetime(),
        }
    }

    fn instant_field(self, token: &str) -> Result<String> {
        let resolved;
        let at = match self {
            Self::Exact(at) => at,
            Self::Local(dt) => {
                resolved = jiff::tz::TimeZone::try_system()
                    .map_err(super::err)?
                    .to_ambiguous_zoned(dt)
                    .unambiguous()
                    .map_err(super::err)?;
                &resolved
            }
        };
        let ms = at.timestamp().as_millisecond();
        Ok(match token {
            "x" => ms.to_string(),
            "X" => ms.div_euclid(1000).to_string(),
            _ => {
                let minutes = at.offset().seconds() / 60;
                let sign = if minutes < 0 { '-' } else { '+' };
                let sep = if token == "Z" { ":" } else { "" };
                let m = minutes.unsigned_abs();
                format!("{sign}{:02}{sep}{:02}", m / 60, m % 60)
            }
        })
    }
}

impl Pattern {
    pub fn parse(input: &str, locale: DateLocale, daily: bool) -> Result<Self> {
        Self::parse_inner(input, locale, daily, None)
    }
    fn parse_inner(
        input: &str,
        locale: DateLocale,
        daily: bool,
        display: Option<DisplayTime<'_>>,
    ) -> Result<Self> {
        if input.trim().is_empty() || input.len() > 256 || input.chars().any(char::is_control) {
            return Err("Проверьте длину и символы формата".into());
        }
        let mut p = Self {
            parts: Vec::new(),
            locale,
        };
        p.read(input, display)?;
        if daily {
            if p.step_millis().is_some_and(|ms| ms < 86_400_000) || p.has(&["a", "A"]) {
                return Err("Имя ежедневной заметки не должно зависеть от времени".into());
            }
            if !(p.has(&["YYYYYY", "YYYYY", "YYYY", "YY", "Y"])
                && (p.has(&["DDD", "DDDD", "DDDo"])
                    || (p.has(&["M", "MM", "MMM", "MMMM", "Mo"]) && p.has(&["D", "DD", "Do"])))
                || ((p.has(&["GG", "GGGG", "GGGGG"]) && p.has(&["W", "WW", "Wo"]))
                    || (p.has(&["gg", "gggg", "ggggg"]) && p.has(&["w", "ww", "wo"])))
                    && p.has(&["E", "e", "d", "do", "dd", "ddd", "dddd"]))
            {
                return Err(
                    "Укажите год, месяц и день, день года с годом или год недели, неделю и день недели"
                        .into(),
                );
            }
        }
        Ok(p)
    }
    fn read(&mut self, mut input: &str, display: Option<DisplayTime<'_>>) -> Result<()> {
        let mut after_day = false;
        while !input.is_empty() {
            if let Some(s) = input.strip_prefix('[') {
                let (literal, tail) = s
                    .split_once(']')
                    .ok_or("Не закрыта скобка в формате даты")?;
                self.parts.push(Part::Literal(literal.into()));
                input = tail;
            } else if display.is_some()
                && let Some(s) = input.strip_prefix('\\')
            {
                // In text only, escape one complete format token or Unicode character.
                let first = s
                    .chars()
                    .next()
                    .ok_or("Незавершённое экранирование в формате даты")?;
                let width = TOKENS
                    .iter()
                    .chain(["ZZ", "Z", "X", "x"].iter())
                    .find(|t| s.starts_with(**t))
                    .map_or(first.len_utf8(), |t| t.len());
                self.parts.push(Part::Literal(s[..width].into()));
                input = &s[width..];
                after_day = false;
            } else if let Some(at) = display
                && let Some(t) = ["ZZ", "Z", "X", "x"]
                    .into_iter()
                    .find(|t| input.starts_with(*t))
            {
                self.parts.push(Part::Literal(at.instant_field(t)?));
                input = &input[t.len()..];
                after_day = false;
            } else if let Some(&t) = TOKENS.iter().find(|t| input.starts_with(**t)) {
                if let Some(expanded) = self.locale.shorthand(t) {
                    self.read(expanded, display)?;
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
        if self
            .parts
            .iter()
            .any(|part| matches!(part, Part::Token(t, _) if t.starts_with("SSS")))
        {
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
            "D", "DD", "Do", "DDD", "DDDD", "DDDo", "d", "do", "dd", "ddd", "dddd", "E", "e",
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
        let local = loc.local_week(at.date());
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
                "YYYYYY" | "YYYYY" | "YYYY" | "YY" | "Y" => at.year(),
                "GGGGG" | "GGGG" | "GG" => iso.year(),
                "ggggg" | "gggg" | "gg" => local.0,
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
                "d" | "do" => dow as i16,
                "e" => loc.weekday_index(at.weekday()).into(),
                "w" | "ww" | "wo" => local.1.into(),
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
                _ if t.starts_with('S') => {
                    // Moment has millisecond precision even for longer fractions.
                    out.push_str(&format!("{:03}000000", at.millisecond())[..t.len()]);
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
                "YYYYYY" => write!(out, "{n:+07}").unwrap(),
                "YYYYY" | "GGGGG" | "ggggg" => write!(out, "{n:05}").unwrap(),
                "Y" | "YYYY" | "GGGG" | "gggg" => write!(out, "{n:04}").unwrap(),
                "YY" | "GG" | "gg" => write!(out, "{:02}", n.rem_euclid(100)).unwrap(),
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
}

impl Daily {
    pub fn new(input: &str, locale: DateLocale) -> Result<Self> {
        Ok(Self {
            pattern: Pattern::parse(input, locale, true)?,
        })
    }

    // A constant prefix followed by fixed-width chronological fields makes
    // canonical file names sort by date, regardless of any trailing fields.
    pub(super) fn chronological_prefix(&self) -> Option<String> {
        let mut prefix = String::new();
        let mut fields = Vec::with_capacity(3);
        for part in &self.pattern.parts {
            match part {
                Part::Literal(s) if fields.is_empty() => prefix.push_str(s),
                Part::Literal(_) => continue,
                Part::Token(t, _) => fields.push(*t),
            }
            match fields.as_slice() {
                ["YYYY", "DDDD"]
                | ["YYYY", "MM", "DD"]
                | ["GGGG", "WW", "E"]
                | ["gggg", "ww", "e"] => return Some(prefix),
                [_, _, _] => break,
                _ => {}
            }
        }
        None
    }

    pub(super) fn verified_name(&self, at: DateTime) -> Option<String> {
        let name = self.pattern.format(at);
        (self.date(&name).ok()? == Some(at.date())).then_some(name)
    }

    pub fn date(&self, file: &str) -> Result<Option<Date>> {
        // Numeric fields may have more than one valid boundary. In YYYYMD,
        // 2026112 means both Jan 12 and Nov 2. A greedy match followed by
        // formatting the first date alone would silently accept one of them.
        // Traverse depth first, keeping only the current field slices and
        // alternate boundaries. Reject excessive work instead of guessing.
        let mut pending = Vec::new();
        let mut fields = Vec::new();
        let mut found = None;
        let (mut index, mut offset) = (0, 0);
        let mut budget = 8192usize;
        loop {
            budget = budget
                .checked_sub(1)
                .ok_or("Слишком сложное имя ежедневной заметки. Добавьте разделители")?;
            let rest = &file[offset..];
            match self.pattern.parts.get(index) {
                None => {
                    if rest.is_empty()
                        && let Some(day) = self.decode(file, &fields)
                    {
                        if found.is_some_and(|prior| prior != day) {
                            return Err("Одно имя соответствует нескольким датам. Используйте MM и DD или разделители".into());
                        }
                        found = Some(day);
                    }
                }
                Some(Part::Literal(literal)) => {
                    if rest.starts_with(literal) {
                        offset += literal.len();
                        index += 1;
                        continue;
                    }
                }
                Some(Part::Token(token, genitive)) => {
                    let mut accept = |width: usize| {
                        pending.push((index + 1, offset, offset + width, fields.len()));
                    };
                    let locale = self.pattern.locale;
                    match *token {
                        "MMM" | "MMMM" => {
                            for i in 0..12 {
                                let name = locale.month(i, *token == "MMM", *genitive);
                                if rest.starts_with(name) {
                                    accept(name.len());
                                }
                            }
                        }
                        "dd" | "ddd" | "dddd" => {
                            for i in 0..7 {
                                let name = locale.weekday(i, token);
                                if rest.starts_with(name) {
                                    accept(name.len());
                                }
                            }
                        }
                        "YYYYYY" => {
                            if let Some(label) = rest.get(..7)
                                && label.starts_with('+')
                                && label[1..].bytes().all(|b| b.is_ascii_digit())
                            {
                                accept(7);
                            }
                        }
                        t => {
                            let (min, max) = match t {
                                "YYYYY" | "GGGGG" | "ggggg" => (5, 5),
                                "Y" | "YYYY" | "GGGG" | "gggg" => (4, 4),
                                "YY" | "GG" | "gg" | "MM" | "DD" | "WW" | "ww" => (2, 2),
                                "DDDD" => (3, 3),
                                "DDD" | "DDDo" => (1, 3),
                                "M" | "D" | "W" | "w" | "Mo" | "Do" | "Wo" | "wo" => (1, 2),
                                "d" | "E" | "e" | "Q" | "do" | "Qo" => (1, 1),
                                _ => return Err("Проверьте формат ежедневной заметки".into()),
                            };
                            for width in min..=max {
                                let Some(digits) = rest.get(..width) else {
                                    break;
                                };
                                if !digits.bytes().all(|b| b.is_ascii_digit()) {
                                    break;
                                }
                                if t.ends_with('o') {
                                    let label = locale.ordinal(
                                        digits.parse().map_err(|_| "Проверьте номер дня")?,
                                        t,
                                    );
                                    if rest.starts_with(&label) {
                                        accept(label.len());
                                    }
                                } else {
                                    accept(width);
                                }
                            }
                        }
                    }
                }
            }
            let Some((next, start, end, keep)) = pending.pop() else {
                break;
            };
            fields.truncate(keep);
            fields.push(&file[start..end]);
            index = next;
            offset = end;
        }
        Ok(found)
    }

    fn decode(&self, file: &str, values: &[&str]) -> Option<Date> {
        let mut fields = values.iter().copied();
        let (mut year, mut month, mut day, mut ordinal) = (None, None, None, None);
        let (mut local_year, mut local_week) = (None, None);
        let (mut iso, mut week, mut weekday) = (None, None, None);
        for part in &self.pattern.parts {
            let Part::Token(t, g) = part else { continue };
            let v = fields.next()?;
            let number = || {
                v.trim_end_matches(|c: char| !c.is_ascii_digit())
                    .parse::<i16>()
                    .ok()
            };
            let short = || number().map(|n| if n <= 68 { 2000 + n } else { 1900 + n });
            match *t {
                "Y" | "YYYY" | "YYYYY" | "YYYYYY" => year = number(),
                "YY" if year.is_none() => year = short(),
                "GGGG" | "GGGGG" => iso = number(),
                "gggg" | "ggggg" => local_year = number(),
                "gg" if local_year.is_none() => local_year = short(),
                "w" | "ww" | "wo" => local_week = number(),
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
                "d" | "do" => {
                    weekday = Weekday::from_sunday_zero_offset(i8::try_from(number()?).ok()?).ok()
                }
                "e" => {
                    let local = number()? as i8;
                    weekday = match self.pattern.locale {
                        DateLocale::En => Weekday::from_sunday_zero_offset(local).ok(),
                        DateLocale::Ru => Weekday::from_monday_one_offset(local + 1).ok(),
                    };
                }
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
        } else if let (Some(y), Some(w)) = (iso, week) {
            ISOWeekDate::new(y, w, weekday?).ok()?.date()
        } else {
            self.pattern
                .locale
                .local_date(local_year?, local_week?, weekday?)?
        };
        // Repeated fields, folder names, ordinal suffixes and weekdays must
        // all describe the same calendar day.
        (self.pattern.format(date.at(0, 0, 0, 0)) == file).then_some(date)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extended_years_round_trip_at_week_boundary() {
        let date = Date::new(2021, 1, 1).unwrap();
        for (fmt, expected) in [
            ("Y-MM-DD", "2021-01-01"),
            ("YYYYY-DDDD", "02021-001"),
            ("YYYYYY/MM/DD", "+002021/01/01"),
            ("GGGGG-[W]WW-E", "02020-W53-5"),
            ("ggggg-[w]ww-e", "02021-w01-5"),
        ] {
            let daily = Daily::new(fmt, DateLocale::En).unwrap();
            assert_eq!(
                daily.verified_name(date.at(0, 0, 0, 0)).as_deref(),
                Some(expected)
            );
            assert_eq!(daily.date(expected).unwrap(), Some(date));
        }
    }

    #[test]
    fn text_escapes_and_millisecond_precision() {
        let at = Date::new(2026, 1, 2).unwrap().at(8, 9, 10, 123_456_789);
        let text = DisplayTime::Local(at);
        assert_eq!(
            text.format(
                r"\YYYY \ZZ \[DD\] \📝 S SS SSS SSSS SSSSSSSSS",
                DateLocale::En
            )
            .unwrap(),
            "YYYY ZZ [02] 📝 1 12 123 1230 123000000"
        );
        assert!(text.format("YYYY\\", DateLocale::Ru).is_err());
        assert_eq!(
            Pattern::parse("SSSSSS", DateLocale::Ru, false)
                .unwrap()
                .step_millis(),
            Some(1)
        );
        assert!(Daily::new("YYYY-MM-DD-SSSS", DateLocale::En).is_err());
    }
}
