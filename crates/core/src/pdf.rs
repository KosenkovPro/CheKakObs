//! Local PDF links and bounded, read-only snapshots. Page numbers start at one.
use super::*;
use std::io::Read;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PdfTarget {
    pub path: String,
    pub page: u32,
    pub height: Option<u32>,
}
impl PdfTarget {
    pub fn new(path: String) -> Self {
        Self {
            path,
            page: 1,
            height: None,
        }
    }
    pub fn fragment(mut self, fragment: &str) -> Result<Self> {
        let mut page = false;
        for part in fragment
            .trim_start_matches('#')
            .split('&')
            .filter(|s| !s.is_empty())
        {
            let Some((key, value)) = part.split_once('=') else {
                return Err("Неизвестный фрагмент PDF".into());
            };
            match key {
                "page" if !page => {
                    self.page = value
                        .parse()
                        .ok()
                        .filter(|n: &u32| *n > 0)
                        .ok_or("Нумерация страниц PDF начинается с 1")?;
                    page = true
                }
                "height" if self.height.is_none() => {
                    self.height = Some(
                        value
                            .parse()
                            .ok()
                            .filter(|n| (1..=8192).contains(n))
                            .ok_or("Высота PDF должна быть от 1 до 8192")?,
                    )
                }
                "selection" | "annotation" | "rect" | "color" => {}
                _ => return Err(format!("Неизвестный параметр PDF · {key}")),
            }
        }
        Ok(self)
    }
}
impl Vault {
    pub fn pdf_target(&self, from: &str, link: &str) -> Option<Result<PdfTarget>> {
        let dest = link.split('|').next()?.trim();
        let (name, fragment) = dest.split_once('#').unwrap_or((dest, ""));
        if !percent_encoding::percent_decode_str(name)
            .decode_utf8()
            .ok()?
            .to_ascii_lowercase()
            .ends_with(".pdf")
            || name.contains(':')
        {
            return None;
        }
        Some(
            self.attachment_target(from, name)
                .unwrap_or_else(|| Err(format!("PDF недоступен · {name}")))
                .and_then(|path| PdfTarget::new(path).fragment(fragment)),
        )
    }
    pub fn pdf_stamp(&self, path: &str) -> Option<(u64, std::time::SystemTime)> {
        if self.local_media(path) != Some(LocalMedia::Pdf) {
            return None;
        }
        let m = self.search_attachment(path).ok()?.metadata().ok()?;
        Some((m.len(), m.modified().ok()?))
    }
    pub fn pdf_bytes(&self, path: &str) -> Result<Vec<u8>> {
        const LIMIT: u64 = 64 << 20;
        let before = self.pdf_stamp(path).ok_or("PDF недоступен")?;
        if before.0 > LIMIT {
            return Err("PDF больше 64 МиБ".into());
        }
        let file_path = self.search_attachment(path)?;
        let mut file = fs::File::open(&file_path).map_err(err)?;
        let id = same_file::Handle::from_file(file.try_clone().map_err(err)?).map_err(err)?;
        let mut bytes = Vec::new();
        (&mut file)
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(err)?;
        if bytes.len() as u64 != before.0
            || self.pdf_stamp(path) != Some(before)
            || id != same_file::Handle::from_path(file_path).map_err(err)?
        {
            return Err("Документ изменился при чтении".into());
        }
        if !bytes.starts_with(b"%PDF-") {
            return Err("Неверный заголовок PDF".into());
        }
        Ok(bytes)
    }
}
