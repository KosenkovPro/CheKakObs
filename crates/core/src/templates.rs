use super::*;
use jiff::{
    Timestamp,
    civil::{Date, DateTime},
    tz::TimeZone,
};
use serde::Deserialize;
mod calendar;
mod capture;
mod insertion;
pub use calendar::DateLocale;
pub(crate) use calendar::DisplayTime;
use calendar::{Daily, Pattern};
pub use insertion::TemplateInsertion;
pub(crate) use insertion::merge_template_header;

pub fn check_insertion(target: &str, start: usize, text: &str) -> Result<()> {
    if text.is_empty() {
        return Err("Пустой шаблон".into());
    }
    if !target.is_empty() && text.lines().next().is_some_and(|s| s.trim_end() == "---") {
        return Err("Шаблон со свойствами можно вставить только в пустую заметку".into());
    }
    check_body_position(target, start)
}
/// First byte available for body edits. An unclosed header or a closing
/// marker at EOF without a newline has no safe insertion point after it.
pub fn note_body_start(target: &str) -> Option<usize> {
    note_body_start_chars(target.chars())
}

/// Same delimiter rules for a rope or a contiguous note. No need to collect
/// the document or even a complete line when the first token is not YAML.
pub fn note_body_start_chars(chars: impl Iterator<Item = char>) -> Option<usize> {
    let mut opening = true;
    let mut end = 0;
    let mut marker = '-';
    let mut matched = 0;
    let mut possible = true;
    for c in chars {
        end += c.len_utf8();
        if c == '\n' {
            if possible && matched == 3 {
                if !opening {
                    return Some(end);
                }
                opening = false;
            } else if opening {
                return Some(0);
            }
            matched = 0;
            possible = true;
            continue;
        }
        if !possible {
            continue;
        }
        if matched == 0 {
            marker = c;
            possible = c == '-' || (!opening && c == '.');
            matched = 1;
        } else if matched < 3 {
            possible = c == marker;
            matched += 1;
        } else {
            possible = c.is_whitespace();
        }
        if opening && !possible {
            return Some(0);
        }
    }
    // A closing delimiter requires a trailing newline, including at EOF.
    (opening && matched != 3).then_some(0)
}

pub fn check_body_position(target: &str, start: usize) -> Result<()> {
    if note_body_start(target).is_some_and(|boundary| start >= boundary) {
        Ok(())
    } else {
        Err("Поместите курсор в текст ниже свойств".into())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Journal {
    #[serde(skip_serializing_if = "DateLocale::english")]
    pub daily_locale: DateLocale,
    #[serde(skip_serializing_if = "DateLocale::english")]
    pub template_locale: DateLocale,
    #[serde(skip_serializing_if = "DateLocale::english")]
    pub unique_locale: DateLocale,
    pub random: bool,
    pub excluded: String,
    pub unique: bool,
    pub unique_format: String,
    pub unique_folder: String,
    pub unique_template: String,
    pub composer_template: String,
    pub daily: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub autorun: bool,
    pub templates: bool,
    pub folder: String,
    pub format: String,
    pub template: String,
    pub library: String,
    pub date: String,
    pub time: String,
}
impl Default for Journal {
    fn default() -> Self {
        Self {
            daily_locale: DateLocale::En,
            template_locale: DateLocale::En,
            unique_locale: DateLocale::En,
            random: true,
            excluded: String::new(),
            unique: true,
            unique_format: "YYYYMMDDHHmm".into(),
            unique_folder: String::new(),
            unique_template: String::new(),
            composer_template: String::new(),
            daily: true,
            autorun: false,
            templates: true,
            folder: String::new(),
            format: "YYYY-MM-DD".into(),
            template: String::new(),
            library: String::new(),
            date: "YYYY-MM-DD".into(),
            time: "HH:mm".into(),
        }
    }
}
pub(super) fn now() -> Result<DateTime> {
    Ok(clock()?.datetime())
}
pub(crate) fn clock() -> Result<jiff::Zoned> {
    Ok(Timestamp::now().to_zoned(TimeZone::try_system().map_err(err)?))
}

pub(crate) fn ensure_review_time(stamp: &jiff::Zoned) -> Result<()> {
    let now = clock()?;
    if now.date() != stamp.date() || now.time_zone() != stamp.time_zone() {
        return Err("Дата или часовой пояс изменились. Повторите предпросмотр".into());
    }
    Ok(())
}

pub(super) fn format_at(at: DateTime, fmt: &str) -> Result<String> {
    DisplayTime::Local(at).format(fmt, DateLocale::En)
}
pub(super) fn format_instant(at: &jiff::Zoned, fmt: &str, locale: DateLocale) -> Result<String> {
    DisplayTime::Exact(at).format(fmt, locale)
}
pub(super) fn prefix(dir: &str) -> String {
    if dir.is_empty() || dir == "/" {
        String::new()
    } else {
        format!("{}/", dir.trim_end_matches('/'))
    }
}
pub(super) fn title(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}
impl Journal {
    /// Apply each relocation to the original path, including a directory
    /// named without the trailing slash used by the tree.
    pub fn relocate_paths(&mut self, moves: &[(String, String)]) -> bool {
        let map = |path: &str| -> Option<String> {
            if path.is_empty() || path == "/" {
                return None;
            }
            moves.iter().find_map(|(old, new)| {
                if old.strip_suffix('/') == Some(path) {
                    Some(new.trim_end_matches('/').to_owned())
                } else {
                    crate::relocated(path, old, new)
                }
            })
        };
        self.map_paths(map, |_| {})
    }

    /// Preview the same fields as relocation without exposing unrelated exclusion rules.
    pub fn planned_fields(&self, plan: &RenamePlan) -> Vec<&'static str> {
        let mut fields = Vec::new();
        self.clone().map_paths(
            |path| {
                if path.is_empty() || path == "/" {
                    return None;
                }
                plan.remap(path).or_else(|| {
                    plan.remap(&format!("{path}/"))
                        .map(|s| s.trim_end_matches('/').to_owned())
                })
            },
            |key| fields.push(key),
        );
        fields
    }

    fn map_paths(
        &mut self,
        map: impl Fn(&str) -> Option<String>,
        mut record: impl FnMut(&'static str),
    ) -> bool {
        let mut changed = false;
        for (key, path) in [
            ("dailyFolder", &mut self.folder),
            ("dailyTemplate", &mut self.template),
            ("templateFolder", &mut self.library),
            ("uniqueFolder", &mut self.unique_folder),
            ("uniqueTemplate", &mut self.unique_template),
            ("composerTemplate", &mut self.composer_template),
        ] {
            if let Some(next) = map(path) {
                *path = next;
                record(key);
                changed = true;
            }
        }
        let mut updated = false;
        let rules = self
            .excluded
            .split('|')
            .map(|raw| {
                let path = raw.trim();
                let Some(next) = map(path) else {
                    return raw.to_owned();
                };
                updated = true;
                let start = raw.len() - raw.trim_start().len();
                format!("{}{}{}", &raw[..start], next, &raw[start + path.len()..])
            })
            .collect::<Vec<_>>();
        if updated {
            record("excluded");
            self.excluded = rules.join("|");
        }
        changed || updated
    }

    pub(crate) fn random_filter(&self) -> Result<impl Fn(&str) -> bool + '_> {
        if !self.random {
            return Err("Случайная заметка выключена".into());
        }
        let excluded = self.exclusions()?;
        Ok(move |path: &str| {
            !excluded.contains(path)
                && !path
                    .match_indices('/')
                    .any(|(i, _)| excluded.contains(&path[..i]))
        })
    }

    fn exclusions(&self) -> Result<BTreeSet<&str>> {
        let mut excluded = BTreeSet::new();
        for path in self
            .excluded
            .split('|')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let path = path.trim_end_matches('/');
            if path.contains('\\') || path.split('/').any(|s| matches!(s, "" | "." | "..")) {
                return Err("Проверьте относительные пути исключений".into());
            }
            excluded.insert(path);
        }
        Ok(excluded)
    }
    pub fn exclusion_count(&self) -> Result<usize> {
        Ok(self.exclusions()?.len())
    }
    fn unique_pattern(&self) -> Result<(Pattern, i64)> {
        let pattern = Pattern::parse(&self.unique_format, self.unique_locale, false)?;
        let step = pattern
            .step_millis()
            .ok_or("Включите день, часы, минуты или секунды в формат имени")?;
        Ok((pattern, step))
    }
    fn format(&self, at: DisplayTime<'_>, fmt: &str) -> Result<String> {
        at.format(fmt, self.template_locale)
    }
    pub(crate) fn choose_unique(
        &self,
        at: DateTime,
        accept: impl FnMut(&str) -> Result<bool>,
    ) -> Result<String> {
        self.choose_named_unique(at, "", accept)
    }

    pub(crate) fn choose_named_unique(
        &self,
        at: DateTime,
        suffix: &str,
        mut accept: impl FnMut(&str) -> Result<bool>,
    ) -> Result<String> {
        if suffix.len() > 255
            || suffix.trim() != suffix
            || suffix.contains(['/', '\\'])
            || suffix.chars().any(char::is_control)
            || suffix.ends_with('.')
        {
            return Err("Для уникальной заметки укажите имя без пути".into());
        }
        if !self.unique {
            return Err("Уникальная заметка выключена".into());
        }
        let (fmt, step) = self.unique_pattern()?;
        let mut seen = BTreeSet::new();
        for offset in 0..10000 {
            let stamp = at
                .checked_add(jiff::SignedDuration::from_millis(offset * step))
                .map_err(err)?;
            let mut name = fmt.format(stamp);
            if !suffix.is_empty() {
                name.push(' ');
                name.push_str(suffix);
            }
            let path = format!("{}{name}.md", prefix(&self.unique_folder));
            if !seen.insert(path.clone()) {
                break;
            }
            if accept(&path)? {
                return Ok(path);
            }
        }
        Err("Нет свободной отметки времени. Уточните формат имени".into())
    }

    pub fn unique_example(&self) -> Result<String> {
        let (fmt, _) = self.unique_pattern()?;
        let name = fmt.format(now()?);
        Ok(format!("{}{name}.md", prefix(&self.unique_folder)))
    }
    pub(crate) fn checked_daily_path(&self, at: DateTime) -> Result<String> {
        let file = Daily::new(&self.format, self.daily_locale)?
            .verified_name(at)
            .ok_or("Не удалось однозначно восстановить дату из имени. Используйте MM и DD или разделители")?;
        Ok(format!("{}{file}.md", prefix(&self.folder)))
    }
    pub fn property_day_path(&self, date: &str) -> Option<String> {
        if !self.daily || date.len() != 10 {
            return None;
        }
        let day = date.parse::<Date>().ok()?;
        if day.to_string() != date {
            return None;
        }
        self.checked_daily_path(day.at(0, 0, 0, 0)).ok()
    }
    pub fn daily_example(&self) -> Result<String> {
        self.checked_daily_path(now()?)
    }
    pub fn template_examples(&self) -> Result<[String; 2]> {
        let instant = clock()?;
        let at = DisplayTime::Exact(&instant);
        Ok([self.format(at, &self.date)?, self.format(at, &self.time)?])
    }
    pub fn examples(&self) -> Result<[String; 3]> {
        let instant = clock()?;
        let at = DisplayTime::Exact(&instant);
        Ok([
            self.checked_daily_path(instant.datetime())?,
            self.format(at, &self.date)?,
            self.format(at, &self.time)?,
        ])
    }
    pub fn clock_text(&self, time: bool) -> Result<String> {
        self.format(
            DisplayTime::Exact(&clock()?),
            if time { &self.time } else { &self.date },
        )
    }
    pub(crate) fn expand<'a>(
        &self,
        source: &str,
        target: &str,
        at: impl Into<DisplayTime<'a>>,
    ) -> Result<String> {
        self.expand_title(source, title(target), at.into())
    }

    pub(crate) fn expand_title(
        &self,
        source: &str,
        target: &str,
        at: DisplayTime<'_>,
    ) -> Result<String> {
        static VAR: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"\{\{(title|date|time)(?::([^{}\r\n]*))?\}\}").unwrap()
        });
        let mut out = String::new();
        let mut offset = 0;
        if source.lines().next().is_some_and(|s| s.trim_end() == "---") {
            let body = properties::body(source);
            let end = if body.len() == source.len() {
                source.len()
            } else {
                source.len() - body.len()
            };
            let raw = &source[..end];
            if VAR.is_match(raw) {
                out = insertion::expand_header(raw, &VAR, |cap| self.variable(cap, target, at))?;
                offset = end;
            }
        }
        let body = &source[offset..];
        let mut pos = 0;
        for cap in VAR.captures_iter(body) {
            let m = cap.get(0).unwrap();
            out.push_str(&body[pos..m.start()]);
            out.push_str(&self.variable(&cap, target, at)?);
            pos = m.end();
        }
        out.push_str(&body[pos..]);
        Ok(out)
    }

    fn variable(
        &self,
        cap: &regex::Captures<'_>,
        target: &str,
        at: DisplayTime<'_>,
    ) -> Result<String> {
        match &cap[1] {
            "title" if cap.get(2).is_none() => Ok(target.to_owned()),
            "title" => Ok(cap[0].to_owned()),
            key => self.format(
                at,
                cap.get(2).map(|v| v.as_str()).unwrap_or(if key == "time" {
                    &self.time
                } else {
                    &self.date
                }),
            ),
        }
    }
}
#[derive(Default, Clone)]
pub struct DailyMonth {
    pub existing: Vec<u8>,
    pub unresolved: Vec<u8>,
}

impl Vault {
    pub(crate) fn journal_folder(&self, dir: &str, create: bool) -> Result<()> {
        let check = format!("{}test.md", prefix(dir));
        self.validate_note_path(&check)?;
        let mut path = self.root.clone();
        let mut parts = check.split('/');
        parts.next_back();
        for part in parts {
            path.push(part);
            if !crate::access::plain_directory(&path)? {
                if create {
                    fs::create_dir(&path).map_err(err)?;
                }
                if !create || !crate::access::plain_directory(&path)? {
                    return Err(format!("Папка недоступна · {dir}"));
                }
            }
        }
        Ok(())
    }
    pub fn validate_journal(&self, j: &Journal) -> Result<()> {
        self.validate_daily_settings(j)?;
        self.validate_template_settings(j)
    }
    pub(crate) fn validate_template_settings(&self, j: &Journal) -> Result<()> {
        j.template_examples()?;
        if !j.library.is_empty() {
            self.journal_folder(&j.library, false)?;
        }
        Ok(())
    }
    pub(crate) fn validate_daily_settings(&self, j: &Journal) -> Result<()> {
        self.validate_note_path(&j.daily_example()?)?;
        self.journal_folder(&j.folder, false)?;
        if !j.template.is_empty() {
            self.read(&j.template)?;
        }
        Ok(())
    }
    fn library(&self, j: &Journal) -> Result<String> {
        if !j.templates {
            return Err("Модуль шаблонов выключен".into());
        }
        if j.library.is_empty() {
            return Err("Выберите папку в настройках шаблонов".into());
        }
        self.journal_folder(&j.library, false)?;
        Ok(prefix(&j.library))
    }
    pub fn templates(&self, j: &Journal) -> Result<Vec<String>> {
        let base = self.library(j)?;
        let paths: Vec<_> = self
            .paths
            .range(base.clone()..)
            .take_while(|p| p.starts_with(&base))
            .cloned()
            .collect();
        if paths.is_empty() {
            return Err("В папке нет шаблонов Markdown".into());
        }
        Ok(paths)
    }
    // Keep the checked source open until the new note and any attachments
    // have been published. Windows denies writers and renames for this handle.
    pub(crate) fn pin_template(&self, path: &str, expected: &str) -> Result<RecoveryPin> {
        self.pin_template_limited(path, expected, u64::MAX)
    }

    pub(crate) fn pin_template_limited(
        &self,
        path: &str,
        expected: &str,
        limit: u64,
    ) -> Result<RecoveryPin> {
        self.pin_journal_file(path, expected, limit, true)
    }

    /// Recheck both the approved bytes and the original file identity.
    /// Windows holds an exclusive deny-write/deny-delete sharing mode.
    pub(crate) fn verify_template_pin(
        &self,
        source: Option<(&str, &str)>,
        pin: Option<&RecoveryPin>,
    ) -> Result<()> {
        match (source, pin) {
            (None, None) => Ok(()),
            (Some((path, revision)), Some(pin)) => {
                if cfg!(unix) {
                    let _checked = self.pin_template(path, revision)?;
                }
                pin.verify()
            }
            _ => Err("Повторите предпросмотр шаблона".into()),
        }
    }

    fn pin_journal_file(
        &self,
        path: &str,
        expected: &str,
        limit: u64,
        template: bool,
    ) -> Result<RecoveryPin> {
        use std::io::Read;
        let source = self.checked(path)?;
        let pin = if template {
            RecoveryPin::open(&source)?
        } else {
            RecoveryPin::external(&source)?
        };
        if pin.file.metadata().map_err(err)?.len() > limit {
            return Err("Превышен размер шаблона".into());
        }
        let mut digest = self.revision_hasher(path);
        digest
            .update_reader((&pin.file).take(limit.saturating_add(1)))
            .map_err(err)?;
        pin.verify()?;
        if digest.finalize().to_hex().as_str() != expected {
            return Err(if template {
                format!("Шаблон изменился · {path}")
            } else {
                format!("Заметка изменилась. Проверьте её перед вставкой · {path}")
            });
        }
        Ok(pin)
    }

    pub fn guard_journal_target(&self, note: &Note) -> Result<fs::File> {
        Ok(self
            .pin_journal_file(&note.path, &note.rev, u64::MAX, false)?
            .file)
    }

    pub fn guard_insertion(&self, plan: &TemplateInsertion) -> Result<impl Sized + use<>> {
        plan.ensure_current()?;
        self.pin_template(&plan.path, &plan.revision)
    }

    /// Keep both handles alive through the in-memory edit. Call immediately
    /// before mutation, after encoding and editor selection checks.
    pub fn guard_journal_edit(
        &self,
        note: &Note,
        plan: Option<&TemplateInsertion>,
    ) -> Result<impl Fn() -> Result<()> + use<>> {
        let source = plan
            .map(|plan| {
                plan.ensure_current()?;
                self.pin_journal_file(&plan.path, &plan.revision, u64::MAX, true)
            })
            .transpose()?;
        let destination = self.pin_journal_file(&note.path, &note.rev, u64::MAX, false)?;
        Ok(move || {
            if let Some(pin) = &source {
                pin.verify()?;
            }
            destination.verify()
        })
    }

    fn creation_template(&self, path: &str) -> Result<Option<(Note, RecoveryPin)>> {
        use std::io::Read;
        if path.is_empty() {
            return Ok(None);
        }
        let pin = RecoveryPin::open(&self.checked(path)?)?;
        let mut raw = String::new();
        (&pin.file).read_to_string(&mut raw).map_err(err)?;
        pin.verify()?;
        let note = Self::decode_note(path, &raw, self.revision(path, raw.as_bytes()))?;
        Ok(Some((note, pin)))
    }

    fn template_note(&self, j: &Journal, path: &str, target: &str) -> Result<Note> {
        if !path.starts_with(&self.library(j)?) || target == path {
            return Err("Проверьте источник и назначение шаблона".into());
        }
        self.checked(target)?;
        self.read(path)
    }
    pub(super) fn web_template(
        &self,
        j: &Journal,
        path: &str,
        target: &str,
    ) -> Result<(String, String)> {
        if !path.starts_with(&self.library(j)?) || !self.contains_note(path) || path == target {
            return Err("Выберите Markdown из папки шаблонов".into());
        }
        let note = self.read(path)?;
        if note.text.len() > 65_536 || note.text.matches("{{").count() > 256 {
            return Err("Для вырезки нужен шаблон до 64 КиБ и до 256 подстановок".into());
        }
        Ok((
            j.expand(&note.text, target, DisplayTime::Exact(&clock()?))?,
            note.rev,
        ))
    }
    pub fn template_text(&self, j: &Journal, path: &str, target: &str) -> Result<String> {
        j.expand(
            &self.template_note(j, path, target)?.text,
            target,
            DisplayTime::Exact(&clock()?),
        )
    }
    pub fn random_exclusion_choices(&self, input: &str) -> Vec<(String, String)> {
        let tail = input.rsplit('|').next().unwrap_or("").trim();
        let complete = self.paths.contains(tail)
            || self
                .folders
                .contains(&format!("{}/", tail.trim_end_matches('/')));
        let (prefix, query) = if complete {
            (input, String::new())
        } else {
            (
                input.rsplit_once('|').map_or("", |(s, _)| s),
                tail.to_lowercase(),
            )
        };
        let used: BTreeSet<_> = prefix
            .split('|')
            .map(|p| p.trim().trim_end_matches('/'))
            .collect();
        let mut result = Vec::new();
        for entries in [&self.folders, &self.paths] {
            for path in entries
                .iter()
                .filter(|p| {
                    !used.contains(p.trim_end_matches('/'))
                        && !p.contains('|')
                        && (query.is_empty() || p.to_lowercase().contains(&query))
                })
                .take(8)
            {
                let value = if prefix.trim().is_empty() {
                    path.clone()
                } else {
                    format!("{} | {path}", prefix.trim_end())
                };
                result.push((path.clone(), value));
            }
        }
        result
    }

    pub fn random_note(&self, j: &Journal) -> Result<String> {
        if j.random && j.excluded.trim().is_empty() && !self.paths.is_empty() {
            return Ok(self
                .paths
                .iter()
                .nth(fastrand::usize(..self.paths.len()))
                .unwrap()
                .clone());
        }
        let allowed = j.random_filter()?;
        let mut choice = None;
        for (i, path) in self.paths.iter().filter(|p| allowed(p)).enumerate() {
            if fastrand::usize(..=i) == 0 {
                choice = Some(path.clone());
            }
        }
        choice.ok_or_else(|| "Нет доступных заметок для случайного выбора".into())
    }
    pub fn validate_unique(&self, j: &Journal) -> Result<()> {
        self.validate_note_path(&j.unique_example()?)?;
        self.journal_folder(&j.unique_folder, false)?;
        if !j.unique_template.is_empty() {
            self.read(&j.unique_template)?;
        }
        Ok(())
    }
    pub fn unique_note(&mut self, j: &Journal) -> Result<String> {
        self.unique_at(j, DisplayTime::Exact(&clock()?))
    }
    fn unique_at<'a>(&mut self, j: &Journal, at: impl Into<DisplayTime<'a>>) -> Result<String> {
        let stamp = at.into();
        let at = stamp.datetime();
        if !j.unique {
            return Err("Уникальная заметка выключена".into());
        }
        self.journal_folder(&j.unique_folder, false)?;
        let template = self.creation_template(&j.unique_template)?;
        j.choose_unique(at, |path| {
            self.validate_note_path(path)?;
            if self.paths.contains(path) || self.missing.contains(path) {
                return Ok(false);
            }
            let text = if let Some((t, _)) = &template {
                t.encoded(&j.expand(&t.text, path, stamp)?)?
            } else {
                String::new()
            };
            if let Some((dir, _)) = path.rsplit_once('/') {
                self.journal_folder(dir, true)?
            }
            let dest = self.destination(path)?;
            if !self.recovery_name_free(path)? {
                return Ok(false);
            }
            match self.create_from_template(path, &text, template.as_ref().map(|(_, pin)| pin)) {
                Ok(()) => Ok(true),
                Err(_) if dest.try_exists().map_err(err)? => Ok(false),
                Err(e) => Err(e),
            }
        })
    }
    pub fn today(&mut self, j: &Journal) -> Result<String> {
        self.daily_at(j, DisplayTime::Exact(&clock()?))
    }
    fn daily_at<'a>(&mut self, j: &Journal, at: impl Into<DisplayTime<'a>>) -> Result<String> {
        let stamp = at.into();
        let at = stamp.datetime();
        if !j.daily {
            return Err("Ежедневные заметки выключены".into());
        }
        let path = j.checked_daily_path(at)?;
        self.validate_note_path(&path)?;
        self.journal_folder(&j.folder, false)?;
        if self.paths.contains(&path) || self.missing.contains(&path) {
            self.read(&path)?;
            return Ok(path);
        }
        if self.destination(&path).is_ok_and(|d| d.is_file()) {
            self.index_folders(&path);
            self.paths.insert(path.clone());
            if let Err(e) = self.read(&path) {
                self.paths.remove(&path);
                return Err(e);
            }
            return Ok(path);
        }
        let template = self.creation_template(&j.template)?;
        let text = if let Some((note, _)) = &template {
            let expanded = j.expand(&note.text, &path, stamp)?;
            note.encoded(&expanded)?
        } else {
            String::new()
        };
        if let Some((dir, _)) = path.rsplit_once('/') {
            self.journal_folder(dir, true)?
        }
        self.create_from_template(&path, &text, template.as_ref().map(|(_, pin)| pin))?;
        Ok(path)
    }

    pub(crate) fn create_from_template(
        &mut self,
        path: &str,
        text: &str,
        source: Option<&RecoveryPin>,
    ) -> Result<()> {
        self.create_recovery_checked(path, text, |_| RecoveryPin::verify_optional(source))
    }

    pub fn indexed_daily_days(&self, j: &Journal, month: &str) -> Vec<u8> {
        self.daily_month(j, month).existing
    }

    /// Probe only canonical names, without reading notes or listing unrelated folders.
    pub fn daily_month(&self, j: &Journal, month: &str) -> DailyMonth {
        let mut result = DailyMonth::default();
        if !j.daily {
            return result;
        }
        let Some(month) = crate::properties::month(month, 0) else {
            return result;
        };
        let Ok(pattern) = Daily::new(&j.format, j.daily_locale) else {
            return result;
        };
        let base = prefix(&j.folder);
        for day in 1..=month.days {
            let Ok(date) = month.first.with().day(day as i8).build() else {
                continue;
            };
            let Some(name) = pattern.verified_name(date.at(0, 0, 0, 0)) else {
                result.unresolved.push(day);
                continue;
            };
            let path = format!("{base}{name}.md");
            if self.contains_note(&path) && self.daily_link_allowed(&path) {
                result.existing.push(day);
            }
        }
        result
    }

    pub fn nearby_daily(&self, j: &Journal, current: &str, next: bool) -> Result<String> {
        self.nearby_daily_until(j, current, next, || false)
    }

    pub fn nearby_daily_until(
        &self,
        j: &Journal,
        current: &str,
        next: bool,
        cancelled: impl Fn() -> bool,
    ) -> Result<String> {
        if !j.daily {
            return Err("Ежедневные заметки выключены".into());
        }
        let base = prefix(&j.folder);
        let fmt = Daily::new(&j.format, j.daily_locale)?;
        let date = |p: &str| {
            let Some(file) = p.strip_prefix(&base).and_then(|s| s.strip_suffix(".md")) else {
                return Ok(None);
            };
            fmt.date(file)
        };
        let anchor = match date(current)? {
            Some(day) => day,
            None => now()?.date(),
        };
        self.daily_neighbor(&fmt, &base, anchor, next, cancelled)
            .map(|(_, path)| path)
    }

    pub fn adjacent_daily_date(&self, j: &Journal, date: &str, next: bool) -> Result<String> {
        self.adjacent_daily_date_until(j, date, next, || false)
    }

    pub fn adjacent_daily_date_until(
        &self,
        j: &Journal,
        date: &str,
        next: bool,
        cancelled: impl Fn() -> bool,
    ) -> Result<String> {
        let anchor = date.parse::<Date>().map_err(|_| "Некорректная дата")?;
        if !j.daily || date.len() != 10 || anchor.to_string() != date {
            return Err("Ежедневная заметка недоступна".into());
        }
        let fmt = Daily::new(&j.format, j.daily_locale)?;
        self.daily_neighbor(&fmt, &prefix(&j.folder), anchor, next, cancelled)
            .map(|(day, _)| day.to_string())
    }

    fn daily_neighbor(
        &self,
        fmt: &Daily,
        base: &str,
        anchor: Date,
        next: bool,
        cancelled: impl Fn() -> bool,
    ) -> Result<(Date, String)> {
        use std::ops::Bound::{Excluded, Included};
        let candidate = |path: &String| {
            let file = path.strip_prefix(base)?.strip_suffix(".md")?;
            let day = fmt.date(file).ok()??;
            let beyond = if next { day > anchor } else { day < anchor };
            (beyond && self.daily_link_allowed(path)).then_some(day)
        };
        let absent = || {
            if cancelled() {
                "Поиск отменён".to_owned()
            } else {
                "Нет соседней ежедневной заметки".to_owned()
            }
        };
        if let Some(head) = fmt.chronological_prefix()
            && let Some(name) = fmt.verified_name(anchor.at(0, 0, 0, 0))
            && name
                .strip_prefix(&head)
                .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
        {
            let pivot = format!("{base}{name}.md");
            let pick = |path: &String| candidate(path).map(|day| (day, path.clone()));
            // ':' is the first ASCII character after '9'.
            return if next {
                self.paths
                    .range((Excluded(pivot), Excluded(format!("{base}{head}:"))))
                    .take_while(|_| !cancelled())
                    .find_map(pick)
            } else {
                self.paths
                    .range((Included(format!("{base}{head}0")), Excluded(pivot)))
                    .rev()
                    .take_while(|_| !cancelled())
                    .find_map(pick)
            }
            .ok_or_else(absent);
        }
        // Localized and unpadded names need calendar ordering. Probe a week
        // directly before falling back to parsing the journal directory.
        for distance in 1..=7 {
            if cancelled() {
                return Err(absent());
            }
            let delta = if next { distance } else { -distance };
            let Ok(day) = anchor.checked_add(jiff::Span::new().days(delta)) else {
                break;
            };
            let Some(name) = fmt.verified_name(day.at(0, 0, 0, 0)) else {
                continue;
            };
            let path = format!("{base}{name}.md");
            if self.paths.contains(&path) && self.daily_link_allowed(&path) {
                return Ok((day, path));
            }
        }
        let mut best = None;
        for path in self
            .paths
            .range(base.to_owned()..)
            .take_while(|p| p.starts_with(base))
        {
            if cancelled() {
                return Err(absent());
            }
            if let Some(day) = candidate(path)
                && best.is_none_or(|(old, _)| if next { day < old } else { day > old })
            {
                best = Some((day, path))
            }
        }
        best.map(|(day, p)| (day, p.clone())).ok_or_else(absent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at() -> DateTime {
        jiff::civil::date(2026, 12, 15).at(2, 29, 0, 0)
    }
    #[test]
    fn template_variables_preserve_yaml_values_and_body() {
        let j = Journal::default();
        let raw = "---\nname: {{title}} # {{date:YYYY}}\naliases: ['{{title}}', \"{{title}}\"]\ncreated: {{date}}\nunchanged: '007'\n---\n# {{title}}";
        let target = "Дни/O'Brien, [план] #2.md";
        let text = j.expand(raw, target, at()).unwrap();
        assert_eq!(
            text,
            "---\nname: \"O'Brien, [план] #2\" # 2026\naliases: ['O''Brien, [план] #2', \"O'Brien, [план] #2\"]\ncreated: 2026-12-15\nunchanged: '007'\n---\n# O'Brien, [план] #2"
        );
        for name in ["007", "true", "null", "{{time}}", "2026-12-15"] {
            let text = j
                .expand("---\nname: {{title}}\n---\n", &format!("{name}.md"), at())
                .unwrap();
            assert_eq!(text, format!("---\nname: \"{name}\"\n---\n"));
        }
        assert!(
            j.expand("---\n{{title}}: value\n---\n", "A.md", at())
                .is_err()
        );
        assert!(j.expand("---\nname: {{title}}\n", "A.md", at()).is_err());
        assert_eq!(
            j.expand("---\nkey: [1, [2]]\n---\n{{title}}", "A.md", at())
                .unwrap(),
            "---\nkey: [1, [2]]\n---\nA"
        );
    }

    #[test]
    fn journal_edit_rechecks_both_reviewed_paths() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        fs::create_dir(root.join("T")).unwrap();
        fs::write(root.join("T/a.md"), "text").unwrap();
        fs::write(root.join("target.md"), "body").unwrap();
        let v = Vault::open(root).unwrap();
        let j = Journal {
            templates: true,
            library: "T".into(),
            ..Default::default()
        };
        let n = v.read("target.md").unwrap();
        let plan = v
            .plan_template(&j, "T/a.md", &n.path, &n.text, (4..4, false))
            .unwrap();
        let verify = v.guard_journal_edit(&n, Some(&plan)).unwrap();
        verify().unwrap();
        let source = root.join("T/a.md");
        #[cfg(unix)]
        {
            fs::write(root.join("new.md"), "text").unwrap();
            fs::rename(root.join("new.md"), &source).unwrap();
            assert!(verify().is_err());
        }
        #[cfg(windows)]
        assert!(fs::write(&source, "replacement").is_err());
        drop(verify);
        let verify = v.guard_journal_edit(&n, None).unwrap();
        let change = fs::write(root.join("target.md"), "external edit");
        #[cfg(unix)]
        {
            change.unwrap();
            assert!(verify().is_err());
        }
        #[cfg(windows)]
        assert!(change.is_err());
        drop(verify);
        fs::write(&source, "different template").unwrap();
        assert!(v.guard_journal_edit(&n, Some(&plan)).is_err());
    }

    #[test]
    fn template_guard_and_vault_local_settings() {
        let body = "---\nx: 007\n---\n";
        assert!(check_insertion(body, 0, "text").is_err());
        assert!(check_insertion(body, body.len(), "text").is_ok());
        assert!(check_insertion("before", 0, body).is_err());
        assert!(check_insertion("", 0, body).is_ok());
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let mut v = Vault::open(a.path()).unwrap();
        v.create_folder("Шаблоны").unwrap();
        assert_eq!(v.path_suggestions("шаб", true), ["Шаблоны"]);
        assert_eq!(v.tree(&Default::default(), 0), ["Шаблоны/"]);
        for bad in ["../bad", ".obsidian", "Шаблоны", "X:/bad", "abc/../bad"] {
            assert!(v.create_folder(bad).is_err());
        }
        let old = v.workspace().unwrap();
        let mut changed = old.clone();
        changed.journal.library = "Шаблоны".into();
        v.save_workspace(&old, &changed).unwrap();
        assert_eq!(Vault::open(b.path()).unwrap().workspace().unwrap(), old);
        assert_eq!(Vault::open(a.path()).unwrap().workspace().unwrap(), changed);
    }

    #[test]
    fn random_respects_folder_boundaries_and_empty_selection() {
        let d = tempfile::tempdir().unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        let mut j = Journal::default();
        assert!(v.random_note(&j).is_err());
        v.create("Одна.md", "1").unwrap();
        assert_eq!(v.random_note(&j).unwrap(), "Одна.md");
        fs::create_dir_all(d.path().join("А/Б")).unwrap();
        fs::create_dir(d.path().join("АА")).unwrap();
        v.create("А/Б/С.md", "2").unwrap();
        v.create("АА/С.md", "3").unwrap();
        j.excluded = "А/ | Одна.md | А".into();
        assert_eq!(j.exclusion_count().unwrap(), 2);
        for _ in 0..10 {
            assert_eq!(v.random_note(&j).unwrap(), "АА/С.md");
        }
        j.excluded.push_str("| АА");
        assert!(v.random_note(&j).is_err());
        j.excluded = "../выход".into();
        assert!(v.random_note(&j).is_err());
        j.excluded.clear();
        j.random = false;
        assert!(v.random_note(&j).is_err());
    }
    #[test]
    fn unique_timestamp_template_and_external_collision() {
        let d = tempfile::tempdir().unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        let mut j = Journal::default();
        let end = jiff::civil::date(2026, 12, 31).at(23, 59, 59, 0);
        let first = v.unique_at(&j, end).unwrap();
        assert_eq!(first, "202612312359.md");
        assert_eq!(fs::read(d.path().join(&first)).unwrap(), b"");
        fs::write(d.path().join("202701010000.md"), "внешняя").unwrap();
        assert_eq!(v.unique_at(&j, end).unwrap(), "202701010001.md");
        assert_eq!(
            fs::read_to_string(d.path().join("202701010000.md")).unwrap(),
            "внешняя"
        );
        v.create(
            "Шаблон.md",
            "\u{feff}# {{title}}\r\n{{date}} {{time:HHmmss}}",
        )
        .unwrap();
        j.unique_template = "Шаблон.md".into();
        j.unique_format = "YYYY/MM/DD-HHmmss".into();
        assert_eq!(v.unique_at(&j, end).unwrap(), "2026/12/31-235959.md");
        let p = v.unique_at(&j, end).unwrap();
        assert_eq!(p, "2027/01/01-000000.md");
        assert_eq!(
            fs::read_to_string(d.path().join(p)).unwrap(),
            "\u{feff}# 01-000000\r\n2026-12-31 235959"
        );
        j.unique = false;
        assert!(v.unique_at(&j, end).is_err());
    }
    #[test]
    fn unique_rejects_bad_destinations_and_template_before_creation() {
        let d = tempfile::tempdir().unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        let mut j = Journal::default();
        for fmt in [
            "../YYYYMMDD",
            ".obsidian/YYYYMMDD",
            "[fixed]",
            "HH:mm",
            "[ss]",
        ] {
            j.unique_format = fmt.into();
            assert!(v.unique_at(&j, at()).is_err());
        }
        j.unique_format = "YYYY/MM/DD".into();
        j.unique_template = "Нет.md".into();
        assert!(v.unique_at(&j, at()).is_err());
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 0);
    }
    #[test]
    fn concurrent_unique_notes_never_replace_each_other() {
        let d = tempfile::tempdir().unwrap();
        let a = Vault::open(d.path()).unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
        let workers: Vec<_> = (0..4)
            .map(|_| {
                let mut v = a.clone();
                let start = barrier.clone();
                std::thread::spawn(move || {
                    start.wait();
                    v.unique_at(&Journal::default(), at()).unwrap()
                })
            })
            .collect();
        let names: BTreeSet<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect();
        assert_eq!(names.len(), 4);
        for name in names {
            assert_eq!(fs::read(d.path().join(name)).unwrap(), b"");
        }
    }
    #[test]
    #[ignore = "scripts/c09.ps1 prepares two disposable vaults in a new run directory"]
    fn c09_prepare() {
        let id = std::env::var("CK_C09_RUN").unwrap();
        assert!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()));
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let lab = root.parent().unwrap().join("DebugVault");
        let run = root.join("target/checks").join(id);
        let control = run.join("control");
        let edited = run.join("edited");
        for dest in [&control, &edited] {
            fs::create_dir(dest).unwrap();
            for name in [
                "Обзор.md",
                "Архив/А.md",
                "Проекты/А.md",
                "Цикл.md",
                "Ёж 42.md",
                "Доска.canvas",
                "образец.svg",
                "Реестр.base",
            ] {
                let target = dest.join(name);
                fs::create_dir_all(target.parent().unwrap()).unwrap();
                fs::copy(lab.join("Originals").join(name), target).unwrap();
            }
        }
        let mut v = Vault::open(&edited).unwrap();
        let page = v.reading("Обзор.md").unwrap();
        let task = page.iter().find_map(|line| line.task.as_ref()).unwrap();
        assert_eq!(task.path, "Проекты/А.md");
        v.toggle_task(task).unwrap();
        let rename = v.plan_rename("Ёж 42.md", "Ёж 43.md").unwrap();
        assert_eq!(rename.count(), 1);
        v.apply_rename(rename, LinkPolicy::Once).unwrap();
        let note = v.read("Обзор.md").unwrap();
        let text = note.text + " — тест 🧭";
        let rev = v.save(&note.path, &note.rev, &text).unwrap();
        // Simulate the external writer from DebugVault/21 on the disposable copy.
        fs::write(edited.join(&note.path), text + "\n\nИзвне LAB37").unwrap();
        assert!(v.changed(&note.path, &rev));
        fs::copy(edited.join("Реестр.base"), edited.join("Повтор.base")).unwrap();
        let mut v = Vault::open(&edited).unwrap();
        let rename = v.plan_rename("Ёж 43.md", "Ёж 44.md").unwrap();
        v.apply_rename(rename, LinkPolicy::Skip).unwrap();
        let j = Journal {
            library: "LabTemplates".into(),
            template: "LabTemplates/Проба.md".into(),
            ..Default::default()
        };
        fs::create_dir(edited.join(&j.library)).unwrap();
        v.create(
            &j.template,
            "Заголовок {{title}} · Дата {{date:YYYYMMDD}} · Часы {{time:HH:mm}}",
        )
        .unwrap();
        assert_eq!(v.daily_at(&j, at()).unwrap(), "2026-12-15.md");
        let v = Vault::open(&edited).unwrap();
        assert_eq!(v.search("task-done:маяк", 0), ["Проекты/А.md"]);
        assert!(v.resolve("Обзор.md", "Ёж%2043.md").is_none());
        assert_eq!(v.resolve("Обзор.md", "А").as_deref(), Some("Архив/А.md"));
        assert_eq!(v.board("Доска.canvas").unwrap().edges.len(), 1);
        for path in ["Реестр.base", "Повтор.base"] {
            let table = v.base(path, 0, || false).unwrap().table.unwrap();
            assert_eq!(table.rows.len(), 7);
            assert!(table.rows.iter().any(|r| r.cells == ["Обзор", "/", "007"]));
            let mut raw = fs::read(edited.join(path)).unwrap();
            raw.push(b'\n');
            assert_eq!(raw, fs::read(lab.join("CKObsLab").join(path)).unwrap());
        }
        let canvas = |dir: &Path| {
            serde_json::from_slice::<serde_json::Value>(
                &fs::read(dir.join("Доска.canvas")).unwrap(),
            )
            .unwrap()
        };
        assert_eq!(canvas(&edited), canvas(&lab.join("CKObsLab")));
    }
    #[test]
    fn journal_creation_keeps_original_template_identity() {
        let d = tempfile::tempdir().unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        let raw = "\u{feff}{{title}}\r\n";
        v.create("Source.md", raw).unwrap();
        let (note, pin) = v.creation_template("Source.md").unwrap().unwrap();
        let reviewed = Some((note.path.as_str(), note.rev.as_str()));
        v.verify_template_pin(reviewed, Some(&pin)).unwrap();
        let source = d.path().join("Source.md");
        let replacement = d.path().join("Replacement.md");
        fs::write(&replacement, raw).unwrap();
        let change = fs::rename(&replacement, &source);
        #[cfg(unix)]
        {
            change.unwrap();
            assert!(v.verify_template_pin(reviewed, Some(&pin)).is_err());
            assert!(
                v.create_from_template("New.md", "text", Some(&pin))
                    .is_err()
            );
            assert!(!d.path().join("New.md").exists());
            assert!(!v.contains_note("New.md"));
        }
        #[cfg(windows)]
        {
            assert!(change.is_err());
            v.create_from_template("New.md", "text", Some(&pin))
                .unwrap();
        }
        drop(pin);
        assert_eq!(fs::read(source).unwrap(), raw.as_bytes());
    }

    #[test]
    fn daily_capture_rejects_bom_change_before_creating_folder() {
        let d = tempfile::tempdir().unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        let j = Journal {
            daily: true,
            folder: "Days".into(),
            format: "YYYY/MM/DD".into(),
            template: "Source.md".into(),
            ..Default::default()
        };
        v.create(&j.template, "{{title}}\r\n").unwrap();
        let req = crate::launch::Capture::property_daily("2026-12-15").unwrap();
        // The configured base must exist. Year and month are created on commit.
        assert!(v.prepare_capture(&req, &j, "/", None).is_err());
        assert!(!d.path().join(&j.folder).exists());
        fs::create_dir(d.path().join(&j.folder)).unwrap();
        let plan = v.prepare_capture(&req, &j, "/", None).unwrap();
        assert_eq!(plan.template_source().unwrap().0, j.template);
        fs::write(d.path().join(&j.template), "\u{feff}{{title}}\r\n").unwrap();
        assert!(v.save_capture(&plan).is_err());
        assert!(!d.path().join(&j.folder).join("2026").exists());
    }

    #[test]
    fn c08_daily_and_template_bytes() {
        let d = tempfile::tempdir().unwrap();
        let lab = Path::new(env!("CARGO_MANIFEST_DIR")).join(
            if std::env::var("CK_SYNTHETIC_CI").as_deref() == Ok("1") {
                "../../target/ci-expected"
            } else {
                "../../../DebugVault/CKObsLab"
            },
        );
        let target = "2026-12-15.md";
        let path = "LabTemplates/Проба.md";
        let mut j = Journal::default();
        let mut v = Vault::open(d.path()).unwrap();
        let unconfigured = v.templates(&j).unwrap_err();
        j.library = "LabTemplates".into();
        let absent = v.templates(&j).unwrap_err();
        fs::create_dir(d.path().join(&j.library)).unwrap();
        let empty = v.templates(&j).unwrap_err();
        assert_ne!(unconfigured, absent);
        assert_ne!(absent, empty);
        let source = fs::read_to_string(lab.join(path)).unwrap();
        v.create(path, &source).unwrap();
        assert_eq!(v.templates(&j).unwrap(), [path]);
        assert_eq!(v.daily_at(&j, at()).unwrap(), target);
        assert!(fs::read(d.path().join(target)).unwrap().is_empty());
        let n = v.read(target).unwrap();
        let rendered = j.expand(&source, target, at()).unwrap();
        v.save(target, &n.rev, &rendered).unwrap();
        j.template = path.into();
        v.daily_at(&j, at()).unwrap();
        assert_eq!(
            fs::read(d.path().join(target)).unwrap(),
            fs::read(lab.join(target)).unwrap()
        );
        assert_eq!(fs::read_to_string(d.path().join(path)).unwrap(), source);
        assert_eq!(v.search("", 0).len(), 2);
    }
    #[test]
    fn cancelled_calendar_scan_never_returns_a_partial_match() {
        let d = tempfile::tempdir().unwrap();
        let j = Journal {
            format: "D-M-YYYY".into(),
            ..Journal::default()
        };
        for file in ["1-12-2024.md", "2-2-2024.md"] {
            fs::write(d.path().join(file), "").unwrap();
        }
        let v = Vault::open(d.path()).unwrap();
        // Seven probes, then one non-optimal candidate in lexical order.
        let polls = std::cell::Cell::new(0);
        let result = v.adjacent_daily_date_until(&j, "2024-01-01", true, || {
            polls.set(polls.get() + 1);
            polls.get() > 8
        });
        assert!(result.is_err());
        assert_eq!(
            v.adjacent_daily_date(&j, "2024-01-01", true).unwrap(),
            "2024-02-02"
        );
        assert!(
            v.nearby_daily_until(&j, "1-12-2024.md", false, || true)
                .is_err()
        );
    }

    #[test]
    fn calendar_neighbors_skip_gaps_and_sort_by_date() {
        for format in [
            "[Journal-]YYYY-MM-DD",
            "YYYY-DDDD",
            "GGGG-[W]WW-E",
            "gggg-ww-e",
            "D-M-YYYY",
            "YYYY-M-D",
        ] {
            let d = tempfile::tempdir().unwrap();
            let j = Journal {
                format: format.into(),
                ..Journal::default()
            };
            for date in ["2024-02-29", "2024-11-02", "2025-01-03"] {
                fs::write(d.path().join(j.property_day_path(date).unwrap()), "").unwrap();
            }
            fs::write(d.path().join("Journal-2024-02-30.md"), "").unwrap();
            fs::write(d.path().join("Journal-2024-11-03-copy.md"), "").unwrap();
            let v = Vault::open(d.path()).unwrap();
            let jump = |date, next| v.adjacent_daily_date(&j, date, next);
            assert_eq!(jump("2024-03-01", false).unwrap(), "2024-02-29", "{format}");
            assert_eq!(jump("2024-02-29", true).unwrap(), "2024-11-02", "{format}");
            assert_eq!(jump("2024-11-02", true).unwrap(), "2025-01-03", "{format}");
            assert_eq!(jump("2025-01-03", false).unwrap(), "2024-11-02", "{format}");
            assert!(jump("2024-02-29", false).is_err());
            assert!(jump("2025-01-03", true).is_err());
            assert!(jump("2024-02-30", true).is_err());
        }
    }

    #[test]
    fn nested_daily_local_formats_and_nearby() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("Дни")).unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        let j = Journal {
            folder: "Дни".into(),
            format: "YYYY/MM/DD-MM-YYYY".into(),
            template: "T.md".into(),
            ..Journal::default()
        };
        v.create(
            "T.md",
            "\u{feff}# {{title}}\r\n{{date}} {{time}} {{unknown}}",
        )
        .unwrap();
        let first = v.daily_at(&j, at()).unwrap();
        assert_eq!(first, "Дни/2026/12/15-12-2026.md");
        assert_eq!(
            fs::read_to_string(d.path().join(&first)).unwrap(),
            "\u{feff}# 15-12-2026\r\n2026-12-15 02:29 {{unknown}}"
        );
        let second = v
            .daily_at(&j, jiff::civil::date(2027, 1, 1).at(0, 0, 0, 0))
            .unwrap();
        assert_eq!(v.nearby_daily(&j, &second, false).unwrap(), first);
        assert_eq!(v.nearby_daily(&j, &first, true).unwrap(), second);
        assert!(v.nearby_daily(&j, &second, true).is_err());
        assert_eq!(
            j.expand("{{time:h:mm A}} {{date:[day] D.M.YY}}", "x.md", at())
                .unwrap(),
            "2:29 AM day 15.12.26"
        );
    }
    #[test]
    fn daily_refuses_unsafe_or_failed_creation() {
        let d = tempfile::tempdir().unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        for format in [
            "../YYYY-MM-DD",
            ".obsidian/YYYYMMDD",
            "YYYY-MM-DD HH:mm",
            "YYYY",
            "[x]//YYYYMMDD",
        ] {
            let j = Journal {
                format: format.into(),
                ..Journal::default()
            };
            assert!(v.daily_at(&j, at()).is_err());
        }
        let mut j = Journal {
            template: "missing.md".into(),
            ..Journal::default()
        };
        assert!(v.daily_at(&j, at()).is_err());
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 0);
        j.template.clear();
        FAIL_SYNC.set(Some(0));
        assert!(v.daily_at(&j, at()).is_err());
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 0);
        let file = d.path().join("2026-12-15.md");
        fs::write(&file, "external").unwrap();
        j.template = "missing.md".into();
        v.daily_at(&j, at()).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "external");
        fs::remove_file(&file).unwrap();
        assert!(v.daily_at(&j, at()).is_err());
        assert!(!file.exists());
    }
}
