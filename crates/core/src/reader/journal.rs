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
    pub fn template_content(&mut self, path: &str, target: Option<&str>) -> Result<String> {
        let (_, j) = self.journal_index()?;
        if !j.templates || j.library.is_empty() || !path.starts_with(&templates::prefix(&j.library))
        {
            return Err("Выберите Markdown из включённой папки шаблонов".into());
        }
        self.select(path)?;
        let (text, _) = self.read(path)?;
        let Some(target) = target else {
            return Ok(text);
        };
        self.index.validate_note_path(target)?;
        if path == target {
            return Err("Укажите другой путь назначения".into());
        }
        expand(&j, &text, target, templates::now()?)
    }
}

pub(super) fn preview_time(confirm: Option<&str>, now: DateTime, bad: &str) -> Result<DateTime> {
    let Some(token) = confirm else { return Ok(now) };
    let previous = token
        .split_once('_')
        .ok_or(bad)?
        .0
        .parse::<DateTime>()
        .map_err(|_| bad)?;
    if previous.date() != now.date() {
        return Err(bad.into());
    }
    Ok(previous)
}

pub(super) fn expand(j: &Journal, text: &str, path: &str, at: DateTime) -> Result<String> {
    if text.len() > 1_048_576 || text.matches("{{").count() > 1024 || path.len() > 4096 {
        return Err("Шаблон превышает 1 МиБ или 1024 подстановки".into());
    }
    let body = j.expand(text, path, at)?;
    if body.len() > LIMIT as usize {
        return Err("Результат превышает 8 МиБ".into());
    }
    Ok(body)
}

/// A preview pins the clock for {{time}} but cannot carry a plan across midnight.
pub struct JournalCreation {
    owner: VaultReader,
    settings: Journal,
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

impl JournalCreation {
    pub fn prepare(
        reader: &VaultReader,
        date: Option<&str>,
        confirm: Option<&str>,
    ) -> Result<Self> {
        Self::prepare_inner(reader, date, confirm, false)
    }

    pub fn prepare_unique(reader: &VaultReader, confirm: Option<&str>) -> Result<Self> {
        Self::prepare_inner(reader, None, confirm, true)
    }

    fn prepare_inner(
        reader: &VaultReader,
        date: Option<&str>,
        confirm: Option<&str>,
        unique: bool,
    ) -> Result<Self> {
        let now = templates::now()?;
        let bad = if unique {
            "Повторите предпросмотр уникальной заметки"
        } else {
            "Повторите предпросмотр ежедневной заметки"
        };
        let stamp = preview_time(confirm, now, bad)?;
        let at = day(date, stamp)?;
        let (index, settings, path) = if unique {
            let (index, settings) = reader.journal_index()?;
            if !settings.unique {
                return Err("Уникальная заметка выключена".into());
            }
            index.journal_folder(&settings.unique_folder, false)?;
            let path = settings.choose_unique(at, |path| {
                index.validate_note_path(path)?;
                free_target(&reader.root, path)
            })?;
            (index, settings, path)
        } else {
            let target = reader.daily_target(at)?;
            if !free_target(&reader.root, &target.2)? {
                return Err(
                    "Ежедневная заметка уже существует. Используйте daily:read или daily:append"
                        .into(),
                );
            }
            target
        };
        if path.len() > 4096 {
            return Err(UNAVAILABLE.into());
        }
        let template_path = if unique {
            settings.unique_template.clone()
        } else {
            settings.template.clone()
        };
        let mut owner = reader.for_plan()?;
        owner.index = index;
        let mut template_revision = None;
        let data = if template_path.is_empty() {
            String::new()
        } else {
            owner.select(&template_path)?;
            let raw = owner.read_raw(&template_path)?;
            let rev = owner.index.revision(&template_path, raw.as_bytes());
            let template = Vault::decode_note(&template_path, &raw, rev)?;
            let content = template.encoded(&expand(&settings, &template.text, &path, at)?)?;
            template_revision = Some(template.rev);
            content
        };
        if data.len() > LIMIT as usize {
            return Err("Результат превышает 8 МиБ".into());
        }
        let mut hash = owner.index.revision_hasher(&path);
        if unique {
            hash.update(b"ckobs-unique-v1\0");
        } else {
            hash.update(b"ckobs-daily-v1\0");
        }
        hash.update(
            &serde_json::to_vec(&(date, stamp.to_string(), &settings, &template_revision))
                .map_err(err)?,
        );
        hash.update(data.as_bytes());
        let token = format!("{stamp}_{}", hash.finalize().to_hex());
        Ok(Self {
            owner,
            settings,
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
        self.owner.check()?;
        if self.owner.index.workspace()?.journal != self.settings {
            return Err("Настройки изменились".into());
        }
        let _template = if let Some(rev) = self.template_revision {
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
        self.owner.index.create(&self.path, &self.data)
    }
}
