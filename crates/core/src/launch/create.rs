use super::{Pane, Vault, pane_type};
use crate::{FormatEdit, Result};
use std::collections::BTreeMap;

pub struct Capture {
    action: &'static str,
    timestamp: Option<i64>,
    property_date: Option<jiff::civil::Date>,
    pub(super) target: String,
    pub(super) absolute: bool,
    by_name: bool,
    content: String,
    clipboard: bool,
    pub success: Option<super::Callback>,
    append: bool,
    prepend: bool,
    overwrite: bool,
    spacing: &'static str,
    heading: Option<String>,
    silent: bool,
    pane: Pane,
}

fn flag(value: Option<String>) -> Result<bool> {
    match value.as_deref() {
        None | Some("false" | "0") => Ok(false),
        Some("" | "true" | "1") => Ok(true),
        _ => Err("Неизвестное значение параметра URI".into()),
    }
}

impl Capture {
    pub fn pane(&self) -> Pane {
        self.pane
    }

    // Internal calendar and property navigation only. URI timestamps still have to be current.
    pub fn property_daily(date: &str) -> Result<Self> {
        let day = date.parse::<jiff::civil::Date>().map_err(crate::err)?;
        if day.to_string() != date {
            return Err("Invalid daily note date".into());
        }
        let mut req = Self::parse("daily", &mut BTreeMap::new(), &mut None)?;
        req.property_date = Some(day);
        Ok(req)
    }
    pub fn property_date(&self) -> Option<String> {
        self.property_date.map(|date| date.to_string())
    }

    pub fn needs_clipboard(&self) -> bool {
        self.clipboard
    }
    pub fn action_name(&self) -> &'static str {
        self.action
    }

    /// Bind one user-approved snapshot. Revalidation at commit must never re-read the clipboard.
    pub fn supply_clipboard(&mut self, text: &str) -> Result<()> {
        if !self.clipboard || text.is_empty() || text.len() > 32768 {
            return Err("Нужен непустой текст буфера обмена до 32 КиБ".into());
        }
        let content = text.replace("\r\n", "\n");
        if content.chars().any(|c| {
            (c.is_control() && !matches!(c, '\n' | '\t'))
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}')
        }) {
            return Err("Недопустимый управляющий символ в тексте буфера обмена".into());
        }
        self.content = content;
        self.clipboard = false;
        Ok(())
    }

    pub fn timestamp(&self) -> Option<i64> {
        self.timestamp
    }
    pub fn restore_timestamp(&mut self, ms: i64) -> Result<()> {
        if self
            .timestamp
            .is_none_or(|now| ms > now || now.saturating_sub(ms) > 900_000)
        {
            return Err("Обновите предпросмотр URI".into());
        }
        self.timestamp = Some(ms);
        Ok(())
    }
    pub(crate) fn parse(
        cmd: &str,
        p: &mut BTreeMap<&str, String>,
        vault: &mut Option<String>,
    ) -> Result<Self> {
        let action = match cmd {
            "daily" => "daily",
            "unique" => "unique",
            _ => "new",
        };
        let timestamp = (action != "new").then(|| jiff::Timestamp::now().as_millisecond());
        if timestamp.is_some()
            && ["file", "path", "name"]
                .iter()
                .any(|key| p.contains_key(key))
        {
            return Err("Имя заметки задаётся настройками журнала".into());
        }
        if action == "unique"
            && ["append", "prepend", "heading", "spacing", "overwrite"]
                .iter()
                .any(|key| p.contains_key(key))
        {
            return Err("Уникальная заметка всегда создаётся заново".into());
        }
        let path = p.remove("path");
        let file = p.remove("file");
        let name = p.remove("name");
        let absolute = path.is_some();
        let by_name = !absolute && file.is_none();
        if absolute {
            *vault = None;
        }
        let target = path
            .or(file)
            .or(name)
            .or_else(|| timestamp.map(|_| action.to_owned()))
            .ok_or("Укажите имя или путь новой заметки")?;
        let heading = p.remove("heading");
        let clipboard = flag(p.remove("clipboard"))?;
        if clipboard && p.contains_key("content") {
            return Err("Укажите либо clipboard, либо content".into());
        }
        let content = p.remove("content").unwrap_or_default();
        let append = flag(p.remove("append"))?;
        let prepend = flag(p.remove("prepend"))?;
        let overwrite = flag(p.remove("overwrite"))? && !append && !prepend;
        if overwrite && content.is_empty() && !clipboard {
            return Err("Для замены нужен непустой текст".into());
        }
        let spacing = match p.remove("spacing").as_deref() {
            None => "auto",
            Some(_) if !(append || prepend) => {
                return Err("spacing требует append или prepend".into());
            }
            Some("inline") => "inline",
            Some("newline") => "newline",
            Some("auto") => "auto",
            _ => return Err("Неизвестный режим spacing".into()),
        };
        if target.trim().is_empty()
            || target.trim() != target
            || (by_name && target.contains(['/', '\\']))
            || (append && prepend)
            || heading.is_some() && !(append || prepend)
            || heading.as_ref().is_some_and(|s| s.trim().is_empty())
            || target
                .chars()
                .chain(content.chars())
                .chain(heading.iter().flat_map(|s| s.chars()))
                .any(|c| matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}'))
        {
            return Err("Проверьте имя, текст и режим вставки URI".into());
        }
        Ok(Self {
            action,
            timestamp,
            property_date: None,
            target,
            absolute,
            by_name,
            heading,
            content,
            clipboard,
            success: p
                .remove("x-success")
                .map(super::Callback::parse)
                .transpose()?,
            append,
            prepend,
            overwrite,
            spacing,
            silent: flag(p.remove("silent"))?,
            pane: pane_type(p.remove("paneType").as_deref())?,
        })
    }
}

pub struct CapturePlan {
    pub action: &'static str,
    pub template_revision: Option<String>,
    template_path: Option<String>,
    pub path: String,
    pub revision: Option<String>,
    pub spacing: &'static str,
    header: Option<(String, String)>,
    pub offset: usize,
    pub line: usize,
    pub insert: String,
    pub folders: Vec<String>,
    pub callback_endpoint: Option<String>,
    replaced: Option<String>,
    pub before: String,
    pub after: String,
    pub heading: Option<String>,
    pub operation: &'static str,
    pub silent: bool,
    pub pane: Pane,
}

impl CapturePlan {
    fn new(req: &Capture, path: String, template: Option<&crate::Note>) -> Self {
        Self {
            action: req.action,
            template_revision: template.map(|t| t.rev.clone()),
            template_path: template.map(|t| t.path.clone()),
            path,
            revision: None,
            offset: 0,
            header: None,
            spacing: req.spacing,
            line: 1,
            insert: req.content.clone(),
            folders: Vec::new(),
            callback_endpoint: req.success.as_ref().map(|c| c.endpoint().to_owned()),
            replaced: None,
            before: String::new(),
            after: String::new(),
            heading: req.heading.clone(),
            operation: "create",
            silent: req.silent,
            pane: req.pane,
        }
    }

    pub(crate) fn apply_daily_content(req: &Capture, path: &str, text: &mut String) -> Result<()> {
        if req.content.is_empty()
            || req
                .content
                .lines()
                .next()
                .is_some_and(|s| s.trim() == "---")
        {
            return Err("Для вставки передайте непустой текст без начального блока YAML".into());
        }
        let mut plan = Self::new(req, path.to_owned(), None);
        plan.insert_into(req, text, false)?;
        let edit = plan.edit(text)?;
        text.replace_range(edit.range, &edit.text);
        Ok(())
    }

    pub fn template_source(&self) -> Option<(&str, &str)> {
        self.template_path
            .as_deref()
            .zip(self.template_revision.as_deref())
    }

    pub fn header_change(&self) -> Option<(&str, &str)> {
        self.header.as_ref().map(|(a, b)| (a.as_str(), b.as_str()))
    }
    pub fn replaced_body(&self) -> Option<&str> {
        self.replaced.as_deref()
    }

    pub fn edit(&self, text: &str) -> Result<FormatEdit> {
        let mut edit = FormatEdit {
            range: self.offset..self.offset,
            text: self.insert.clone(),
            selections: vec![],
        };
        if let Some(previous) = self.replaced_body() {
            if self.operation != "overwrite"
                || self.insert.is_empty()
                || self.header.is_some()
                || text.get(self.offset..) != Some(previous)
                || crate::properties::body(text) != previous
            {
                return Err("Содержимое заметки изменилось".into());
            }
            edit.range.end = text.len();
        }
        if !self.insert.is_empty() && !edit.body_only(text) {
            return Err("Вставка может изменить YAML".into());
        }
        if let Some((old, new)) = self.header_change() {
            if !text.starts_with(old)
                || crate::properties::body(text).len() + old.len() != text.len()
            {
                return Err("Свойства изменились".into());
            }
            let middle = text
                .get(old.len()..self.offset)
                .ok_or("Недопустимая граница вставки")?;
            edit.range.start = 0;
            edit.text = [new, middle, &self.insert].concat();
        }
        Ok(edit)
    }
}

fn separation(left: &str, right: &str, needed: usize) -> String {
    let existing = left.bytes().rev().take_while(|b| *b == b'\n').count()
        + right.bytes().take_while(|b| *b == b'\n').count();
    "\n".repeat(needed.saturating_sub(existing))
}

impl Vault {
    fn capture_destination(
        &self,
        req: &Capture,
        journal: &crate::Journal,
        rule: &str,
        origin: Option<&str>,
    ) -> Result<(String, Option<crate::Note>)> {
        let (path, template) = if let Some(ms) = req.timestamp {
            self.journal_capture(journal, req.action == "unique", ms, req.property_date)?
        } else {
            let target = if req.absolute {
                self.uri_relative_path(&req.target)?
            } else {
                req.target.clone()
            };
            let path = if !req.by_name && target.contains(['/', '\\']) {
                let path = Self::note_destination(&target, "/", origin)?;
                self.capture_folders(&path)?;
                path
            } else {
                self.new_note_path(&target, if req.by_name { rule } else { "/" }, origin)?
            };
            (path, None)
        };
        Ok((path, template))
    }

    pub fn capture_path(
        &self,
        req: &Capture,
        journal: &crate::Journal,
        rule: &str,
        origin: Option<&str>,
    ) -> Result<String> {
        self.capture_destination(req, journal, rule, origin)
            .map(|p| p.0)
    }

    pub fn prepare_capture(
        &self,
        req: &Capture,
        journal: &crate::Journal,
        rule: &str,
        origin: Option<&str>,
    ) -> Result<CapturePlan> {
        self.prepare_capture_inner(req, journal, rule, origin, false)
    }

    pub(crate) fn prepare_template_capture(&self, req: &Capture) -> Result<CapturePlan> {
        self.prepare_capture_inner(req, &crate::Journal::default(), "/", None, true)
    }

    fn prepare_capture_inner(
        &self,
        req: &Capture,
        journal: &crate::Journal,
        rule: &str,
        origin: Option<&str>,
        template_insert: bool,
    ) -> Result<CapturePlan> {
        if req.needs_clipboard() {
            return Err("Подтвердите чтение буфера обмена".into());
        }
        let (path, template) = self.capture_destination(req, journal, rule, origin)?;
        let mut plan = CapturePlan::new(req, path, template.as_ref());
        if !self.contains_note(&plan.path) {
            plan.folders = self.capture_folders(&plan.path)?;
            if req.timestamp.is_none() && plan.folders.is_empty() {
                self.require_recovery_name(&plan.path)?;
            } else if !self.note_reservation_free(&plan.path)? {
                // A daily or unique note may still need its parent directory.
                return Err("Путь заметки связан с черновиком или открытым редактором".into());
            }
            if let Some(t) = template {
                let mut text = t.text.clone();
                if !req.content.is_empty() {
                    if text.is_empty() && req.heading.is_none() {
                        text = req.content.clone();
                    } else {
                        plan.insert_into(req, &text, false)?;
                        let edit = plan.edit(&text)?;
                        text.replace_range(edit.range, &edit.text);
                    }
                } else if req.heading.is_some() {
                    return Err("Для вставки под заголовком нужен текст".into());
                }
                plan.insert = t.encoded(&text)?;
                plan.header = None;
                plan.operation = "create";
                plan.before.clear();
                plan.after.clear();
                plan.offset = 0;
                plan.line = 1;
            } else if req.heading.is_some() {
                return Err("Для раздела нужна заметка или шаблон с заголовком".into());
            }
            if req.timestamp.is_some() && plan.insert.len() > 262144 {
                return Err("Шаблон слишком велик для предпросмотра URI".into());
            }
            return Ok(plan);
        }
        if req.action == "unique" {
            return Err("Имя уже занято".into());
        }
        let note = self.read(&plan.path)?;
        plan.revision = Some(note.rev);
        if req.overwrite {
            plan.replace_body(&note.text)?;
            return Ok(plan);
        }
        if req.action == "daily"
            && req.content.is_empty()
            && req.heading.is_none()
            && !req.append
            && !req.prepend
            && !req.silent
        {
            plan.operation = "open";
            return Ok(plan);
        }
        if !(req.append || req.prepend) || req.content.is_empty() {
            return Err("Заметка уже существует. Укажите append или prepend и содержимое".into());
        }
        plan.insert_into(req, &note.text, template_insert)?;
        Ok(plan)
    }
}
impl CapturePlan {
    fn replace_body(&mut self, text: &str) -> Result<()> {
        let old = crate::properties::body(text);
        if old.len() > 262144 {
            return Err("Заметка слишком велика для предпросмотра замены (256 КиБ)".into());
        }
        let header = &text[..text.len() - old.len()];
        if (header.is_empty() && text.lines().next().is_some_and(|s| s.trim() == "---"))
            || (!header.is_empty() && !header.ends_with('\n'))
        {
            return Err("Не удалось безопасно отделить YAML от содержимого заметки".into());
        }
        if self
            .insert
            .lines()
            .next()
            .is_some_and(|s| s.trim() == "---")
        {
            let body = crate::properties::body(&self.insert);
            let incoming = &self.insert[..self.insert.len() - body.len()];
            if incoming.is_empty() || incoming != header {
                return Err("Замена текста не может изменять YAML".into());
            }
            self.insert = body.to_owned();
        }
        if self.insert.is_empty() || self.insert == old {
            return Err("Для замены нужен новый непустой текст".into());
        }
        self.operation = "overwrite";
        self.offset = header.len();
        self.line = header.bytes().filter(|b| *b == b'\n').count() + 1;
        self.replaced = Some(old.to_owned());
        self.edit(text)?;
        Ok(())
    }

    fn insert_into(&mut self, req: &Capture, text: &str, template_insert: bool) -> Result<()> {
        let plan = self;
        let body_start = text.len() - crate::properties::body(text).len();
        if req
            .content
            .lines()
            .next()
            .is_some_and(|s| s.trim() == "---")
        {
            let body = crate::properties::body(&req.content);
            if body.len() == req.content.len()
                || body_start == 0 && text.lines().next().is_some_and(|s| s.trim() == "---")
            {
                return Err("Не удалось определить границы YAML".into());
            }
            let incoming = &req.content[..req.content.len() - body.len()];
            let old = &text[..body_start];
            let (mut merged, body) = if template_insert {
                let merged = crate::templates::merge_template_header(old, incoming)?;
                (merged, if body.trim().is_empty() { "" } else { body })
            } else {
                (crate::properties::merge_header(old, incoming)?, body)
            };
            let needs_break = if template_insert {
                body_start < text.len() || !body.is_empty()
            } else {
                old.is_empty() && !text.is_empty()
            };
            if needs_break && !merged.ends_with('\n') {
                merged.push('\n');
            }
            if merged != old {
                plan.header = Some((old.to_owned(), merged));
            }
            plan.insert = body.to_owned();
            if body.is_empty() && plan.header.is_none() {
                return Err("Свойства уже совпадают".into());
            }
        }
        let mut section_start = body_start;
        let mut at = if let Some(title) = &req.heading {
            let headings = crate::outline(text);
            let mut found = headings
                .iter()
                .filter(|h| h.title == *title || h.source_title == *title);
            let h = found.next().ok_or("Заголовок не найден")?;
            if found.next().is_some() {
                return Err("Заголовок повторяется".into());
            }
            section_start = text
                .split_inclusive('\n')
                .take(h.underline.unwrap_or(h.row) + 1)
                .map(str::len)
                .sum();
            let row = if req.prepend {
                h.underline.unwrap_or(h.row) + 1
            } else {
                h.end
            };
            text.split_inclusive('\n').take(row).map(str::len).sum()
        } else if req.prepend {
            text.len() - crate::properties::body(text).len()
        } else {
            text.len()
        };
        if plan.insert.is_empty() {
            at = body_start;
        } else {
            let gap = match req.spacing {
                "inline" => 0,
                "newline" => 1,
                _ => 2,
            };
            if req.append && gap == 0 && at > section_start && text[..at].ends_with('\n') {
                at -= 1;
            }
            let left = if at == 0 {
                0
            } else if at <= section_start {
                1
            } else {
                gap
            };
            let right = if at == text.len() {
                0
            } else if req.prepend {
                gap
            } else {
                1
            };
            let prefix = separation(&text[..at], &plan.insert, left);
            let suffix = if req.append && text[at..].starts_with('\n') {
                String::new()
            } else {
                separation(&plan.insert, &text[at..], right)
            };
            plan.insert = format!("{prefix}{}{suffix}", plan.insert);
        }
        let prior = text
            .get(body_start..at)
            .ok_or("Недопустимая граница вставки")?;
        plan.before = prior
            .chars()
            .rev()
            .take(180)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        plan.after = text[at..].chars().take(180).collect();
        plan.operation = if req.prepend { "prepend" } else { "append" };
        plan.offset = at;
        plan.line = text[..at].bytes().filter(|&b| b == b'\n').count() + 1;
        plan.edit(text)?;
        Ok(())
    }
}
impl Vault {
    pub fn save_capture(&mut self, plan: &CapturePlan) -> Result<()> {
        if plan.operation == "open" {
            return Err("Запись не запрошена".into());
        }
        if let Some(rev) = &plan.revision {
            let mut note = self.read(&plan.path)?;
            if &note.rev != rev || !note.text.is_char_boundary(plan.offset) {
                return Err("Заметка изменилась. Откройте ссылку повторно".into());
            }
            let edit = plan.edit(&note.text)?;
            note.text.replace_range(edit.range, &edit.text);
            self.save(&plan.path, rev, &note.text)?;
            Ok(())
        } else {
            let template = match (&plan.template_path, &plan.template_revision) {
                (Some(path), Some(revision)) => Some(self.pin_template(path, revision)?),
                (None, None) => None,
                _ => return Err("Повторите предпросмотр шаблона".into()),
            };
            let _folders = self.create_capture_folders(&plan.path, &plan.folders)?;
            self.create_recovery_checked(&plan.path, &plan.insert, |vault| {
                vault.verify_template_pin(plan.template_source(), template.as_ref())
            })?;
            self.index_folders(&plan.path);
            Ok(())
        }
    }
}
