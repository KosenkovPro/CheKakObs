//! Self-contained offline editions. No web service, scripts or source file writes.
use super::*;
use base64::prelude::*;
use pulldown_cmark::{Event, Options, Parser, Tag, html};
use serde::Deserialize;
use std::collections::BTreeMap;

type Paths = BTreeSet<String>;
#[derive(Default, Serialize, Deserialize, PartialEq, Eq)]
struct Manifest {
    revisions: BTreeMap<String, String>,
    rules: BTreeMap<String, bool>,
}
struct Page {
    rev: String,
    auto: bool,
    links: Paths,
}
pub struct Plan {
    old: Manifest,
    pages: BTreeMap<String, Page>,
    blocked: BTreeMap<String, String>,
    media: BTreeMap<String, String>,
    rules: BTreeMap<String, bool>,
    selected: Paths,
    omitted: Paths,
    folders: Paths,
}
#[derive(PartialEq, Eq)]
pub struct Edition {
    manifest: Manifest,
    html: String,
    pub preview: String,
    pub removed: Vec<String>,
    pub hidden: usize,
}
impl Edition {
    pub fn bytes(&self) -> usize {
        self.html.len()
    }
    pub fn files(&self) -> usize {
        self.manifest.revisions.len()
    }
}
fn content(text: &str) -> Result<(bool, String)> {
    let mut auto = false;
    for f in properties::fields(text)? {
        if f.key.eq_ignore_ascii_case("publish") {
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
    if url.contains(':') || url.starts_with("//") {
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
    pub fn publication(&self) -> Result<Plan> {
        let old: Manifest = preferences::read(&self.state_dir("publish", &self.root)?)?;
        let mut plan = Plan {
            rules: old.rules.clone(),
            old,
            pages: BTreeMap::new(),
            blocked: BTreeMap::new(),
            media: BTreeMap::new(),
            selected: Paths::new(),
            omitted: Paths::new(),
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
    fn rule(&self, path: &str) -> Option<bool> {
        let mut key = path;
        while let Some((folder, _)) = key.rsplit_once('/') {
            if let Some(&v) = self.rules.get(folder) {
                return Some(v);
            }
            key = folder;
        }
        None
    }
    fn defaults(&mut self) {
        self.selected = self
            .pages
            .iter()
            .filter(|(p, item)| {
                self.rule(p)
                    .unwrap_or(item.auto || self.old.revisions.contains_key(*p))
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
        if self.rule(p) == Some(false) {
            return;
        }
        if self.pages.contains_key(p) {
            if !self.selected.remove(p) {
                self.selected.insert(p.into());
            }
        } else if self.media.contains_key(p) && !self.omitted.remove(p) {
            self.omitted.insert(p.into());
        }
    }
    pub fn linked(&mut self) {
        let mut queue: Vec<_> = self.selected.iter().cloned().collect();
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
    pub fn rows(&self) -> Vec<(&str, &str, Option<bool>)> {
        let mut rows = vec![];
        let assets = self.assets();
        for (p, rev) in self
            .pages
            .iter()
            .map(|(p, item)| (p, &item.rev))
            .chain(&self.media)
        {
            if self.rule(p) == Some(false) {
                rows.push((p.as_str(), "Исключено", None));
                continue;
            }
            if self.media.contains_key(p) && !assets.contains(p) {
                continue;
            }
            let status = match self.old.revisions.get(p) {
                None => "Новый",
                Some(r) if r == rev => "Без изменений",
                _ => "Изменён",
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
            if !self.pages.contains_key(p) && !self.blocked.contains_key(p) && !assets.contains(p) {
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
        const LIMIT: usize = 32 << 20;
        if v.rescan(&[])?.is_some() {
            return Err(CHANGED.into());
        }
        let mut html = String::from(
            r#"<!doctype html><html lang="ru"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'"><title>Заметки</title><style>
:root{color-scheme:light dark;--accent:light-dark(#6746be,#bcafff)}
body{font:17px/1.65 system-ui;margin:auto;max-width:48rem;padding:2rem;overflow-wrap:anywhere}
nav{display:flex;flex-wrap:wrap;gap:.45rem 1rem}a{color:var(--accent);text-underline-offset:3px}
article{border-top:1px solid #8885;margin-top:3rem;padding-top:1rem}
blockquote,pre,td,th{background:#8881;padding:.55rem .9rem;margin-inline:0}blockquote{border-left:3px solid var(--accent)}
pre,table{display:block;overflow:auto}img{max-width:100%}footer{font-size:.87rem;opacity:.85}
</style><body><h1 id="top">Заметки</h1><nav>"#,
        );
        let mut preview = String::new();
        let mut hidden = 0;
        let mut revisions = BTreeMap::new();
        let ids: BTreeMap<_, _> = self
            .selected
            .iter()
            .enumerate()
            .map(|(i, p)| (p, i))
            .collect();
        let mut back: BTreeMap<&String, Vec<&String>> = BTreeMap::new();
        for (p, id) in &ids {
            html.push_str(&format!("<a href=\"#p{id}\">{}</a>", esc(title(p))));
            for q in &self.pages[*p].links {
                if q != *p && ids.contains_key(q) {
                    back.entry(q).or_default().push(p)
                }
            }
        }
        html.push_str("</nav>");
        for (&p, id) in &ids {
            let n = v.read(p)?;
            if self.pages[p].rev != n.rev {
                return Err(CHANGED.into());
            }
            revisions.insert(p.clone(), n.rev);
            let (_, body) = content(&n.text)?;
            html.push_str(&format!("<article id=\"p{id}\"><h1>{}</h1>", esc(title(p))));
            preview.push_str(&format!("\n◆ {}\n", title(p)));
            let mut input = parser(&body);
            let mut events = vec![];
            let mut size = html.len();
            while let Some(e) = input.next() {
                match e {
                    Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                        let mut depth = 1;
                        let mut label = String::new();
                        for inner in input.by_ref() {
                            match inner {
                                Event::Start(_) => depth += 1,
                                Event::End(_) => depth -= 1,
                                Event::Text(t) | Event::Code(t) => label.push_str(&t),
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
                            preview.push_str(&label);
                            format!("<a href=\"#p{i}\">{}</a>", esc(&label))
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
                            preview.push_str(&format!("[Изображение · {q}]"));
                            format!(
                                "<img alt=\"\" src=\"data:image/{};base64,{}\">",
                                mime(q).ok_or(CHANGED)?,
                                BASE64_STANDARD.encode(data)
                            )
                        } else {
                            hidden += 1;
                            preview.push_str("[Ссылка скрыта]");
                            "<i>[Ссылка скрыта]</i>".into()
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
                    other => {
                        match &other {
                            Event::Text(s) | Event::Code(s) => preview.push_str(s),
                            Event::SoftBreak
                            | Event::HardBreak
                            | Event::End(
                                pulldown_cmark::TagEnd::Paragraph
                                | pulldown_cmark::TagEnd::Heading(_)
                                | pulldown_cmark::TagEnd::Item,
                            ) => preview.push('\n'),
                            _ => {}
                        }
                        events.push(other)
                    }
                }
            }
            html::push_html(&mut html, events.into_iter());
            html.push_str("<footer><a href=\"#top\">К списку</a>");
            if let Some(from) = back.get(p) {
                html.push_str(" · Обратные ссылки");
                for q in from {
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
        html.push_str("</body></html>");
        let removed = self
            .old
            .revisions
            .keys()
            .filter(|p| !revisions.contains_key(*p))
            .cloned()
            .collect();
        Ok(Edition {
            manifest: Manifest {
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
        let dir = v.state_dir("publish", &v.root)?;
        if preferences::read::<Manifest>(&dir)? != self.old || self.review(v)? != *edition {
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
