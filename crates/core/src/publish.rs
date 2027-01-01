//! Self-contained HTML editions for local export or explicit network publication.
use super::*;
use base64::prelude::*;
use pulldown_cmark::{Event, Options, Parser, Tag, html};
use serde::Deserialize;
use std::collections::BTreeMap;

mod article;
mod snapshot;
pub use snapshot::{PublicationChange, PublishedSite};
mod notes;

const CHANGED: &str = "Файлы изменились. Откройте публикацию заново";
const LIMIT: usize = EDITION_LIMIT;

type Paths = BTreeSet<String>;

pub fn site_url(input: &str) -> Result<String> {
    let mut url = crate::pair::webdav::checked_url(input.trim())?;
    if !matches!(url.path(), "/" | "/index.html") {
        return Err("Укажите адрес сервера CheKak Publish без пути или с /index.html".into());
    }
    url.set_path("/index.html");
    Ok(url.to_string())
}

pub const PDF_LIMIT: usize = 64 << 20;
pub const EDITION_LIMIT: usize = 32 << 20;
pub const EDITION_PREFIX: &str = r#"<!doctype html><html lang="ru"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">"#;
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
struct SavedOutput {
    blake3: String,
    verified_upload: bool,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Manifest {
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    omitted: Paths,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    upload: Option<PublishedSite>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output: Option<SavedOutput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    strict_line_breaks: Option<bool>,
    #[serde(default)]
    site: Site,
    revisions: BTreeMap<String, String>,
    rules: BTreeMap<String, bool>,
}
#[derive(Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Site {
    pub name: String,
    pub home: Option<String>,
    pub hide_backlinks: bool,
    pub hide_outline: bool,
    pub hide_tags: bool,
}
impl Site {
    fn ordered<'a>(
        &'a self,
        notes: impl Iterator<Item = &'a String> + 'a,
    ) -> impl Iterator<Item = &'a String> {
        self.home
            .iter()
            .chain(notes.filter(|p| Some(*p) != self.home.as_ref()))
    }

    pub fn label(&self) -> &str {
        if self.name.is_empty() {
            "Заметки"
        } else {
            &self.name
        }
    }
    fn validate(&self, selected: &Paths) -> Result<()> {
        if self.name.chars().count() > 120
            || self.name.chars().any(|c| {
                c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
        {
            return Err(
                "Название сайта должно содержать до 120 символов без управляющих знаков".into(),
            );
        }
        if self.home.as_ref().is_some_and(|p| !selected.contains(p)) {
            return Err("Стартовая заметка не выбрана для публикации. Откройте «Сайт» и смените её или выберите автоматический порядок".into());
        }
        Ok(())
    }
}
struct Page {
    rev: String,
    auto: bool,
    links: Paths,
    headings: Vec<references::NavigationHeading>,
    blocks: BTreeMap<String, usize>,
}
impl Page {
    // Fragments refer to rows in the stripped, reviewed body. No source path
    // or unchecked fragment is ever interpolated into an HTML attribute.
    fn fragment(&self, url: &str) -> Option<usize> {
        let (_, part) = url.split_once('#')?;
        let decoded = percent_encoding::percent_decode_str(part)
            .decode_utf8()
            .ok()?;
        if decoded.starts_with('^') {
            return self.blocks.get(decoded.as_ref()).copied();
        }
        references::navigation_range(&self.headings, part).map(|range| range.start)
    }
}
// Offsets belong to the Markdown source. Synthesized events may point back
// to an earlier span, so never slice assuming a monotonically increasing range.
#[derive(Default)]
struct LineCursor {
    pos: usize,
    row: usize,
}
impl LineCursor {
    fn at(&mut self, body: &str, pos: usize) -> usize {
        if pos < self.pos {
            *self = Self::default()
        }
        self.row += body.as_bytes()[self.pos..pos]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
        self.pos = pos;
        self.row
    }
}
fn block_rows(body: &str) -> BTreeMap<String, usize> {
    references::block_targets(body, None)
        .into_iter()
        .map(|t| (t.id.to_owned(), t.rows.start))
        .collect()
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    New,
    Changed,
    Unchanged,
    Unavailable,
}

pub struct Plan {
    site: Site,
    standalone: bool,
    old: Manifest,
    upload_baseline: Option<Box<Manifest>>,
    pages: BTreeMap<String, Page>,
    blocked: BTreeMap<String, String>,
    media: BTreeMap<String, String>,
    rules: BTreeMap<String, bool>,
    selected: Paths,
    omitted: Paths,
    approved: Paths,
    folders: Paths,
}
#[derive(PartialEq, Eq)]
pub struct Edition {
    file_title: bool,
    manifest: Manifest,
    html: String,
    pub preview: String,
    pub removed: Vec<String>,
    pub added: usize,
    pub changed: usize,
    pub changes: String,
    pub hidden: usize,
    pub note_embeds: usize,
    pub linked_embeds: usize,
    pub tag_count: usize,
    pub html_changed: Option<bool>,
    pub previous_output: Option<&'static str>,
}
impl Edition {
    pub fn html_digest(&self) -> Option<&str> {
        self.manifest.output.as_ref().map(|o| o.blake3.as_str())
    }
    pub fn comparison_label(&self, lang: crate::UiLanguage) -> &'static str {
        match (self.previous_output, self.html_changed) {
            (Some("upload"), Some(true)) => lang.text(
                "HTML отличается от последней подтверждённой отправки",
                "HTML differs from the last verified upload",
            ),
            (Some("upload"), Some(false)) => lang.text(
                "HTML совпадает с последней подтверждённой отправкой",
                "HTML matches the last verified upload",
            ),
            (Some("local"), Some(true)) => lang.text(
                "HTML отличается от последнего локального экспорта",
                "HTML differs from the last local export",
            ),
            (Some("local"), Some(false)) => lang.text(
                "HTML совпадает с последним локальным экспортом",
                "HTML matches the last local export",
            ),
            _ => lang.text(
                "Нет предыдущей версии для сравнения HTML",
                "No previous version for HTML comparison",
            ),
        }
    }
    pub fn strict_line_breaks(&self) -> bool {
        self.manifest.strict_line_breaks.unwrap_or(true)
    }
    pub fn sources(&self) -> impl ExactSizeIterator<Item = &str> {
        self.manifest.revisions.keys().map(String::as_str)
    }
    pub fn html(&self) -> &str {
        &self.html
    }
    pub fn bytes(&self) -> usize {
        self.html.len()
    }
    pub fn files(&self) -> usize {
        self.manifest.revisions.len()
    }
}
fn content(text: &str) -> Result<(bool, String)> {
    page_content(text, false)
}
fn page_content(text: &str, standalone: bool) -> Result<(bool, String)> {
    let mut auto = false;
    for f in properties::fields(text)? {
        if !standalone && f.key.eq_ignore_ascii_case("publish") {
            if f.list || f.values.len() != 1 || f.values[0].kind != properties::Kind::Boolean {
                return Err("Проверьте publish".into());
            }
            if f.values[0].text == "false" {
                return Err("publish: false".into());
            }
            auto = true;
        }
    }
    let body = properties::body(text);
    if body.trim_start().starts_with("---") && body == text {
        return Err("Проверьте YAML".into());
    }
    if !body.contains("%%") {
        return Ok((auto, body.to_owned()));
    }
    // Scan the full source just like the editor. Masking the stripped body
    // could mistake a second horizontal rule for another YAML header.
    let masked = references::mask_code(text);
    let base = text.len() - body.len();
    let mut markers = crate::delimiters::comment_markers(&masked, base);
    let mut visible = String::with_capacity(body.len());
    let mut cursor = base;
    while let Some(open) = markers.next() {
        let close = markers.next().ok_or("Незакрытый комментарий")? + 2;
        visible.push_str(&text[cursor..open]);
        // Don't concatenate two lines, tag names or halves of a destination.
        // Keep only line boundaries, not private text or its byte length.
        let lines = text[open..close].bytes().filter(|&b| b == b'\n').count();
        if lines == 0 {
            visible.push(' ');
        } else {
            visible.extend(std::iter::repeat_n('\n', lines));
        }
        cursor = close;
    }
    visible.push_str(&text[cursor..]);
    Ok((auto, visible))
}
fn parser_options() -> Options {
    Options::ENABLE_WIKILINKS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
}
fn parser(body: &str) -> Parser<'_> {
    Parser::new_ext(body, parser_options())
}
fn target(v: &Vault, path: &str, url: &str) -> Option<String> {
    if references::path_part(url).contains(':') || url.starts_with("//") {
        return None;
    }
    if let Some(asset) = v.picture_target(path, url) {
        return asset.ok();
    }
    match v.link_targets(path, url).as_slice() {
        [p] => Some(p.clone()),
        _ => None,
    }
}
fn image_attributes(label: &str, url: &str) -> String {
    let caption = if label == url { "" } else { label.trim() };
    let mut attrs = String::new();
    let alt = if let Some((width, height)) =
        crate::pictures::dimensions(caption.rsplit('|').next().unwrap_or("").trim())
    {
        attrs.push_str(&format!("width=\"{width}\" "));
        if let Some(height) = height {
            attrs.push_str(&format!("height=\"{height}\" "));
        }
        crate::pictures::sized_caption(caption)
            .unwrap_or_default()
            .trim()
    } else {
        caption
    };
    attrs.push_str(&format!("alt=\"{}\" ", esc(alt)));
    attrs
}
fn mime(path: &str) -> Option<&'static str> {
    Some(
        match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "png" => "png",
            "jpg" | "jpeg" => "jpeg",
            "gif" => "gif",
            "webp" => "webp",
            _ => return None,
        },
    )
}
// Build labels from the same visible events as the article. Raw outline titles
// can contain aliases of private notes or the original paths of embedded images.
#[derive(Default)]
struct ArticleOutline {
    current: Option<(usize, usize, String)>,
    entries: String,
    count: usize,
}
impl ArticleOutline {
    fn text(&mut self, value: &str) {
        if let Some((_, _, label)) = &mut self.current {
            label.push_str(value);
        }
    }
    fn finish(&mut self, page: usize) {
        let Some((row, level, label)) = self.current.take() else {
            return;
        };
        let text = label.split_whitespace().collect::<Vec<_>>().join(" ");
        let text = if text.is_empty() {
            "Раздел"
        } else {
            &text
        };
        self.entries.push_str(&format!(
            r##"<li class="level-{level}"><a href="#p{page}-r{row}">{}</a></li>"##,
            esc(text)
        ));
        self.count += 1;
    }
    fn append(self, html: &mut String) {
        if self.count == 0 {
            return;
        }
        html.push_str(&format!(
            r#"<details class="outline"><summary>В этой заметке · {}</summary><ul>"#,
            self.count
        ));
        html.push_str(&self.entries);
        html.push_str("</ul></details>");
    }
}
// Index only literal hashtags in visible text events, never link targets,
// Markdown metadata or code. IDs follow the final order, including the home page.
#[derive(Default)]
struct TagIndex {
    groups: BTreeMap<String, (String, Vec<usize>)>,
    minimum_bytes: usize,
}

impl TagIndex {
    fn add(&mut self, tag: &str, page: usize) -> Result<()> {
        for end in tag
            .match_indices('/')
            .map(|(i, _)| i)
            .chain(std::iter::once(tag.len()))
        {
            let name = &tag[..end];
            let (_, pages) = self.groups.entry(name.to_lowercase()).or_insert_with(|| {
                self.minimum_bytes += name.len() + 40;
                (name.to_owned(), Vec::new())
            });
            if pages.last() != Some(&page) {
                pages.push(page);
                self.minimum_bytes += 18;
            }
            if self.minimum_bytes > EDITION_LIMIT {
                return Err(
                    "Указатель тегов слишком велик. Отключите его в настройках сайта".into(),
                );
            }
        }
        Ok(())
    }

    fn insert(self, html: &mut String, position: usize, ordered: &[&String]) -> Result<()> {
        if self.groups.is_empty() {
            return Ok(());
        }
        let mut menu = format!(
            r#"<details class="tag-index"><summary>Теги · {}</summary>"#,
            self.groups.len()
        );
        for (_, (name, pages)) in self.groups {
            menu.push_str(&format!(
                "<details><summary>#{}</summary><ul>",
                esc(&format!("{name} · {}", pages.len()))
            ));
            for page in pages {
                menu.push_str(&format!(
                    r##"<li><a href="#p{page}">{}</a></li>"##,
                    esc(title(ordered[page]))
                ));
                if html.len() + menu.len() > EDITION_LIMIT {
                    return Err(
                        "Размер сайта превышает 32 МиБ. Попробуйте отключить указатель тегов"
                            .into(),
                    );
                }
            }
            menu.push_str("</ul></details>");
        }
        menu.push_str("</details>");
        html.insert_str(position, &menu);
        Ok(())
    }
}

fn title(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p).trim_end_matches(".md")
}
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
impl Vault {
    /// An explicitly requested local copy never reads or commits the site manifest.
    pub fn note_export(&self, path: &str, revision: &str) -> Result<Plan> {
        let note = self.read(path)?;
        if note.rev != revision {
            return Err("Заметка изменилась. Обновите её перед экспортом".into());
        }
        self.export_snapshot(note)
    }

    /// The explorer has no editor revision for a closed note. Pin the saved
    /// snapshot now and recheck it during review and again at export.
    pub fn saved_note_export(&self, path: &str) -> Result<Plan> {
        self.export_snapshot(self.read(path)?)
    }

    fn export_snapshot(&self, note: crate::Note) -> Result<Plan> {
        let path = note.path.as_str();
        let (_, body) = page_content(&note.text, true)?;
        let mut media = BTreeMap::new();
        let expanded = notes::expand(&body)?;
        for event in parser(&expanded) {
            if let Event::Start(Tag::Image { dest_url, .. }) = event
                && let Some(file) = target(self, path, &dest_url)
                && mime(&file).is_some()
                && !media.contains_key(&file)
            {
                let bytes = self.image_bytes(&file)?;
                media.insert(file.clone(), self.revision(&file, &bytes));
            }
        }
        let page = Page {
            rev: note.rev,
            auto: false,
            links: Paths::new(),
            headings: references::navigation_outline(&body),
            blocks: block_rows(&body),
        };
        Ok(Plan {
            standalone: true,
            upload_baseline: None,
            site: Site::default(),
            old: Manifest::default(),
            rules: BTreeMap::new(),
            selected: Paths::from([path.to_owned()]),
            pages: BTreeMap::from([(path.to_owned(), page)]),
            media,
            blocked: BTreeMap::new(),
            folders: Paths::new(),
            omitted: Paths::new(),
            approved: Paths::new(),
        })
    }

    pub fn publication(&self) -> Result<Plan> {
        let old: Manifest = preferences::read(&self.state_dir("publish", &self.root)?)?;
        let mut plan = Plan {
            standalone: false,
            upload_baseline: None,
            site: old.site.clone(),
            rules: old.rules.clone(),
            omitted: old.omitted.clone(),
            old,
            pages: BTreeMap::new(),
            blocked: BTreeMap::new(),
            media: BTreeMap::new(),
            selected: Paths::new(),
            approved: Paths::new(),
            folders: self
                .folders
                .iter()
                .map(|p| p.trim_end_matches('/').to_owned())
                .collect(),
        };
        let mut media = Paths::new();
        for path in &self.paths {
            let result = self.read(path).and_then(|n| {
                let (auto, body) = content(&n.text)?;
                let expanded = notes::expand(&body)?;
                let links: Paths = parser(&expanded)
                    .filter_map(|e| match e {
                        Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                            target(self, path, &dest_url)
                        }
                        _ => None,
                    })
                    .collect();
                media.extend(links.iter().filter(|p| mime(p).is_some()).cloned());
                Ok(Page {
                    rev: n.rev,
                    auto,
                    headings: references::navigation_outline(&body),
                    blocks: block_rows(&body),
                    links,
                })
            });
            match result {
                Ok(page) => {
                    plan.pages.insert(path.clone(), page);
                }
                Err(e) => {
                    plan.blocked.insert(path.clone(), e);
                }
            }
        }
        for path in media {
            match self.image_bytes(&path) {
                Ok(bytes) => {
                    plan.media
                        .insert(path.clone(), self.revision(&path, &bytes));
                }
                Err(e) => {
                    plan.blocked.insert(path, e);
                }
            }
        }
        plan.defaults();
        Ok(plan)
    }
}
impl Plan {
    /// Covers all mutable choices, including hidden images and approvals.
    pub fn selection_revision(&self) -> Result<String> {
        let mut digest = blake3::Hasher::new();
        serde_json::to_writer(
            &mut digest,
            &(
                &self.site,
                &self.rules,
                &self.selected,
                &self.omitted,
                &self.approved,
                &self.upload_baseline,
            ),
        )
        .map_err(err)?;
        Ok(digest.finalize().to_hex().to_string())
    }
    pub fn exception_approved(&self, path: &str) -> bool {
        self.approved.contains(path)
    }
    pub fn folder_rule_value(&self, path: &str) -> Option<bool> {
        self.rules.get(path).copied()
    }
    pub fn site(&self) -> &Site {
        &self.site
    }
    pub fn selected_notes(&self) -> impl Iterator<Item = &str> {
        self.selected.iter().map(String::as_str)
    }
    pub fn configure(&mut self, mut site: Site) -> Result<()> {
        if self.standalone {
            return Err("Настройки доступны только для сайта".into());
        }
        site.name = site.name.trim().to_owned();
        site.validate(&self.selected)?;
        self.site = site;
        Ok(())
    }
    fn rule(&self, path: &str) -> Option<bool> {
        self.folder_rule(path).map(|(_, value)| value)
    }
    fn folder_rule<'a>(&self, path: &'a str) -> Option<(&'a str, bool)> {
        let mut key = path;
        while let Some((folder, _)) = key.rsplit_once('/') {
            if let Some(&v) = self.rules.get(folder) {
                return Some((folder, v));
            }
            key = folder;
        }
        None
    }
    pub fn exception_folder<'a>(&self, path: &'a str) -> Option<&'a str> {
        if !self.pages.get(path).is_some_and(|page| page.auto) {
            return None;
        }
        self.folder_rule(path)
            .and_then(|(folder, include)| (!include).then_some(folder))
    }
    pub fn exceptions(&self) -> impl Iterator<Item = (&str, bool, bool)> {
        self.pages
            .iter()
            .filter(|(path, page)| page.auto && self.rule(path) == Some(false))
            .map(|(path, _)| {
                (
                    path.as_str(),
                    self.selected.contains(path),
                    self.approved.contains(path),
                )
            })
    }
    pub fn approve_exception(&mut self, path: &str) {
        if self.selected.contains(path) && self.exception_folder(path).is_some() {
            self.approved.insert(path.to_owned());
        }
    }
    fn defaults(&mut self) {
        self.selected = self
            .pages
            .iter()
            .filter(|(p, item)| {
                item.auto
                    || self
                        .rule(p)
                        .unwrap_or_else(|| self.old.revisions.contains_key(*p))
            })
            .map(|(p, _)| p.clone())
            .collect();
    }
    pub fn cycle(&mut self, folder: &str) {
        if !self.folders.contains(folder) {
            return;
        }
        match self.rules.get(folder) {
            None => {
                self.rules.insert(folder.into(), true);
            }
            Some(true) => {
                self.rules.insert(folder.into(), false);
            }
            Some(false) => {
                self.rules.remove(folder);
            }
        }
        let prefix = format!("{folder}/");
        self.approved.retain(|p| !p.starts_with(&prefix));
        let keep = self.selected.clone();
        self.defaults();
        self.selected.retain(|p| p.starts_with(&prefix));
        self.selected
            .extend(keep.into_iter().filter(|p| !p.starts_with(&prefix)));
    }
    pub fn folders(&self) -> impl Iterator<Item = (&str, &'static str)> {
        self.folders_in(crate::UiLanguage::Ru)
    }
    pub fn folders_in(
        &self,
        lang: crate::UiLanguage,
    ) -> impl Iterator<Item = (&str, &'static str)> {
        self.folders.iter().map(move |p| {
            (
                p.as_str(),
                match self.rules.get(p) {
                    Some(true) => lang.text("Включать", "Include"),
                    Some(false) => lang.text("Исключать", "Exclude"),
                    None => lang.text("Авто", "Auto"),
                },
            )
        })
    }
    fn assets(&self) -> Paths {
        self.selected
            .iter()
            .flat_map(|p| self.pages[p].links.iter())
            .filter(|p| self.media.contains_key(*p) && self.rule(p) != Some(false))
            .cloned()
            .collect()
    }
    /// Seed the existing site selection from the explorer. Never clear a
    /// previous choice or implicitly approve an excluded folder.
    pub fn include_note(&mut self, path: &str) -> bool {
        if self.standalone || !self.pages.contains_key(path) {
            return false;
        }
        if !self.selected.contains(path) {
            self.toggle(path);
        }
        self.selected.contains(path)
    }

    pub fn toggle(&mut self, p: &str) {
        if self.rule(p) == Some(false) && self.exception_folder(p).is_none() {
            return;
        }
        self.approved.remove(p);
        if self.pages.contains_key(p) {
            if !self.selected.remove(p) {
                self.selected.insert(p.into());
            }
        } else if self.media.contains_key(p) && !self.omitted.remove(p) {
            self.omitted.insert(p.into());
        }
    }
    pub fn dismiss_exceptions(&mut self) {
        let paths: Vec<_> = self
            .exceptions()
            .filter(|(_, selected, _)| *selected)
            .map(|(path, _, _)| path.to_owned())
            .collect();
        for path in paths {
            self.selected.remove(&path);
        }
        self.approved.clear();
    }
    /// Direct local targets of selected pages. Keep excluded destinations
    /// visible for review, but never expand an unapproved source.
    pub fn publication_sources(&self) -> BTreeMap<&str, Vec<&str>> {
        let mut sources = BTreeMap::<&str, Vec<&str>>::new();
        for path in &self.selected {
            if self.rule(path) == Some(false) && !self.approved.contains(path) {
                continue;
            }
            for link in &self.pages[path].links {
                if !self.selected.contains(link) {
                    sources
                        .entry(link.as_str())
                        .or_default()
                        .push(path.as_str());
                }
            }
        }
        sources
    }

    pub fn linked(&mut self) {
        let mut queue: Vec<_> = self
            .selected
            .iter()
            .filter(|p| self.rule(p) != Some(false) || self.approved.contains(*p))
            .cloned()
            .collect();
        while let Some(path) = queue.pop() {
            for link in &self.pages[&path].links {
                if self.pages.contains_key(link)
                    && self.rule(link) != Some(false)
                    && self.selected.insert(link.clone())
                {
                    queue.push(link.clone())
                }
            }
        }
    }
    pub fn file_state(&self, path: &str) -> FileState {
        let Some(rev) = self
            .pages
            .get(path)
            .map(|p| &p.rev)
            .or_else(|| self.media.get(path))
        else {
            return FileState::Unavailable;
        };
        match self.comparison().revisions.get(path) {
            None => FileState::New,
            Some(old) if old == rev => FileState::Unchanged,
            _ => FileState::Changed,
        }
    }
    pub fn previously_published(&self, path: &str) -> bool {
        self.comparison().revisions.contains_key(path)
    }
    pub fn rows(&self) -> Vec<(&str, &str, Option<bool>)> {
        self.rows_in(crate::UiLanguage::Ru)
    }
    pub fn rows_in(&self, lang: crate::UiLanguage) -> Vec<(&str, &str, Option<bool>)> {
        let mut rows = vec![];
        let assets = self.assets();
        for p in self.pages.keys().chain(self.media.keys()) {
            if self.rule(p) == Some(false) {
                if self.exception_folder(p).is_some() {
                    let status = if self.approved.contains(p) {
                        lang.text("publish: true · подтверждено", "publish: true · approved")
                    } else if self.selected.contains(p) {
                        lang.text("publish: true · проверить", "publish: true · review")
                    } else {
                        lang.text("publish: true · снято", "publish: true · deselected")
                    };
                    rows.push((p.as_str(), status, Some(self.selected.contains(p))));
                    continue;
                }
                rows.push((p.as_str(), lang.text("Исключено", "Excluded"), None));
                continue;
            }
            if self.media.contains_key(p) && !assets.contains(p) {
                continue;
            }
            let status = match self.file_state(p) {
                FileState::New => lang.text("Новый", "New"),
                FileState::Unchanged => lang.text("Без изменений", "Unchanged"),
                FileState::Changed => lang.text("Изменён", "Changed"),
                FileState::Unavailable => unreachable!(),
            };
            rows.push((
                p,
                status,
                Some(self.selected.contains(p) || assets.contains(p) && !self.omitted.contains(p)),
            ));
        }
        for (p, reason) in &self.blocked {
            rows.push((p, reason, None))
        }
        for p in self.comparison().revisions.keys() {
            if !self.pages.contains_key(p)
                && !self.blocked.contains_key(p)
                && !assets.contains(p)
                && !(self.media.contains_key(p) && self.rule(p) == Some(false))
            {
                rows.push((p, lang.text("Убран", "Removed"), None))
            }
        }
        rows.sort_by_key(|r| {
            if r.1 == lang.text("Изменён", "Changed") {
                0
            } else if r.1 == lang.text("Новый", "New") {
                1
            } else if r.1 == lang.text("Без изменений", "Unchanged") {
                2
            } else {
                3
            }
        });
        rows
    }

    pub fn review(&self, v: &Vault) -> Result<Edition> {
        self.review_with_file_title(v, true)
    }

    /// The file name is optional for a single local copy. Site navigation
    /// and published page titles are independent of this export choice.
    pub fn review_with_file_title(&self, v: &Vault, file_title: bool) -> Result<Edition> {
        let file_title = !self.standalone || file_title;
        let strict = v.workspace()?.strict_line_breaks;
        self.site.validate(&self.selected)?;
        if self
            .exceptions()
            .any(|(_, selected, approved)| selected && !approved)
        {
            return Err("Проверьте заметки с publish: true в исключённых папках".into());
        }
        if !self.standalone && v.rescan(&[])?.is_some() {
            return Err(CHANGED.into());
        }
        let mut html = String::from(EDITION_PREFIX);
        html.push_str(
            r#"<title>Заметки</title><style>
*{box-sizing:border-box}
:root{color-scheme:light dark;--accent:#6746be;--panel:#f6f5f9;--line:#dedce6;--ink:#272531;--paper:#fff}
@media(prefers-color-scheme:dark){:root{--accent:#b9a6ff;--panel:#25242c;--line:#42414d;--ink:#e7e5f0;--paper:#1c1b21}}
body{font:17px/1.65 system-ui,sans-serif;color:var(--ink);background:var(--paper);margin:0 auto;max-width:76rem;padding:2rem;overflow-wrap:anywhere}
h1,h2,h3,h4,h5,h6{line-height:1.24;letter-spacing:-.02em}h1{font-size:1.9em}
a{color:var(--accent);text-underline-offset:.18em}a:focus-visible{outline:2px solid currentColor;outline-offset:3px}
summary{cursor:pointer;font-weight:600;color:var(--accent);padding:.6rem .8rem;border-radius:.45rem}
summary:hover{background:var(--panel)}summary:focus-visible{outline:2px solid currentColor;outline-offset:2px}
.skip{position:absolute;left:1rem;top:1rem;transform:translateY(-200%);background:var(--paper);padding:.6rem;z-index:2}
.skip:focus{transform:none}
.outline{border:1px solid var(--line);border-radius:.55rem;margin:1rem 0;font-size:.93rem}
.outline ul{margin:.2rem .8rem .7rem;list-style:none;padding:0;max-height:42vh;overflow:auto}
.outline a{display:block;text-decoration:none;padding:.25rem .4rem;border-radius:.35rem}
.outline a:hover,.outline a:focus-visible{background:var(--panel);text-decoration:underline}
.level-2{padding-left:.65rem}.level-3{padding-left:1.3rem}.level-4{padding-left:1.95rem}.level-5{padding-left:2.6rem}.level-6{padding-left:3.25rem}
.tag-index{margin-bottom:.75rem;border-bottom:1px solid var(--line);padding-bottom:.5rem}
.tag-index details{margin-left:.5rem;color:var(--accent);overflow-wrap:anywhere}
.tag-index ul{list-style:none;padding:0 0 0 .55rem;margin:.25rem 0;font-size:.92em}
.menu{display:none}nav{display:flex;flex-wrap:wrap;gap:.45rem 1rem;font-size:.95rem}
nav a{padding:.32rem .6rem;border-radius:.42rem;text-decoration:none}
nav a[rel=start]{font-weight:650;background:var(--panel)}nav a:hover,nav a:focus-visible{background:var(--panel);text-decoration:underline}
article{border-top:1px solid var(--line);margin-top:2rem;padding-top:1rem;scroll-margin-top:1rem}
article:target>h1:first-child,article :target{color:var(--accent)}article [id]{scroll-margin-top:2rem}
blockquote,pre,td,th{padding:.55rem .9rem;margin-inline:0}blockquote,pre,th{background:var(--panel)}
blockquote{border-left:3px solid var(--accent)}pre,table{display:block;overflow:auto}
code{font: .92em ui-monospace,Consolas,monospace;background:var(--panel);border-radius:.3em;padding:.1em .3em}pre code{padding:0}
table{border-collapse:collapse}th,td{border:1px solid var(--line)}
.note-embed{border-inline-start:2px solid currentColor;padding-inline:.85em;overflow-wrap:anywhere}section.note-embed{margin-block:1em}span.note-embed{white-space:pre-wrap}
.footnotes{border-top:1px solid var(--line);margin-top:2rem;font-size:.9em}.footnotes li{margin-block:.65rem}.footnotes li>p:last-of-type{display:inline}.footnotes a[role=doc-backlink]{white-space:nowrap}sup:target,.footnotes li:target{background:var(--panel)}
img{max-width:100%;border-radius:.5rem;object-fit:contain}img:not([height]){height:auto}footer{font-size:.87rem;margin-top:2rem;color:var(--ink)}
@media(min-width:54rem){body{display:grid;grid-template-columns:16rem minmax(0,1fr);grid-template-rows:auto 1fr;column-gap:3rem}
body>h1{grid-column:1;grid-row:1;margin:0 0 1rem;font-size:1.4rem}
nav{grid-column:1;grid-row:2;display:block;position:sticky;top:1.5rem;align-self:start;max-height:calc(100vh - 3rem);overflow:auto;padding-right:.8rem;border-right:1px solid var(--line)}
nav a{display:block}main{grid-column:2;grid-row:1/3;min-width:0}article:first-child{margin:0;padding:0;border:0}article:first-child>h1:first-child{margin-top:0}}
@media screen and (max-width:53.99rem){
.menu{display:block;background:var(--panel);border-radius:.45rem}
.menu:not([open])+nav{display:none}
.menu+nav{display:block;max-height:45vh;overflow:auto;padding:.45rem 0;border-bottom:1px solid var(--line)}
.menu+nav a,.outline a{display:block;min-height:44px;padding:.6rem .5rem}
article{margin-top:1rem}footer a{display:inline-block;padding:.55rem .2rem}
table{display:block;overflow-x:auto;max-width:100%}}
@media(max-width:38rem){body{padding:1rem;font-size:16px}}
@media print{
:root{color-scheme:light;--ink:#111;--paper:#fff;--line:#bbb;--panel:#f2f2f2;--accent:#392580}
nav,footer,body>h1,.outline,.menu,.skip{display:none}body{display:block;padding:0;font-size:11pt;max-width:none}
article{border:0;margin:0;padding:0}article+article{break-before:page}h1,h2,h3,h4,h5,h6{break-after:avoid}
pre{white-space:pre-wrap;overflow:visible}table{max-width:100%;display:table;overflow:visible}
tr,figure,img,blockquote{break-inside:avoid}img{max-height:85vh;object-fit:contain}p{orphans:3;widows:3}
}
"#,
        );
        if self.standalone {
            let path = self.selected.first().ok_or("Заметка не выбрана")?;
            if file_title {
                html = html.replace(
                    "<title>Заметки</title>",
                    &format!("<title>{}</title>", esc(title(path))),
                );
            }
            html.push_str("nav,footer,body>h1{display:none}body{display:block}@media screen{body{max-width:52rem}}article{margin:0;padding:0;border:0}</style><body><nav>");
        } else {
            let name = esc(self.site.label());
            html = html.replace("<title>Заметки</title>", &format!("<title>{name}</title>"));
            html.push_str(&format!(
                r##"</style><body><a class="skip" href="#content">Перейти к заметкам</a><h1 id="top" tabindex="-1">{name}</h1><details class="menu"><summary aria-controls="pages">Страницы · {}</summary></details><nav id="pages" aria-label="Страницы">"##,self.selected.len()
            ));
        }
        let mut preview = String::new();
        if !self.standalone {
            preview.push_str(self.site.label());
        }
        let ordered: Vec<_> = self.site.ordered(self.selected.iter()).collect();
        let ids: BTreeMap<_, _> = ordered
            .iter()
            .copied()
            .enumerate()
            .map(|(i, p)| (p, i))
            .collect();
        let tag_position = html.len();
        let mut renderer = article::Renderer::new(self, v, &ids, strict);
        let mut back: BTreeMap<&String, Vec<&String>> = BTreeMap::new();
        for (id, &p) in ordered.iter().enumerate() {
            let start = if id == 0 && self.site.home.is_some() {
                " rel=\"start\""
            } else {
                ""
            };
            if file_title {
                html.push_str(&format!("<a href=\"#p{id}\"{start}>{}</a>", esc(title(p))));
            }
            if html.len() > LIMIT {
                return Err("Размер сайта превышает 32 МиБ".into());
            }
            if self.site.hide_backlinks {
                continue;
            }
            for q in &self.pages[p].links {
                if q != p && ids.contains_key(q) {
                    back.entry(q).or_default().push(p)
                }
            }
        }
        html.push_str(r#"</nav><main id="content" tabindex="-1">"#);
        for (id, &p) in ordered.iter().enumerate() {
            let n = v.read(p)?;
            if self.pages[p].rev != n.rev {
                return Err(CHANGED.into());
            }
            renderer.revisions.insert(p.clone(), n.rev);
            let (_, body) = page_content(&n.text, self.standalone)?;
            html.push_str(&format!("<article id=\"p{id}\">"));
            if file_title {
                html.push_str(&format!("<h1>{}</h1>", esc(title(p))));
                preview.push_str(&format!("\n◆ {}\n", title(p)));
            }
            let (article, text) = renderer.render(p, id, id, &body, None)?;
            html.push_str(&article);
            preview.push_str(&text);
            html.push_str("<footer><a href=\"#top\">К списку</a>");
            if !self.standalone {
                if id > 0 {
                    html.push_str(&format!(
                        " · <a href=\"#p{}\" rel=\"prev\">Назад</a>",
                        id - 1
                    ));
                }
                if id + 1 < ordered.len() {
                    html.push_str(&format!(
                        " · <a href=\"#p{}\" rel=\"next\">Далее</a>",
                        id + 1
                    ));
                }
                if id > 0 && self.site.home.is_some() {
                    html.push_str(" · <a href=\"#p0\">На главную</a>");
                }
            }
            if let Some(from) = back.get(p) {
                html.push_str(" · Обратные ссылки");
                preview.push_str("\nОбратные ссылки");
                for q in from {
                    preview.push_str(&format!(" · {}", title(q)));
                    html.push_str(&format!(
                        " · <a href=\"#p{}\">{}</a>",
                        ids[q],
                        esc(title(q))
                    ))
                }
            }
            html.push_str("</footer></article>");
            if html.len() > LIMIT {
                return Err("Размер сайта превышает 32 МиБ".into());
            }
        }
        html.push_str("</main></body></html>");
        let note_embeds = renderer.note_embeds;
        let linked_embeds = renderer.linked_embeds;
        let article::Renderer {
            hidden,
            revisions,
            tag_index,
            ..
        } = renderer;
        let tag_count = tag_index.groups.len();
        tag_index.insert(&mut html, tag_position, &ordered)?;
        if html.len() > LIMIT {
            return Err("Размер сайта превышает 32 МиБ".into());
        }
        // A renderer change or a formerly ambiguous link can change HTML
        // without changing the revision of any selected source file.
        let output = (!self.standalone).then(|| SavedOutput {
            blake3: blake3::hash(html.as_bytes()).to_hex().to_string(),
            verified_upload: false,
        });
        let previous = self
            .comparison()
            .output
            .as_ref()
            .filter(|o| blake3::Hash::from_hex(&o.blake3).is_ok());
        let html_changed = previous
            .zip(output.as_ref())
            .map(|(old, new)| old.blake3 != new.blake3);
        let previous_output = previous.map(|o| if o.verified_upload { "upload" } else { "local" });
        let removed: Vec<String> = self
            .comparison()
            .revisions
            .keys()
            .filter(|p| !revisions.contains_key(*p))
            .cloned()
            .collect();
        // Only report files materialized in this edition, including embedded images.
        // This local inventory is never appended to the exported HTML.
        let mut changes = String::new();
        let mut added = 0;
        let mut changed = 0;
        if !self.standalone {
            if !self.comparison().revisions.is_empty()
                && strict != self.comparison().strict_line_breaks.unwrap_or(true)
            {
                changes.push_str(if strict {
                    "Включены строгие переносы строк\n"
                } else {
                    "Одиночные переносы строк сохранены\n"
                });
            }
            if self.site != self.comparison().site {
                changes.push_str("Изменены настройки сайта\n");
            }
            for path in &removed {
                changes.push_str(&format!("Не войдёт · {path}\n"));
            }
            for (path, rev) in &revisions {
                match self.comparison().revisions.get(path) {
                    None => {
                        added += 1;
                        changes.push_str(&format!("Добавится · {path}\n"));
                    }
                    Some(old) if old != rev => {
                        changed += 1;
                        changes.push_str(&format!("Изменён · {path}\n"));
                    }
                    _ => {}
                }
            }
            if changes.is_empty() {
                changes.push_str("Состав файлов и их исходные версии не изменились.");
            }
        }
        let mut edition = Edition {
            note_embeds,
            linked_embeds,
            file_title,
            html_changed,
            previous_output,
            added,
            changed,
            changes,
            manifest: Manifest {
                upload: self.old.last_upload(),
                omitted: self.omitted.clone(),
                output,
                strict_line_breaks: Some(strict),
                site: self.site.clone(),
                revisions,
                rules: self.rules.clone(),
            },
            html,
            preview,
            tag_count,
            removed,
            hidden,
        };
        if !self.standalone {
            edition.changes = format!(
                "{}\n{}",
                edition.comparison_label(crate::UiLanguage::Ru),
                edition.changes
            );
        }
        Ok(edition)
    }
    pub fn verify_publication(&self, v: &Vault, edition: &Edition) -> Result<()> {
        if self.standalone || self.selected.is_empty() {
            return Err("Для публикации выберите хотя бы одну заметку".into());
        }
        let dir = v.state_dir("publish", &v.root)?;
        if preferences::read::<Manifest>(&dir)? != self.old || self.review(v)? != *edition {
            return Err(
                "После просмотра изменились файлы или настройки. Обновите публикацию".into(),
            );
        }
        Ok(())
    }

    pub fn remember_publication(&self, v: &Vault, edition: &Edition) -> Result<()> {
        self.remember_upload(v, edition, None)
    }

    pub fn remember_upload(
        &self,
        v: &Vault,
        edition: &Edition,
        address: Option<&str>,
    ) -> Result<()> {
        if self.standalone {
            return Err("Режим экспорта одной заметки".into());
        }
        let dir = v.state_dir("publish", &v.root)?;
        let mut confirmed = edition.manifest.clone();
        let output = confirmed
            .output
            .as_mut()
            .ok_or("Нет версии сайта для подтверждения")?;
        output.verified_upload = true;
        confirmed.upload = Some(PublishedSite {
            url: address.map(site_url).transpose()?,
            digest: Some(output.blake3.clone()),
            strict: confirmed.strict_line_breaks,
            omitted: confirmed.omitted.clone(),
            site: confirmed.site.clone(),
            revisions: confirmed.revisions.clone(),
        });
        preferences::store(&dir, &self.old, &confirmed)
    }

    pub fn export(&self, v: &Vault, edition: &Edition, file: &Path) -> Result<()> {
        self.export_bytes(v, edition, file, "html", edition.html.as_bytes())
    }

    /// The PDF is a local derivative of a single reviewed note. It never
    /// advances the publication manifest or becomes a network payload.
    pub fn check_pdf_output(&self, pdf: &[u8]) -> Result<()> {
        if !self.standalone
            || pdf.len() > PDF_LIMIT
            || !pdf.starts_with(b"%PDF-")
            || !pdf.trim_ascii_end().ends_with(b"%%EOF")
        {
            return Err("Не удалось получить полный PDF заметки".into());
        }
        Ok(())
    }

    pub fn export_pdf(&self, v: &Vault, edition: &Edition, file: &Path, pdf: &[u8]) -> Result<()> {
        self.check_pdf_output(pdf)?;
        self.export_bytes(v, edition, file, "pdf", pdf)
    }

    fn export_bytes(
        &self,
        v: &Vault,
        edition: &Edition,
        file: &Path,
        ext: &str,
        data: &[u8],
    ) -> Result<()> {
        if !file
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
            || file
                .components()
                .any(|c| c.as_os_str().eq_ignore_ascii_case(".obsidian"))
            || file
                .file_name()
                .is_none_or(|s| s.to_string_lossy().contains(':'))
        {
            return Err(format!("Выберите новый файл .{ext}"));
        }
        let parent = file
            .parent()
            .ok_or("Нет папки")?
            .canonicalize()
            .map_err(err)?;
        if parent.starts_with(&v.root)
            || parent
                .components()
                .any(|c| c.as_os_str().eq_ignore_ascii_case(".obsidian"))
        {
            return Err("Выберите папку вне хранилища".into());
        }
        let dir = if self.standalone {
            None
        } else {
            Some(v.state_dir("publish", &v.root)?)
        };
        if let Some(dir) = &dir
            && preferences::read::<Manifest>(dir)? != self.old
        {
            return Err("Список публикации изменился".into());
        }
        if self.review_with_file_title(v, edition.file_title)? != *edition {
            return Err("Изменения после просмотра. Откройте публикацию заново".into());
        }
        let dest = parent.join(file.file_name().ok_or("Нет имени")?);
        // Verify the exact staged file with bounded memory on every platform.
        let verify = |file: &mut fs::File| -> Result<()> {
            use std::io::{Read, Seek};
            file.rewind().map_err(err)?;
            let mut buffer = vec![0; 65536];
            for chunk in data.chunks(buffer.len()) {
                let read = &mut buffer[..chunk.len()];
                file.read_exact(read).map_err(err)?;
                if read != chunk {
                    return Err(format!("Ошибка записи {ext}"));
                }
            }
            if file.metadata().map_err(err)?.len() != data.len() as u64 {
                return Err(format!("Размер {ext} изменился"));
            }
            Ok(())
        };
        #[cfg(windows)]
        {
            use crate::access::stage::{Purpose, Stage};
            let _parent = crate::access::pin_directory(&parent, false)?;
            let mut tmp = Stage::create(&parent, Purpose::Export)?;
            write_bytes(&mut tmp.file, data)?;
            sync_file(&tmp.file)?;
            verify(&mut tmp.file)?;
            tmp.publish(&dest)?;
            tmp.keep = true;
        }
        #[cfg(not(windows))]
        {
            let mut tmp = tempfile::NamedTempFile::new_in(&parent).map_err(err)?;
            write_bytes(&mut tmp, data)?;
            sync_file(tmp.as_file())?;
            verify(tmp.as_file_mut())?;
            crate::access::verify_identity(tmp.path(), tmp.as_file())?;
            tmp.persist_noclobber(dest).map_err(err)?;
        }
        let Some(dir) = dir else { return Ok(()) };
        preferences::store(&dir, &self.old, &edition.manifest)
            .map_err(|e| format!("HTML сохранён, список не обновлён · {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> (tempfile::TempDir, Vault) {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("notes");
        fs::create_dir_all(dir.join("Private")).unwrap();
        for (p, s) in [
            (
                "Index.md",
                "---\npublish: true\nsecret: METADATA\n---\n# Index\n[[Next|Next page]] ![[Private/Deny]] [PRIVATE](Private/Deny.md) %%COMMENT%% ![[test.png]]\n\n<script>JS</script>\n\n[remote](https://example.com)",
            ),
            ("Next.md", "[Other](Other.md) ![[Invalid]]"),
            ("Other.md", "[[Index]]"),
            ("Private/Deny.md", "---\npublish: false\n---\nSECRET"),
            ("Invalid.md", "---\npublish: yes\n---\nBAD"),
            ("Private/Visible.md", "Hello"),
            ("test.png", "image"),
        ] {
            fs::write(dir.join(p), s).unwrap()
        }
        (temp, Vault::open(&dir).unwrap())
    }
    #[test]
    fn local_copy_can_omit_file_title_without_dropping_authored_headings() {
        let (temp, v) = sample();
        let n = v.read("Index.md").unwrap();
        let plan = v.note_export(&n.path, &n.rev).unwrap();
        let normal = plan.review(&v).unwrap();
        let without = plan.review_with_file_title(&v, false).unwrap();
        assert_eq!(normal.html().matches("<h1").count(), 2);
        assert_eq!(without.html().matches("<h1").count(), 1);
        assert!(normal.preview.contains("◆ Index"));
        assert!(!without.preview.contains("◆ Index"));
        assert!(without.preview.contains("Index"));
        assert!(!without.html().contains("<title>Index</title>"));
        assert!(!without.html().contains("METADATA"));
        let dest = temp.path().join("copy.html");
        plan.export(&v, &without, &dest).unwrap();
        assert_eq!(fs::read_to_string(dest).unwrap(), without.html());
        let site = v.publication().unwrap();
        assert!(site.review(&v).unwrap() == site.review_with_file_title(&v, false).unwrap());
        assert_eq!(v.read("Index.md").unwrap().rev, n.rev);
        fs::write(temp.path().join("notes/Index.md"), "external").unwrap();
        let stale = temp.path().join("stale.html");
        assert!(plan.export(&v, &without, &stale).is_err());
        assert!(!stale.exists());
    }

    #[test]
    fn nested_heading_embed_stops_before_the_next_list_item() {
        let temp = tempfile::tempdir().unwrap();
        for (path, body) in [
            ("A.md", "![[B#Quoted]]\n\n![[B#Item]]"),
            (
                "B.md",
                "> # Quoted\n> FirstInside\n\nOutsideQuote\n\n- # Item\n  SecondInside\n- OutsideItem",
            ),
        ] {
            fs::write(
                temp.path().join(path),
                format!("---\npublish: true\n---\n{body}"),
            )
            .unwrap();
        }
        let v = Vault::open(temp.path()).unwrap();
        let plan = v.publication().unwrap();
        let edition = plan.review(&v).unwrap();
        assert_eq!(edition.note_embeds, 2);
        let html = edition.html();
        for (marker, outside) in [
            ("FirstInside", "OutsideQuote"),
            ("SecondInside", "OutsideItem"),
        ] {
            let mut pieces = html
                .split("<section class=\"note-embed\">")
                .skip(1)
                .filter_map(|s| s.split_once("</section>").map(|(body, _)| body));
            assert!(pieces.any(|s| s.contains(marker) && !s.contains(outside)));
        }
    }

    #[test]
    fn edition_embeds_only_selected_sections_and_breaks_cycles() {
        let temp = tempfile::tempdir().unwrap();
        let write = |path: &str, body: &str| {
            fs::write(
                temp.path().join(path),
                format!("---\npublish: true\n---\n{body}"),
            )
            .unwrap()
        };
        write(
            "A.md",
            "![[B#Part]]\n\n![[B#^anchor]]\n\n![[B#Missing]]\n\n![[Hidden]]\n\n![[C]]",
        );
        write(
            "B.md",
            "# Part\nIncluded **bold** %%Private%%\n\n![[A]]\n\n# Else\nOutside\n\nTarget ^anchor\n\nAfter",
        );
        write("C.md", "Entire note\n\n![[A]]");
        fs::write(
            temp.path().join("Hidden.md"),
            "---\npublish: false\n---\nSecret",
        )
        .unwrap();
        let v = Vault::open(temp.path()).unwrap();
        let plan = v.publication().unwrap();
        let edition = plan.review(&v).unwrap();
        assert_eq!(
            edition.note_embeds,
            edition
                .html()
                .matches("<section class=\"note-embed\">")
                .count()
        );
        assert!(edition.linked_embeds >= 3);
        let first = edition
            .html()
            .split_once("<article id=\"p0\">")
            .unwrap()
            .1
            .split_once("</article>")
            .unwrap()
            .0;
        assert_eq!(first.matches("<section class=\"note-embed\">").count(), 3);
        assert!(first.contains("Included <strong>bold</strong>"));
        assert!(first.contains("Target"));
        assert!(first.contains("Entire note"));
        for forbidden in [
            "Outside",
            "After",
            "Private",
            "Secret",
            "^anchor",
            "id=\"p1-r",
        ] {
            assert!(!first.contains(forbidden), "{forbidden}");
        }
        let source = v.read("A.md").unwrap();
        let local = v
            .note_export("A.md", &source.rev)
            .unwrap()
            .review(&v)
            .unwrap();
        assert!(!local.html().contains("Included"));
        assert!(!local.html().contains("Entire note"));
        write("B.md", "Changed");
        assert!(plan.review(&v).is_err());
    }

    #[test]
    fn embedded_section_uses_external_footnotes_without_copying_other_rows() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("A.md"),
            "---\npublish: true\n---\n![[B#Part]]",
        )
        .unwrap();
        fs::write(
            temp.path().join("B.md"),
            concat!(
                "---\npublish: true\n---\n",
                "[^early]: Earlier explanation\n\n",
                "# Part\nText[^early] and again[^EARLY]. More[^late]. \x60[^unused]\x60\n\n",
                "# Other\nNeighbouring text\n\n",
                "[^late]: Later **explanation** with [^child]. %%hidden%%\n",
                "  Continuation\n",
                "Unrelated paragraph\n\n",
                "[^child]: Nested [private](Hidden.md) [^late]\n\n",
                "[^unused]: Unused explanation\n",
            ),
        )
        .unwrap();
        fs::write(
            temp.path().join("Hidden.md"),
            "---\npublish: false\n---\nPrivate content",
        )
        .unwrap();
        let v = Vault::open(temp.path()).unwrap();
        let edition = v.publication().unwrap().review(&v).unwrap();
        let article = edition
            .html()
            .split_once("<article id=\"p0\">")
            .unwrap()
            .1
            .split_once("</article>")
            .unwrap()
            .0;
        assert_eq!(article.matches("role=\"doc-noteref\"").count(), 5);
        assert_eq!(article.matches("role=\"doc-backlink\"").count(), 5);
        assert_eq!(article.matches("Earlier explanation").count(), 1);
        for included in [
            "Later <strong>explanation</strong>",
            "Continuation",
            "Nested",
            "[Ссылка скрыта]",
        ] {
            assert!(article.contains(included), "{included}");
        }
        for excluded in [
            "Neighbouring text",
            "Unrelated paragraph",
            "Unused explanation",
            "hidden",
            "Hidden.md",
            "Private content",
        ] {
            assert!(!article.contains(excluded), "{excluded}");
        }
    }

    #[test]
    fn embedded_reference_links_keep_source_context_and_publication_rules() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("A.md"),
            "---\npublish: true\n---\n![[B#Part]]\n\n[where]: Hidden.md",
        )
        .unwrap();
        fs::write(
            temp.path().join("B.md"),
            concat!(
                "---\npublish: true\n---\n",
                "# Part\n[return][WHERE] and [sensitive][private] ![photo][pic]\n\n",
                "# Other\n[where]: A.md\n[private]: Hidden.md\n[pic]: photo.png\n",
            ),
        )
        .unwrap();
        fs::write(temp.path().join("photo.png"), "image").unwrap();
        fs::write(
            temp.path().join("Hidden.md"),
            "---\npublish: false\n---\nPrivate content",
        )
        .unwrap();
        let v = Vault::open(temp.path()).unwrap();
        let edition = v.publication().unwrap().review(&v).unwrap();
        let article = edition
            .html()
            .split_once("<article id=\"p0\">")
            .unwrap()
            .1
            .split_once("</article>")
            .unwrap()
            .0;
        assert!(article.contains("<a href=\"#p0\">return</a>"));
        assert!(article.contains("data:image/png;base64,"));
        assert!(article.contains("[Ссылка скрыта]"));
        assert!(!article.contains("sensitive"));
        assert!(!article.contains("Hidden.md"));
    }

    #[test]
    fn repeated_note_embeds_have_independent_footnote_targets() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("A.md"),
            "---\npublish: true\n---\n![[B]]\n\n![[B]]",
        )
        .unwrap();
        fs::write(
            temp.path().join("B.md"),
            "---\npublish: true\n---\nText[^a]\n\n[^a]: Example",
        )
        .unwrap();
        let v = Vault::open(temp.path()).unwrap();
        let edition = v.publication().unwrap().review(&v).unwrap();
        for id in [1, 3, 4] {
            for target in ["fn1", "ref1-1"] {
                let key = format!("p{id}-{target}");
                assert_eq!(edition.html().matches(&format!("id=\"{key}\"")).count(), 1);
                assert!(edition.html().contains(&format!("href=\"#{key}\"")));
            }
        }
    }

    #[test]
    fn export_numbers_notes_per_article_and_keeps_private_destinations_out() {
        let temp = tempfile::tempdir().unwrap();
        for path in ["A.md", "B.md"] {
            fs::write(
                temp.path().join(path),
                concat!(
                    "---\npublish: true\n---\n",
                    "One[^same] two^[inline **bold**] again[^same].\n\n",
                    "Literal \x60^[code]\x60 and %% ^[secret] %% text.\n\n",
                    "[^same]: Named *emphasis* [private](Hidden.md)\n  Continuation.\n\n",
                    "    Second paragraph."
                ),
            )
            .unwrap();
        }
        fs::write(
            temp.path().join("Hidden.md"),
            "---\npublish: false\n---\nsecret",
        )
        .unwrap();
        let v = Vault::open(temp.path()).unwrap();
        let site = v.publication().unwrap().review(&v).unwrap();
        for page in [0, 1] {
            for anchor in ["fn1", "ref1-1", "ref1-2", "fn2", "ref2-1"] {
                let key = format!("p{page}-{anchor}");
                assert_eq!(site.html.matches(&format!("id=\"{key}\"")).count(), 1);
                assert!(site.html.contains(&format!("href=\"#{key}\"")));
            }
        }
        for expected in [
            "<strong>bold</strong>",
            "<em>emphasis</em>",
            "Continuation.",
            "Second paragraph.",
            "<code>^[code]</code>",
        ] {
            assert!(site.html.contains(expected), "{expected}");
        }
        for private in ["secret", "private", "Hidden.md", "[^ck-"] {
            assert!(!site.html.contains(private), "{private}");
        }
        let note = v.read("A.md").unwrap();
        let copy = v
            .note_export(&note.path, &note.rev)
            .unwrap()
            .review(&v)
            .unwrap();
        assert!(copy.preview.contains("One[1] two[2] again[1]"));
        assert!(copy.preview.contains("[1] Named emphasis"));
        assert!(copy.preview.contains("[2] inline bold"));
        assert!(!copy.html.contains("secret"));
    }

    #[test]
    fn export_picture_sizes_are_bounded_and_captions_escaped() {
        let (_temp, v) = sample();
        fs::write(
            v.root.join("Index.md"),
            "![A & B|160x90](test.png)\n\n![[test.png|240]]\n\n![0](test.png)",
        )
        .unwrap();
        let note = v.read("Index.md").unwrap();
        let copy = v
            .note_export(&note.path, &note.rev)
            .unwrap()
            .review(&v)
            .unwrap();
        assert!(
            copy.html
                .contains("<img width=\"160\" height=\"90\" alt=\"A &amp; B\"")
        );
        assert!(copy.html.contains("<img width=\"240\" alt=\"\""));
        assert!(!copy.html.contains("width=\"0\""));
        assert_eq!(
            image_attributes("a\" onclick=\"b|20", "x.png"),
            "width=\"20\" alt=\"a&quot; onclick=&quot;b\" "
        );
        assert!(!image_attributes("999999x1", "x.png").contains("width="));
    }

    #[test]
    fn tree_publication_keeps_previous_choices_and_respects_exclusions() {
        let (_temp, v) = sample();
        let mut p = v.publication().unwrap();
        assert!(p.include_note("Next.md"));
        assert!(p.include_note("Next.md"));
        assert!(p.selected_notes().any(|name| name == "Index.md"));
        assert!(!p.include_note("Private/Deny.md"));
        assert!(!p.include_note("Invalid.md"));
        assert!(!p.include_note("test.png"));
        p.cycle("Private");
        p.cycle("Private");
        assert!(!p.include_note("Private/Visible.md"));
        assert!(p.selected_notes().any(|name| name == "Next.md"));
        assert!(!p.review(&v).unwrap().html().contains("SECRET"));
    }

    #[test]
    fn selection_and_privacy() {
        let (_temp, v) = sample();
        let mut p = v.publication().unwrap();
        assert_eq!(p.review(&v).unwrap().files(), 2);
        p.linked();
        p.cycle("Private");
        let e = p.review(&v).unwrap();
        assert_eq!(e.files(), 5);
        for s in [
            "SECRET",
            "PRIVATE",
            "Deny",
            "COMMENT",
            "METADATA",
            "BAD",
            "Invalid",
            "<script>",
            "example.com",
        ] {
            assert!(!e.html.contains(s), "{s}")
        }
        for s in [
            "Next page",
            "Обратные ссылки",
            "data:image/png;base64,",
            "Hello",
        ] {
            assert!(e.html.contains(s), "{s}")
        }
        p.cycle("Private");
        p.toggle("test.png");
        let e = p.review(&v).unwrap();
        assert_eq!(e.files(), 3);
        assert!(!e.html.contains("Hello") && !e.html.contains("base64,"));
    }
    #[test]
    fn new_file_only_and_manifest() {
        let (temp, v) = sample();
        let p = v.publication().unwrap();
        let e = p.review(&v).unwrap();
        let out = temp.path().join("index.html");
        assert!(p.export(&v, &e, &v.root.join("out.html")).is_err());
        p.export(&v, &e, &out).unwrap();
        assert_eq!(fs::read_to_string(&out).unwrap(), e.html);
        assert!(p.export(&v, &e, &temp.path().join("stale.html")).is_err());
        let mut p = v.publication().unwrap();
        assert!(
            p.rows()
                .contains(&("Index.md", "Без изменений", Some(true)))
        );
        p.toggle("Index.md");
        let removed = p.review(&v).unwrap();
        assert_eq!(removed.removed, ["Index.md", "test.png"]);
        assert!(p.export(&v, &removed, &out).is_err());
        assert_eq!(fs::read_to_string(out).unwrap(), e.html);
        fs::write(v.root.join("Index.md"), "Changed").unwrap();
        assert!(
            v.publication()
                .unwrap()
                .rows()
                .contains(&("Index.md", "Изменён", Some(true)))
        );
    }
    #[test]
    fn code_and_escaped_markers_do_not_expose_private_text_or_links() {
        let (_temp, v) = sample();
        let body = concat!(
            "---\npublish: true\n---\n",
            "Before \x60%%\x60 #public\n\n",
            "%% HIDEME [[Next]] ![[test.png]] #internal\nsecond line %%\n\n",
            "~~~text\n%%\n~~~\n\n",
            "\\%% public %% PRIVATE %% \\%% after",
        );
        fs::write(v.root.join("Index.md"), body).unwrap();
        let mut plan = v.publication().unwrap();
        assert!(plan.publication_sources().is_empty());
        plan.linked();
        let note = v.read("Index.md").unwrap();
        let single = v.note_export("Index.md", &note.rev).unwrap();
        for edition in [plan.review(&v).unwrap(), single.review(&v).unwrap()] {
            assert_eq!(edition.files(), 1);
            for text in [edition.html(), &edition.preview] {
                for secret in ["HIDEME", "PRIVATE", "internal", "second line", "test.png"] {
                    assert!(!text.contains(secret), "{secret}");
                }
                assert!(text.contains("Before") && text.contains("after"));
            }
        }
        assert!(content("\x60%%\x60 %% unclosed").is_err());
        assert_eq!(content("a%%приватно\nещё%%b").unwrap().1, "a\nb");
        assert_eq!(content("left \\%% right").unwrap().1, "left \\%% right");
    }

    #[test]
    fn stage_publication_separates_offline_choices_and_network_exclusions() {
        use crate::launch::PublicationEdit;
        let (temp, v) = sample();
        let mut plan = v.publication().unwrap();
        plan.toggle("test.png");
        let uploaded = plan.review(&v).unwrap();
        plan.remember_upload(&v, &uploaded, Some("https://example.org/"))
            .unwrap();
        let mut offline = v.publication().unwrap();
        assert_eq!(offline.review(&v).unwrap().files(), 1);
        offline.toggle("test.png");
        assert!(offline.include_note("Other.md"));
        let edition = offline.review(&v).unwrap();
        offline
            .export(&v, &edition, &temp.path().join("offline.html"))
            .unwrap();
        let stage = |edit| {
            let mut p = v.publication().unwrap();
            p.stage_publication(edit).unwrap();
            p.review(&v).unwrap()
        };
        let add = stage(PublicationEdit::Add("Next.md".into()));
        assert_eq!(add.sources().collect::<Vec<_>>(), ["Index.md", "Next.md"]);
        assert_eq!(add.previous_output, Some("upload"));
        assert_eq!(add.added, 1);
        let all = stage(PublicationEdit::Changes);
        assert_eq!(all.sources().collect::<Vec<_>>(), ["Index.md", "Other.md"]);
        let removed = stage(PublicationEdit::Remove("Index.md".into()));
        assert_eq!(removed.files(), 0);
        assert_eq!(removed.removed, ["Index.md"]);
        assert!(
            v.publication()
                .unwrap()
                .stage_publication(PublicationEdit::Add("Private/Deny.md".into()))
                .is_err()
        );
        assert_eq!(v.published_site().unwrap().unwrap().files().len(), 1);
    }

    #[test]
    fn upload_survives_local_exports_and_tracks_the_reviewed_site() {
        let (temp, v) = sample();
        let mut plan = v.publication().unwrap();
        assert!(plan.include_note("Next.md"));
        plan.configure(Site {
            home: Some("Next.md".into()),
            ..Default::default()
        })
        .unwrap();
        let edition = plan.review(&v).unwrap();
        let url = "https://example.org/";
        plan.remember_upload(&v, &edition, Some(url)).unwrap();
        let site = v.published_site().unwrap().unwrap();
        assert_eq!(
            site.page_url("Next.md").unwrap(),
            "https://example.org/index.html#p0"
        );
        assert_eq!(
            site.page_url("Index.md").unwrap(),
            "https://example.org/index.html#p1"
        );
        assert!(site.page_url("test.png").is_err());
        assert!(v.publication_changes().unwrap().is_empty());

        let mut local = v.publication().unwrap();
        assert!(local.include_note("Other.md"));
        let preview = local.review(&v).unwrap();
        local
            .export(&v, &preview, &temp.path().join("offline.html"))
            .unwrap();
        assert!(
            v.published_site()
                .unwrap()
                .unwrap()
                .page_url("Other.md")
                .is_err()
        );
        let changes = v.publication_changes().unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(
            (changes[0].path.as_str(), changes[0].status),
            ("Other.md", "new")
        );
        assert!(local.remember_removal(&v, url).is_err());
        let current = v.publication().unwrap();
        current
            .remember_removal(&v, "https://other.example.org/")
            .unwrap();
        assert!(v.published_site().unwrap().is_some());
        current.remember_removal(&v, url).unwrap();
        assert!(v.published_site().unwrap().is_none());
        assert!(
            v.publication_changes()
                .unwrap()
                .iter()
                .all(|change| change.status == "new")
        );
    }

    #[test]
    fn source_changes_and_rendered_changes_are_independent() {
        let (temp, v) = sample();
        let plan = v.publication().unwrap();
        let initial = plan.review(&v).unwrap();
        assert_eq!(initial.html_changed, None);
        plan.export(&v, &initial, &temp.path().join("first.html"))
            .unwrap();
        let plan = v.publication().unwrap();
        let again = plan.review(&v).unwrap();
        assert_eq!(again.previous_output, Some("local"));
        assert_eq!(again.html_changed, Some(false));
        plan.remember_publication(&v, &again).unwrap();
        let mut plan = v.publication().unwrap();
        let same = plan.review(&v).unwrap();
        assert_eq!(same.previous_output, Some("upload"));
        assert_eq!(same.html_changed, Some(false));
        plan.old.output.as_mut().unwrap().blake3 = "0".repeat(64);
        let rebuilt = plan.review(&v).unwrap();
        assert_eq!(rebuilt.changed, 0);
        assert_eq!(rebuilt.html_changed, Some(true));
        plan.old.output = None;
        assert_eq!(plan.review(&v).unwrap().html_changed, None);
    }

    #[test]
    fn stale_and_excluded() {
        let (temp, v) = sample();
        let p = v.publication().unwrap();
        let e = p.review(&v).unwrap();
        fs::write(v.root.join("test.png"), "changed").unwrap();
        let out = temp.path().join("out.html");
        assert!(p.export(&v, &e, &out).is_err());
        assert!(!out.exists());
        fs::write(v.root.join("Index.md"), "---\npublish: false\n---\nsecret").unwrap();
        assert!(p.review(&v).is_err());
        assert!(content("%% hidden").is_err());
    }
}
