use super::*;
use image::{ImageFormat, ImageReader};
use std::io::Cursor;
use std::ops::Range;

// No final name is visible until the editor confirms its paste target again.
pub struct PreparedPicture {
    root: PathBuf,
    path: String,
    rev: String,
    stem: String,
    ext: &'static str,
    expected: blake3::Hash,
    tmp: tempfile::NamedTempFile,
}

fn raster(mut bytes: Vec<u8>) -> Result<(Vec<u8>, &'static str)> {
    let bad = "Не удалось прочитать изображение из буфера обмена";
    if bytes.len() > 64 << 20 {
        return Err("Слишком большой буфер изображения".into());
    }
    let format = image::guess_format(&bytes).map_err(|_| bad)?;
    let ext = match format {
        ImageFormat::Bmp | ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::WebP => "webp",
        ImageFormat::Gif => "gif",
        _ => return Err("Формат изображения не поддерживается".into()),
    };
    let reader = || ImageReader::with_format(Cursor::new(&bytes), format);
    let (w, h) = reader().into_dimensions().map_err(|_| bad)?;
    if w == 0 || h == 0 || w > 8192 || h > 8192 || w * h > 16_000_000 {
        return Err("Превышен лимит размера изображения".into());
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 << 20);
    let mut input = reader();
    input.limits(limits);
    let pixels = input.decode().map_err(|_| bad)?;
    if format == ImageFormat::Bmp {
        bytes.clear();
        pixels
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .map_err(err)?;
    }
    if bytes.len() > 16 << 20 {
        return Err("Изображение больше 16 МиБ".into());
    }
    Ok((bytes, ext))
}

impl Vault {
    fn picture_destination(&self, path: &str, rev: &str) -> Result<()> {
        if self.root.canonicalize().map_err(err)? != self.root || self.read(path)?.rev != rev {
            return Err("Заметка изменилась до вставки изображения".into());
        }
        access::writable(&self.checked(path)?)?;
        Ok(())
    }

    pub fn prepare_picture(
        &self,
        path: &str,
        rev: &str,
        text: &str,
        range: Range<usize>,
        bytes: Vec<u8>,
    ) -> Result<PreparedPicture> {
        text.get(range.clone())
            .ok_or("Недопустимый диапазон вставки")?;
        templates::check_body_position(text, range.start)?;
        let marker = "![[image.png]]";
        let at = range.start;
        let mut probe = text.to_owned();
        probe.replace_range(range, marker);
        if references::mask_code(&probe).get(at..at + marker.len()) != Some(marker) {
            return Err("Выберите место вне кода и формул".into());
        }
        self.picture_destination(path, rev)?;
        let (bytes, ext) = raster(bytes)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&self.root).map_err(err)?;
        write_bytes(&mut tmp, &bytes)?;
        sync_file(tmp.as_file())?;
        Ok(PreparedPicture {
            root: self.root.clone(),
            path: path.into(),
            rev: rev.into(),
            stem: jiff::Zoned::now()
                .strftime("Pasted image %Y%m%d%H%M%S")
                .to_string(),
            ext,
            expected: blake3::hash(&bytes),
            tmp,
        })
    }

    pub fn commit_picture(
        &mut self,
        prepared: PreparedPicture,
        format: LinkFormat,
    ) -> Result<(String, String)> {
        let PreparedPicture {
            root,
            path,
            rev,
            stem,
            ext,
            expected,
            mut tmp,
        } = prepared;
        if root != self.root {
            return Err("Хранилище изменилось".into());
        }
        let _guard = Self::writer(&self.history_dir(&path)?)?;
        self.picture_destination(&path, &rev)?;
        let mut digest = blake3::Hasher::new();
        digest
            .update_reader(std::io::Read::take(
                tmp.reopen().map_err(err)?,
                (16 << 20) + 1,
            ))
            .map_err(err)?;
        if digest.finalize() != expected {
            return Err("Ошибка проверки копии изображения".into());
        }
        for i in 0..1000 {
            let suffix = if i == 0 {
                String::new()
            } else {
                format!(" {i}")
            };
            let name = format!("{stem}{suffix}.{ext}");
            if self.attachment_target("", &name).is_some() {
                continue;
            }
            self.assets.insert(name.clone());
            let Ok(link) = self.new_link(&path, &name, "", None, format) else {
                self.assets.remove(&name);
                continue;
            };
            match tmp.persist_noclobber(self.root.join(&name)) {
                Ok(_) => return Ok((name, format!("!{link}"))),
                Err(e) => {
                    self.assets.remove(&name);
                    if e.error.kind() != std::io::ErrorKind::AlreadyExists {
                        return Err(err(e));
                    }
                    tmp = e.file;
                }
            }
        }
        Err("Нет свободного имени для изображения".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(format: ImageFormat) -> Vec<u8> {
        let mut dst = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(5, 3)
            .write_to(&mut dst, format)
            .unwrap();
        dst.into_inner()
    }
    #[test]
    fn paste_preserves_original_and_handles_collisions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("Тест")).unwrap();
        let path = "Тест/А.md";
        let raw = "\u{feff}---\r\nid: 007\r\n---\r\n😺 фото";
        fs::write(root.join(path), raw).unwrap();
        fs::write(root.join("Тест/Pasted.png"), "old").unwrap();
        let mut v = Vault::open(root).unwrap();
        let n = v.read(path).unwrap();
        let data = sample(ImageFormat::Png);
        let at = n.text.find("фото").unwrap();
        let mut p = v
            .prepare_picture(path, &n.rev, &n.text, at..n.text.len(), data.clone())
            .unwrap();
        p.stem = "Pasted".into();
        fs::write(root.join("Pasted 1.png"), "new").unwrap();
        let (name, embed) = v
            .commit_picture(
                p,
                LinkFormat {
                    path: LinkPath::Relative,
                    markdown: true,
                },
            )
            .unwrap();
        assert_eq!(name, "Pasted 2.png");
        assert!(embed.contains("../Pasted%202.png"));
        assert_eq!(v.picture(path, &embed).unwrap().unwrap().path, name);
        assert_eq!(v.image_bytes(&name).unwrap(), data);
        assert_eq!(fs::read(root.join(path)).unwrap(), raw.as_bytes());
        assert_eq!(fs::read(root.join("Pasted 1.png")).unwrap(), b"new");
        assert_eq!(fs::read(root.join("Тест/Pasted.png")).unwrap(), b"old");
        assert_eq!(raster(sample(ImageFormat::Bmp)).unwrap().0[..8], data[..8]);
    }
    #[test]
    fn paste_verifies_staged_bytes() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("А.md"), "abc").unwrap();
        let mut v = Vault::open(dir.path()).unwrap();
        let n = v.read("А.md").unwrap();
        let p = v
            .prepare_picture(&n.path, &n.rev, &n.text, 0..0, sample(ImageFormat::Png))
            .unwrap();
        fs::write(p.tmp.path(), "bad").unwrap();
        assert!(
            v.commit_picture(p, LinkFormat::default())
                .unwrap_err()
                .contains("копии")
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
    #[test]
    fn paste_rejects_bad_target_and_stale_revision() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("А.md");
        fs::write(&path, "---\nid: 7\n---\n~~~\nx\n~~~\nтекст").unwrap();
        let mut v = Vault::open(dir.path()).unwrap();
        let n = v.read("А.md").unwrap();
        let end = n.text.len();
        let data = sample(ImageFormat::Png);
        for at in [4, n.text.find('x').unwrap(), end - 1] {
            assert!(
                v.prepare_picture(&n.path, &n.rev, &n.text, at..at, data.clone())
                    .is_err()
            );
        }
        assert!(
            v.prepare_picture(&n.path, &n.rev, &n.text, end..end, data[..16].to_vec())
                .is_err()
        );
        let p = v
            .prepare_picture(&n.path, &n.rev, &n.text, end..end, data)
            .unwrap();
        fs::write(&path, "внешняя версия").unwrap();
        assert!(v.commit_picture(p, LinkFormat::default()).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "внешняя версия");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
