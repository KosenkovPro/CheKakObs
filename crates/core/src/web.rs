use super::{Result, UiLanguage, Vault};

struct WebNote<'a> {
    url: &'a str,
    title: &'a str,
    text: &'a str,
    structured: bool,
    lang: UiLanguage,
}

mod clip_images;
mod clip_pdf;
mod clip_table;
pub mod reader;
pub mod snapshot;
mod visibility;
use clip_images::Images;
mod paste;
pub use paste::{HtmlPaste, html_to_markdown};

/// Validate again on navigation, including redirects from an allowed page.
pub fn address(raw: &str) -> Result<String> {
    let bad = "Укажите адрес http:// или https:// без пароля";
    let raw = raw.trim();
    if raw.len() > 8192
        || raw.contains(['\\', '\0'])
        || raw
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return Err(bad.into());
    }
    let (scheme, tail) = raw.split_once("://").ok_or(bad)?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
        || tail.starts_with('/')
        || tail
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|s| s.contains('@'))
    {
        return Err(bad.into());
    }
    let url = url::Url::parse(raw).map_err(|_| bad)?;
    if url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.as_str().len() > 8192
    {
        return Err(bad.into());
    }
    Ok(url.into())
}
/// Match DNS label boundaries, including IDNA names, without fetching lists.
#[derive(Default, Clone)]
pub struct Filter(std::collections::BTreeSet<String>);
impl Filter {
    pub fn parse(raw: &str) -> Result<Self> {
        if raw.len() > 16384 {
            return Err("Список доменов длиннее 16 КиБ".into());
        }
        let mut domains = std::collections::BTreeSet::new();
        for (i, item) in raw.split([';', ',', '\n']).enumerate() {
            let name = item.trim();
            if name.is_empty() {
                continue;
            }
            let bad = || {
                format!(
                    "Домен №{} · укажите имя без схемы, порта, пути и маски",
                    i + 1
                )
            };
            if name.contains(['/', ':', '@', '\\', '?', '#', '%'])
                || name.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(bad());
            }
            let url::Host::Domain(domain) = url::Host::parse(name).map_err(|_| bad())? else {
                return Err(bad());
            };
            let domain = domain.strip_suffix('.').unwrap_or(&domain);
            if domain.len() > 253
                || domain.split('.').any(|label| {
                    label.is_empty()
                        || label.len() > 63
                        || label.starts_with('-')
                        || label.ends_with('-')
                        || !label
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                })
            {
                return Err(bad());
            }
            domains.insert(domain.to_owned());
            if domains.len() > 256 {
                return Err("Можно указать до 256 доменов".into());
            }
        }
        Ok(Self(domains))
    }
    pub fn blocks(&self, raw: &str) -> bool {
        let Ok(url) = url::Url::parse(raw) else {
            return true;
        };
        if !matches!(url.scheme(), "http" | "https") {
            return true;
        }
        let Some(mut host) = url.host_str().map(|h| h.trim_end_matches('.')) else {
            return true;
        };
        loop {
            if matches!(
                host,
                "doubleclick.net"
                    | "googlesyndication.com"
                    | "googleadservices.com"
                    | "adnxs.com"
                    | "ads.localhost"
            ) || self.0.contains(host)
            {
                return true;
            }
            let Some((_, tail)) = host.split_once('.') else {
                return false;
            };
            host = tail;
        }
    }
}
pub fn blocked_resource(raw: &str) -> bool {
    Filter::default().blocks(raw)
}
impl Vault {
    pub fn video_profile(&self) -> Result<std::path::PathBuf> {
        let dir = self.state_dir("video", &self.root)?;
        std::fs::create_dir_all(&dir).map_err(super::err)?;
        self.state_dir("video", &self.root)
    }
    pub fn web_profile(&self) -> Result<std::path::PathBuf> {
        let dir = self.state_dir("web", &self.root)?;
        std::fs::create_dir_all(&dir).map_err(super::err)?;
        self.state_dir("web", &self.root)
    }
    /// Web text stays literal, even if it contains embeds, HTML or front matter.
    pub fn save_page(&mut self, raw: &str, title: &str, text: &str) -> Result<String> {
        self.save_page_in("", raw, title, text)
    }
    pub fn check_web_folder(&self, folder: &str) -> Result<()> {
        if folder.is_empty() {
            return Ok(());
        }
        if folder.len() > 4096 || !self.folders.contains(&format!("{folder}/")) {
            return Err("Выберите существующую папку хранилища".into());
        }
        let dest = self.destination(&format!("{folder}/web.md"))?;
        if !dest.parent().is_some_and(|p| p.is_dir()) {
            return Err("Папка для веб-копий недоступна".into());
        }
        Ok(())
    }
    pub fn save_page_in(
        &mut self,
        folder: &str,
        raw: &str,
        title: &str,
        text: &str,
    ) -> Result<String> {
        let draft = self.prepare_page(folder, raw, title, text)?;
        self.save_clip(draft)
    }
    pub fn prepare_page(
        &self,
        folder: &str,
        raw: &str,
        title: &str,
        text: &str,
    ) -> Result<ClipDraft> {
        self.prepare_page_localized(folder, raw, title, text, UiLanguage::Ru)
    }
    pub fn prepare_page_localized(
        &self,
        folder: &str,
        raw: &str,
        title: &str,
        text: &str,
        lang: UiLanguage,
    ) -> Result<ClipDraft> {
        self.prepare_web_note(
            folder,
            WebNote {
                url: raw,
                title,
                text,
                structured: false,
                lang,
            },
            None,
        )
    }
    pub fn prepare_clip(&self, folder: &str, title: &str, clip: &Clip) -> Result<ClipDraft> {
        self.prepare_clip_with_template(folder, title, clip, None)
    }
    pub fn prepare_clip_with_template(
        &self,
        folder: &str,
        title: &str,
        clip: &Clip,
        template: Option<(&super::Journal, &str)>,
    ) -> Result<ClipDraft> {
        self.prepare_clip_localized(folder, title, clip, template, UiLanguage::Ru)
    }
    pub fn prepare_clip_localized(
        &self,
        folder: &str,
        title: &str,
        clip: &Clip,
        template: Option<(&super::Journal, &str)>,
        lang: UiLanguage,
    ) -> Result<ClipDraft> {
        let mut draft = self.prepare_web_note(
            folder,
            WebNote {
                url: &clip.url,
                title,
                text: clip.preview(),
                structured: clip.is_structured(),
                lang,
            },
            template,
        )?;
        draft.attach(self, clip, lang)?;
        Ok(draft)
    }
    fn prepare_web_note(
        &self,
        folder: &str,
        note: WebNote<'_>,
        template: Option<(&super::Journal, &str)>,
    ) -> Result<ClipDraft> {
        self.check_web_folder(folder)?;
        let WebNote {
            url: raw,
            title,
            text,
            structured,
            lang,
        } = note;
        let url = address(raw)?;
        if text.trim().is_empty() || text.len() > 2_000_000 || text.contains('\0') {
            return Err("Пустая или слишком большая страница".into());
        }
        let name = title
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
            .take(72)
            .collect::<String>();
        let name = if name.trim().is_empty() {
            lang.text("Веб-страница", "Web page")
        } else {
            name.trim()
        };
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let content = if structured {
            text
        } else {
            fenced(&text, "text")?
        };
        let source = markdown_destination(&url);
        let source = format!("[{}](<{source}>)", lang.text("Источник", "Source"));
        for i in 1..=999 {
            let path = if i == 1 {
                format!("{name}.md")
            } else {
                format!("{name} {i}.md")
            };
            let path = if folder.is_empty() {
                path
            } else {
                format!("{folder}/{path}")
            };
            if self.contains_note(&path)
                || !crate::new_vault::windows_name(path.rsplit('/').next().unwrap())
                || !self.recovery_name_free(&path)?
            {
                continue;
            }
            self.validate_note_path(&path)?;
            let (body, revision) = if let Some((settings, file)) = template {
                let (layout, rev) = self.web_template(settings, file, &path)?;
                (
                    apply_layout(layout, &source, &content)?,
                    Some((file.to_owned(), rev)),
                )
            } else {
                (format!("# {name}\n\n{source}\n\n{content}\n"), None)
            };
            return Ok(ClipDraft {
                images: Vec::new(),
                template: revision,
                path,
                body,
                root: self.root.clone(),
            });
        }
        Err("Нет свободного имени для страницы".into())
    }
    pub fn save_clip(&mut self, draft: ClipDraft) -> Result<String> {
        if self.root != draft.root {
            return Err("Хранилище изменилось".into());
        }
        let template = draft
            .template
            .as_ref()
            .map(|(path, rev)| self.pin_template(path, rev))
            .transpose()
            .map_err(|_| "Шаблон изменился или недоступен. Проверьте вырезку заново")?;
        self.create_clip_files(&draft, template.as_ref())?;
        Ok(draft.path)
    }
}

// Expand trusted local template variables first. Never reparse page data as a template.
fn apply_layout(mut layout: String, source: &str, content: &str) -> Result<String> {
    use pulldown_cmark::{Event, Options, Parser, Tag};
    const BODY: &str = "{{content}}";
    const SOURCE: &str = "{{source}}";
    if layout.matches(BODY).count() > 1 || layout.matches(SOURCE).count() > 1 {
        return Err("Используйте {{content}} и {{source}} не более одного раза".into());
    }
    if !layout.contains(BODY) {
        layout.push_str("\n\n{{content}}\n");
    }
    let separate = layout.contains(SOURCE);
    let mut depth = 0usize;
    let mut slots = Vec::new();
    let options = Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES;
    for (event, range) in Parser::new_ext(&layout, options).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0 && matches!(tag, Tag::Paragraph) {
                    let token = layout[range.clone()].trim_end();
                    if matches!(token, BODY | SOURCE)
                        && (range.start == 0 || layout[..range.start].ends_with('\n'))
                    {
                        super::templates::check_body_position(&layout, range.start)?;
                        slots.push((range.start..range.start + token.len(), token == BODY));
                    }
                }
                depth += 1;
            }
            Event::End(_) => depth -= 1,
            _ => {}
        }
    }
    if slots.len() != 1 + usize::from(separate) {
        return Err(
            "Поместите {{content}} и {{source}} в отдельные абзацы вне свойств, списков и кода"
                .into(),
        );
    }
    for (range, body) in slots.into_iter().rev() {
        if body && !separate {
            layout.replace_range(range, &format!("{source}\n\n{content}"));
        } else {
            layout.replace_range(range, if body { content } else { source });
        }
    }
    if layout.len() > 2_100_000 || layout.contains('\0') {
        return Err("Слишком большой или некорректный результат шаблона".into());
    }
    Ok(layout)
}

fn fenced(text: &str, language: &str) -> Result<String> {
    let mut depth = 3;
    for line in text.lines() {
        depth = depth.max(line.trim_start().bytes().take_while(|b| *b == b'~').count() + 1);
    }
    if depth > 128 {
        return Err("Слишком длинная граница блока".into());
    }
    let fence = "~".repeat(depth);
    Ok(format!("{fence}{language}\n{text}\n{fence}"))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Article {
    #[serde(default)]
    images: Images,
    title: String,
    url: String,
    blocks: Vec<Block>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Block {
    kind: Kind,
    text: String,
    #[serde(default)]
    depth: usize,
    ordinal: Option<u32>,
    checked: Option<bool>,
    #[serde(default)]
    links: Vec<ClipLink>,
    #[serde(default)]
    marks: Vec<ClipMark>,
    #[serde(default)]
    align: Vec<Option<clip_table::Align>>,
    header: Option<bool>,
    #[serde(default)]
    csv: bool,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ClipLink {
    start: usize,
    end: usize,
    url: String,
}

fn escape_fragment(text: &str, out: &mut String) {
    if text.starts_with(char::is_whitespace) {
        out.push(' ');
    }
    let mut first = true;
    for word in text.split_whitespace() {
        if !first {
            out.push(' ');
        }
        for (i, c) in word.char_indices() {
            if r"\~`*_{}[]<>#!|^$%=&".contains(c)
                || (first
                    && (matches!(c, '-' | '+') && i == 0
                        || matches!(c, '.' | ')')
                            && i > 0
                            && i <= 9
                            && word[..i].bytes().all(|b| b.is_ascii_digit())))
            {
                out.push('\\');
            }
            out.push(c);
        }
        first = false;
    }

    if !first && text.ends_with(char::is_whitespace) {
        out.push(' ');
    }
}

// Preserve IPv6 authority delimiters. Escape brackets in the path/query only.
fn markdown_destination(url: &str) -> String {
    let start = url.find("://").map_or(0, |i| i + 3);
    let at = url[start..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |i| start + i);
    let suffix = url[at..].replace('[', "%5B").replace(']', "%5D");
    format!("{}{suffix}", &url[..at])
        .replace('<', "%3C")
        .replace('>', "%3E")
        .replace('|', "%7C")
        .replace('&', "&amp;")
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ClipMark {
    start: usize,
    end: usize,
    kind: MarkKind,
}

#[derive(serde::Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum MarkKind {
    Bold,
    Italic,
    Strike,
    Highlight,
}

impl MarkKind {
    fn marker(self) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Strike => "~~",
            Self::Highlight => "==",
        }
    }
}

// Markup is generated locally. A range may contain other styles or a
// reviewed link, but it may never overlap just one end of another range.
fn inline_clip(
    text: &str,
    links: Vec<ClipLink>,
    marks: Vec<ClipMark>,
    out: &mut String,
) -> Result<()> {
    let bad = "Некорректная ссылка или граница форматирования в вырезке";
    let mut spans = Vec::with_capacity(links.len() + marks.len());
    let mut last = 0;
    for link in links {
        if link.start < last {
            return Err(bad.into());
        }
        last = link.end;
        let url = address(&link.url)?;
        spans.push((
            link.start,
            link.end,
            None,
            format!("](<{}>)", markdown_destination(&url)),
        ));
    }
    for mark in marks {
        spans.push((
            mark.start,
            mark.end,
            Some(mark.kind),
            mark.kind.marker().to_owned(),
        ));
    }
    spans.sort_by_key(|(start, end, _, _)| (*start, std::cmp::Reverse(*end)));
    let mut stack: Vec<(usize, Option<MarkKind>, String)> = Vec::new();
    let mut cursor = 0;
    for (start, end, kind, close) in spans {
        let label = text.get(start..end).ok_or(bad)?;
        if label.is_empty() || label.trim() != label {
            return Err(bad.into());
        }
        while stack.last().is_some_and(|s| s.0 <= start) {
            let (at, _, suffix) = stack.pop().ok_or(bad)?;
            escape_fragment(&text[cursor..at], out);
            out.push_str(&suffix);
            cursor = at;
        }
        if stack.last().is_some_and(|s| end > s.0) || stack.iter().any(|s| s.1 == kind) {
            return Err(bad.into());
        }
        escape_fragment(&text[cursor..start], out);
        out.push_str(kind.map_or("[", MarkKind::marker));
        stack.push((end, kind, close));
        cursor = start;
    }
    for (at, _, suffix) in stack.into_iter().rev() {
        escape_fragment(&text[cursor..at], out);
        out.push_str(&suffix);
        cursor = at;
    }
    escape_fragment(&text[cursor..], out);
    Ok(())
}
#[derive(serde::Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Paragraph,
    H1,
    H2,
    H3,
    H4,
    H5,
    H6,
    Quote,
    Bullet,
    Number,
    Code,
    Table,
}

// Only local prefixes supply Markdown syntax. Clipboard strings never become raw markup.
fn render_blocks(
    blocks: Vec<Block>,
    tables: &mut Vec<std::sync::Arc<[u8]>>,
) -> Result<(String, String)> {
    use Kind::*;
    if blocks.is_empty() || blocks.len() > 10_000 {
        return Err("Вырезка должна содержать от 1 до 10 000 блоков".into());
    }
    let mut plain = String::new();
    let mut md = String::new();
    let mut widths: Vec<usize> = Vec::new();
    let mut link_count = 0;
    let mut mark_count = 0;
    for Block {
        kind,
        text,
        depth,
        ordinal,
        checked,
        links,
        marks,
        align,
        header,
        csv,
    } in blocks
    {
        if kind != Table && (csv || !align.is_empty() || header.is_some()) {
            return Err("Параметры таблицы недоступны для этого блока".into());
        }
        mark_count += marks.len();
        if mark_count > 8192 || (kind == Code && !marks.is_empty()) {
            return Err("Проверьте количество и расположение стилей в вырезке".into());
        }
        link_count += links.len();
        if link_count > 2048 || (kind == Code && !links.is_empty()) {
            return Err("Проверьте количество и расположение ссылок в вырезке".into());
        }
        let list = matches!(kind, Bullet | Number);
        if checked.is_some() && !list {
            return Err("Флажок задачи допустим только в пункте списка".into());
        }
        if ordinal.is_some_and(|n| kind != Number || n > 999_999_999) {
            return Err("Неверный номер пункта списка в вырезке".into());
        }
        if depth > 12 || depth > widths.len() || (!list && depth != 0) {
            return Err("Неверная вложенность списка в вырезке".into());
        }
        if text.trim().is_empty()
            || text.chars().any(|c| {
                (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
        {
            return Err("Пустой блок или скрытые управляющие символы в статье".into());
        }
        if kind == Table && text.contains('\r') {
            return Err("В строках таблицы нужен разделитель LF".into());
        }
        if kind != Table
            && (!links.is_empty() || !marks.is_empty())
            && (text.contains(['\n', '\r']) || text.trim() != text)
        {
            return Err("Некорректные границы текста со ссылками".into());
        }
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if !md.is_empty() {
            plain.push_str("\n\n");
            md.push_str(if list && !widths.is_empty() {
                "\n"
            } else {
                "\n\n"
            });
        }
        widths.truncate(depth);
        if list {
            md.push_str(&" ".repeat(widths.iter().sum()));
            let marker = if kind == Number {
                format!("{}. ", ordinal.unwrap_or(1))
            } else {
                "- ".into()
            };
            widths.push(marker.len());
            md.push_str(&marker);
            if let Some(done) = checked {
                md.push_str(if done { "[x] " } else { "[ ] " });
            }
        }
        plain.push_str(&text);
        if kind == Table {
            clip_table::render(&text, links, marks, &align, header.unwrap_or(true), &mut md)?;
            if csv {
                if tables.len() >= 8 {
                    return Err("Выберите до 8 таблиц для CSV".into());
                }
                tables.push(clip_table::csv(&text));
            }
        } else if kind == Code {
            md.push_str(&fenced(&text, "")?);
        } else {
            md.push_str(match kind {
                Paragraph => "",
                H1 => "# ",
                H2 => "## ",
                H3 => "### ",
                H4 => "#### ",
                H5 => "##### ",
                H6 => "###### ",
                Quote => "> ",
                Bullet | Number => "",
                Code | Table => unreachable!(),
            });
            inline_clip(&text, links, marks, &mut md)?;
        }
        if md.len() > 2_000_000 || plain.len() > 2_000_000 {
            return Err("Статья после преобразования превышает 2 МБ".into());
        }
    }
    Ok((plain, md))
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ClipRule {
    pub folder: String,
    pub template: Option<String>,
}

impl super::Workspace {
    /// A moved template may have left its library. Preserve just those site
    /// rules whose new targets are unusable, without dropping other settings.
    pub fn restore_invalid_clip_moves(&mut self, old: &Self, vault: &Vault) -> usize {
        let mut skipped = 0;
        for (site, rule) in &mut self.clip_rules {
            let Some(before) = old.clip_rules.get(site) else {
                continue;
            };
            if rule != before
                && (rule.folder.len() > 4096
                    || rule.template.as_ref().is_some_and(|path| path.len() > 4096)
                    || vault.check_clip_rule(&self.journal, rule).is_err())
            {
                *rule = before.clone();
                skipped += 1;
            }
        }
        skipped
    }
}

impl ClipRule {
    fn mapped(&self, map: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let folder = if self.folder.is_empty() {
            None
        } else {
            map(&format!("{}/", self.folder)).map(|path| path.trim_end_matches('/').to_owned())
        };
        let template = self.template.as_deref().and_then(map);
        if folder.is_none() && template.is_none() {
            return None;
        }
        Some(Self {
            folder: folder.unwrap_or_else(|| self.folder.clone()),
            template: template.or_else(|| self.template.clone()),
        })
    }

    pub fn relocated(&self, moves: &[(String, String)]) -> Option<Self> {
        self.mapped(|path| {
            moves
                .iter()
                .find_map(|(old, new)| super::relocated(path, old, new))
        })
    }

    pub fn planned(&self, plan: &super::RenamePlan) -> Option<Self> {
        self.mapped(|path| plan.remap(path))
    }
}

fn clip_origin(raw: &str) -> Result<String> {
    let url = url::Url::parse(&address(raw)?).map_err(|_| "Проверьте адрес сайта")?;
    Ok(url.origin().ascii_serialization())
}

pub(super) fn validate_rules(workspace: &super::Workspace) -> Result<()> {
    if workspace.clip_rules.len() > 128 {
        return Err(
            "Можно сохранить правила для 128 сайтов. Удалите ненужные в настройках веб-просмотра"
                .into(),
        );
    }
    for (site, rule) in &workspace.clip_rules {
        if site.len() > 1024
            || clip_origin(site)? != *site
            || rule.folder.len() > 4096
            || rule
                .template
                .as_ref()
                .is_some_and(|s| s.is_empty() || s.len() > 4096)
        {
            return Err("Проверьте правила веб-вырезок".into());
        }
    }
    Ok(())
}

impl Vault {
    pub fn check_clip_rule(&self, journal: &super::Journal, rule: &ClipRule) -> Result<()> {
        self.check_web_folder(&rule.folder)?;
        self.check_indexed_clip_rule(journal, rule)
    }
    // Settings can render every frame. Only consult the in-memory file index here.
    pub fn check_indexed_clip_rule(&self, journal: &super::Journal, rule: &ClipRule) -> Result<()> {
        if !rule.folder.is_empty() && !self.folders.contains(&format!("{}/", rule.folder)) {
            return Err("Папка сайта недоступна".into());
        }
        if let Some(path) = &rule.template
            && (!journal.templates
                || journal.library.is_empty()
                || !path.starts_with(&super::templates::prefix(&journal.library))
                || !self.contains_note(path))
        {
            return Err(
                "Шаблон сайта недоступен. Проверьте папку шаблонов и состояние модуля".into(),
            );
        }
        Ok(())
    }
}

pub struct ClipDraft {
    images: Vec<(String, std::sync::Arc<[u8]>)>,
    template: Option<(String, String)>,
    path: String,
    body: String,
    root: std::path::PathBuf,
}
impl ClipDraft {
    pub fn template_source(&self) -> Option<(&str, &str)> {
        self.template
            .as_ref()
            .map(|(path, rev)| (path.as_str(), rev.as_str()))
    }

    pub fn rule(&self) -> ClipRule {
        ClipRule {
            folder: self
                .path
                .rsplit_once('/')
                .map_or("", |(folder, _)| folder)
                .to_owned(),
            template: self.template.as_ref().map(|(name, _)| name.clone()),
        }
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn markdown(&self) -> &str {
        &self.body
    }
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clip {
    #[serde(default)]
    images: Images,
    pub title: String,
    pub url: String,
    pub text: String,
    #[serde(skip)]
    structured: Option<String>,
    #[serde(skip)]
    tasks: (usize, usize),
    #[serde(skip)]
    tables: Vec<std::sync::Arc<[u8]>>,
}
impl Clip {
    pub fn origin(&self) -> Result<String> {
        clip_origin(&self.url)
    }
    pub fn from_reader(url: &str, title: &str, text: &str) -> Result<Self> {
        if text.trim().is_empty() || text.len() > 2_000_000 || text.contains('\0') {
            return Err("Пустая или слишком большая страница".into());
        }
        Ok(Self {
            url: address(url)?,
            title: title
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(240)
                .collect(),
            text: text.to_owned(),
            images: Images::default(),
            structured: None,
            tasks: (0, 0),
            tables: Vec::new(),
        })
    }
    /// Rebuild Markdown only from reader text and reviewed HTTP(S) ranges.
    /// No source markup, local paths or image downloads are used.
    pub fn reader_links(
        &self,
        offset: usize,
        links: &[reader::Link],
        filter: &Filter,
    ) -> Option<(Self, usize)> {
        let (content, count) = self.reader_markdown(offset, links, filter)?;
        if count == 0 {
            return None;
        }
        let mut clip = Self::from_reader(&self.url, &self.title, &self.text).ok()?;
        clip.structured = Some(content);
        Some((clip, count))
    }

    /// The clipboard also accepts escaped prose without any allowed links.
    pub fn reader_markdown(
        &self,
        offset: usize,
        links: &[reader::Link],
        filter: &Filter,
    ) -> Option<(String, usize)> {
        fn escaped(text: &str, out: &mut String) {
            for part in text.split_inclusive('\n') {
                escape_fragment(part.trim_end_matches('\n'), out);
                if part.ends_with('\n') {
                    out.push('\n');
                }
            }
        }
        let limit = offset.checked_add(self.text.len())?;
        let mut content = String::new();
        let mut count = 0;
        let mut cursor = 0;
        for link in links {
            if link.range.start < offset || link.range.end > limit {
                continue;
            }
            let start = link.range.start - offset;
            let end = link.range.end - offset;
            let label = self.text.get(start..end)?;
            if label.is_empty() || label.trim() != label || label.contains(['\r', '\n']) {
                continue;
            }
            let Ok(url) = address(&link.url) else {
                continue;
            };
            if filter.blocks(&url) {
                continue;
            }
            escaped(self.text.get(cursor..start)?, &mut content);
            content.push('[');
            escape_fragment(label, &mut content);
            content.push_str("](<");
            content.push_str(&markdown_destination(&url));
            content.push_str(">)");
            if content.len() > 2_000_000 {
                return None;
            }
            cursor = end;
            count += 1;
        }
        escaped(self.text.get(cursor..)?, &mut content);
        (content.len() <= 2_000_000).then_some((content, count))
    }

    pub fn preview(&self) -> &str {
        self.structured.as_deref().unwrap_or(&self.text)
    }
    /// Completed and total tasks explicitly marked by the clipper.
    pub fn task_counts(&self) -> (usize, usize) {
        self.tasks
    }
    pub fn is_structured(&self) -> bool {
        self.structured.is_some()
    }
    pub fn decode(input: &str) -> Result<Self> {
        if input.len() > 4_194_304 {
            return Err("Вырезка превышает 4 МиБ".into());
        }
        let bad = "Повреждённая вырезка";
        let (header, payload) = input.split_once('\n').ok_or(bad)?;
        let mut clip: Self = match header.strip_suffix('\r').unwrap_or(header) {
            "CheKakObs-Clip/1" => serde_json::from_str(payload).map_err(|_| bad)?,
            "CheKakObs-Clip/2" => {
                let data: Article = serde_json::from_str(payload).map_err(|_| bad)?;
                let mut tables = Vec::new();
                let tasks = data
                    .blocks
                    .iter()
                    .filter_map(|b| b.checked)
                    .fold((0, 0), |(done, total), checked| {
                        (done + usize::from(checked), total + 1)
                    });
                let (text, markdown) = render_blocks(data.blocks, &mut tables)?;
                Self {
                    tasks,
                    tables,
                    images: data.images,
                    title: data.title,
                    url: data.url,
                    text,
                    structured: Some(markdown),
                }
            }
            _ => return Err("Скопируйте вырезку в расширении CheKakObs".into()),
        };
        clip.url = address(&clip.url)?;
        if clip.title.len() > 1024
            || clip.title.chars().any(char::is_control)
            || clip.text.trim().is_empty()
            || clip.text.len() > 2_000_000
            || clip.text.contains('\0')
        {
            return Err("Проверьте заголовок и текст вырезки".into());
        }
        Ok(clip)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clip_styles_follow_utf8_boundaries_links_and_table_cells() {
        let read = |block: serde_json::Value| {
            let data =
                serde_json::json!({"title":"Styled","url":"https://example.org/","blocks":[block]});
            Clip::decode(&format!("CheKakObs-Clip/2\n{data}"))
        };
        let clip = read(serde_json::json!({
            "kind":"paragraph","text":"А Б 😄",
            "links":[{"start":0,"end":5,"url":"https://example.org/"}],
            "marks":[{"kind":"bold","start":0,"end":5},{"kind":"italic","start":3,"end":5},
                     {"kind":"highlight","start":6,"end":10}]
        }))
        .unwrap();
        assert_eq!(clip.text, "А Б 😄");
        assert_eq!(clip.preview(), "[**А *Б***](<https://example.org/>) ==😄==");
        let table = read(serde_json::json!({
            "kind":"table","text":"X\tY\n1\tЯ",
            "marks":[{"kind":"strike","start":6,"end":8}]
        }))
        .unwrap();
        assert!(table.preview().ends_with("| 1 | ~~Я~~ |"));
        for block in [
            serde_json::json!({"kind":"paragraph","text":"Я","marks":[{"kind":"bold","start":0,"end":1}]}),
            serde_json::json!({"kind":"table","text":"X\tY","marks":[{"kind":"bold","start":0,"end":3}]}),
            serde_json::json!({"kind":"code","text":"x","marks":[{"kind":"italic","start":0,"end":1}]}),
            serde_json::json!({"kind":"paragraph","text":"xyz","marks":[{"kind":"italic","start":0,"end":2},{"kind":"bold","start":1,"end":3}]}),
            serde_json::json!({"kind":"paragraph","text":"xyz","links":[{"start":1,"end":3,"url":"https://example.org/"}],"marks":[{"kind":"italic","start":0,"end":2}]}),
        ] {
            assert!(read(block).is_err());
        }
    }

    #[test]
    fn clip_tasks_and_ordered_markers_keep_utf8_link_offsets() {
        let decode = |blocks: serde_json::Value| {
            let data =
                serde_json::json!({"title":"Tasks","url":"https://example.org/","blocks":blocks});
            Clip::decode(&format!("CheKakObs-Clip/2\n{data}"))
        };
        let clip = decode(serde_json::json!([
            {"kind":"number","ordinal":123,"checked":true,"text":"План",
             "links":[{"start":0,"end":8,"url":"https://example.org/"}]},
            {"kind":"bullet","depth":1,"checked":false,"text":"Подзадача"},
            {"kind":"number","text":"Следующий"},
            {"kind":"bullet","text":"[x] не задача"}
        ]))
        .unwrap();
        assert_eq!(clip.task_counts(), (1, 2));
        assert_eq!(
            clip.preview(),
            "123. [x] [План](<https://example.org/>)\n     - [ ] Подзадача\n1. Следующий\n- \\[x\\] не задача"
        );
        for block in [
            serde_json::json!({"kind":"paragraph","text":"a","checked":false}),
            serde_json::json!({"kind":"bullet","text":"a","ordinal":1}),
            serde_json::json!({"kind":"number","text":"a","ordinal":1000000000}),
            serde_json::json!({"kind":"number","text":"a","ordinal":-1}),
        ] {
            assert!(decode(serde_json::json!([block])).is_err());
        }
    }

    #[test]
    fn web_note_locale_only_changes_generated_labels() {
        let d = tempfile::tempdir().unwrap();
        let v = Vault::open(d.path()).unwrap();
        let url = "https://example.org/article";
        let body = "Источник {{source}} · 🐈\n![[literal]]";
        let en = v
            .prepare_page_localized("", url, "???", body, UiLanguage::En)
            .unwrap();
        let ru = v.prepare_page("", url, "???", body).unwrap();
        assert_eq!(en.path(), "Web page.md");
        assert_eq!(ru.path(), "Веб-страница.md");
        assert!(
            en.markdown()
                .contains("[Source](<https://example.org/article>)")
        );
        assert!(
            ru.markdown()
                .contains("[Источник](<https://example.org/article>)")
        );
        for draft in [en, ru] {
            assert!(draft.markdown().contains(body));
            assert!(!d.path().join(draft.path()).exists());
        }
    }

    #[test]
    fn clip_csv_is_optional_and_uses_edited_cells() {
        let d = tempfile::tempdir().unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        let payload = serde_json::json!({
            "title":"Table","url":"https://example.org/article",
            "blocks":[
                {"kind":"table","text":"А\tБ\n=1+2\t\"да\"","csv":true},
                {"kind":"table","text":"Skip\n123"}
            ]
        });
        let clip = Clip::decode(&format!("CheKakObs-Clip/2\n{payload}")).unwrap();
        assert_eq!(clip.csv_count(), 1);
        assert_eq!(clip.image_count(), 0);
        let draft = v.prepare_clip("", "Table", &clip).unwrap();
        let path = draft.csv_paths().next().unwrap().to_owned();
        let en = v
            .prepare_clip_localized("", "Table", &clip, None, UiLanguage::En)
            .unwrap();
        assert!(en.markdown().contains(&format!("[Table 1 · CSV]({path})")));
        assert!(
            draft
                .markdown()
                .contains(&format!("[Таблица 1 · CSV]({path})"))
        );
        assert!(draft.markdown().contains(&format!("]({path})")));
        assert!(!d.path().join(&path).exists());
        v.save_clip(draft).unwrap();
        assert_eq!(
            std::fs::read_to_string(d.path().join(&path)).unwrap(),
            "\u{feff}\"А\",\"Б\"\r\n\"'=1+2\",\"\"\"да\"\"\""
        );
        assert!(v.is_other_file(&path));
        assert!(
            matches!(v.file_target("Table.md", &path), Some(Ok(crate::FileTarget::Csv(p))) if p == path)
        );
        assert!(v.file_target("Folder/Table.md", &path).is_none());
    }

    #[test]
    fn block_subresources() {
        assert!(blocked_resource("https://x.doubleclick.net/a"));
        assert!(blocked_resource("https://DOUBLECLICK.NET./"));
        assert!(blocked_resource("file:///C:/test"));
        assert!(!blocked_resource("https://notdoubleclick.net/"));
        assert!(!blocked_resource("https://example.org/doubleclick.net"));
    }
    #[test]
    fn schemes() {
        for raw in [
            "file:///C:/test",
            "javascript:alert(1)",
            "data:text/plain,x",
            "https://user:pass@site/",
            "https://host\\@bad",
            "//localhost",
            "https://a/\nb",
            "obsidian://open",
            "https:///bad",
        ] {
            assert!(address(raw).is_err(), "{raw}");
        }
        assert_eq!(
            address("HTTPS://EXAMPLE.COM/а").unwrap(),
            "https://example.com/%D0%B0"
        );
    }
    #[test]
    fn link_and_safe_copy() {
        let d = tempfile::tempdir().unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        let url = "http://127.0.0.1:8137/demo";
        v.create("Тест.md", &format!("[Ссылка]({url})")).unwrap();
        let page = v.reading_page("Тест.md", None).unwrap();
        assert!(page.lines.iter().any(|l| l.text == "Ссылка"
            && matches!(&l.spans[0].1,crate::Inline::Link{target,..} if target==url)));
        let name = v
            .save_page(url, "..//Тест", "~~~\n![[Тест]]\n---\n#tag")
            .unwrap();
        assert_eq!(name, "Тест 2.md");
        let saved = v.read(&name).unwrap();
        assert!(saved.text.contains("~~~~text"));
        assert!(!saved.links.contains(&"Тест".to_string()));
        assert!(v.save_page("file:///bad", "Тест", "x").is_err());
        assert_eq!(v.read("Тест.md").unwrap().text, format!("[Ссылка]({url})"));
    }
}
