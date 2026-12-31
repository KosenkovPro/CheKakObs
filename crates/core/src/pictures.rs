use super::*;
use std::io::Read;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Picture {
    pub path: String,
    pub size: Option<(u32, Option<u32>)>,
    /// Source note and outer Markdown destination for a linked image.
    pub link: Option<(String, String)>,
}

pub(super) fn dimensions(raw: &str) -> Option<(u32, Option<u32>)> {
    let valid = |s: &str| s.parse::<u32>().ok().filter(|v| (1..=16384).contains(v));
    if let Some((w, h)) = raw.split_once(['x', 'X']) {
        Some((valid(w)?, Some(valid(h)?)))
    } else {
        Some((valid(raw)?, None))
    }
}

/// Return the caption before an embed size, excluding the table escape.
/// A size without a caption returns an empty prefix.
pub(super) fn sized_caption(raw: &str) -> Option<&str> {
    let (label, size) = raw.rsplit_once('|').unwrap_or(("", raw));
    dimensions(size.trim())?;
    Some(label.strip_suffix('\\').unwrap_or(label))
}

pub(super) fn is_image(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp" | "svg"
        )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalMedia {
    Pdf,
    Picture,
    Audio,
    Video,
}
impl Vault {
    /// A path supplied by the file index is already resolved. Never parse #, | or
    /// percent escapes here, or fall back to another folder with the same basename.
    pub fn local_media(&self, path: &str) -> Option<LocalMedia> {
        if !self.assets.contains(path) {
            return None;
        }
        Self::media_extension(path)
    }

    // Syntax only. Always use local_media before acting on a user-supplied path.
    pub(crate) fn media_extension(path: &str) -> Option<LocalMedia> {
        if is_image(path) {
            Some(LocalMedia::Picture)
        } else if path.to_ascii_lowercase().ends_with(".pdf") {
            Some(LocalMedia::Pdf)
        } else if video_type(path).is_some() {
            Some(LocalMedia::Video)
        } else if playback::supported(path) {
            Some(LocalMedia::Audio)
        } else {
            None
        }
    }
    pub fn video_target(&self, from: &str, link: &str) -> Option<Result<String>> {
        let name = video_link(link)?;
        self.attachment_target(from, name).map(|p| {
            p.and_then(|path| {
                if self.local_media(&path) == Some(LocalMedia::Video) {
                    Ok(path)
                } else {
                    Err("Неподдерживаемый тип видео".into())
                }
            })
        })
    }
    pub fn video_source(&self, path: &str) -> Result<(std::fs::File, &'static str)> {
        let mime = match self.local_media(path) {
            Some(LocalMedia::Video) => video_type(path).ok_or("Неподдерживаемый тип видео")?,
            Some(LocalMedia::Audio) if crate::mixed_container(path) => {
                if path.to_ascii_lowercase().ends_with(".webm") {
                    "video/webm"
                } else {
                    "video/3gpp"
                }
            }
            _ => return Err("Видео недоступно".into()),
        };
        let source = self.search_attachment(path)?;
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1 | 4);
        }
        let file = options.open(&source).map_err(err)?;
        if !file.metadata().map_err(err)?.is_file()
            || source.canonicalize().map_err(err)? != source
            || same_file::Handle::from_file(file.try_clone().map_err(err)?).map_err(err)?
                != same_file::Handle::from_path(&source).map_err(err)?
        {
            return Err("Видео недоступно".into());
        }
        Ok((file, mime))
    }
    /// Two independent cursors over the same file, for separate audio and video demuxers.
    pub fn video_streams(
        &self,
        path: &str,
    ) -> Result<(std::fs::File, std::fs::File, &'static str)> {
        let (video, mime) = self.video_source(path)?;
        let (audio, _) = self.video_source(path)?;
        if video.metadata().map_err(err)?.len() == 0
            || same_file::Handle::from_file(video.try_clone().map_err(err)?).map_err(err)?
                != same_file::Handle::from_file(audio.try_clone().map_err(err)?).map_err(err)?
        {
            return Err("Пустое или изменившееся видео".into());
        }
        Ok((video, audio, mime))
    }
    pub fn picture_target(&self, from: &str, link: &str) -> Option<Result<String>> {
        let name = crate::references::path_part(link).trim();
        if !is_image(name)
            && !is_image(
                &percent_encoding::percent_decode_str(name)
                    .decode_utf8()
                    .ok()?,
            )
        {
            return None;
        }
        self.attachment_target(from, name)
    }
    pub(super) fn attachment_target(&self, from: &str, name: &str) -> Option<Result<String>> {
        self.attachment_with(from, name, |name| {
            let mut candidates = self.attachment_candidates(name);
            let path = candidates.next()?;
            if candidates.next().is_some() {
                return Some(Err(format!("Уточните путь к вложению · {name}")));
            }
            Some(Ok(path.to_owned()))
        })
    }

    pub(super) fn attachment_candidates(&self, name: &str) -> impl Iterator<Item = &str> {
        self.assets
            .candidates(name)
            .iter()
            .chain(self.canvases.candidates(name))
            .map(AsRef::as_ref)
    }

    pub(super) fn attachment_with<E>(
        &self,
        from: &str,
        name: &str,
        short: impl Fn(&str) -> Option<std::result::Result<String, E>>,
    ) -> Option<std::result::Result<String, E>> {
        self.indexed_file_with(from, name, true, short)
    }

    pub(super) fn indexed_file_with<E>(
        &self,
        from: &str,
        name: &str,
        require_dot: bool,
        short: impl Fn(&str) -> Option<std::result::Result<String, E>>,
    ) -> Option<std::result::Result<String, E>> {
        let find = |name: &str| {
            if require_dot && !name.contains('.') {
                return None;
            }
            self.locate_attachment(from, name, &short)
        };
        find(name).or_else(|| {
            if !name.contains('%') {
                return None;
            }
            let decoded = percent_encoding::percent_decode_str(name)
                .decode_utf8()
                .ok()?;
            (decoded != name).then(|| find(&decoded)).flatten()
        })
    }

    fn locate_attachment<E>(
        &self,
        from: &str,
        name: &str,
        short: impl Fn(&str) -> Option<std::result::Result<String, E>>,
    ) -> Option<std::result::Result<String, E>> {
        if name.contains([':', '\\', '\0']) || name.starts_with('/') {
            return None;
        }
        if name.contains('/') {
            let mut parts = from.split('/').collect::<Vec<_>>();
            parts.pop();
            for component in name.split('/') {
                match component {
                    ".." => {
                        parts.pop()?;
                    }
                    "." => {}
                    _ => parts.push(component),
                }
            }
            let local = parts.join("/");
            let indexed = |path: &str| {
                self.assets
                    .lookup(path)
                    .or_else(|| self.canvases.lookup(path))
            };
            return indexed(&local).or_else(|| indexed(name)).map(Ok);
        }
        short(name)
    }

    /// Local pictures inside one link, with source ranges including the '!'.
    pub fn caption_pictures(
        &self,
        from: &str,
        raw: &str,
        target: &str,
        resolve: impl Fn(usize, &str) -> Option<String>,
        span: &std::ops::Range<usize>,
        row: Option<&MarkdownRow>,
    ) -> Vec<(std::ops::Range<usize>, Picture)> {
        if span.len() != raw.len() {
            return Vec::new();
        }
        let images = graph::linked_images(raw);
        if images.is_empty() || row.is_some_and(|row| !row.contains_span(span)) {
            return Vec::new();
        }
        // The enclosing destination may be defined elsewhere in the note.
        // Use the same resolved address as the text in the caption.
        if crate::markup::link_caption(raw, target).is_none() {
            return Vec::new();
        }
        images
            .into_iter()
            .filter_map(|(inner, address)| {
                let r = inner.start - 1..inner.end;
                let source = span.start + r.start..span.start + r.end;
                let resolved;
                let spelling = if address.is_none() {
                    resolved = resolve(source.start, &raw[r])?;
                    &resolved
                } else {
                    &raw[r]
                };
                let mut pic = self.picture_at(from, spelling, &source, row)?.ok()?;
                pic.link = Some((from.to_owned(), target.to_owned()));
                Some((source, pic))
            })
            .collect()
    }

    /// A table escapes pipe separators in wiki sizes and Markdown alt text.
    /// Only unescape after confirming the full embed belongs to one cell.
    pub fn picture_at(
        &self,
        from: &str,
        raw: &str,
        span: &std::ops::Range<usize>,
        row: Option<&MarkdownRow>,
    ) -> Option<Result<Picture>> {
        if let Some((inner, _, _)) = graph::linked_image(raw) {
            let (whole, _, target) = graph::visible_links(raw, raw).next()?;
            if whole != (0..raw.len()) {
                return None;
            }
            crate::markup::link_caption(raw, target)?;
            return self
                .picture_at(from, &raw[inner.start - 1..inner.end], span, row)
                .map(|result| {
                    result.map(|mut picture| {
                        picture.link = Some((from.to_owned(), target.to_owned()));
                        picture
                    })
                });
        }
        if let Some(row) = row {
            if !row.contains_span(span) {
                return None;
            }
            if raw.contains("\\|") {
                return self.picture(from, &raw.replace("\\|", "|"));
            }
        }
        self.picture(from, raw)
    }

    /// Only resolve indexed Canvas paths. A tile never loads the linked note or a URL.
    pub fn canvas_picture_at(
        &self,
        from: &str,
        raw: &str,
        span: &std::ops::Range<usize>,
        row: Option<&MarkdownRow>,
    ) -> Option<Result<Picture>> {
        let logical;
        let raw = if let Some(row) = row {
            if !row.contains_span(span) {
                return None;
            }
            logical = crate::references::logical(raw);
            &logical
        } else {
            raw
        };
        let source = raw.strip_prefix('!')?;
        let (r, _, target) = graph::visible_links(source, source).next()?;
        if r != (0..source.len()) {
            return None;
        }
        self.canvas_picture(from, source, target)
    }

    pub(crate) fn canvas_picture(
        &self,
        from: &str,
        source: &str,
        target: &str,
    ) -> Option<Result<Picture>> {
        let file = self.board_target(from, target)?;
        Some(file.and_then(|path| {
            if !self.is_board(&path) {
                return Err("Холст недоступен".into());
            }
            let caption = graph::inline_label(source, target);
            let size = dimensions(caption.rsplit('|').next().unwrap_or_default().trim());
            Ok(Picture {
                path,
                size,
                link: Some((from.to_owned(), target.to_owned())),
            })
        }))
    }

    pub fn picture(&self, from: &str, line: &str) -> Option<Result<Picture>> {
        let (target, size) =
            if let Some(inner) = line.strip_prefix("![[").and_then(|s| s.strip_suffix("]]")) {
                if inner.contains(['[', ']']) {
                    return None;
                }
                let (path, caption) = inner.split_once('|').unwrap_or((inner, ""));
                (path, dimensions(caption.rsplit('|').next()?.trim()))
            } else {
                let source = line.strip_prefix('!')?;
                let (range, _, path) = graph::visible_links(source, source).next()?;
                if range != (0..source.len()) {
                    return None;
                }
                let caption = graph::inline_label(source, path);
                (path, dimensions(caption.rsplit('|').next()?.trim()))
            };
        let name = target.split('#').next()?.trim();
        if name.is_empty() || name.contains(':') || name.starts_with('/') {
            return None;
        }
        let decoded = percent_encoding::percent_decode_str(name)
            .decode_utf8()
            .ok()?;
        if !is_image(&decoded) && !is_image(name) {
            return None;
        }
        let path = self.picture_target(from, name);
        if path.is_none() && self.resolve(from, name).is_some() {
            return None;
        }
        Some(
            path.unwrap_or_else(|| Err(format!("Изображение недоступно · {name}")))
                .map(|path| Picture {
                    path,
                    size,
                    link: None,
                }),
        )
    }

    pub fn image_choices<'a>(&'a self, query: &str) -> Vec<&'a str> {
        let q = query.to_lowercase();
        self.assets
            .iter()
            .filter(|s| is_image(s) && (q.is_empty() || s.to_lowercase().contains(&q)))
            .take(4)
            .map(String::as_str)
            .collect()
    }
    fn image_path(&self, path: &str) -> Result<PathBuf> {
        if self.assets.contains(path) && is_image(path) {
            let p = self.root.join(path);
            if p.canonicalize().map_err(err)? == p && p.is_file() {
                return Ok(p);
            }
        }
        Err("Изображение недоступно".into())
    }

    pub fn image_stamp(&self, path: &str) -> Option<(u64, std::time::SystemTime)> {
        let m = self.image_path(path).ok()?.metadata().ok()?;
        Some((m.len(), m.modified().ok()?))
    }

    /// Return the revision of exactly the bytes handed to the image decoder.
    /// A replacement may preserve both file size and modification time.
    pub fn image_snapshot(&self, path: &str) -> Result<(String, Vec<u8>)> {
        let bytes = self.image_bytes(path)?;
        Ok((hash(&bytes), bytes))
    }

    pub fn image_bytes(&self, path: &str) -> Result<Vec<u8>> {
        let file = fs::File::open(self.image_path(path)?).map_err(err)?;
        let limit = if path.to_ascii_lowercase().ends_with(".svg") {
            2 << 20
        } else {
            16 << 20
        };
        let mut bytes = Vec::new();
        file.take(limit + 1).read_to_end(&mut bytes).map_err(err)?;
        if bytes.len() as u64 > limit {
            return Err("Слишком большой файл изображения".into());
        }
        Ok(bytes)
    }
}

pub(super) fn video_link(link: &str) -> Option<&str> {
    let name = crate::references::path_part(link).trim();
    if name.contains(':') || name.starts_with("//") {
        return None;
    }
    video_type(
        &percent_encoding::percent_decode_str(name)
            .decode_utf8()
            .ok()?,
    )?;
    Some(name)
}

fn video_type(path: &str) -> Option<&'static str> {
    match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "mp4" => Some("video/mp4"),
        "mov" => Some("video/quicktime"),
        "mkv" => Some("video/x-matroska"),
        "ogv" => Some("video/ogg"),
        _ => None,
    }
}
