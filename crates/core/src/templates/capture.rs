use super::*;

impl Vault {
    // Preview may precede the creation of year/month subfolders. Check each
    // existing ancestor before looking at anything below it.
    fn journal_exists(&self, path: &str) -> Result<bool> {
        self.validate_note_path(path)?;
        if self.paths.contains(path) || self.missing.contains(path) {
            return Ok(true);
        }
        let mut dir = self.root.clone();
        let mut parts = path.split('/');
        parts.next_back();
        for part in parts {
            dir.push(part);
            match dir.symlink_metadata() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
                Err(e) => return Err(err(e)),
                Ok(m) if m.is_dir() && dir.canonicalize().map_err(err)? == dir => (),
                _ => return Err("Папка журнала недоступна".into()),
            }
        }
        self.destination(path)?.try_exists().map_err(err)
    }

    pub(crate) fn journal_capture(
        &self,
        j: &Journal,
        unique: bool,
        ms: i64,
        property_date: Option<Date>,
    ) -> Result<(String, Option<Note>)> {
        let zone = TimeZone::try_system().map_err(err)?;
        let instant = Timestamp::from_millisecond(ms)
            .map_err(err)?
            .to_zoned(zone.clone());
        let at = instant.datetime();
        if at.date() != zone.to_datetime(Timestamp::now()).date() {
            return Err("Дата изменилась. Откройте ссылку повторно".into());
        }
        let at = match property_date {
            Some(day) if !unique => DateTime::from_parts(day, at.time()),
            Some(_) => return Err("Invalid unique note date".into()),
            None => at,
        };
        let (path, template) = if unique {
            if !j.unique {
                return Err("Уникальная заметка выключена".into());
            }
            self.journal_folder(&j.unique_folder, false)?;
            let (fmt, step) = j.unique_pattern()?;
            let mut seen = BTreeSet::new();
            let mut free = None;
            for offset in 0..10000 {
                let stamp = at
                    .checked_add(jiff::SignedDuration::from_millis(offset * step))
                    .map_err(err)?;
                let path = format!("{}{}.md", prefix(&j.unique_folder), fmt.format(stamp));
                if !seen.insert(path.clone()) {
                    break;
                }
                if !self.journal_exists(&path)? && self.note_reservation_free(&path)? {
                    free = Some(path);
                    break;
                }
            }
            (
                free.ok_or("Нет свободной отметки времени")?,
                &j.unique_template,
            )
        } else {
            if !j.daily {
                return Err("Ежедневные заметки выключены".into());
            }
            self.journal_folder(&j.folder, false)?;
            let path = j.checked_daily_path(at)?;
            if self.journal_exists(&path)? {
                if !self.contains_note(&path) {
                    return Err("Обновите индекс ежедневных заметок".into());
                }
                return Ok((path, None));
            }
            (path, &j.template)
        };
        let expanded = if template.is_empty() {
            None
        } else {
            let mut note = self.read(template)?;
            let stamp = if at == instant.datetime() {
                DisplayTime::Exact(&instant)
            } else {
                DisplayTime::Local(at)
            };
            note.text = j.expand(&note.text, &path, stamp)?;
            Some(note)
        };
        Ok((path, expanded))
    }
}
