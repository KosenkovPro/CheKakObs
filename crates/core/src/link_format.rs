//! Syntax and address selection for newly inserted links only.
use super::*;
use serde::Deserialize;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum LinkPath {
    #[default]
    Shortest,
    Relative,
    Vault,
}
impl LinkPath {
    pub fn label(self) -> &'static str {
        match self {
            Self::Shortest => "Кратчайший уникальный",
            Self::Relative => "Относительно заметки",
            Self::Vault => "От корня хранилища",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Shortest => Self::Relative,
            Self::Relative => Self::Vault,
            Self::Vault => Self::Shortest,
        }
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct LinkFormat {
    pub path: LinkPath,
    pub markdown: bool,
}
pub(crate) fn encode_url(raw: &str) -> String {
    use percent_encoding::{AsciiSet, CONTROLS};
    const ESCAPE: &AsciiSet = &CONTROLS
        .add(b' ')
        .add(b'%')
        .add(b'(')
        .add(b')')
        .add(b'<')
        .add(b'>')
        .add(b'"')
        .add(b'?')
        .add(b'\\')
        .add(b'[')
        .add(b']')
        .add(b'|');
    let mut result = String::new();
    for c in raw.chars() {
        if c.is_ascii() {
            result.extend(percent_encoding::percent_encode(&[c as u8], ESCAPE))
        } else {
            result.push(c)
        }
    }
    result
}
pub(super) fn encode_trail<'a>(parts: impl IntoIterator<Item = &'a str>, markdown: bool) -> String {
    parts
        .into_iter()
        .map(|part| {
            let escaped = if markdown {
                encode_url(part)
            } else {
                part.replace('%', "%25")
            };
            escaped.replace('#', "%23")
        })
        .collect::<Vec<_>>()
        .join("#")
}

pub(super) fn valid_view_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && !name.chars().any(char::is_control)
        && !name.contains(['[', ']', '|', '\\'])
        && !name.contains("%%")
}

impl Vault {
    /// The destination of a paste is unknown. A document-relative fallback
    /// or a path shadowed by a nested note would silently change its target.
    pub fn clipboard_link(&self, path: &str, markdown: bool) -> Result<String> {
        self.clipboard_links(&[path], markdown)
    }

    /// Check all possible vault-relative targets together. Each existing file
    /// contributes its component suffixes once, regardless of selection size.
    pub fn clipboard_links(&self, paths: &[&str], markdown: bool) -> Result<String> {
        if let Some(path) = paths.iter().find(|p| !self.paths.contains(**p)) {
            return Err(format!("Невозможно создать ссылку · {path}"));
        }
        self.clipboard_file_links(paths, markdown)
    }

    /// Keep attachment extensions. A raw or URL-decoded candidate may
    /// coincide with the target itself, never with a second file.
    pub fn clipboard_file_links(&self, paths: &[&str], markdown: bool) -> Result<String> {
        self.checked_clipboard_links(paths.iter().copied(), |path, note| {
            if path.contains(['#', '|', '[', ']']) {
                return Err(format!("Невозможно создать ссылку · {path}"));
            }
            let name = path.rsplit('/').next().unwrap();
            let title = if note { &name[..name.len() - 3] } else { name };
            let short = path
                .strip_suffix(".md")
                .filter(|p| !p.to_ascii_lowercase().ends_with(".md") && !title.is_empty())
                .unwrap_or(path);
            let link = if markdown {
                format!("[{title}]({})", encode_url(path))
            } else {
                format!("[[{short}]]")
            };
            Ok(link)
        })
    }

    /// Validate the exact syntax produced by each caller. Share a single
    /// suffix scan across the batch, including encoded and literal aliases.
    pub(crate) fn checked_clipboard_links<'a>(
        &self,
        paths: impl IntoIterator<Item = &'a str>,
        render: impl Fn(&str, bool) -> Result<String>,
    ) -> Result<String> {
        use std::collections::HashMap;
        let ambiguous = "Путь неоднозначен. Скопируйте путь от корня хранилища";
        let mut notes = HashMap::new();
        let mut attachments = HashMap::new();
        let mut text = String::new();
        for path in paths {
            let note = self.paths.contains(path);
            if !(note || self.assets.contains(path) || self.canvases.contains(path))
                || path.contains(['\r', '\n'])
                || (!note
                    && (path.contains([':', '\\', '?']) || path.chars().any(char::is_control)))
            {
                return Err(format!("Невозможно создать ссылку · {path}"));
            }
            let name = path.rsplit('/').next().unwrap();
            let link = render(path, note)?;
            let (_, _, raw) = graph::inline_links(&link)
                .find(|(r, _, _)| *r == (0..link.len()))
                .ok_or_else(|| format!("Не удалось разобрать ссылку · {path}"))?;
            let decoded = percent_encoding::percent_decode_str(raw).decode_utf8_lossy();
            if note {
                // Full vault paths need no basename fallback. In particular
                // avoid scanning every file for each encoded root filename.
                if self.resolve_with(path, raw, |_| None).as_deref() != Some(path) {
                    return Err(format!("{ambiguous} · {path}"));
                }
            } else if (raw != path && decoded != path)
                || !name.contains('.')
                || (path.contains('/')
                    && !self
                        .attachment_target(path, raw)
                        .is_some_and(|r| r.as_deref() == Ok(path)))
            {
                return Err(format!("{ambiguous} · {path}"));
            }
            for candidate in [raw, decoded.as_ref()] {
                if candidate.split('/').any(|p| matches!(p, "." | ".."))
                    || candidate.starts_with('/')
                {
                    return Err(ambiguous.into());
                }
                let key = if candidate.to_ascii_lowercase().ends_with(".md") {
                    candidate.to_owned()
                } else {
                    format!("{candidate}.md")
                };
                if notes
                    .insert(crate::file_paths::key(&key).into_owned(), path)
                    .is_some_and(|other| other != path)
                {
                    return Err(format!("{ambiguous} · {path}"));
                }
                if candidate.contains('.')
                    && attachments
                        .insert(crate::file_paths::key(candidate).into_owned(), path)
                        .is_some_and(|other| other != path)
                {
                    return Err(format!("{ambiguous} · {path}"));
                }
            }
            if !text.is_empty() {
                text.push('\n')
            }
            text.push_str(&link);
        }
        fn suffixes(p: &str) -> impl Iterator<Item = usize> + '_ {
            std::iter::once(0).chain(p.match_indices('/').map(|(i, _)| i + 1))
        }
        for file in &self.paths {
            for i in suffixes(file) {
                if let Some(target) = notes.get(crate::file_paths::key(&file[i..]).as_ref())
                    && *target != file.as_str()
                {
                    return Err(format!("{ambiguous} · {target}"));
                }
            }
        }
        if !attachments.is_empty() {
            for file in self.assets.iter().chain(&self.canvases) {
                if suffixes(file).any(|i| {
                    attachments
                        .get(crate::file_paths::key(&file[i..]).as_ref())
                        .is_some_and(|p| *p != file.as_str())
                }) {
                    return Err(format!("{ambiguous} · {file}"));
                }
            }
        }
        Ok(text)
    }

    /// A detached PDF has no note to resolve relative paths against.
    /// Use the same ambiguity checks as other clipboard file links and
    /// verify the complete destination after attaching the fragment.
    pub fn clipboard_pdf_fragment(
        &self,
        path: &str,
        fragment: &str,
        markdown: bool,
    ) -> Result<String> {
        self.clipboard_pdf_caption(path, fragment, markdown, None)
    }

    pub fn clipboard_pdf_caption(
        &self,
        path: &str,
        fragment: &str,
        markdown: bool,
        caption: Option<&str>,
    ) -> Result<String> {
        if self.local_media(path) != Some(LocalMedia::Pdf)
            || caption.is_some_and(|s| s.contains(['[', ']', '|', '\r', '\n']))
            || !fragment.starts_with("#page=")
            || fragment.contains(['|', '[', ']', '\r', '\n'])
        {
            return Err("Не удалось создать ссылку на PDF".into());
        }
        let target = PdfTarget::new(path.to_owned()).fragment(fragment)?;
        let mut link = self.clipboard_file_links(&[path], markdown)?;
        let end = if markdown { ")" } else { "]]" };
        let invalid = "Не удалось проверить ссылку на PDF";
        let label = caption.filter(|s| !s.is_empty());
        if markdown && let Some(label) = label {
            let close = link.find("](").ok_or(invalid)?;
            link.replace_range(1..close, label);
        }
        let mut suffix = encode_trail(fragment.split('#'), markdown);
        if !markdown && let Some(label) = label {
            suffix.push('|');
            suffix.push_str(label);
        }
        let at = link.strip_suffix(end).ok_or(invalid)?.len();
        link.insert_str(at, &suffix);
        if graph::inline_links(&link).any(|(span, _, raw)| {
            span == (0..link.len())
                && self.pdf_target("", raw).and_then(|v| v.ok()).as_ref() == Some(&target)
        }) {
            return Ok(link);
        }
        Err(invalid.into())
    }

    /// Clipboard links may be pasted into a different folder. A shorter
    /// suffix is safe only when every relative resolution points here.
    pub fn clipboard_base_view(
        &self,
        path: &str,
        doc: &crate::bases::Document,
        markdown: bool,
    ) -> Result<String> {
        let name = doc
            .link_name()
            .ok_or("Нужно уникальное имя представления")?;
        let revision = doc.file_revision().ok_or("Нужен файл базы")?;
        if self.base_changed(path, revision)
            || self.revision(path, doc.source.as_bytes()) != revision
        {
            return Err("Обновите базу перед копированием".into());
        }
        let fragment = encode_trail(["", name], markdown);
        for candidate in [path.rsplit('/').next().unwrap_or(path), path] {
            let raw = if markdown || candidate.contains(['#', '[', ']', '|', '%']) {
                encode_url(candidate).replace('#', "%23")
            } else {
                candidate.to_owned()
            };
            let shadowed = |file: &str| {
                [candidate, raw.as_str()].iter().any(|suffix| {
                    file == *suffix || file.strip_suffix(*suffix).is_some_and(|s| s.ends_with('/'))
                })
            };
            if self
                .assets
                .iter()
                .chain(&self.canvases)
                .any(|p| p != path && shadowed(p))
                || self.paths.iter().any(|p| shadowed(&p[..p.len() - 3]))
            {
                continue;
            }
            let link = if markdown {
                format!("[{name}]({raw}{fragment})")
            } else {
                format!("[[{raw}{fragment}]]")
            };
            if graph::inline_links(&link).any(|(span, _, target)| {
                span == (0..link.len())
                    && self
                        .base_target("", target)
                        .is_some_and(|p| p.as_deref() == Ok(path))
                    && crate::bases::view_fragment(target)
                        .ok()
                        .flatten()
                        .as_deref()
                        == Some(name)
            }) {
                return Ok(link);
            }
        }
        Err("Нельзя однозначно указать представление базы".into())
    }

    /// The paste destination is unknown, so reject paths shadowed in any subfolder.
    pub fn clipboard_audio_time(
        &self,
        path: &str,
        frame: u32,
        rate: u32,
        markdown: bool,
    ) -> Result<String> {
        if self.local_media(path) != Some(LocalMedia::Audio) || rate == 0 {
            return Err("Аудиозапись недоступна".into());
        }
        let ms = u64::from(frame) * 1000 / u64::from(rate);
        self.media_link_at(path, ms, markdown, false)
    }
    pub fn clipboard_video_time(&self, path: &str, ms: u64, markdown: bool) -> Result<String> {
        match self.local_media(path) {
            Some(LocalMedia::Video) => self.media_link_at(path, ms, markdown, true),
            Some(LocalMedia::Audio) if crate::mixed_container(path) => {
                self.media_link_at(path, ms, markdown, false)
            }
            _ => Err("Видео недоступно".into()),
        }
    }
    fn media_link_at(&self, path: &str, ms: u64, markdown: bool, video: bool) -> Result<String> {
        let stamp = format!("{}.{:03}", ms / 1000, ms % 1000);
        let name = path.rsplit('/').next().unwrap_or(path);
        let label = format!("{}:{:02}", ms / 60000, ms / 1000 % 60);
        let invalid = "Не удалось однозначно записать ссылку на медиа";
        for candidate in [name, path] {
            let raw = if markdown || candidate.contains(['#', '[', ']', '|', '%']) {
                encode_url(candidate).replace('#', "%23")
            } else {
                candidate.to_owned()
            };
            if self.assets.iter().chain(&self.canvases).any(|p| {
                p != path
                    && [candidate, raw.as_str()].iter().any(|suffix| {
                        p == suffix || p.strip_suffix(*suffix).is_some_and(|s| s.ends_with('/'))
                    })
            }) {
                continue;
            }
            let link = if markdown {
                format!("[{label}]({raw}#t={stamp})")
            } else {
                format!("[[{raw}#t={stamp}|{label}]]")
            };
            if graph::inline_links(&link).any(|(span, _, target)| {
                span == (0..link.len())
                    && target
                        .split('|')
                        .next()
                        .is_some_and(|s| s.ends_with(&format!("#t={stamp}")))
                    && (if video {
                        self.video_target("", target)
                    } else {
                        self.audio_target("", target)
                    })
                    .is_some_and(|r| r.as_deref() == Ok(path))
            }) {
                return Ok(link);
            }
        }
        Err(invalid.into())
    }

    /// Build a Markdown list for the document or a subtree, regardless of folds.
    /// A nonempty title filter retains matching headings and their ancestors.
    /// Resolve the file once and index earlier heading trails by leaf title.
    /// Both display and source titles participate in fragment resolution.
    pub fn clipboard_outline(
        &self,
        path: &str,
        headings: &[Heading],
        root: Option<usize>,
        filter: &str,
        links: Option<bool>,
    ) -> Result<String> {
        self.render_outline(Some(path), headings, root, filter, links)
    }

    fn render_outline(
        &self,
        path: Option<&str>,
        headings: &[Heading],
        root: Option<usize>,
        filter: &str,
        links: Option<bool>,
    ) -> Result<String> {
        let (start, end, depth) = if let Some(i) = root {
            let first = headings.get(i).ok_or("Заголовок не найден")?;
            (
                i,
                headings.partition_point(|h| h.row < first.end),
                first.depth,
            )
        } else {
            (0, headings.len(), 0)
        };
        let query = references::heading_key(filter.trim());
        let mut include = vec![query.is_empty(); end];
        if !query.is_empty() {
            let mut branch = Vec::new();
            for (i, h) in headings[..end].iter().enumerate().skip(start) {
                branch.truncate(h.depth.saturating_sub(depth));
                branch.push(i);
                if references::heading_key(&h.title).contains(&query) {
                    for &index in &branch {
                        include[index] = true;
                    }
                }
            }
        }
        if !include.iter().skip(start).any(|&v| v) {
            return Err("Нет заголовков для копирования".into());
        }
        let mut output = String::new();
        let base = links
            .zip(path)
            .map(|(markdown, path)| self.clipboard_link(path, markdown))
            .transpose()?;
        let address = base
            .as_ref()
            .map(|link| {
                graph::inline_links(link)
                    .find(|(span, _, _)| *span == (0..link.len()))
                    .map(|(_, _, target)| target.to_string())
                    .ok_or("Не удалось разобрать ссылку")
            })
            .transpose()?;
        let address = address.or_else(|| links.map(|_| String::new()));
        let mut stack = Vec::<usize>::new();
        // Intern both spellings once so repeated child titles never cause
        // repeated Unicode folding of potentially long parent headings.
        let mut symbols = std::collections::HashMap::<String, usize>::new();
        let mut intern = |text: &str| {
            let next = symbols.len();
            *symbols.entry(references::heading_key(text)).or_insert(next)
        };
        let mut titles = Vec::<(usize, usize)>::new();
        let mut prior = std::collections::HashMap::<usize, Vec<usize>>::new();
        let mut parents = Vec::new();
        let mut comparisons = 0usize;
        for (i, h) in headings[..end].iter().enumerate() {
            stack.truncate(h.depth);
            parents.push(stack.last().copied());
            stack.push(i);
            let (name, source) = if links.is_some() {
                let name = intern(&h.title);
                let source = if h.title == h.source_title {
                    name
                } else {
                    intern(&h.source_title)
                };
                titles.push((name, source));
                (name, source)
            } else {
                (0, 0)
            };
            if i >= start && include[i] {
                let label = h.title.split_whitespace().collect::<Vec<_>>().join(" ");
                let invalid = || {
                    format!(
                        "Нельзя точно сослаться на заголовок в строке {}. Скопируйте список без ссылок",
                        h.row + 1
                    )
                };
                output.push_str(&"    ".repeat(h.depth.saturating_sub(depth)));
                output.push_str("- ");
                if let (Some(markdown), Some(addr)) = (links, &address) {
                    if stack.iter().any(|&n| {
                        let s = &headings[n].title;
                        s.trim().is_empty()
                            || s.trim() != s
                            || s.contains(['|', '[', ']', '\r', '\n', '\\'])
                    }) || headings[stack[0]].title.starts_with('^')
                    {
                        return Err(invalid());
                    }
                    // A shorter trail can also match a suffix of an earlier,
                    // more deeply nested heading. Never link to the wrong row.
                    if let Some(candidates) = prior.get(&name) {
                        for &candidate in candidates {
                            comparisons += 1;
                            if comparisons > 1_000_000 {
                                return Err(
                                    "Слишком много повторов. Скопируйте список без ссылок".into()
                                );
                            }
                            let mut ancestor = parents[candidate];
                            if stack[..stack.len() - 1].iter().rev().all(|&part| {
                                let Some(n) = ancestor else { return false };
                                ancestor = parents[n];
                                let expected = titles[part].0;
                                titles[n].0 == expected || titles[n].1 == expected
                            }) {
                                return Err(invalid());
                            }
                        }
                    }
                    let fragment =
                        encode_trail(stack.iter().map(|&n| headings[n].title.as_str()), markdown);
                    let target = format!("{addr}#{fragment}");
                    let link = if markdown {
                        format!("[{label}]({target})")
                    } else {
                        format!("[[{target}|{label}]]")
                    };
                    if !graph::inline_links(&link).any(|(span, _, raw)| {
                        span == (0..link.len()) && references::address(raw) == target
                    }) {
                        return Err(invalid());
                    }
                    output.push_str(&link);
                } else {
                    output.push_str(&label);
                }
                output.push('\n');
                if output.len() > 4 * 1024 * 1024 {
                    return Err("Оглавление превышает 4 МиБ".into());
                }
            }
            if links.is_some() {
                if source != name {
                    prior.entry(source).or_default().push(i);
                }
                prior.entry(name).or_default().push(i);
            }
        }
        Ok(output)
    }

    /// Insert a self-contained Markdown list, or refresh an explicitly
    /// selected local heading list. Never infer a replacement from the caret.
    pub fn edit_toc(
        &self,
        src: &str,
        selections: &[(std::ops::Range<usize>, bool)],
        markdown: bool,
    ) -> Result<FormatEdit> {
        use pulldown_cmark::{Event, Options, Parser, Tag};
        fn standalone_list(src: &str, start: usize, end: usize) -> bool {
            let body = properties::body(src);
            let base = src.len() - body.len();
            let mut depth = 0usize;
            for (event, span) in
                Parser::new_ext(body, Options::ENABLE_TABLES | Options::ENABLE_MATH)
                    .into_offset_iter()
            {
                match event {
                    Event::Start(Tag::List(None)) if depth == 0 && base + span.start == start => {
                        return base + span.start + body[span].trim_end_matches(['\n', '\r']).len()
                            == end;
                    }
                    Event::Start(_) => depth += 1,
                    Event::End(_) => depth = depth.saturating_sub(1),
                    _ => {}
                }
            }
            false
        }
        let [(selection, _)] = selections else {
            return Err("Для оглавления оставьте один курсор или одно выделение".into());
        };
        let raw = src.get(selection.clone()).ok_or("Недопустимое выделение")?;
        templates::check_body_position(src, selection.start)?;
        let newline = if src.contains("\r\n") { "\r\n" } else { "\n" };
        let start = selection.start;
        let mut end = selection.end;
        if selection.is_empty() {
            if (start > 0 && !src[..start].ends_with('\n'))
                || (start < src.len() && !src[start..].starts_with(newline))
            {
                return Err("Поставьте курсор на пустую строку для вставки оглавления".into());
            }
        } else {
            let list = raw.strip_suffix(newline).unwrap_or(raw);
            end = start + list.len();
            let valid = !list.is_empty()
                && list.lines().all(|line| {
                    let item = line.trim_start_matches(' ');
                    let Some(link) = ["- ", "+ ", "* "]
                        .iter()
                        .find_map(|prefix| item.strip_prefix(prefix))
                    else {
                        return false;
                    };
                    graph::inline_links(link).any(|(span, _, target)| {
                        span == (0..link.len())
                            && references::address(target)
                                .strip_prefix('#')
                                .is_some_and(|s| !s.is_empty() && !s.starts_with('^'))
                    })
                });
            if !valid || !standalone_list(src, start, end) {
                return Err("Для обновления выделите весь отдельный список ссылок на заголовки этой заметки".into());
            }
        }
        if delimiters::comment_ranges(src)
            .iter()
            .any(|r| r.start < end && start < r.end)
        {
            return Err("Оглавление нельзя поместить в комментарий".into());
        }
        let headings = references::outline(src);
        let list = self.render_outline(None, &headings, None, "", Some(markdown))?;
        let list = list.trim_end_matches('\n').replace('\n', newline);
        let before = &src[..start];
        let after = &src[end..];
        let pad_before = selection.is_empty()
            && !before.is_empty()
            && !before
                .strip_suffix(newline)
                .is_some_and(|s| s.is_empty() || s.ends_with('\n'));
        let pad_after = selection.is_empty()
            && after
                .strip_prefix(newline)
                .is_some_and(|s| !s.is_empty() && !s.starts_with(newline));
        let mut text = String::new();
        if pad_before {
            text.push_str(newline);
        }
        let first = start + text.len();
        text.push_str(&list);
        let last = start + text.len();
        if pad_after {
            text.push_str(newline);
        }
        let mut edit = FormatEdit {
            range: start..end,
            text,
            selections: vec![(first..last, false)],
        };
        // CommonMark can join lists even across a blank line. Keep the existing
        // bullet on refresh, or choose another bullet to isolate a new list.
        let preferred = if selection.is_empty() {
            '-'
        } else {
            raw.trim_start().chars().next().unwrap_or('-')
        };
        let mut updated = src.to_owned();
        let mut isolated = false;
        for bullet in std::iter::once(preferred)
            .chain(['-', '+', '*'].into_iter().filter(|&b| b != preferred))
        {
            let marker = bullet.to_string();
            let begin = first - start;
            let finish = last - start;
            let mut cursor = begin;
            for line in list.split_inclusive('\n') {
                let pos = cursor + line.len() - line.trim_start_matches(' ').len();
                if pos >= finish || !line.trim_start_matches(' ').starts_with("- ") {
                    return Err("Не удалось собрать список заголовков".into());
                }
                edit.text.replace_range(pos..pos + 1, &marker);
                cursor += line.len();
            }
            if !edit.body_only(src) {
                return Err("Оглавление затрагивает свойства заметки".into());
            }
            updated.replace_range(edit.range.clone(), &edit.text);
            if standalone_list(&updated, first, last) {
                isolated = true;
                break;
            }
            updated.clear();
            updated.push_str(src);
        }
        if !isolated
            || delimiters::comment_ranges(&updated)
                .iter()
                .any(|r| r.start < last && first < r.end)
        {
            return Err("Поместите оглавление вне других блоков Markdown".into());
        }
        let next = references::outline(&updated);
        if next.len() != headings.len()
            || next.iter().zip(&headings).any(|(a, b)| {
                a.level != b.level || a.title != b.title || a.source_title != b.source_title
            })
        {
            return Err("Вставка меняет структуру разделов. Выберите другую строку".into());
        }
        Ok(edit)
    }

    /// A link copied out of a reading page must work outside that note.
    pub fn clipboard_fragment(
        &self,
        mark: &Bookmark,
        text: &str,
        markdown: bool,
    ) -> Result<String> {
        let (path, fragment) = match mark {
            Bookmark::Block { path, id } => (path, encode_trail([id.as_str()], markdown)),
            Bookmark::Heading { path, trail, .. } => {
                if trail.iter().any(|part| {
                    part.trim().is_empty() || part.contains(['|', '[', ']', '\n', '\r'])
                }) {
                    return Err("Заголовок нельзя однозначно записать в ссылке".into());
                }
                (
                    path,
                    encode_trail(trail.iter().map(String::as_str), markdown),
                )
            }
            _ => return Err("Нужен раздел или блок".into()),
        };
        let row = mark.row(text)?;
        let mut link = self.clipboard_link(path, markdown)?;
        let at = link.len() - if markdown { 1 } else { 2 };
        link.insert_str(at, &format!("#{fragment}"));
        let valid = graph::inline_links(&link).any(|(span, _, target)| {
            span == (0..link.len())
                && self.resolve(path, target).as_ref() == Some(path)
                && fragment_row(text, target) == Some(row)
        });
        if !valid {
            return Err("Ссылка не ведёт к выбранному разделу или блоку".into());
        }
        Ok(link)
    }

    /// The caller inserts the leading exclamation mark for an embed.
    pub fn new_link(
        &self,
        from: &str,
        to: &str,
        fragment: &str,
        caption: Option<&str>,
        format: LinkFormat,
    ) -> Result<String> {
        let encoded = if self.is_base(to) && !fragment.is_empty() {
            let view = fragment
                .strip_prefix('#')
                .filter(|name| valid_view_name(name))
                .ok_or("Недопустимое имя представления")?;
            if Self::named_views(&self.read_definition(to)?, view)?.len() != 1 {
                return Err("Представление отсутствует или имя неоднозначно".into());
            }
            encode_trail(["", view], format.markdown)
        } else {
            encode_trail(fragment.split('#'), format.markdown)
        };
        self.link_with_fragment(from, to, fragment, &encoded, caption, format)
    }

    pub(super) fn link_with_fragment(
        &self,
        from: &str,
        to: &str,
        fragment: &str,
        encoded: &str,
        caption: Option<&str>,
        format: LinkFormat,
    ) -> Result<String> {
        let note = self.paths.contains(to);
        let base_view = self.is_base(to) && !fragment.is_empty();
        let pdf = self.local_media(to) == Some(LocalMedia::Pdf);
        if pdf && !fragment.is_empty() {
            PdfTarget::new(to.to_owned()).fragment(fragment)?;
        }
        if !(self.paths.contains(from) || (note && fragment.is_empty() && self.is_board(from)))
            || !(note || self.assets.contains(to) || self.canvases.contains(to))
        {
            return Err("Не найдена цель ссылки".into());
        }
        if to.contains(['#', '|', '[', ']', '\r', '\n'])
            || !fragment.is_empty()
                && ((!note && !pdf && !base_view)
                    || !fragment.starts_with('#')
                    || fragment.len() == 1)
            || fragment.contains(['|', '[', ']', '\r', '\n'])
            || caption.is_some_and(|s| s.contains(['[', ']', '\n', '\r']))
        {
            return Err("Неподдерживаемые символы в ссылке".into());
        }
        let base = to.rsplit('/').next().unwrap();
        let short = if note { &base[..base.len() - 3] } else { base };
        let unique = if note {
            self.paths.candidates(base).len() == 1
        } else {
            self.attachment_candidates(base).take(2).count() == 1
        };
        let local = from == to && !fragment.is_empty();
        let matches = |raw: &str| {
            if base_view
                && crate::bases::view_fragment(raw).ok().flatten().as_deref()
                    != fragment.strip_prefix('#')
            {
                return false;
            }
            if note {
                self.resolve(from, raw).as_deref() == Some(to)
                    && self
                        .attachment_target(from, raw.split('#').next().unwrap())
                        .is_none()
            } else {
                self.attachment_target(from, raw.split('#').next().unwrap())
                    .is_some_and(|r| r.as_deref() == Ok(to))
                    && self.resolve(from, raw).is_none()
            }
        };
        let mut paths = Vec::new();
        if local {
            paths.push(String::new())
        } else {
            if format.path == LinkPath::Shortest && unique {
                paths.push(base.to_owned())
            }
            if format.path != LinkPath::Relative && (unique || to.contains('/')) {
                paths.push(to.to_owned())
            }
            let mut relative = rename::relative(from, to);
            if !relative.starts_with("../") {
                relative.insert_str(0, "./")
            }
            paths.push(relative);
        }
        for mut path in paths {
            if note
                && !format.markdown
                && !local
                && path.ends_with(".md")
                && !path[..path.len() - 3].to_ascii_lowercase().ends_with(".md")
            {
                path.truncate(path.len() - 3);
            }
            if !local && path.is_empty() {
                continue;
            }
            let raw = if format.markdown {
                format!("{}{encoded}", encode_url(&path))
            } else {
                format!("{path}{encoded}")
            };
            if !matches(&raw) {
                continue;
            }
            let label = caption.filter(|s| !s.is_empty());
            let rendered = if format.markdown {
                let default = if local {
                    fragment[1..].to_string()
                } else {
                    format!("{short}{fragment}")
                };
                format!("[{}]({raw})", label.unwrap_or(&default))
            } else if let Some(label) = label.filter(|s| *s != raw) {
                format!("[[{raw}|{label}]]")
            } else {
                format!("[[{raw}]]")
            };
            if graph::inline_links(&rendered)
                .any(|(r, _, target)| r == (0..rendered.len()) && matches(target))
            {
                return Ok(rendered);
            }
        }
        Err("Нельзя однозначно указать цель ссылки".into())
    }
}
