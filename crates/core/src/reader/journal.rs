use super::*;
use jiff::civil::{Date, DateTime};

fn day(date: Option<&str>, now: DateTime) -> Result<DateTime> {
    let Some(date) = date else { return Ok(now) };
    let parsed = date.parse::<Date>().map_err(|_| "Нужна дата ГГГГ-ММ-ДД")?;
    if parsed.to_string() != date || date.len() != 10 {
        return Err("Нужна дата ГГГГ-ММ-ДД".into());
    }
    Ok(parsed.to_datetime(now.time()))
}

impl VaultReader {
    fn journal_index(&self) -> Result<(Vault, Journal)> {
        self.check()?;
        let v = Vault {
            root: self.root.clone(),
            ..Vault::default()
        };
        let settings = v.workspace()?.journal;
        Ok((v, settings))
    }

    fn daily_target(&self, at: DateTime) -> Result<(Vault, Journal, String)> {
        let (v, j) = self.journal_index()?;
        if !j.daily {
            return Err("Ежедневные заметки выключены".into());
        }
        let path = j.checked_daily_path(at)?;
        v.validate_note_path(&path)?;
        v.journal_folder(&j.folder, false)?;
        Ok((v, j, path))
    }
    pub fn daily_path(&self, date: Option<&str>) -> Result<String> {
        Ok(self.daily_target(day(date, templates::now()?)?)?.2)
    }
    /// Only a missing path can switch a reviewed overwrite to creation.
    pub fn existing_note_target(&mut self, path: &str) -> Result<bool> {
        self.check()?;
        if !safe_name(path) {
            return Err(UNAVAILABLE.into());
        }
        self.index.root = self.root.clone();
        self.index.validate_note_path(path)?;
        if free_target(&self.root, path)? {
            return Ok(false);
        }
        self.select(path)?;
        self.file(path)?;
        Ok(true)
    }

    pub fn existing_daily(&mut self, date: Option<&str>) -> Result<Option<String>> {
        let path = self.daily_path(date)?;
        if free_target(&self.root, &path)? {
            return Ok(None);
        }
        self.select(&path)?;
        self.file(&path)?;
        Ok(Some(path))
    }

    pub fn random_path(&mut self, folder: &str) -> Result<String> {
        self.pick_random(folder, |reader, path| {
            reader.file(path).map(|_| path.to_owned())
        })
    }

    pub fn random_read(&mut self, folder: &str) -> Result<(String, String)> {
        self.pick_random(folder, |reader, path| {
            reader.read(path).map(|(text, _)| (path.to_owned(), text))
        })
    }

    fn pick_random<T>(
        &mut self,
        folder: &str,
        sample: impl Fn(&Self, &str) -> Result<T>,
    ) -> Result<T> {
        let (vault, journal) = self.journal_index()?;
        let allowed = journal.random_filter()?;
        let prefix = templates::prefix(folder);
        if !prefix.is_empty() {
            vault.validate_entry_path(prefix.trim_end_matches('/'))?;
        }
        self.refresh(|| false)?;
        // Draw without replacement. Only verify the sampled files, since a
        // full reader check opens both the document and its vault root.
        let mut candidates: Vec<_> = self
            .index
            .paths
            .iter()
            .filter(|p| p.starts_with(&prefix) && allowed(p))
            .collect();
        while !candidates.is_empty() {
            let path = candidates.swap_remove(fastrand::usize(..candidates.len()));
            if let Ok(value) = sample(self, path) {
                return Ok(value);
            }
            self.check()?;
        }
        Err("Нет доступных заметок для случайного выбора".into())
    }

    pub fn template_paths(&mut self) -> Result<Vec<String>> {
        let (_, j) = self.journal_index()?;
        self.refresh(|| false)?;
        self.index.templates(&j)
    }
    /// Only resolve inside the enabled library. Ambiguous names need an exact path.
    pub fn resolve_template(&mut self, name: &str) -> Result<String> {
        use unicode_normalization::UnicodeNormalization;
        if !safe_name(name) {
            return Err("Недопустимое имя шаблона".into());
        }
        let normalize = |s: &str| s.nfc().collect::<String>().to_lowercase();
        let mut key = normalize(name);
        if !key.ends_with(".md") {
            key.push_str(".md");
        }
        let mut matches = self.template_paths()?.into_iter().filter(|path| {
            let candidate = if name.contains('/') {
                path.as_str()
            } else {
                path.rsplit('/').next().unwrap_or(path)
            };
            normalize(candidate) == key
        });
        let path = matches.next().ok_or("Шаблон не найден в выбранной папке")?;
        if matches.next().is_some() {
            return Err(
                "Несколько шаблонов с этим именем. Укажите полный путь от корня хранилища".into(),
            );
        }
        Ok(path)
    }

    pub fn template_resolved(&mut self, path: &str, title: &str) -> Result<String> {
        if title.len() > 4096 || title.chars().any(char::is_control) {
            return Err("Недопустимый заголовок шаблона".into());
        }
        let (j, text) = self.read_template(path)?;
        expand_title(
            &j,
            &text,
            title,
            templates::DisplayTime::Exact(&templates::clock()?),
        )
    }

    fn read_template(&mut self, path: &str) -> Result<(Journal, String)> {
        let (_, j) = self.journal_index()?;
        if !j.templates || j.library.is_empty() || !path.starts_with(&templates::prefix(&j.library))
        {
            return Err("Выберите Markdown из включённой папки шаблонов".into());
        }
        self.select(path)?;
        let (text, _) = self.read(path)?;
        Ok((j, text))
    }

    pub fn template_content(&mut self, path: &str, target: Option<&str>) -> Result<String> {
        let (j, text) = self.read_template(path)?;
        let Some(target) = target else {
            return Ok(text);
        };
        self.index.validate_note_path(target)?;
        if path == target {
            return Err("Укажите другой путь назначения".into());
        }
        expand(
            &j,
            &text,
            target,
            templates::DisplayTime::Exact(&templates::clock()?),
        )
    }
}

// A UTC timestamp has no zone-name separators and survives the repeated
// local hour. The token digest additionally covers the local zone and offset.
pub(super) fn preview_time(confirm: Option<&str>, bad: &str) -> Result<jiff::Zoned> {
    let now = templates::clock()?;
    let Some(token) = confirm else { return Ok(now) };
    let previous = token
        .split_once('_')
        .ok_or(bad)?
        .0
        .parse::<jiff::Timestamp>()
        .map_err(|_| bad)?
        .to_zoned(now.time_zone().clone());
    if previous.date() != now.date() {
        return Err(bad.into());
    }
    Ok(previous)
}

pub(super) fn expand(
    j: &Journal,
    text: &str,
    path: &str,
    at: templates::DisplayTime<'_>,
) -> Result<String> {
    if path.len() > 4096 {
        return Err(UNAVAILABLE.into());
    }
    expand_title(j, text, templates::title(path), at)
}

fn expand_title(
    j: &Journal,
    text: &str,
    title: &str,
    at: templates::DisplayTime<'_>,
) -> Result<String> {
    if text.len() > 1_048_576 || text.matches("{{").count() > 1024 {
        return Err("Шаблон превышает 1 МиБ или 1024 подстановки".into());
    }
    let body = j.expand_title(text, title, at)?;
    if body.len() > LIMIT as usize {
        return Err("Результат превышает 8 МиБ".into());
    }
    Ok(body)
}

/// A preview pins the clock for {{time}} but cannot carry a plan across midnight.
pub struct JournalCreation {
    owner: VaultReader,
    settings: Journal,
    stamp: jiff::Zoned,
    template_revision: Option<String>,
    template_path: String,
    path: String,
    data: String,
    token: String,
}

pub type DailyCreation = JournalCreation;

fn free_target(root: &Path, path: &str) -> Result<bool> {
    let mut dest = root.to_path_buf();
    let mut parts = path.split('/');
    let leaf = parts.next_back().ok_or(UNAVAILABLE)?;
    for part in parts {
        dest.push(part);
        if !crate::access::plain_directory(&dest)? {
            return Ok(true);
        }
    }
    match dest.join(leaf).symlink_metadata() {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(err(e)),
    }
}

enum Creation<'a> {
    Daily,
    Unique { name: &'a str, content: &'a str },
    Template { path: &'a str, source: &'a str },
}

impl JournalCreation {
    pub fn prepare(
        reader: &VaultReader,
        date: Option<&str>,
        confirm: Option<&str>,
    ) -> Result<Self> {
        Self::prepare_inner(reader, date, confirm, Creation::Daily)
    }

    /// One no-clobber publication for both the daily template and the initial edit.
    pub fn prepare_daily_edit(
        reader: &VaultReader,
        date: Option<&str>,
        prepend: bool,
        content: &str,
        heading: Option<&str>,
        spacing: &str,
        confirm: Option<&str>,
    ) -> Result<Self> {
        use crate::launch::{Capture, CapturePlan};
        if content.len() > LIMIT as usize {
            return Err(UNAVAILABLE.into());
        }
        let mut plan = Self::prepare(reader, date, confirm)?;
        let operation = if prepend { "prepend" } else { "append" };
        let mut params = std::collections::BTreeMap::from([
            ("file", plan.path.clone()),
            (operation, "true".into()),
            ("spacing", spacing.to_owned()),
            ("content", crate::encode(content, false, false)?),
        ]);
        if let Some(title) = heading {
            params.insert("heading", title.to_owned());
        }
        let request = Capture::parse("new", &mut params, &mut None)?;
        let note = Vault::decode_note(&plan.path, &plan.data, String::new())?;
        let mut text = note.text.clone();
        CapturePlan::apply_daily_content(&request, &plan.path, &mut text)?;
        plan.data = note.encoded(&text)?;
        if plan.data.len() > LIMIT as usize {
            return Err("Результат превышает 8 МиБ".into());
        }
        let mut hash = plan.owner.index.revision_hasher(&plan.path);
        hash.update(b"ckobs-daily-edit-v1\0");
        hash.update(
            &serde_json::to_vec(&(&plan.token, operation, heading, spacing, content))
                .map_err(err)?,
        );
        hash.update(plan.data.as_bytes());
        plan.token = format!("{}_{}", plan.stamp.timestamp(), hash.finalize().to_hex());
        Ok(plan)
    }

    pub fn prepare_unique(reader: &VaultReader, confirm: Option<&str>) -> Result<Self> {
        Self::prepare_unique_with(reader, "", "", confirm)
    }

    pub fn prepare_unique_with(
        reader: &VaultReader,
        name: &str,
        content: &str,
        confirm: Option<&str>,
    ) -> Result<Self> {
        if content.len() > LIMIT as usize {
            return Err("Принимается до 8 МиБ текста UTF-8".into());
        }
        Self::prepare_inner(reader, None, confirm, Creation::Unique { name, content })
    }

    pub fn prepare_template(
        reader: &VaultReader,
        path: &str,
        source: &str,
        confirm: Option<&str>,
    ) -> Result<Self> {
        Self::prepare_inner(reader, None, confirm, Creation::Template { path, source })
    }

    fn prepare_inner(
        reader: &VaultReader,
        date: Option<&str>,
        confirm: Option<&str>,
        kind: Creation<'_>,
    ) -> Result<Self> {
        let bad = match kind {
            Creation::Daily => "Повторите предпросмотр ежедневной заметки",
            Creation::Unique { .. } => "Повторите предпросмотр уникальной заметки",
            Creation::Template { .. } => "Повторите предпросмотр создания по шаблону",
        };
        let stamp = preview_time(confirm, bad)?;
        let at = day(date, stamp.datetime())?;
        let display = if at == stamp.datetime() {
            templates::DisplayTime::Exact(&stamp)
        } else {
            templates::DisplayTime::Local(at)
        };
        let (index, settings, path) = match kind {
            Creation::Template { path, source } => {
                let (index, settings) = reader.journal_index()?;
                if !settings.templates
                    || settings.library.is_empty()
                    || !source.starts_with(&templates::prefix(&settings.library))
                    || !safe_name(path)
                    || !safe_name(source)
                    || path == source
                {
                    return Err("Выберите отдельный файл из включённой папки шаблонов".into());
                }
                index.validate_note_path(path)?;
                index.validate_note_path(source)?;
                if !free_target(&reader.root, path)? || !index.note_reservation_free(path)? {
                    return Err("Путь занят файлом или черновиком".into());
                }
                (index, settings, path.to_owned())
            }
            Creation::Unique { name, .. } => {
                let (index, settings) = reader.journal_index()?;
                if !settings.unique {
                    return Err("Уникальная заметка выключена".into());
                }
                index.journal_folder(&settings.unique_folder, false)?;
                let path = settings.choose_named_unique(at, name, |path| {
                    index.validate_note_path(path)?;
                    Ok(free_target(&reader.root, path)? && index.note_reservation_free(path)?)
                })?;
                (index, settings, path)
            }
            Creation::Daily => {
                let target = reader.daily_target(at)?;
                if !free_target(&reader.root, &target.2)? {
                    return Err(
                    "Ежедневная заметка уже существует. Используйте daily:read или daily:append"
                        .into(),
                );
                }
                target
            }
        };
        if path.len() > 4096 {
            return Err(UNAVAILABLE.into());
        }
        let (template_path, content) = match kind {
            Creation::Template { source, .. } => (source.to_owned(), ""),
            Creation::Unique { content, .. } => (settings.unique_template.clone(), content),
            Creation::Daily => (settings.template.clone(), ""),
        };
        let mut owner = reader.for_plan()?;
        owner.index = index;
        let mut template_revision = None;
        let data = if template_path.is_empty() {
            crate::encode(content, false, false)?
        } else {
            owner.select(&template_path)?;
            let raw = owner.read_raw(&template_path)?;
            let rev = owner.index.revision(&template_path, raw.as_bytes());
            let template = Vault::decode_note(&template_path, &raw, rev)?;
            let mut expanded = expand(&settings, &template.text, &path, display)?;
            if !content.is_empty() {
                if !expanded.is_empty()
                    && !expanded.ends_with('\n')
                    && !content.starts_with(['\n', '\r'])
                {
                    expanded.push('\n');
                }
                expanded.push_str(content);
            }
            let data = template.encoded(&expanded)?;
            template_revision = Some(template.rev);
            data
        };
        if data.len() > LIMIT as usize {
            return Err("Результат превышает 8 МиБ".into());
        }
        let mut hash = owner.index.revision_hasher(&path);
        if matches!(kind, Creation::Template { .. }) {
            hash.update(b"ckobs-template-create-v1\0");
            hash.update(&serde_json::to_vec(&template_path).map_err(err)?);
        } else if matches!(kind, Creation::Unique { .. }) {
            hash.update(b"ckobs-unique-v1\0");
        } else {
            hash.update(b"ckobs-daily-v1\0");
        }
        hash.update(
            &serde_json::to_vec(&(date, stamp.to_string(), &settings, &template_revision))
                .map_err(err)?,
        );
        hash.update(data.as_bytes());
        let token = format!("{}_{}", stamp.timestamp(), hash.finalize().to_hex());
        Ok(Self {
            owner,
            settings,
            stamp,
            template_revision,
            template_path,
            path,
            data,
            token,
        })
    }
    pub fn preview(&self) -> (&str, &str, &str, &str) {
        (&self.path, &self.template_path, &self.data, &self.token)
    }
    pub fn commit(mut self, confirm: &str) -> Result<()> {
        if self.token != confirm {
            return Err("Изменились параметры или шаблон. Повторите предпросмотр".into());
        }
        templates::ensure_review_time(&self.stamp)?;
        self.owner.check()?;
        if self.owner.index.workspace()?.journal != self.settings {
            return Err("Настройки изменились".into());
        }
        let template = if let Some(rev) = self.template_revision {
            let _input = self.owner.file(&self.template_path)?;
            Some(
                self.owner
                    .index
                    .pin_template_limited(&self.template_path, &rev, LIMIT)?,
            )
        } else {
            None
        };
        if let Some((dir, _)) = self.path.rsplit_once('/') {
            self.owner.index.journal_folder(dir, true)?;
        }
        self.owner
            .index
            .create_recovery_checked(&self.path, &self.data, |v| {
                templates::ensure_review_time(&self.stamp)?;
                if v.workspace()?.journal != self.settings {
                    return Err("Настройки изменились".into());
                }
                crate::RecoveryPin::verify_optional(template.as_ref())
            })
    }
}
