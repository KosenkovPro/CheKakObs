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
use calendar::{Daily, Pattern};
pub use insertion::TemplateInsertion;

pub fn check_insertion(target: &str, start: usize, text: &str) -> Result<()> {
    if text.is_empty() {
        return Err("Пустой шаблон".into());
    }
    if !target.is_empty() && text.lines().next().is_some_and(|s| s.trim_end() == "---") {
        return Err("Шаблон со свойствами можно вставить только в пустую заметку".into());
    }
    check_body_position(target, start)
}
pub fn check_body_position(target: &str, start: usize) -> Result<()> {
    if target.lines().next().is_some_and(|s| s.trim_end() == "---") {
        let mut lines = target.split_inclusive('\n');
        let mut end = lines.next().unwrap().len();
        for line in lines {
            end += line.len();
            if matches!(line.trim_end(), "---" | "...") {
                if start >= end && line.ends_with('\n') {
                    return Ok(());
                }
                break;
            }
        }
        return Err("Поместите курсор в текст ниже свойств".into());
    }
    Ok(())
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
    Ok(TimeZone::try_system()
        .map_err(err)?
        .to_datetime(Timestamp::now()))
}

pub(super) fn format_at(at: DateTime, fmt: &str) -> Result<String> {
    Ok(Pattern::parse(fmt, DateLocale::En, false)?.format(at))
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
        let mut changed = false;
        for path in [
            &mut self.folder,
            &mut self.template,
            &mut self.library,
            &mut self.unique_folder,
            &mut self.unique_template,
            &mut self.composer_template,
        ] {
            if let Some(next) = map(path) {
                *path = next;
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
            self.excluded = rules.join("|");
        }
        changed || updated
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
    fn format(&self, at: DateTime, fmt: &str) -> Result<String> {
        Ok(Pattern::parse(fmt, self.template_locale, false)?.format(at))
    }
    pub fn unique_example(&self) -> Result<String> {
        let (fmt, _) = self.unique_pattern()?;
        let name = fmt.format(now()?);
        Ok(format!("{}{name}.md", prefix(&self.unique_folder)))
    }
    fn daily_path(&self, at: DateTime) -> Result<String> {
        let file = Pattern::parse(&self.format, self.daily_locale, true)?.format(at);
        Ok(format!("{}{file}.md", prefix(&self.folder)))
    }
    fn checked_daily_path(&self, at: DateTime) -> Result<String> {
        let path = self.daily_path(at)?;
        let name = &path[prefix(&self.folder).len()..path.len() - 3];
        if Daily::new(&self.format, self.daily_locale)?.date(name) != Some(at.date()) {
            return Err("Не удалось однозначно восстановить дату из имени. Используйте MM и DD или разделители".into());
        }
        Ok(path)
    }
    pub(crate) fn property_day_path(&self, date: &str) -> Option<String> {
        if !self.daily || date.len() != 10 { return None; }
        let day = date.parse::<Date>().ok()?;
        if day.to_string() != date { return None; }
        self.checked_daily_path(day.at(0,0,0,0)).ok()
    }
    pub fn daily_example(&self) -> Result<String> {
        self.checked_daily_path(now()?)
    }
    pub fn template_examples(&self) -> Result<[String; 2]> {
        let at = now()?;
        Ok([self.format(at, &self.date)?, self.format(at, &self.time)?])
    }
    pub fn examples(&self) -> Result<[String; 3]> {
        let at = now()?;
        Ok([
            self.daily_path(at)?,
            self.format(at, &self.date)?,
            self.format(at, &self.time)?,
        ])
    }
    pub fn clock_text(&self, time: bool) -> Result<String> {
        self.format(now()?, if time { &self.time } else { &self.date })
    }
    fn expand(&self, source: &str, target: &str, at: DateTime) -> Result<String> {
        static VAR: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"\{\{(title|date|time)(?::([^{}\r\n]*))?\}\}").unwrap()
        });
        let mut out = String::new();
        let mut offset = 0;
        for cap in VAR.captures_iter(source) {
            let m = cap.get(0).unwrap();
            out.push_str(&source[offset..m.start()]);
            match &cap[1] {
                "title" if cap.get(2).is_none() => out.push_str(title(target)),
                "title" => out.push_str(m.as_str()),
                key => {
                    let fmt = cap.get(2).map(|v| v.as_str()).unwrap_or(if key == "time" {
                        &self.time
                    } else {
                        &self.date
                    });
                    out.push_str(&self.format(at, fmt)?);
                }
            }
            offset = m.end();
        }
        out.push_str(&source[offset..]);
        Ok(out)
    }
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
            if create && !path.try_exists().map_err(err)? {
                fs::create_dir(&path).map_err(err)?
            }
            if !path.is_dir() || path.canonicalize().map_err(err)? != path {
                return Err(format!("Папка недоступна · {dir}"));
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
        Ok((j.expand(&note.text, target, now()?)?, note.rev))
    }
    pub fn template_text(&self, j: &Journal, path: &str, target: &str) -> Result<String> {
        j.expand(&self.template_note(j, path, target)?.text, target, now()?)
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
        if !j.random {
            return Err("Случайная заметка выключена".into());
        }
        let excluded = j.exclusions()?;
        let selected = if excluded.is_empty() {
            if self.paths.is_empty() {
                None
            } else {
                self.paths.iter().nth(fastrand::usize(..self.paths.len()))
            }
        } else {
            // Reservoir sampling avoids constructing a second list of vault paths.
            let mut choice = None;
            let mut count = 0usize;
            for path in &self.paths {
                if excluded.contains(path.as_str())
                    || path
                        .match_indices('/')
                        .any(|(i, _)| excluded.contains(&path[..i]))
                {
                    continue;
                }
                count += 1;
                if fastrand::usize(..count) == 0 {
                    choice = Some(path)
                }
            }
            choice
        };
        selected
            .cloned()
            .ok_or_else(|| "Нет доступных заметок для случайного выбора".into())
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
        self.unique_at(j, now()?)
    }
    fn unique_at(&mut self, j: &Journal, at: DateTime) -> Result<String> {
        if !j.unique {
            return Err("Уникальная заметка выключена".into());
        }
        let (fmt, step) = j.unique_pattern()?;
        self.journal_folder(&j.unique_folder, false)?;
        let template = if j.unique_template.is_empty() {
            None
        } else {
            Some(self.read(&j.unique_template)?)
        };
        let mut seen = BTreeSet::new();
        for offset in 0..10000 {
            let stamp = at
                .checked_add(jiff::SignedDuration::from_millis(offset * step))
                .map_err(err)?;
            let name = fmt.format(stamp);
            let path = format!("{}{name}.md", prefix(&j.unique_folder));
            self.validate_note_path(&path)?;
            if !seen.insert(path.clone()) {
                break;
            }
            if self.paths.contains(&path) || self.missing.contains(&path) {
                continue;
            }
            let text = if let Some(t) = &template {
                t.encoded(&j.expand(&t.text, &path, at)?)?
            } else {
                String::new()
            };
            if let Some((dir, _)) = path.rsplit_once('/') {
                self.journal_folder(dir, true)?
            }
            let dest = self.destination(&path)?;
            if dest.try_exists().map_err(err)? {
                continue;
            }
            // Another writer may claim the timestamp between the check and persist_noclobber.
            match self.create(&path, &text) {
                Ok(()) => return Ok(path),
                Err(_) if dest.try_exists().map_err(err)? => continue,
                Err(e) => return Err(e),
            }
        }
        Err("Нет свободной отметки времени. Уточните формат имени".into())
    }
    pub fn today(&mut self, j: &Journal) -> Result<String> {
        self.daily_at(j, now()?)
    }
    fn daily_at(&mut self, j: &Journal, at: DateTime) -> Result<String> {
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
        let text = if j.template.is_empty() {
            String::new()
        } else {
            let template = self.read(&j.template)?;
            let expanded = j.expand(&template.text, &path, at)?;
            template.encoded(&expanded)?
        };
        if let Some((dir, _)) = path.rsplit_once('/') {
            self.journal_folder(dir, true)?
        }
        self.create(&path, &text)?;
        Ok(path)
    }
    pub fn nearby_daily(&self, j: &Journal, current: &str, next: bool) -> Result<String> {
        if !j.daily {
            return Err("Ежедневные заметки выключены".into());
        }
        let base = prefix(&j.folder);
        let fmt = Daily::new(&j.format, j.daily_locale)?;
        let date = |p: &str| {
            let file = p.strip_prefix(&base)?.strip_suffix(".md")?;
            fmt.date(file)
        };
        let anchor = date(current).unwrap_or(now()?.date());
        let mut best = None;
        for path in self
            .paths
            .range(base.clone()..)
            .take_while(|p| p.starts_with(&base))
        {
            if let Some(day) = date(path)
                && if next { day > anchor } else { day < anchor }
                && best.is_none_or(|(old, _)| if next { day < old } else { day > old })
            {
                best = Some((day, path))
            }
        }
        best.map(|(_, p)| p.clone())
            .ok_or_else(|| "Нет соседней ежедневной заметки".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at() -> DateTime {
        jiff::civil::date(2026, 12, 15).at(2, 29, 0, 0)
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
    fn c08_daily_and_template_bytes() {
        let d = tempfile::tempdir().unwrap();
        let lab = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../DebugVault/CKObsLab");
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
