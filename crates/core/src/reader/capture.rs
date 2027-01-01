use super::{LIMIT, UNAVAILABLE, VaultReader};
use crate::{
    Journal, Result, encode,
    launch::{Capture, CapturePlan},
};
use std::{collections::BTreeMap, path::Path};

/// One reviewed change to a local Markdown file. The caller cannot alter the
/// proposed bytes after preview or reuse an append as a create.
pub struct NoteCapture {
    owner: VaultReader,
    plan: CapturePlan,
    token: String,
    updated: Option<String>,
    source: Option<TemplateSource>,
}

struct TemplateSource {
    stamp: jiff::Zoned,
    reader: VaultReader,
    path: String,
    revision: String,
    settings: Journal,
}

impl NoteCapture {
    pub fn prepare(
        root: &Path,
        operation: &str,
        path: &str,
        content: &str,
        heading: Option<&str>,
        spacing: Option<&str>,
    ) -> Result<Self> {
        Self::prepare_inner(root, operation, path, content, heading, spacing, false)
    }

    fn prepare_inner(
        root: &Path,
        operation: &str,
        path: &str,
        content: &str,
        heading: Option<&str>,
        spacing: Option<&str>,
        template_insert: bool,
    ) -> Result<Self> {
        let mut owner = VaultReader::open(root)?;
        if path.len() > 4096 || content.len() > LIMIT as usize || content.contains('\0') {
            return Err(UNAVAILABLE.into());
        }
        let content = content.replace("\r\n", "\n");
        if content.contains('\r') {
            return Err("Не поддерживаются одиночные CR".into());
        }
        if !template_insert
            && !matches!(operation, "create" | "overwrite")
            && content.lines().next().is_some_and(|s| s.trim() == "---")
        {
            return Err("Для вставки передайте текст без начального блока YAML".into());
        }
        let input = blake3::hash(content.as_bytes());
        let mut params = BTreeMap::from([("file", path.to_owned()), ("content", content)]);
        match operation {
            "create" => {
                owner.index.root = owner.root.clone();
                owner.index.validate_note_path(path)?;
            }
            "append" | "prepend" | "overwrite" => {
                owner.select(path)?;
                owner.file(path)?;
                params.insert(operation, "true".into());
            }
            _ => return Err("Неизвестный режим записи".into()),
        }
        if let Some(value) = heading {
            params.insert("heading", value.into());
        }
        if let Some(value) = spacing {
            params.insert("spacing", value.into());
        }
        let request = Capture::parse("new", &mut params, &mut None)?;
        let plan = if template_insert {
            owner.index.prepare_template_capture(&request)?
        } else {
            owner
                .index
                .prepare_capture(&request, &Journal::default(), "/", None)?
        };
        if plan.path != path
            || plan.operation != operation
            || (!template_insert && plan.header_change().is_some())
        {
            return Err("Вставка должна сохранять исходный YAML и путь".into());
        }
        let mut hash = owner.index.revision_hasher(path);
        hash.update(b"ckobs-capture-v1\0");
        hash.update(input.as_bytes());
        if let Some((old, new)) = plan.header_change() {
            hash.update(b"template-header-v1\0");
            for header in [old, new] {
                hash.update(&(header.len() as u64).to_le_bytes());
                hash.update(header.as_bytes());
            }
        }
        if !plan.folders.is_empty() {
            hash.update(&serde_json::to_vec(&plan.folders).map_err(crate::err)?);
        }
        for part in [
            operation,
            plan.revision.as_deref().unwrap_or(""),
            plan.spacing,
            heading.unwrap_or(""),
            &plan.offset.to_string(),
            &plan.insert,
        ] {
            hash.update(&(part.len() as u64).to_le_bytes());
            hash.update(part.as_bytes());
        }
        let token = hash.finalize().to_hex().to_string();
        let updated = if let Some(rev) = &plan.revision {
            let mut note = owner.index.read(path)?;
            if &note.rev != rev {
                return Err("Заметка изменилась. Повторите предпросмотр".into());
            }
            let edit = plan.edit(&note.text)?;
            note.text.replace_range(edit.range, &edit.text);
            if encode(&note.text, note.bom, note.crlf)?.len() > LIMIT as usize {
                return Err("Результат превышает 8 МиБ".into());
            }
            Some(note.text)
        } else {
            None
        };
        owner.check()?;
        Ok(Self {
            owner,
            plan,
            token,
            updated,
            source: None,
        })
    }

    pub fn prepare_template(
        root: &Path,
        source: &str,
        target: &str,
        prepend: bool,
        heading: Option<&str>,
        spacing: Option<&str>,
        confirm: Option<&str>,
    ) -> Result<Self> {
        let operation = if prepend { "prepend" } else { "append" };
        Self::template_change(root, source, target, operation, heading, spacing, confirm)
    }

    pub fn prepare_template_overwrite(
        root: &Path,
        source: &str,
        target: &str,
        confirm: Option<&str>,
    ) -> Result<Self> {
        Self::template_change(root, source, target, "overwrite", None, None, confirm)
    }

    fn template_change(
        root: &Path,
        source: &str,
        target: &str,
        operation: &str,
        heading: Option<&str>,
        spacing: Option<&str>,
        confirm: Option<&str>,
    ) -> Result<Self> {
        let stamp =
            super::journal::preview_time(confirm, "Повторите предпросмотр вставки шаблона")?;
        let mut reader = VaultReader::open(root)?;
        reader.select(source)?;
        let settings = reader.index.workspace()?.journal;
        if !settings.templates
            || settings.library.is_empty()
            || !source.starts_with(&crate::templates::prefix(&settings.library))
            || source == target
        {
            return Err("Выберите отдельный файл из включённой папки шаблонов".into());
        }
        let (body, revision) = reader.read(source)?;
        reader.index.validate_note_path(target)?;
        let expanded = super::journal::expand(
            &settings,
            &body,
            target,
            crate::templates::DisplayTime::Exact(&stamp),
        )?;
        let mut change = Self::prepare_inner(
            root,
            operation,
            target,
            &expanded,
            heading,
            spacing,
            operation != "overwrite",
        )?;
        if !reader.matches_vault(&change.owner.index) {
            return Err(UNAVAILABLE.into());
        }
        let mut hash = reader.index.revision_hasher(source);
        hash.update(b"ckobs-template-insert-v1\0");
        hash.update(
            &serde_json::to_vec(&(stamp.to_string(), &settings, &revision, &change.token))
                .map_err(crate::err)?,
        );
        change.token = format!("{}_{}", stamp.timestamp(), hash.finalize().to_hex());
        change.source = Some(TemplateSource {
            stamp,
            reader,
            path: source.to_owned(),
            revision,
            settings,
        });
        Ok(change)
    }

    pub fn plan(&self) -> &CapturePlan {
        &self.plan
    }
    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn commit(mut self, token: &str) -> Result<()> {
        if token != self.token {
            return Err("Изменились параметры или файл. Повторите предпросмотр".into());
        }
        self.owner.check()?;
        let source = if let Some(src) = &self.source {
            crate::templates::ensure_review_time(&src.stamp)?;
            let _input = src.reader.file(&src.path)?;
            if src.reader.index.workspace()?.journal != src.settings {
                return Err("Настройки изменились. Повторите предпросмотр".into());
            }
            Some(
                src.reader
                    .index
                    .pin_template_limited(&src.path, &src.revision, LIMIT)?,
            )
        } else {
            None
        };
        let path = &self.plan.path;
        if let Some(rev) = &self.plan.revision {
            self.owner.file(path)?;
            let text = self.updated.as_deref().ok_or(UNAVAILABLE)?;
            self.owner.index.write_document_guarded(
                path,
                rev,
                None,
                crate::DocumentKind::Note,
                |old| encode(text, old.starts_with('\u{feff}'), old.contains("\r\n")),
                |_| {
                    if let Some(src) = &self.source {
                        crate::templates::ensure_review_time(&src.stamp)?;
                        src.reader.check()?;
                        if src.reader.index.workspace()?.journal != src.settings {
                            return Err("Настройки изменились. Повторите предпросмотр".into());
                        }
                    }
                    crate::RecoveryPin::verify_optional(source.as_ref())
                },
            )?;
            Ok(())
        } else if source.is_some() {
            Err("Для вставки шаблона требуется существующая заметка".into())
        } else {
            self.owner.index.save_capture(&self.plan)
        }
    }
}

impl VaultReader {
    /// Resolve a one-based Markdown task line against the exact saved revision.
    /// No replacement character means toggle a standard checkbox.
    pub fn task_proposal(
        &self,
        path: &str,
        line: usize,
        status: Option<char>,
    ) -> Result<(crate::proposal::Proposal, String)> {
        let (text, revision) = self.read(path)?;
        let filtered = crate::references::mask_code(&text);
        let (row, source, column, mark) = crate::reading::task_rows(&text, &filtered)
            .find(|(row, _, _, _)| row + 1 == line)
            .ok_or("На этой строке нет доступной задачи")?;
        let next = match (status, mark) {
            (Some(c), _) if !c.is_control() && !matches!(c, '[' | ']') => c,
            (None, ' ') => 'x',
            (None, 'x' | 'X') => ' ',
            _ => return Err("Укажите явный статус задачи".into()),
        };
        if next == mark {
            return Err("У задачи уже такой статус".into());
        }
        let at = text
            .split_inclusive('\n')
            .take(row)
            .map(str::len)
            .sum::<usize>()
            + column;
        let edit = crate::proposal::Proposal {
            format: crate::proposal::Proposal::FORMAT.into(),
            path: path.into(),
            revision,
            offset: text[..at].chars().count(),
            before: mark.to_string(),
            after: next.to_string(),
        };
        edit.range(path, &edit.revision, &text)?;
        Ok((edit, source.into()))
    }
}
