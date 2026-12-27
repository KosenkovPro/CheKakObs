//! Self-contained offline editions. No web service, scripts or source file writes.
use super::*;
use base64::prelude::*;
use pulldown_cmark::{Event, Options, Parser, Tag, html};
use serde::Deserialize;
use std::collections::BTreeMap;

type Paths = BTreeSet<String>;

pub const EDITION_LIMIT: usize = 32 << 20;
pub const EDITION_PREFIX: &str = r#"<!doctype html><html lang="ru"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">"#;
#[derive(Default, Serialize, Deserialize, PartialEq, Eq)]
struct Manifest {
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
}
impl Site {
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
    headings: Vec<references::Heading>,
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
        references::heading_range(&self.headings, part).map(|range| range.start)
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
    manifest: Manifest,
    html: String,
    pub preview: String,
    pub removed: Vec<String>,
    pub added: usize,
    pub changed: usize,
    pub changes: String,
    pub hidden: usize,
}
impl Edition {
    pub fn strict_line_breaks(&self) -> bool {
        self.manifest.strict_line_breaks.unwrap_or(true)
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
    let mut visible = String::new();
    let mut comment = false;
    for chunk in body.split("%%") {
        if !comment {
            visible.push_str(chunk)
        }
        comment = !comment;
    }
    if !comment {
        return Err("Незакрытый комментарий".into());
    }
    Ok((auto, visible))
}
fn parser(body: &str) -> Parser<'_> {
    Parser::new_ext(
        body,
        Options::ENABLE_WIKILINKS
            | Options::ENABLE_TABLES
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_STRIKETHROUGH,
    )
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
        let (_, body) = page_content(&note.text, true)?;
        let mut media = BTreeMap::new();
        for event in parser(&body) {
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
            headings: references::outline(&body),
            blocks: block_rows(&body),
        };
        Ok(Plan {
            standalone: true,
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
            site: old.site.clone(),
            rules: old.rules.clone(),
            old,
            pages: BTreeMap::new(),
            blocked: BTreeMap::new(),
            media: BTreeMap::new(),
            selected: Paths::new(),
            omitted: Paths::new(),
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
                let links: Paths = parser(&body)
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
                    headings: references::outline(&body),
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
        self.pages.iter().filter_map(|(path, page)| {
            (page.auto && self.rule(path) == Some(false)).then(|| {
                (
                    path.as_str(),
                    self.selected.contains(path),
                    self.approved.contains(path),
                )
            })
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
        self.folders.iter().map(|p| {
            (
                p.as_str(),
                match self.rules.get(p) {
                    Some(true) => "Включать",
                    Some(false) => "Исключать",
                    None => "Авто",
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
        match self.old.revisions.get(path) {
            None => FileState::New,
            Some(old) if old == rev => FileState::Unchanged,
            _ => FileState::Changed,
        }
    }
    pub fn previously_published(&self, path: &str) -> bool {
        self.old.revisions.contains_key(path)
    }
    pub fn rows(&self) -> Vec<(&str, &str, Option<bool>)> {
        let mut rows = vec![];
        let assets = self.assets();
        for p in self.pages.keys().chain(self.media.keys()) {
            if self.rule(p) == Some(false) {
                if self.exception_folder(p).is_some() {
                    let status = if self.approved.contains(p) {
                        "publish: true · подтверждено"
                    } else if self.selected.contains(p) {
                        "publish: true · проверить"
                    } else {
                        "publish: true · снято"
                    };
                    rows.push((p.as_str(), status, Some(self.selected.contains(p))));
                    continue;
                }
                rows.push((p.as_str(), "Исключено", None));
                continue;
            }
            if self.media.contains_key(p) && !assets.contains(p) {
                continue;
            }
            let status = match self.file_state(p) {
                FileState::New => "Новый",
                FileState::Unchanged => "Без изменений",
                FileState::Changed => "Изменён",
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
        for p in self.old.revisions.keys() {
            if !self.pages.contains_key(p)
                && !self.blocked.contains_key(p)
                && !assets.contains(p)
                && !(self.media.contains_key(p) && self.rule(p) == Some(false))
            {
                rows.push((p, "Убран", None))
            }
        }
        rows.sort_by_key(|r| match r.1 {
            "Изменён" => 0,
            "Новый" => 1,
            "Без изменений" => 2,
            _ => 3,
        });
        rows
    }

    pub fn review(&self, v: &Vault) -> Result<Edition> {
        const CHANGED: &str = "Файлы изменились. Откройте публикацию заново";
        const LIMIT: usize = EDITION_LIMIT;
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
.menu{display:none}nav{display:flex;flex-wrap:wrap;gap:.45rem 1rem;font-size:.95rem}
nav a{padding:.32rem .6rem;border-radius:.42rem;text-decoration:none}
nav a[rel=start]{font-weight:650;background:var(--panel)}nav a:hover,nav a:focus-visible{background:var(--panel);text-decoration:underline}
article{border-top:1px solid var(--line);margin-top:2rem;padding-top:1rem;scroll-margin-top:1rem}
article:target>h1:first-child,article :target{color:var(--accent)}article [id]{scroll-margin-top:2rem}
blockquote,pre,td,th{padding:.55rem .9rem;margin-inline:0}blockquote,pre,th{background:var(--panel)}
blockquote{border-left:3px solid var(--accent)}pre,table{display:block;overflow:auto}
code{font: .92em ui-monospace,Consolas,monospace;background:var(--panel);border-radius:.3em;padding:.1em .3em}pre code{padding:0}
table{border-collapse:collapse}th,td{border:1px solid var(--line)}
img{max-width:100%;height:auto;border-radius:.5rem}footer{font-size:.87rem;margin-top:2rem;color:var(--ink)}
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
            html = html.replace(
                "<title>Заметки</title>",
                &format!("<title>{}</title>", esc(title(path))),
            );
            html.push_str("nav,footer,body>h1{display:none}body{display:block;max-width:52rem}article{margin:0;padding:0;border:0}</style><body><nav>");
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
        let mut hidden = 0;
        let mut revisions = BTreeMap::new();
        let ordered: Vec<_> = self
            .site
            .home
            .iter()
            .chain(
                self.selected
                    .iter()
                    .filter(|p| Some(*p) != self.site.home.as_ref()),
            )
            .collect();
        let ids: BTreeMap<_, _> = ordered
            .iter()
            .copied()
            .enumerate()
            .map(|(i, p)| (p, i))
            .collect();
        let mut back: BTreeMap<&String, Vec<&String>> = BTreeMap::new();
        for (id, &p) in ordered.iter().enumerate() {
            let start = if id == 0 && self.site.home.is_some() {
                " rel=\"start\""
            } else {
                ""
            };
            html.push_str(&format!("<a href=\"#p{id}\"{start}>{}</a>", esc(title(p))));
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
            revisions.insert(p.clone(), n.rev);
            let (_, body) = page_content(&n.text, self.standalone)?;
            html.push_str(&format!("<article id=\"p{id}\"><h1>{}</h1>", esc(title(p))));
            preview.push_str(&format!("\n◆ {}\n", title(p)));
            let mut input = parser(&body).into_offset_iter();
            let mut cursor = LineCursor::default();
            let mut anchors = self.pages[p]
                .blocks
                .values()
                .copied()
                .chain(self.pages[p].headings.iter().map(|h| h.row))
                .collect::<BTreeSet<_>>();
            let mut events = vec![];
            let mut outline = ArticleOutline::default();
            let mut size = html.len();
            while let Some((mut e, span)) = input.next() {
                if !anchors.is_empty()
                    && matches!(
                        e,
                        Event::Start(
                            Tag::Heading { .. }
                                | Tag::Paragraph
                                | Tag::CodeBlock(_)
                                | Tag::BlockQuote(_)
                                | Tag::Table(_)
                        ) | Event::Text(_)
                    )
                {
                    let row = cursor.at(&body, span.start);
                    if anchors.remove(&row) {
                        if let Event::Start(Tag::Heading {
                            level, id: anchor, ..
                        }) = &mut e
                        {
                            *anchor = Some(format!("p{id}-r{row}").into());
                            if !self.standalone && !self.site.hide_outline {
                                outline.current = Some((row, *level as usize, String::new()));
                            }
                        } else {
                            events.push(Event::Html(
                                format!("<span id=\"p{id}-r{row}\"></span>").into(),
                            ));
                        }
                    }
                }
                match e {
                    Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                        let mut depth = 1;
                        let mut label = String::new();
                        for (inner, _) in input.by_ref() {
                            match inner {
                                Event::Start(_) => depth += 1,
                                Event::End(_) => depth -= 1,
                                Event::Text(t) | Event::Code(t) => label.push_str(&t),
                                Event::SoftBreak if strict => label.push(' '),
                                Event::SoftBreak | Event::HardBreak => label.push('\n'),
                                _ => {}
                            }
                            if depth == 0 {
                                break;
                            }
                        }
                        let dest = target(v, p, &dest_url);
                        let snippet = if let Some(ref q) = dest
                            && let Some(i) = ids.get(q)
                        {
                            if label.is_empty() || label == dest_url.as_ref() {
                                label = title(q).into()
                            }
                            outline.text(&label);
                            preview.push_str(&label);
                            let suffix = self.pages[q]
                                .fragment(&dest_url)
                                .map(|r| format!("-r{r}"))
                                .unwrap_or_default();
                            format!(
                                "<a href=\"#p{i}{suffix}\">{}</a>",
                                esc(&label).replace('\n', "<br>")
                            )
                        } else if let Some(ref q) = dest
                            && self.rule(q) != Some(false)
                            && !self.omitted.contains(q)
                            && let Some(rev) = self.media.get(q)
                        {
                            let data = v.image_bytes(q)?;
                            if &v.revision(q, &data) != rev {
                                return Err(CHANGED.into());
                            }
                            revisions.insert(q.clone(), rev.clone());
                            outline.text("[Изображение]");
                            preview.push_str(&format!("[Изображение · {q}]"));
                            format!(
                                "<img alt=\"\" src=\"data:image/{};base64,{}\">",
                                mime(q).ok_or(CHANGED)?,
                                BASE64_STANDARD.encode(data)
                            )
                        } else {
                            hidden += 1;
                            if self.standalone && !label.is_empty() {
                                preview.push_str(&label);
                                esc(&label).replace('\n', "<br>")
                            } else {
                                outline.text("[Ссылка скрыта]");
                                preview.push_str("[Ссылка скрыта]");
                                "<i>[Ссылка скрыта]</i>".into()
                            }
                        };
                        size += snippet.len();
                        if size > LIMIT {
                            return Err("Размер сайта превышает 32 МиБ".into());
                        }
                        events.push(Event::Html(snippet.into()));
                    }
                    Event::Html(_) | Event::InlineHtml(_) => {
                        hidden += 1;
                    }
                    Event::SoftBreak | Event::HardBreak => {
                        outline.text(" ");
                        if strict && matches!(e, Event::SoftBreak) {
                            preview.push(' ');
                            events.push(Event::Text(" ".into()));
                        } else {
                            preview.push('\n');
                            events.push(Event::HardBreak);
                        }
                    }
                    other => {
                        match &other {
                            Event::Text(s) | Event::Code(s) => {
                                outline.text(s);
                                preview.push_str(s);
                            }
                            Event::End(pulldown_cmark::TagEnd::Heading(_)) => {
                                outline.finish(id);
                                preview.push('\n');
                            }
                            Event::End(
                                pulldown_cmark::TagEnd::Paragraph | pulldown_cmark::TagEnd::Item,
                            ) => preview.push('\n'),
                            _ => {}
                        }
                        events.push(other)
                    }
                }
            }
            outline.append(&mut html);
            html::push_html(&mut html, events.into_iter());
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
        if html.len() > LIMIT {
            return Err("Размер сайта превышает 32 МиБ".into());
        }
        let removed: Vec<String> = self
            .old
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
            if !self.old.revisions.is_empty()
                && strict != self.old.strict_line_breaks.unwrap_or(true)
            {
                changes.push_str(if strict {
                    "Включены строгие переносы строк\n"
                } else {
                    "Одиночные переносы строк сохранены\n"
                });
            }
            if self.site != self.old.site {
                changes.push_str("Изменены настройки сайта\n");
            }
            for path in &removed {
                changes.push_str(&format!("Не войдёт · {path}\n"));
            }
            for (path, rev) in &revisions {
                match self.old.revisions.get(path) {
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
        Ok(Edition {
            added,
            changed,
            changes,
            manifest: Manifest {
                strict_line_breaks: Some(strict),
                site: self.site.clone(),
                revisions,
                rules: self.rules.clone(),
            },
            html,
            preview,
            removed,
            hidden,
        })
    }
    pub fn export(&self, v: &Vault, edition: &Edition, file: &Path) -> Result<()> {
        if file.extension().and_then(|e| e.to_str()) != Some("html")
            || file.to_string_lossy().contains(".obsidian")
            || file
                .file_name()
                .is_none_or(|s| s.to_string_lossy().contains(':'))
        {
            return Err("Выберите новый файл .html".into());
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
        if self.review(v)? != *edition {
            return Err("Изменения после просмотра. Откройте публикацию заново".into());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(&parent).map_err(err)?;
        write_bytes(&mut tmp, edition.html.as_bytes())?;
        sync_file(tmp.as_file())?;
        if fs::read(tmp.path()).map_err(err)? != edition.html.as_bytes() {
            return Err("Ошибка записи HTML".into());
        }
        tmp.persist_noclobber(parent.join(file.file_name().ok_or("Нет имени")?))
            .map_err(err)?;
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
