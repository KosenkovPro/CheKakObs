use crate::{MediaTime, PdfTarget, Result, Vault};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FileKind {
    Note,
    MissingNote,
    Pdf,
    Video,
    Audio,
    Base,
    Canvas,
    Image,
    Csv,
}

pub enum FileTarget {
    Pdf(PdfTarget),
    Video(String, MediaTime),
    Audio(String, MediaTime),
    Base(String),
    Canvas(String),
    Image(String),
    Csv(String),
}

impl FileTarget {
    pub fn destination(self) -> (FileKind, String) {
        match self {
            Self::Pdf(t) => (FileKind::Pdf, t.path),
            Self::Video(p, _) => (FileKind::Video, p),
            Self::Audio(p, _) => (FileKind::Audio, p),
            Self::Base(p) => (FileKind::Base, p),
            Self::Canvas(p) => (FileKind::Canvas, p),
            Self::Image(p) => (FileKind::Image, p),
            Self::Csv(p) => (FileKind::Csv, p),
        }
    }
}

impl Vault {
    /// Navigation prefers recognized attachments to a Markdown note with the
    /// same title. A bad fragment must not fall through to a note or creation.
    pub fn navigation_paths(&self, from: &str, link: &str) -> Vec<String> {
        match self.file_target(from, link) {
            None => self.link_targets(from, link),
            Some(Ok(file)) => vec![file.destination().1],
            Some(Err(_)) => {
                let name = crate::references::path_part(link).trim();
                // Resolve literal percent escapes before their decoded spelling,
                // using exactly the same lookup order as attachment_target.
                match self.attachment_with(from, name, |short| {
                    let paths: Vec<_> = self
                        .attachment_candidates(short)
                        .map(str::to_owned)
                        .collect();
                    match paths.as_slice() {
                        [] => None,
                        [only] => Some(Ok(only.clone())),
                        _ => Some(Err(paths)),
                    }
                }) {
                    Some(Err(paths)) => paths,
                    _ => Vec::new(),
                }
            }
        }
    }

    /// Build an ephemeral address for the selected file. Reparse it before
    /// dispatch so a literal percent escape can never redirect this choice.
    pub fn selected_file_link(
        &self,
        from: &str,
        link: &str,
        path: &str,
    ) -> Result<(String, FileKind)> {
        if !(self.assets.contains(path) || self.canvases.contains(path)) {
            return Err("Вложение недоступно".into());
        }
        let mut relative = crate::rename::relative(from, path);
        if !relative.starts_with("../") {
            relative.insert_str(0, "./");
        }
        let suffix = &link[crate::references::path_part(link).len()..];
        let encoded = crate::link_format::encode_url(&relative).replace('#', "%23");
        let mut error = None;
        for address in [encoded, relative] {
            if address.contains(['#', '|', ':', '\\', '\0']) {
                continue;
            }
            let candidate = format!("{address}{suffix}");
            match self.file_target(from, &candidate) {
                Some(Ok(file)) => {
                    let (kind, actual) = file.destination();
                    if actual == path {
                        return Ok((candidate, kind));
                    }
                }
                Some(Err(message)) => error = Some(message),
                _ => {}
            }
        }
        Err(error.unwrap_or_else(|| "Уточните путь к вложению".into()))
    }

    /// Index only. Some(Err) reserves a recognized target even when its
    /// fragment is invalid or the file name is ambiguous.
    pub fn file_target(&self, from: &str, link: &str) -> Option<Result<FileTarget>> {
        if let Some(pdf) = self.pdf_target(from, link) {
            return Some(pdf.map(FileTarget::Pdf));
        }
        if let Some(video) = self.video_target(from, link) {
            return Some(
                video.and_then(|path| Ok(FileTarget::Video(path, MediaTime::parse(link)?))),
            );
        }
        if let Some(audio) = self.audio_target(from, link) {
            return Some(
                MediaTime::parse(link).and_then(|time| Ok(FileTarget::Audio(audio?, time))),
            );
        }
        if let Some(base) = self.base_target(from, link) {
            return Some(base.map(FileTarget::Base));
        }
        if let Some(canvas) = self.board_target(from, link) {
            return Some(canvas.map(FileTarget::Canvas));
        }
        // CSV exports are ordinary files, not media. Only reveal an exact
        // sibling of the source note. Never search another folder by basename.
        let name = crate::references::path_part(link).trim();
        if name
            .get(name.len().saturating_sub(4)..)
            .is_some_and(|s| s.eq_ignore_ascii_case(".csv"))
        {
            let leaf = name.strip_prefix("./").unwrap_or(name);
            if !leaf.starts_with('.') && !leaf.contains(['/', '\\', ':', '\0']) {
                let path = from
                    .rsplit_once('/')
                    .map_or_else(|| leaf.to_owned(), |(dir, _)| format!("{dir}/{leaf}"));
                if self.other_files.contains(&path) {
                    return Some(Ok(FileTarget::Csv(path)));
                }
            }
        }
        self.picture_target(from, link)
            .map(|p| p.map(FileTarget::Image))
    }
}
