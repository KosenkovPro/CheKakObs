use super::*;
use std::io::{Read, Seek};
use std::ops::Range;

/// Never construct Local from an MCP path. Only the native picker and
/// Explorer drop supply absolute paths. Indexed is confined to this vault.
pub enum AttachmentSources {
    Local(Vec<PathBuf>),
    Indexed(Vec<String>),
}

pub struct PreparedAttachments {
    root: PathBuf,
    from: String,
    revision: String,
    items: Vec<Item>,
    range: Range<usize>,
    text: String,
}

struct Item {
    name: String,
    _input: fs::File,
    copy: Option<Stage>,
}

use crate::access::stage::{Purpose, Stage};

impl Stage {
    fn copy(root: &Path, mut source: &fs::File, size: u64) -> Result<Self> {
        let mut staged = Self::create(root, Purpose::Import)?;
        let mut hash = blake3::Hasher::new();
        let mut buffer = vec![0; 128 * 1024];
        while hash.count() < size {
            let n = source.read(&mut buffer).map_err(err)?;
            if n == 0 || hash.count() + n as u64 > size {
                return Err("Размер вложения изменился".into());
            }
            hash.update(&buffer[..n]);
            write_bytes(&mut staged.file, &buffer[..n])?;
        }
        sync_file(&staged.file)?;
        staged.file.rewind().map_err(err)?;
        let mut check = blake3::Hasher::new();
        check
            .update_reader((&staged.file).take(size + 1))
            .map_err(err)?;
        if hash.finalize() != check.finalize() || source.metadata().map_err(err)?.len() != size {
            return Err("Копия вложения отличается от оригинала".into());
        }
        Ok(staged)
    }
}

fn local_path(raw: &Path) -> Result<PathBuf> {
    use std::path::Component;
    let invalid = "Выберите обычный файл вне скрытых папок и ссылок";
    if !raw.is_absolute()
        || raw.components().any(|c| match c {
            Component::Normal(s) => s.to_str().is_none_or(|n| {
                n.starts_with('.')
                    || !crate::new_vault::windows_name(n)
                    || n.chars().any(char::is_control)
            }),
            Component::ParentDir | Component::CurDir => true,
            _ => false,
        })
    {
        return Err(invalid.into());
    }
    #[cfg(windows)]
    if !matches!(raw.components().next(), Some(Component::Prefix(p))
        if matches!(p.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
    {
        return Err(invalid.into());
    }
    if !raw.symlink_metadata().map_err(err)?.is_file() {
        return Err(invalid.into());
    }
    let path = raw.canonicalize().map_err(err)?;
    #[cfg(windows)]
    {
        let plain = |p: &Path| {
            p.to_string_lossy()
                .trim_start_matches(r"\\?\")
                .replace('/', "\\")
        };
        if !plain(raw).eq_ignore_ascii_case(&plain(&path)) {
            return Err(invalid.into());
        }
    }
    #[cfg(not(windows))]
    if path != raw {
        return Err(invalid.into());
    }
    Ok(path)
}

impl Vault {
    pub fn prepare_attachments(
        &self,
        from: &str,
        rev: &str,
        text: &str,
        range: Range<usize>,
        sources: AttachmentSources,
    ) -> Result<PreparedAttachments> {
        self.check_embed_target(from, rev, text, range.clone())?;
        let count = match &sources {
            AttachmentSources::Indexed(paths) => paths.len(),
            AttachmentSources::Local(paths) => paths.len(),
        };
        if !(1..=32).contains(&count) {
            return Err("Выберите от 1 до 32 вложений".into());
        }
        if count > 1
            && text.contains('|')
            && crate::markdown_rows(text)
                .iter()
                .any(|r| r.source.start <= range.end && range.start <= r.source.end)
        {
            return Err("В ячейку таблицы можно вставить одно вложение".into());
        }
        let paths = match sources {
            AttachmentSources::Indexed(paths) => paths
                .into_iter()
                .map(|name| {
                    if self.local_media(&name).is_none() {
                        return Err("Вложение отсутствует в индексе".to_owned());
                    }
                    self.entry_destination(&name)
                })
                .collect::<Result<Vec<_>>>()?,
            AttachmentSources::Local(paths) => paths
                .iter()
                .map(|p| local_path(p))
                .collect::<Result<Vec<_>>>()?,
        };
        let mut items = Vec::new();
        let mut budget = 1u64 << 30;
        let mut seen = std::collections::BTreeSet::new();
        for path in paths {
            if !seen.insert(path.clone()) {
                return Err("Вложение выбрано дважды".into());
            }
            let leaf = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("Недопустимое имя файла")?;
            if Self::media_extension(leaf).is_none()
                || leaf.contains(['#', '[', ']', '|'])
                || leaf
                    .chars()
                    .any(|c| matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
            {
                return Err(
                    "Выберите изображение, PDF, аудио или видео с допустимым именем".into(),
                );
            }
            let (name, input, copy) = if let Ok(rel) = path.strip_prefix(&self.root) {
                let name = rel.to_str().ok_or("Недопустимый путь")?.replace('\\', "/");
                if self.local_media(&name).is_none() {
                    return Err("Обновите список вложений хранилища".into());
                }
                (name, access::external_input(&path)?, None)
            } else {
                let input = access::pinned_copy(&path)?;
                let size = input.metadata().map_err(err)?.len();
                if size == 0 || size > budget {
                    return Err("Вложение пустое или общий размер превышает 1 ГиБ".into());
                }
                budget -= size;
                let copy = Stage::copy(&self.root, &input, size)?;
                (leaf.to_owned(), input, Some(copy))
            };
            items.push(Item {
                name,
                _input: input,
                copy,
            });
        }
        Ok(PreparedAttachments {
            root: self.root.clone(),
            from: from.into(),
            revision: rev.into(),
            items,
            range,
            text: text.into(),
        })
    }

    pub fn commit_attachments(
        &mut self,
        mut batch: PreparedAttachments,
        current_revision: &str,
        format: LinkFormat,
        rule: &str,
        insert: impl FnOnce(String) -> bool,
    ) -> Result<Vec<String>> {
        if self.root != batch.root {
            return Err("Хранилище изменилось".into());
        }
        #[cfg(windows)]
        let _root = access::pin_directory(&self.root, false)?;
        let _writer = Self::writer(&self.history_dir(&batch.from)?)?;
        let (rev, _note) = self.pinned_review_revision(&batch.from)?;
        if rev != current_revision
            || (rev != batch.revision && self.read(&batch.from)?.text != batch.text)
        {
            return Err("Заметка изменилась до вставки вложения".into());
        }
        let prefix = if batch.items.iter().any(|i| i.copy.is_some()) {
            self.attachment_prefix(rule, &batch.from)?
        } else {
            String::new()
        };
        let mut added = Vec::new();
        let mut occupied = std::collections::HashSet::new();
        if batch.items.iter().any(|i| i.copy.is_some()) {
            occupied.extend(
                self.assets
                    .iter()
                    .chain(&self.canvases)
                    .filter_map(|path| path.rsplit('/').next())
                    .map(crate::pair::path_key),
            );
        }
        let result = (|| {
            let mut names = Vec::new();
            for item in &batch.items {
                if item.copy.is_none() {
                    if self.local_media(&item.name).is_none() {
                        return Err("Вложение исчезло из индекса".into());
                    }
                    names.push(item.name.clone());
                    continue;
                }
                let (stem, ext) = item.name.rsplit_once('.').ok_or("Нет расширения")?;
                let mut free = None;
                for i in 0..1000 {
                    let leaf = if i == 0 {
                        item.name.clone()
                    } else {
                        format!("{stem} {i}.{ext}")
                    };
                    if !occupied.insert(crate::pair::path_key(&leaf))
                        || self.attachment_target("", &leaf).is_some()
                    {
                        continue;
                    }
                    let name = format!("{prefix}{leaf}");
                    let dest = self.entry_destination(&name)?;
                    match fs::symlink_metadata(&dest) {
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                            free = Some(name);
                            break;
                        }
                        Err(e) => return Err(err(e)),
                        Ok(_) => continue,
                    }
                }
                let name = free.ok_or("Нет свободного имени для вложения")?;
                if !self.assets.insert(name.clone()) {
                    return Err("Имя вложения занято".into());
                }
                added.push(name.clone());
                names.push(name);
            }
            let mut links = String::new();
            let mut spans = Vec::new();
            for name in &names {
                if !links.is_empty() {
                    links.push('\n');
                }
                links.push('!');
                let at = batch.range.start + links.len();
                links.push_str(&self.new_link(&batch.from, name, "", None, format)?);
                spans.push(at..batch.range.start + links.len());
            }
            batch.text.replace_range(batch.range, &links);
            let mut parsed = crate::defined_links::occurrences(&batch.text);
            if !spans
                .into_iter()
                .all(|span| parsed.any(|(r, ..)| r == span))
            {
                return Err("Проверьте место вставки и имена вложений".into());
            }
            #[cfg(windows)]
            let _parent = access::pin_directory(&self.root.join(&prefix), false)?;
            for (item, name) in batch.items.iter().zip(&names) {
                if let Some(copy) = &item.copy {
                    copy.publish(&self.entry_destination(name)?)?;
                }
            }
            if !insert(links) {
                return Err("Редактор отклонил вставку вложений".into());
            }
            Ok(names)
        })();
        if result.is_ok() {
            for item in &mut batch.items {
                if let Some(copy) = &mut item.copy {
                    copy.keep = true;
                }
            }
            for name in added {
                self.index_folders(&name);
            }
        } else {
            for name in added {
                self.assets.remove(&name);
            }
        }
        result
    }
}
