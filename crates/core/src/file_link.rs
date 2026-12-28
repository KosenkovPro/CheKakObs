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
}

pub enum FileTarget {
    Pdf(PdfTarget),
    Video(String, MediaTime),
    Audio(String, MediaTime),
    Base(String),
    Canvas(String),
    Image(String),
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
        }
    }
}

impl Vault {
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
        self.picture_target(from, link)
            .map(|p| p.map(FileTarget::Image))
    }
}
