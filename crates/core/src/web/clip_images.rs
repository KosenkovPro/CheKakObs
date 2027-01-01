use super::{Clip, ClipDraft, Result, Vault};
use base64::Engine;
use image::ImageEncoder;
use serde::Deserialize;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Images(Vec<(Format, Arc<[u8]>)>, usize);

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Format {
    #[default]
    Png,
    Jpeg,
    Bmp,
    Webp,
    Pdf,
}

impl Format {
    fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Bmp => "bmp",
            Self::Webp => "webp",
            Self::Pdf => "pdf",
        }
    }

    fn encode(self, bytes: &[u8], width: u32, height: u32) -> Result<Arc<[u8]>> {
        use image::{
            ExtendedColorType::*,
            codecs::{bmp, jpeg, png, webp},
        };
        let mut data = Vec::new();
        match self {
            Self::Pdf => return Err("Для PDF нужен набор страниц".into()),
            Self::Png => png::PngEncoder::new(&mut data).write_image(bytes, width, height, Rgba8),
            Self::Webp => {
                webp::WebPEncoder::new_lossless(&mut data).write_image(bytes, width, height, Rgba8)
            }
            Self::Jpeg | Self::Bmp => {
                let mut rgb = Vec::with_capacity(bytes.len() / 4 * 3);
                for pixel in bytes.as_chunks::<4>().0 {
                    if pixel[3] != 255 {
                        return Err("Для прозрачной картинки выберите PNG или WebP".into());
                    }
                    rgb.extend_from_slice(&pixel[..3]);
                }
                if matches!(self, Self::Bmp) {
                    bmp::BmpEncoder::new(&mut data).encode(&rgb, width, height, Rgb8)
                } else {
                    jpeg::JpegEncoder::new_with_quality(&mut data, 90)
                        .write_image(&rgb, width, height, Rgb8)
                }
            }
        }
        .map_err(crate::err)?;
        Ok(data.into())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pixels<'a> {
    width: u32,
    height: u32,
    rgba: &'a str,
    #[serde(default)]
    format: Format,
}

impl<'de> Deserialize<'de> for Images {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error;
        let items = Vec::<Pixels>::deserialize(d)?;
        let bad = || D::Error::custom("Недопустимое изображение в вырезке");
        if items.len() > 8 {
            return Err(bad());
        }
        let mut images = Vec::new();
        let mut pages = super::clip_pdf::Pages::default();
        for Pixels {
            width,
            height,
            rgba,
            format,
        } in items
        {
            if !(1..=960).contains(&width)
                || !(1..=960).contains(&height)
                || width * height > 320000
            {
                return Err(bad());
            }
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(rgba)
                .map_err(|_| bad())?;
            if bytes.len() != (width * height * 4) as usize {
                return Err(bad());
            }
            if matches!(format, Format::Pdf) {
                pages.push(width, height, bytes);
                continue;
            }
            images.push((
                format,
                format
                    .encode(&bytes, width, height)
                    .map_err(D::Error::custom)?,
            ));
        }
        let count = pages.len();
        if count > 0 {
            images.push((Format::Pdf, pages.finish().into()));
        }
        Ok(Self(images, count))
    }
}

impl Clip {
    pub fn csv_count(&self) -> usize {
        self.tables.len()
    }
    pub fn image_count(&self) -> usize {
        self.images.0.len() - usize::from(self.pdf_pages() > 0)
    }
    pub fn pdf_pages(&self) -> usize {
        self.images.1
    }
}

impl ClipDraft {
    pub fn image_paths(&self) -> impl Iterator<Item = &str> {
        self.images
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| !name.ends_with(".pdf") && !name.ends_with(".csv"))
    }
    pub fn csv_paths(&self) -> impl Iterator<Item = &str> {
        self.images
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| name.ends_with(".csv"))
    }
    pub fn pdf_path(&self) -> Option<&str> {
        self.images
            .iter()
            .map(|(name, _)| name.as_str())
            .find(|name| name.ends_with(".pdf"))
    }
    pub(super) fn attach(&mut self, v: &Vault, clip: &Clip, lang: crate::UiLanguage) -> Result<()> {
        let prefix = self
            .path
            .rsplit_once('/')
            .map_or(String::new(), |(dir, _)| format!("{dir}/"));
        let items = clip
            .images
            .0
            .iter()
            .map(|(format, data)| (format.extension(), data))
            .chain(clip.tables.iter().map(|data| ("csv", data)));
        for (i, (ext, data)) in items.enumerate() {
            let hash = crate::hash(data);
            let stem = format!("clip-{}-{}", &hash[..16], i + 1);
            let mut found = false;
            for n in 0..1000 {
                let name = if n == 0 {
                    format!("{stem}.{ext}")
                } else {
                    format!("{stem}-{n}.{ext}")
                };
                let path = format!("{prefix}{name}");
                if v.attachment_target("", &name).is_some()
                    || v.entry_destination(&path)?
                        .try_exists()
                        .map_err(crate::err)?
                {
                    continue;
                }
                if ext == "csv" {
                    let number = i + 1 - clip.images.0.len();
                    self.body.push_str(&format!(
                        "\n\n[{} {number} · CSV]({name})\n",
                        lang.text("Таблица", "Table")
                    ));
                } else {
                    self.body.push_str(&format!("\n\n![]({name})\n"));
                }
                self.images.push((path, data.clone()));
                found = true;
                break;
            }
            if !found {
                return Err("Нет свободного имени для вложения".into());
            }
        }
        Ok(())
    }
}

impl Vault {
    pub(super) fn create_clip_files(
        &mut self,
        draft: &ClipDraft,
        template: Option<&crate::RecoveryPin>,
    ) -> Result<()> {
        let source = draft
            .template
            .as_ref()
            .map(|(path, rev)| (path.as_str(), rev.as_str()));
        if draft.images.is_empty() {
            return self.create_recovery_checked(&draft.path, &draft.body, |v| {
                v.verify_template_pin(source, template)
            });
        }
        let mut created = Vec::new();
        let result = self.create_recovery_checked(&draft.path, &draft.body, |v| {
            let mut staged = Vec::new();
            for (path, data) in &draft.images {
                let dest = v.entry_destination(path)?;
                let leaf = path.rsplit('/').next().unwrap();
                if v.attachment_target("", leaf).is_some()
                    || dest.try_exists().map_err(crate::err)?
                {
                    return Err(format!("Имя занято · {path}. Повторите просмотр"));
                }
                let mut tmp =
                    tempfile::NamedTempFile::new_in(dest.parent().unwrap()).map_err(crate::err)?;
                crate::write_bytes(&mut tmp, data)?;
                crate::sync_file(tmp.as_file())?;
                if std::fs::read(tmp.path()).map_err(crate::err)?.as_slice() != data.as_ref() {
                    return Err("Ошибка записи вложения".into());
                }
                staged.push((path, tmp, data));
            }
            if v.destination(&draft.path)?
                .try_exists()
                .map_err(crate::err)?
            {
                return Err("Имя заметки занято. Повторите просмотр".into());
            }
            if let Some((path, rev)) = &draft.template
                && v.review_revision(path).as_ref() != Ok(rev)
            {
                return Err("Шаблон изменился. Повторите просмотр".into());
            }
            crate::RecoveryPin::verify_optional(template)?;
            let mut guards = Vec::new();
            #[cfg(unix)]
            let mut stamps = Vec::with_capacity(staged.len());
            for (path, tmp, data) in staged {
                let dest = v.entry_destination(path)?;
                drop(tmp.persist_noclobber(&dest).map_err(crate::err)?);
                created.push(path.clone());
                let pinned = crate::access::pinned_copy(&dest)?;
                #[cfg(unix)]
                stamps.push(crate::access::change_stamp(&pinned)?);
                if !crate::access::matches_bytes(&pinned, data)? {
                    return Err(format!("Вложение изменилось при записи · {path}"));
                }
                guards.push(pinned);
            }
            // Unix open handles do not deny replacement or in-place edits.
            // Revalidate the whole set after staging the last attachment.
            v.verify_template_pin(source, template)?;
            #[cfg(unix)]
            {
                for (((path, _), pinned), before) in draft.images.iter().zip(&guards).zip(stamps) {
                    let dest = v.entry_destination(path)?;
                    crate::access::verify_identity(&dest, pinned)?;
                    if crate::access::change_stamp(pinned)? != before
                        || !crate::reader::unique(pinned)
                    {
                        return Err(format!("Вложение изменилось при записи · {path}"));
                    }
                }
            }
            crate::RecoveryPin::verify_optional(template)?;
            // Keep these handles through publication of the note.
            Ok(guards)
        });
        for path in &created {
            if path.ends_with(".csv") {
                self.other_files.insert(path.clone());
            } else {
                self.assets.insert(path.clone());
            }
        }
        if let Err(e) = &result
            && !created.is_empty()
        {
            return Err(format!(
                "{e} · Заметка не создана. Сохранены вложения · {}",
                created.join(", ")
            ));
        } else {
            result?;
        }
        Ok(())
    }
}
