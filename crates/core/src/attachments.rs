//! Destination policy for attachments, pasted pictures and microphone recordings.
use super::*;
mod import;
pub use import::{AttachmentSources, PreparedAttachments};

impl Vault {
    pub fn check_attachment_folder(&self, rule: &str) -> Result<()> {
        if matches!(rule, "/" | "./") {
            return Ok(());
        }
        let folder = rule.strip_prefix("./").unwrap_or(rule);
        if rule.len() > 4096 || folder.contains(['#', '[', ']']) {
            return Err("Недопустимый путь папки вложений".into());
        }
        self.validate_note_path(&format!("{folder}/check.md"))?;
        if !rule.starts_with("./") {
            if !self.folders.contains(&format!("{folder}/")) {
                return Err("Выберите существующую папку хранилища".into());
            }
            self.entry_destination(&format!("{folder}/check.md"))?;
        }
        Ok(())
    }

    fn attachment_prefix(&mut self, rule: &str, from: &str) -> Result<String> {
        self.check_attachment_folder(rule)?;
        if rule == "/" {
            return Ok(String::new());
        }
        let Some(subfolder) = rule.strip_prefix("./") else {
            return Ok(format!("{rule}/"));
        };
        let mut prefix = from
            .rsplit_once('/')
            .map_or(String::new(), |(dir, _)| format!("{dir}/"));
        if prefix.contains(['#', '[', ']']) {
            return Err("Путь к папке заметки не поддерживается в ссылках".into());
        }
        if !prefix.is_empty() {
            self.entry_destination(&format!("{prefix}check.md"))?;
        }
        // Create missing components only on publication. Never follow a
        // directory link or implicitly recreate a missing fixed destination.
        for part in subfolder.split('/').filter(|p| !p.is_empty()) {
            let folder = format!("{prefix}{part}");
            let path = self.entry_destination(&folder)?;
            match fs::symlink_metadata(&path) {
                Ok(m) if m.file_type().is_dir() => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    self.create_folder(&folder)?
                }
                _ => return Err("Вместо папки вложений найден файл или ссылка".into()),
            }
            prefix = format!("{folder}/");
            self.entry_destination(&format!("{prefix}check.md"))?;
        }
        Ok(prefix)
    }

    pub(super) fn publish_attachment(
        &mut self,
        mut tmp: tempfile::NamedTempFile,
        stem: &str,
        ext: &str,
        rule: &str,
        source: Option<(&str, LinkFormat)>,
    ) -> Result<(String, String)> {
        let prefix = self.attachment_prefix(rule, source.map_or("", |(path, _)| path))?;
        for i in 0..1000 {
            let suffix = if i == 0 {
                String::new()
            } else {
                format!(" {i}")
            };
            let leaf = format!("{stem}{suffix}.{ext}");
            // Keep existing short links unambiguous, even across folders.
            if self.attachment_target("", &leaf).is_some() {
                continue;
            }
            let name = format!("{prefix}{leaf}");
            let dest = self.entry_destination(&name)?;
            self.assets.insert(name.clone());
            let link = if let Some((from, format)) = source {
                match self.new_link(from, &name, "", None, format) {
                    Ok(link) => link,
                    Err(error) => {
                        self.assets.remove(&name);
                        return Err(error);
                    }
                }
            } else {
                String::new()
            };
            match tmp.persist_noclobber(dest) {
                Ok(_) => {
                    self.index_folders(&name);
                    return Ok((name, link));
                }
                Err(e) => {
                    self.assets.remove(&name);
                    if e.error.kind() != std::io::ErrorKind::AlreadyExists {
                        return Err(err(e));
                    }
                    tmp = e.file;
                }
            }
        }
        Err("Нет свободного имени для вложения".into())
    }
}
