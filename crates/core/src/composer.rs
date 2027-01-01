//! Plan all byte changes before writing. Destination first, source last.
use super::*;
mod blocks;
mod canvas;
mod frontmatter;
mod routes;
use serde::Deserialize;
use std::ops::Range;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum PlacementMode {
    Append,
    Prepend,
    New,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Replacement {
    #[default]
    Link,
    Embed,
    Empty,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComposeRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<(usize, String)>,
    pub from: String,
    pub rev: String,
    pub to: String,
    pub selection: Option<Range<usize>>,
    pub mode: PlacementMode,
    pub replacement: Replacement,
    pub template: String,
}
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Delta {
    path: String,
    before: Option<String>,
    after: Option<String>,
}
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Composition {
    #[serde(default)]
    format: LinkFormat,
    request: ComposeRequest,
    stamp: String,
    changes: Vec<Delta>,
    details: Vec<String>,
    #[serde(default)]
    warnings: Vec<String>,
    // Review metadata belongs to the current picker, never to the saved notes.
    #[serde(skip)]
    heading_preview: Option<(String, usize)>,
}
impl Vault {
    /// A title is always a single filename component, never a path supplied by Markdown.
    pub fn composition_destination(&self, title: &str, rule: &str, source: &str) -> Option<String> {
        let cleaned: String = title
            .chars()
            .take(256)
            .map(|c| {
                if c.is_control() || r#"/\:*?"<>|[]#^"#.contains(c) {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        let name = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut stem = name.trim_matches([' ', '.']);
        if stem.to_ascii_lowercase().ends_with(".md") {
            stem = stem[..stem.len() - 3].trim_end_matches([' ', '.']);
        }
        let limit = stem.floor_char_boundary(160);
        let stem = stem[..limit].trim_end_matches([' ', '.']);
        if stem.is_empty() {
            return None;
        }
        for number in 1..=1000 {
            let name = if number == 1 {
                format!("{stem}.md")
            } else {
                format!("{stem} {number}.md")
            };
            let path = Self::note_destination(&name, rule, Some(source)).ok()?;
            if self.document_kind_at(&path).is_some() || self.folders.contains(&format!("{path}/"))
            {
                continue;
            }
            // One disk check after resolving indexed collisions. A later plan
            // and the actual write independently check for a new occupant.
            return self.available_note_path(&name, rule, Some(source)).ok();
        }
        None
    }
}

impl Composition {
    pub fn request(&self) -> &ComposeRequest {
        &self.request
    }
    pub fn files(&self) -> impl ExactSizeIterator<Item = &str> {
        self.changes.iter().map(|d| d.path.as_str())
    }
    pub fn link_format(&self) -> LinkFormat {
        self.format
    }
    /// Exact planned revisions, including the original BOM and line endings.
    pub fn change(&self, index: usize) -> Option<(&str, Option<&str>, Option<&str>)> {
        let d = self.changes.get(index)?;
        Some((&d.path, d.before.as_deref(), d.after.as_deref()))
    }
    pub fn details(&self) -> &[String] {
        &self.details
    }
    pub fn heading_bookmark_count(&self) -> Option<usize> {
        self.heading_preview.as_ref().map(|(_, count)| *count)
    }
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
    pub fn preview(&self) -> &str {
        self.changes
            .iter()
            .find(|delta| delta.path == self.request.to)
            .and_then(|delta| delta.after.as_deref())
            .unwrap_or_default()
    }
}

fn header(text: &str) -> Result<&str> {
    let body = properties::body(text);
    if text.starts_with("---\n") && body.len() == text.len() {
        return Err("Проверьте границы YAML".into());
    }
    Ok(&text[..text.len() - body.len()])
}
fn join(first: &str, second: &str) -> String {
    let mut out = first.to_string();
    if !out.is_empty() && !second.is_empty() {
        if !out.ends_with('\n') {
            out.push('\n')
        }
        if !out.ends_with("\n\n") && !second.starts_with('\n') {
            out.push('\n')
        }
    }
    out.push_str(second);
    out
}

fn render_template(
    req: &ComposeRequest,
    template: &str,
    content: &str,
    stamp: &str,
) -> Result<(String, usize)> {
    static VARIABLES: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\{\{(fromTitle|newTitle|content|date:([^{}\r\n]+))\}\}").unwrap()
    });
    let date = stamp.parse::<jiff::civil::DateTime>().map_err(err)?;
    let yaml = if req.selection.is_none() {
        header(content)?
    } else {
        ""
    };
    let body = &content[yaml.len()..];
    let front = header(template)?;
    if !yaml.is_empty() && !front.is_empty() {
        return Err("Проверьте свойства источника и шаблона".into());
    }
    if front.contains("{{content}}") {
        return Err("Перенесите {{content}} ниже свойств".into());
    }
    let mut result = yaml.to_owned();
    if !result.is_empty() && !result.ends_with('\n') {
        result.push('\n')
    }
    let mut offset = 0;
    let mut inserted = None;
    for cap in VARIABLES.captures_iter(template) {
        let m = cap.get(0).unwrap();
        result.push_str(&template[offset..m.start()]);
        match &cap[1] {
            "content" => {
                if inserted.is_some() {
                    return Err("Используйте {{content}} один раз".into());
                }
                inserted = Some(result.len());
                result.push_str(body)
            }
            "fromTitle" => result.push_str(templates::title(&req.from)),
            "newTitle" => result.push_str(templates::title(&req.to)),
            _ => result.push_str(&templates::format_at(date, &cap[2])?),
        }
        offset = m.end();
    }
    result.push_str(&template[offset..]);
    let start = inserted.unwrap_or_else(|| {
        result = join(&result, body);
        result.len() - body.len()
    });
    Ok((result, start))
}
fn destination_text(
    target: &str,
    insert: &str,
    mode: PlacementMode,
    merge: bool,
) -> Result<String> {
    if mode == PlacementMode::New {
        return Ok(insert.to_string());
    }
    let t = header(target)?;
    let s = if merge { header(insert)? } else { "" };
    if !s.is_empty() && !t.is_empty() && t.trim_end_matches('\n') != s.trim_end_matches('\n') {
        return Err("Два разных блока YAML. Согласуйте свойства перед объединением".into());
    }
    let mut out = if t.is_empty() { s } else { t }.to_string();
    let a = &target[t.len()..];
    let b = &insert[s.len()..];
    let body = if mode == PlacementMode::Prepend {
        join(b, a)
    } else {
        join(a, b)
    };
    if !out.is_empty() && !out.ends_with('\n') && !body.is_empty() {
        out.push('\n')
    }
    out.push_str(&body);
    Ok(out)
}

pub(crate) fn address_for(
    v: &Vault,
    parent: &str,
    target: &str,
    old: &str,
    wiki: bool,
    asset: bool,
) -> Result<String> {
    let fits = |s: &str| {
        let file = v.attachment_target(parent, s);
        if asset {
            file.and_then(Result::ok).as_deref() == Some(target) && v.resolve(parent, s).is_none()
        } else {
            file.is_none() && v.link_targets(parent, s) == [target]
        }
    };
    let absolute = rename::address(parent, target, old, wiki);
    let relative = rename::address(parent, target, &format!("./{old}"), wiki);
    for s in [absolute, relative] {
        if fits(&s) {
            return Ok(s);
        }
    }
    Err(format!("Неоднозначная ссылка · {parent} → {target}"))
}

struct Rewriter<'a> {
    old: &'a Vault,
    next: &'a Vault,
    req: &'a ComposeRequest,
    routes: routes::Routes,
    details: Vec<String>,
}
impl Rewriter<'_> {
    fn redirect_address(
        &mut self,
        origin: &str,
        parent: &str,
        raw: &str,
        wiki: bool,
    ) -> Result<Option<(usize, String)>> {
        let path = references::path_part(raw);
        if path.contains(':') || path.starts_with("//") {
            return Ok(None);
        }
        let original = self.old.resolve(origin, raw);
        let attachment = self.old.attachment_target(origin, path);
        let moving = parent != origin;
        let mut replace_len = path.len();
        let mut suffix = String::new();
        let (target, asset) = match (original, attachment) {
            (Some(t), None) => {
                let route = if t == self.req.from || t == self.req.to {
                    self.routes.route(t == self.req.from, raw, wiki)?
                } else {
                    None
                };
                let change = if let Some((dest, fragment)) = route {
                    let addr = references::address(raw);
                    if addr[path.len() + 1..] != fragment {
                        replace_len = addr.len();
                        suffix = format!("#{fragment}");
                    }
                    t == self.req.from && dest
                } else {
                    t == self.req.from && self.req.selection.is_none()
                };
                if !moving
                    && !change
                    && suffix.is_empty()
                    && self.next.resolve(parent, raw) == Some(t.clone())
                {
                    return Ok(None);
                }
                if self.old.link_targets(origin, raw).len() > 1 {
                    return Err(format!("Уточните путь · {} · {raw}", origin));
                }
                (if change { self.req.to.clone() } else { t }, false)
            }
            (None, Some(Ok(t))) if moving => (t, true),
            (_, Some(_)) if moving => return Err(format!("Уточните путь к вложению · {raw}")),
            _ => return Ok(None),
        };
        let mut replacement = if path.is_empty() && target == parent
            || !moving && self.next.resolve(parent, raw).as_ref() == Some(&target)
        {
            path.to_owned()
        } else {
            address_for(self.next, parent, &target, path, wiki, asset)?
        };
        replacement.push_str(&suffix);
        let before = &raw[..replace_len];
        if replacement == before {
            return Ok(None);
        }
        Ok(Some((replace_len, replacement)))
    }

    fn rewrite(&mut self, n: &Note, span: Range<usize>, parent: &str) -> Result<String> {
        let mut out = String::new();
        let mut cursor = span.start;
        let yaml = n.text.len() - properties::body(&n.text).len();
        if yaml > 0
            && span.start == 0
            && span.end >= yaml
            && let Ok(fields) = properties::fields(&n.text)
        {
            out = self.rewrite_fields(&n.path, parent, &n.text[..yaml], fields)?;
            cursor = yaml;
        }
        let defined = crate::defined_links::Defined::parse(&n.text);
        if parent != n.path {
            if defined.addresses.len() != defined.definitions.len() {
                return Err(format!("Проверьте сложные определения ссылок · {}", n.path));
            }
            let included = |r: &Range<usize>| -> Result<bool> {
                if span.start <= r.start && r.end <= span.end {
                    return Ok(true);
                }
                if span.start < r.end && r.start < span.end {
                    return Err("Выделите ссылку или определение целиком".into());
                }
                Ok(false)
            };
            for def in &defined.definitions {
                included(def)?;
            }
            for (r, pos, _) in &defined.uses {
                let start = r.start - usize::from(n.text[..r.start].ends_with('!'));
                if included(&(start..r.end))? != span.contains(pos) {
                    return Err("Перенесите определение вместе со всеми ссылками на него".into());
                }
            }
        }
        let visible = references::mask_code(&n.text);
        // The rewrite iterator separates an image from its enclosing
        // destination. Validate the complete object before moving either.
        if (span.start != 0 || span.end != n.text.len())
            && n.text.contains("![")
            && defined
                .merge(&n.text, &visible, false)
                .iter()
                .any(|(r, ..)| {
                    r.start < span.end
                        && span.start < r.end
                        && (r.start < span.start || r.end > span.end)
                        && !crate::graph::linked_images(&n.text[r.clone()]).is_empty()
                })
        {
            return Err("Выделите ссылку с изображением целиком".into());
        }
        for (range, pos, raw) in defined.merge(&n.text, &visible, true) {
            let start = range.start - usize::from(n.text[..range.start].ends_with('!'));
            if range.end <= cursor || start >= span.end {
                continue;
            }
            if start < cursor || range.end > span.end {
                return Err("Выделите ссылку целиком".into());
            }
            let wiki = n.text[range].starts_with("[[");
            let Some((replace_len, replacement)) =
                self.redirect_address(&n.path, parent, raw, wiki)?
            else {
                continue;
            };
            let before = &raw[..replace_len];
            if pos < yaml {
                return Err(format!("Ссылка в YAML требует проверки · {}", n.path));
            }
            self.details
                .push(format!("{} · {before} → {replacement}", n.path));
            out.push_str(&n.text[cursor..pos]);
            out.push_str(&replacement);
            cursor = pos + replace_len;
        }
        out.push_str(&n.text[cursor..span.end]);
        Ok(out)
    }
}
impl Vault {
    pub fn plan_composition(&self, req: ComposeRequest) -> Result<Composition> {
        self.plan_composition_with(
            req,
            LinkFormat {
                path: LinkPath::Vault,
                markdown: false,
            },
        )
    }
    pub fn plan_composition_with(
        &self,
        req: ComposeRequest,
        format: LinkFormat,
    ) -> Result<Composition> {
        self.plan_composition_until(req, format, || false)
    }

    /// The caller can abandon a read-only preview between files. Once the
    /// user confirms, revalidation and the journaled write run to completion.
    pub fn plan_composition_until(
        &self,
        req: ComposeRequest,
        format: LinkFormat,
        cancelled: impl Fn() -> bool,
    ) -> Result<Composition> {
        let stamp = if req.mode == PlacementMode::New && !req.template.is_empty() {
            templates::now()?.to_string()
        } else {
            String::new()
        };
        self.plan_at(req, stamp, format, &cancelled)
    }
    fn plan_at(
        &self,
        req: ComposeRequest,
        stamp: String,
        format: LinkFormat,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Composition> {
        let check = || {
            if cancelled() {
                Err("Предпросмотр отменён".to_owned())
            } else {
                Ok(())
            }
        };
        check()?;
        let source = self.read(&req.from)?;
        if source.rev != req.rev {
            return Err("Исходная заметка изменилась".into());
        }
        if let Some((row, name)) = &req.heading {
            if req.from != req.to
                || req.selection.is_some()
                || req.mode != PlacementMode::Append
                || !req.template.is_empty()
            {
                return Err("Неверное назначение переименования".into());
            }
            let before = references::navigation_outline(&source.text);
            let index = before
                .binary_search_by_key(row, |h| h.row)
                .map_err(|_| "Заголовок изменился")?;
            let at = source
                .text
                .split_inclusive('\n')
                .take(*row)
                .map(str::len)
                .sum::<usize>();
            let mut details = Vec::new();
            let edit = self.edit_heading(
                &req.from,
                &source.text,
                &[(at..at, false)],
                name,
                Some(&mut details),
            )?;
            let mut output = source.text.clone();
            output.replace_range(edit.range, &edit.text);
            if output == source.text {
                return Err("Укажите другое название заголовка".into());
            }
            let after = references::navigation_outline(&output);
            let mut changes = Vec::new();
            let mut size =
                output.len() + source.text.len() + details.iter().map(String::len).sum::<usize>();
            if size > 32 << 20 {
                return Err("План переименования превышает 32 МиБ".into());
            }
            for path in &self.paths {
                check()?;
                if path == &req.from {
                    continue;
                }
                let note = self.read(path).map_err(|e| format!("{path} · {e}"))?;
                if let Some((text, edits)) = self
                    .rewrite_heading_references(&note, &req.from, &before, &after, index)
                    .map_err(|e| format!("{path} · {e}"))?
                {
                    size +=
                        text.len() + note.text.len() + edits.iter().map(String::len).sum::<usize>();
                    if size > 32 << 20 {
                        return Err("План переименования превышает 32 МиБ".into());
                    }
                    details.extend(edits);
                    changes.push(Delta {
                        path: path.clone(),
                        before: Some(note.encoded(&note.text)?),
                        after: Some(note.encoded(&text)?),
                    });
                }
            }
            changes.push(Delta {
                path: req.from.clone(),
                before: Some(source.encoded(&source.text)?),
                after: Some(source.encoded(&output)?),
            });
            let warnings = canvas::heading_warnings(self, &req, &before, &after, index, check)?;
            if size + warnings.iter().map(String::len).sum::<usize>() > 32 << 20 {
                return Err("План переименования превышает 32 МиБ".into());
            }
            return Ok(Composition {
                heading_preview: None,
                format,
                request: req,
                stamp,
                changes,
                details,
                warnings,
            });
        }
        let path = self.destination(&req.to)?;
        if req.from == req.to || req.to.contains(['#', '[', ']', '^', '%', '|']) {
            return Err("Проверьте имя целевой заметки".into());
        }
        let new = req.mode == PlacementMode::New;
        if new
            && (self.paths.contains(&req.to)
                || self.missing.contains(&req.to)
                || path.try_exists().map_err(err)?)
        {
            return Err("Имя уже занято".into());
        }
        let dest = if new { None } else { Some(self.read(&req.to)?) };
        let merge = req.selection.is_none();
        let range = req.selection.clone().unwrap_or(0..source.text.len());
        let Some(fragment) = source.text.get(range.clone()) else {
            return Err("Некорректное выделение".into());
        };
        if !merge {
            if fragment.trim().is_empty() {
                return Err("Выделите текст".into());
            }
            templates::check_body_position(&source.text, range.start)?;
        }
        let mut next = self.clone();
        if merge {
            next.paths.remove(&req.from);
        }
        next.paths.insert(req.to.clone());
        let template = if new && !req.template.is_empty() {
            if req.template == req.from {
                return Err("Выберите отдельный шаблон".into());
            }
            Some(self.read(&req.template)?)
        } else {
            None
        };
        let mut replacement = String::new();
        if !merge && req.replacement != Replacement::Empty {
            let target = next.new_link(&req.from, &req.to, "", None, format)?;
            if req.replacement == Replacement::Embed {
                replacement.push('!')
            }
            replacement.push_str(&target);
            if fragment.ends_with('\n') {
                replacement.push('\n')
            }
        }
        let original = dest.as_ref().map_or("", |n| n.text.as_str());
        let skip = if merge { header(fragment)?.len() } else { 0 };
        let (layout, moved_at, base_at) = if let Some(t) = &template {
            let (text, at) = render_template(&req, &t.text, fragment, &stamp)?;
            (text, at, 0)
        } else {
            let text = destination_text(original, fragment, req.mode, merge)?;
            let front = header(&text)?.len();
            let (at, base) = match req.mode {
                PlacementMode::New => (skip, 0),
                PlacementMode::Append => (text.len() - (fragment.len() - skip), front),
                PlacementMode::Prepend => (front, text.len() - properties::body(original).len()),
            };
            (text, at, base)
        };
        let routes = routes::Routes::new(
            &source.text,
            original,
            range.start + skip..range.end,
            &layout,
            moved_at,
            base_at,
            &replacement,
            merge,
        )?;
        let mut rw = Rewriter {
            old: self,
            next: &next,
            req: &req,
            routes,
            details: vec![],
        };
        let moved = rw.rewrite(&source, range.clone(), &req.to)?;
        let moved = if let Some(template) = &template {
            let raw = rw.rewrite(template, 0..template.text.len(), &req.to)?;
            render_template(&req, &raw, &moved, &stamp)?.0
        } else {
            moved
        };
        let base = if let Some(d) = &dest {
            rw.rewrite(d, 0..d.text.len(), &d.path)?
        } else {
            String::new()
        };
        let result = destination_text(&base, &moved, req.mode, merge)?;
        if result.contains("]:") || moved.contains("]:") || base.contains("]:") {
            let counts = |s: &str| {
                let refs = crate::defined_links::Defined::parse(s);
                (refs.definitions.len(), refs.uses.len())
            };
            let (a, b) = counts(&base);
            let (c, d) = counts(&moved);
            if counts(&result) != (a + c, b + d) {
                return Err("После объединения изменятся определения или связи Markdown. Проверьте совпадающие имена ссылок".into());
            }
        }
        let mut changes = vec![Delta {
            path: req.to.clone(),
            before: dest.as_ref().map(|d| d.encoded(&d.text)).transpose()?,
            after: Some(dest.as_ref().unwrap_or(&source).encoded(&result)?),
        }];
        for p in &self.paths {
            check()?;
            if p == &req.from || p == &req.to {
                continue;
            }
            let n = self.read(p).map_err(|e| format!("{p} · {e}"))?;
            let after = rw.rewrite(&n, 0..n.text.len(), p)?;
            if after != n.text {
                changes.push(Delta {
                    path: p.clone(),
                    before: Some(n.encoded(&n.text)?),
                    after: Some(n.encoded(&after)?),
                })
            }
        }
        let after = if merge {
            rw.routes.verify(&result, "")?;
            String::new()
        } else {
            let mut out = rw.rewrite(&source, 0..range.start, &req.from)?;
            out.push_str(&replacement);
            out.push_str(&rw.rewrite(&source, range.end..source.text.len(), &req.from)?);
            rw.routes.verify(&result, &out)?;
            out
        };
        let warnings = rw.reference_warnings(&result, &after, check)?;
        let after = if merge {
            None
        } else {
            Some(source.encoded(&after)?)
        };
        changes.push(Delta {
            path: req.from.clone(),
            before: Some(source.encoded(&source.text)?),
            after,
        });
        let details = rw.details;
        Ok(Composition {
            heading_preview: None,
            format,
            request: req,
            stamp,
            changes,
            warnings,
            details,
        })
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
enum State {
    Prepared,
    Applying,
    Done,
    Reverting,
    Undone,
}
#[derive(Serialize, Deserialize)]
struct Operation {
    plan: Composition,
    state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    heading_marks: Option<String>,
}

type MarkUpdate = Result<Option<Workspace>>;

impl Vault {
    fn heading_stamp(&self, plan: &Composition, profile: &Workspace) -> Result<String> {
        let marks: Vec<_> = profile
            .targets
            .iter()
            .filter(
                |mark| matches!(mark, Bookmark::Heading { path, .. } if path == &plan.request.from),
            )
            .collect();
        Ok(self.revision(
            "compose-headings",
            &serde_json::to_vec(&marks).map_err(err)?,
        ))
    }

    pub fn plan_composition_with_marks_until(
        &self,
        req: ComposeRequest,
        format: LinkFormat,
        profile: Option<&Workspace>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Composition> {
        let mut plan = self.plan_composition_until(req, format, &cancelled)?;
        if cancelled() {
            return Err("Отменено".into());
        }
        // A bookmark conflict is reviewable. The note can still be renamed.
        let _update = self.review_heading_marks(&mut plan, profile)?;
        Ok(plan)
    }

    fn review_heading_marks(
        &self,
        plan: &mut Composition,
        profile: Option<&Workspace>,
    ) -> Result<MarkUpdate> {
        let Some(profile) = profile.filter(|_| plan.request.heading.is_some()) else {
            return Ok(Ok(None));
        };
        let stamp = self.heading_stamp(plan, profile)?;
        let update = self.heading_update(plan, profile, false);
        let count = match &update {
            Ok(Some((_, count))) => *count,
            Ok(None) => 0,
            Err(reason) => {
                plan.warnings.insert(
                    0,
                    format!("Закладки разделов останутся без изменений · {reason}"),
                );
                0
            }
        };
        plan.heading_preview = Some((stamp, count));
        Ok(update.map(|next| next.map(|(workspace, _)| workspace)))
    }

    fn heading_update(
        &self,
        plan: &Composition,
        profile: &Workspace,
        undo: bool,
    ) -> Result<Option<(Workspace, usize)>> {
        let path = &plan.request.from;
        if plan.request.heading.is_none()
            || !profile
                .targets
                .iter()
                .any(|mark| matches!(mark, Bookmark::Heading { path: p, .. } if p == path))
        {
            return Ok(None);
        }
        let change = plan
            .changes
            .last()
            .filter(|d| d.path == *path)
            .ok_or("Нет исходной заметки")?;
        let decode = |raw: &Option<String>| -> Result<String> {
            Ok(Self::decode_note(
                path,
                raw.as_deref().ok_or("Нет текста раздела")?,
                String::new(),
            )?
            .text)
        };
        let before = decode(&change.before)?;
        let after = decode(&change.after)?;
        let (src, dest) = if undo {
            (&after, &before)
        } else {
            (&before, &after)
        };
        let mut next = profile.clone();
        let count = next.relocate_heading_marks(path, src, dest)?;
        Ok((count > 0).then_some((next, count)))
    }
}
impl Vault {
    fn record_composition(&self, j: &Operation) -> Result<()> {
        let text = serde_json::to_string(j).map_err(err)?;
        let digest = self.revision("compose", text.as_bytes());
        self.write_state(
            "compose.json",
            &serde_json::to_vec(&(digest, text)).map_err(err)?,
        )
    }
    fn last_composition(&self) -> Result<Option<Operation>> {
        Ok(self.composition_snapshot()?.map(|(_, j)| j))
    }
    fn composition_snapshot(&self) -> Result<Option<(String, Operation)>> {
        let path = self.rename_dir()?.join("compose.json");
        if !path.try_exists().map_err(err)? {
            return Ok(None);
        }
        if !path.symlink_metadata().map_err(err)?.is_file() {
            return Err("Недоступен журнал компоновки".into());
        }
        let (digest, text): (String, String) =
            serde_json::from_slice(&fs::read(path).map_err(err)?).map_err(err)?;
        if self.revision("compose", text.as_bytes()) != digest {
            return Err("Повреждён журнал компоновки".into());
        }
        let j: Operation = serde_json::from_str(&text).map_err(err)?;
        if j.plan.changes.len() < 2 {
            return Err("Пустой журнал компоновки".into());
        }
        Ok(Some((digest, j)))
    }

    pub fn composition_undo_plan(&self) -> Result<UndoPlan> {
        let (revision, j) = self.composition_snapshot()?.ok_or("Нет компоновок")?;
        Ok(Self::composition_restore(revision, j))
    }

    pub fn interrupted_composition(&self) -> Result<Option<UndoPlan>> {
        Ok(self
            .composition_snapshot()?
            .filter(|(_, j)| !matches!(j.state, State::Done | State::Undone))
            .map(|(revision, j)| Self::composition_restore(revision, j)))
    }

    fn composition_restore(revision: String, j: Operation) -> UndoPlan {
        let state = match j.state {
            State::Done => UndoState::Complete,
            State::Undone => UndoState::Undone,
            _ => UndoState::Interrupted,
        };
        let p = j.plan;
        let files = p
            .changes
            .into_iter()
            .rev()
            .map(|d| UndoFile {
                path: d.path,
                published: d.after,
                original: d.before,
            })
            .collect();
        UndoPlan {
            revision,
            state,
            source: p.request.from,
            destination: p.request.to,
            skipped_links: false,
            moves: Vec::new(),
            files,
            warnings: p.warnings,
            details: p.details,
        }
    }

    pub fn pending_composition(&self) -> Result<bool> {
        Ok(self
            .last_composition()?
            .is_some_and(|j| !matches!(j.state, State::Done | State::Undone)))
    }
    fn matches_delta(&self, d: &Delta, raw: &Option<String>) -> Result<bool> {
        let file = self.destination(&d.path)?;
        match raw {
            Some(data) => Ok(!self.changed(&d.path, &self.revision(&d.path, data.as_bytes()))),
            None => Ok(
                matches!(file.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound),
            ),
        }
    }
    fn verify_composition(&self, changes: &[Delta], after: bool) -> Result<()> {
        for d in changes {
            if !self.matches_delta(d, if after { &d.after } else { &d.before })? {
                return Err(format!("Заметка изменилась · {}", d.path));
            }
        }
        Ok(())
    }
    pub fn apply_composition(&mut self, plan: Composition) -> Result<()> {
        self.apply_composition_with_marks(plan, None).map(|_| ())
    }
    pub fn apply_composition_with_marks(
        &mut self,
        plan: Composition,
        profile: Option<&Workspace>,
    ) -> Result<MarkUpdate> {
        let _lock = Self::writer(&self.rename_dir()?)?;
        if self.pending_rename()? || self.pending_composition()? {
            return Err("Сначала отмените незавершённую операцию".into());
        }
        if self.rescan(&[])?.is_some_and(|v| !self.same_files(&v)) {
            return Err("План компоновки устарел".into());
        }
        let mut reviewed = self.plan_at(
            plan.request.clone(),
            plan.stamp.clone(),
            plan.format,
            &|| false,
        )?;
        let update = self.review_heading_marks(&mut reviewed, profile)?;
        if let Some((stamp, _)) = &reviewed.heading_preview
            && (reviewed.heading_preview != plan.heading_preview
                || self.heading_stamp(&reviewed, &self.workspace()?)? != *stamp)
        {
            return Err("Закладки разделов изменились. Откройте предпросмотр заново".into());
        }
        if reviewed != plan {
            return Err("План компоновки устарел".into());
        }
        drop(reviewed);
        let mut claims = Claims::new();
        self.claim_notes(
            plan.changes
                .iter()
                .filter(|d| d.before.is_some())
                .map(|d| &d.path)
                .collect(),
            &mut claims,
        )?;
        let src = self.checked(&plan.request.from)?;
        // Undo recreates a merged source using the destination as its permission model.
        if plan.request.heading.is_none() && plan.request.mode != PlacementMode::New {
            let from = access::writable(&src)?;
            let to = access::writable(&self.checked(&plan.request.to)?)?;
            access::compatible(&from, &to)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let identity = |file: &fs::File| -> Result<_> {
                    let info = file.metadata().map_err(err)?;
                    Ok((info.uid(), info.gid(), info.mode()))
                };
                if identity(&from)? != identity(&to)? {
                    return Err("Разные права доступа у заметок".into());
                }
            }
        }
        for d in &plan.changes {
            let path = self.destination(&d.path)?;
            access::preflight(if d.before.is_none() { &src } else { &path }, &path)?;
        }
        self.verify_composition(&plan.changes, false)?;
        let heading_marks = match &update {
            Ok(Some(next)) => Some(self.heading_stamp(&plan, next)?),
            _ => None,
        };
        let mut j = Operation {
            plan,
            state: State::Prepared,
            heading_marks,
        };
        self.record_composition(&j)?;
        let result = self.finish_composition(&mut j, &src, &mut claims);
        if let Err(e) = result {
            return match self.revert_composition(&mut j, &mut claims) {
                Ok(_) => Err(format!("{e} · изменения отменены")),
                Err(reason) => Err(format!("{e} · проверьте файлы · {reason}")),
            };
        }
        Ok(update)
    }
    fn finish_composition(
        &mut self,
        j: &mut Operation,
        src: &Path,
        claims: &mut Claims,
    ) -> Result<()> {
        let changes = &j.plan.changes;
        let first = &changes[0];
        if first.before.is_none() {
            let lock = self.create_guarded(
                &first.path,
                first.after.as_deref().ok_or("Нет назначения")?,
                Some(src),
                NoteLock::acquire,
            )?;
            claims.insert(first.path.clone(), lock);
        }
        j.state = State::Applying;
        self.record_composition(j)?;
        for (i, d) in changes.iter().enumerate() {
            if i + 1 == changes.len() {
                self.verify_composition(&changes[..i], true)?;
                #[cfg(test)]
                trash::interrupt("compose-target");
            }
            if let Some(old) = &d.before {
                let rev = self.revision(&d.path, old.as_bytes());
                if let Some(after) = &d.after {
                    self.write_note(
                        &d.path,
                        &rev,
                        Some(claims.get_mut(&d.path).ok_or("Нет блокировки заметки")?),
                        |_| Ok(after.clone()),
                    )?;
                } else {
                    self.trash_claimed(&d.path, &rev, take_claim(claims, &d.path)?)?;
                }
            }
        }
        #[cfg(test)]
        trash::interrupt("compose-source");
        self.verify_composition(changes, true)?;
        j.state = State::Done;
        self.record_composition(j)
    }
    pub fn undo_composition(&mut self) -> Result<ComposeRequest> {
        self.undo_composition_checked(None)
    }
    pub fn undo_composition_checked(&mut self, expected: Option<&str>) -> Result<ComposeRequest> {
        self.undo_composition_with_marks(expected, None)
            .map(|(req, _)| req)
    }
    pub fn undo_composition_with_marks(
        &mut self,
        expected: Option<&str>,
        profile: Option<&Workspace>,
    ) -> Result<(ComposeRequest, MarkUpdate)> {
        let _lock = Self::writer(&self.rename_dir()?)?;
        if self.pending_rename()? {
            return Err("Сначала отмените незавершённое переименование".into());
        }
        let (revision, mut j) = self.composition_snapshot()?.ok_or("Нет компоновок")?;
        if expected.is_some_and(|r| r != revision) {
            return Err("Журнал компоновки изменился. Откройте его заново".into());
        }
        let update = match (j.state == State::Done, &j.heading_marks, profile) {
            (true, Some(stamp), Some(profile)) => {
                self.heading_stamp(&j.plan, profile).and_then(|current| {
                    if &current != stamp {
                        return Err("После переименования изменились закладки разделов".into());
                    }
                    self.heading_update(&j.plan, profile, true)
                        .map(|next| next.map(|(workspace, _)| workspace))
                })
            }
            _ => Ok(None),
        };
        self.revert_composition(&mut j, &mut Claims::new())?;
        Ok((j.plan.request, update))
    }
    fn revert_composition(&mut self, j: &mut Operation, claims: &mut Claims) -> Result<()> {
        if j.state == State::Undone {
            return Err("Компоновка уже отменена".into());
        }
        if j.state == State::Prepared {
            // The new path might belong to a competing writer. Never unlink it here.
            j.state = State::Undone;
            self.record_composition(j)?;
            if j.plan.changes[0].before.is_none()
                && self
                    .destination(&j.plan.request.to)?
                    .try_exists()
                    .map_err(err)?
            {
                return Err("Проверьте новый файл. Его создание не подтверждено".into());
            }
            return Ok(());
        }
        let changes = &j.plan.changes;
        // An interrupted operation can contain both original and published
        // versions. Claim every existing note before validating that mix.
        let mut paths = BTreeSet::new();
        for d in changes {
            if !self.matches_delta(d, &None)? {
                paths.insert(&d.path);
            }
        }
        self.claim_notes(paths, claims)?;
        let mut revert = vec![];
        for (i, d) in changes.iter().enumerate().rev() {
            if j.state != State::Done && self.matches_delta(d, &d.before)? {
                continue;
            }
            if !self.matches_delta(d, &d.after)? {
                return Err(format!("Откат остановлен · файл изменился · {}", d.path));
            }
            let path = self.destination(&d.path)?;
            if d.after.is_some() {
                access::preflight(&path, &path)?
            }
            revert.push(i);
        }
        j.state = State::Reverting;
        self.record_composition(j)?;
        for i in revert {
            let d = &changes[i];
            if i == 0 {
                self.verify_composition(&changes[1..], false)?
            }
            match (&d.before, &d.after) {
                (Some(old), Some(after)) => {
                    let rev = self.revision(&d.path, after.as_bytes());
                    self.write_note(
                        &d.path,
                        &rev,
                        Some(claims.get_mut(&d.path).ok_or("Нет блокировки заметки")?),
                        |_| Ok(old.clone()),
                    )?;
                }
                (Some(old), None) => {
                    let lock = self.create_guarded(
                        &d.path,
                        old,
                        Some(&self.checked(&j.plan.request.to)?),
                        NoteLock::acquire,
                    )?;
                    claims.insert(d.path.clone(), lock);
                }
                (None, Some(after)) => {
                    let rev = self.revision(&d.path, after.as_bytes());
                    let _guard = Self::writer(&self.history_dir(&d.path)?)?;
                    self.detach_locked(&d.path, &rev, take_claim(claims, &d.path)?)?;
                }
                _ => return Err("Повреждён журнал компоновки".into()),
            }
            #[cfg(test)]
            if i + 1 == changes.len() {
                trash::interrupt("compose-reverting");
            }
        }
        self.verify_composition(changes, false)?;
        j.state = State::Undone;
        self.record_composition(j)
    }
}

#[cfg(test)]
mod tests;
