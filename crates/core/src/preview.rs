use crate::{Result, Vault, properties, references};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewTarget {
    File(String, Option<u32>),
    Link(String, String),
}
#[derive(Debug)]
pub struct Excerpt {
    pub path: String,
    pub row: u32,
    pub text: String,
}

impl Vault {
    pub fn can_preview(&self, path: &str) -> bool {
        self.contains_note(path)
            || matches!(
                self.local_media(path),
                Some(crate::LocalMedia::Picture | crate::LocalMedia::Pdf)
            )
    }

    /// Indexed filenames are literal. Only links use relative paths, labels and escapes.
    pub fn preview_picture(&self, target: &PreviewTarget) -> Option<Result<String>> {
        match target {
            PreviewTarget::File(path, _) => (self.local_media(path)
                == Some(crate::LocalMedia::Picture))
            .then(|| Ok(path.clone())),
            PreviewTarget::Link(from, link) => self.picture_target(from, link),
        }
    }

    pub fn preview_pdf(&self, target: &PreviewTarget) -> Option<Result<crate::PdfTarget>> {
        match target {
            PreviewTarget::File(path, _) => (self.local_media(path)
                == Some(crate::LocalMedia::Pdf))
            .then(|| Ok(crate::PdfTarget::new(path.clone()))),
            PreviewTarget::Link(from, link) => self.pdf_target(from, link),
        }
    }

    pub fn excerpt(&self, target: &PreviewTarget) -> Result<Excerpt> {
        self.excerpt_source(target, &crate::ReadingBuffers::default())
            .map(|(_, excerpt)| excerpt)
    }

    pub fn excerpt_page(
        &self,
        target: &PreviewTarget,
        buffers: &crate::ReadingBuffers,
    ) -> Result<(Excerpt, Vec<crate::ReadingLine>)> {
        let (mut note, excerpt) = self.excerpt_source(target, buffers)?;
        note.text.clone_from(&excerpt.text);
        let lines = self.preview_lines(note);
        Ok((excerpt, lines))
    }

    fn excerpt_source(
        &self,
        target: &PreviewTarget,
        buffers: &crate::ReadingBuffers,
    ) -> Result<(crate::Note, Excerpt)> {
        let (path, row, link) = match target {
            PreviewTarget::File(p, row) => (p.clone(), *row, None),
            PreviewTarget::Link(from, link) => {
                let paths = self.link_targets(from, link);
                match paths.as_slice() {
                    [] => return Err(format!("Ссылка не найдена · {link}")),
                    [p] => (p.clone(), None, Some(link.as_str())),
                    _ => {
                        return Err(format!(
                            "Несколько заметок · {}",
                            paths.iter().take(5).cloned().collect::<Vec<_>>().join("\n")
                        ));
                    }
                }
            }
        };
        let note = if self.contains_note(&path)
            && let Some(draft) = buffers.draft(self, &path)
        {
            draft?
        } else {
            self.read(&path)?
        };
        let text = &note.text;
        let mut start = row.map_or_else(
            || {
                text[..text.len() - properties::body(text).len()]
                    .lines()
                    .count()
            },
            |r| r as usize,
        );
        let mut end = usize::MAX;
        if let Some(l) = link
            && l.split('|').next().is_some_and(|s| s.contains('#'))
        {
            let range = references::fragment_range(text, l)
                .ok_or_else(|| format!("Фрагмент не найден · {l}"))?;
            start = range.start;
            end = range.end;
        }
        let mut body = String::new();
        for line in text.lines().skip(start).take((end - start).min(16)) {
            if !body.is_empty() {
                body.push('\n')
            }
            body.extend(line.chars().take(320));
        }
        let text = body.trim().chars().take(1400).collect();
        Ok((
            note,
            Excerpt {
                path,
                row: start as u32,
                text,
            },
        ))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_preview_matches_index_and_link_resolution() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(root.join("A")).unwrap();
        fs::create_dir_all(root.join("B")).unwrap();
        for path in [
            "A/x.png",
            "B/x.png",
            "Лист 1.svg",
            "Лист%201.svg",
            "Файл#2.PNG",
            "A/Текст.md",
            "outside.png",
        ] {
            fs::write(root.join(path), path).unwrap();
        }
        fs::write(dir.path().join("outside.png"), "outside").unwrap();
        let v = Vault::open(&root).unwrap();
        let file = |s: &str| v.preview_picture(&PreviewTarget::File(s.into(), None));
        let link = |s: &str| v.preview_picture(&PreviewTarget::Link("A/Текст.md".into(), s.into()));
        assert!(link("x.png").unwrap().is_err());
        assert_eq!(link("../B/x.png|показать").unwrap().unwrap(), "B/x.png");
        assert_eq!(file("Файл#2.PNG").unwrap().unwrap(), "Файл#2.PNG");
        assert_eq!(link("../Файл%232.PNG").unwrap().unwrap(), "Файл#2.PNG");
        assert_eq!(file("Лист%201.svg").unwrap().unwrap(), "Лист%201.svg");
        assert_eq!(link("../Лист%201.svg").unwrap().unwrap(), "Лист%201.svg");
        for bad in [
            "../../outside.png",
            "%2E%2E/%2E%2E/outside.png",
            "https://example.org/outside.png",
            "/outside.png",
            "file:///outside.png",
            "A/Текст.md",
        ] {
            assert!(link(bad).is_none());
            assert!(file(bad).is_none());
        }
        assert!(v.image_bytes("../outside.png").is_err());
        fs::remove_file(root.join("B/x.png")).unwrap();
        assert!(v.image_bytes(&file("B/x.png").unwrap().unwrap()).is_err());
    }
    #[test]
    fn pdf_preview_resolves_literal_paths_and_one_based_pages() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(root.join("A")).unwrap();
        fs::create_dir_all(root.join("B")).unwrap();
        for path in [
            "A/x.pdf",
            "B/x.pdf",
            "План#1.PDF",
            "A/Текст.md",
            "outside.pdf",
        ] {
            fs::write(root.join(path), path).unwrap();
        }
        let v = Vault::open(&root).unwrap();
        let file = |s: &str| v.preview_pdf(&PreviewTarget::File(s.into(), None));
        let link = |s: &str| v.preview_pdf(&PreviewTarget::Link("A/Текст.md".into(), s.into()));
        assert!(v.can_preview("План#1.PDF"));
        assert_eq!(
            file("План#1.PDF").unwrap().unwrap(),
            crate::PdfTarget::new("План#1.PDF".into())
        );
        let target = link("../План%231.PDF#page=2&height=240|раздел")
            .unwrap()
            .unwrap();
        assert_eq!(target.path, "План#1.PDF");
        assert_eq!(target.page, 2);
        assert_eq!(target.height, Some(240));
        assert_eq!(link("../B/x.pdf#page=3").unwrap().unwrap().page, 3);
        for bad in [
            "x.pdf",
            "../B/x.pdf#page=0",
            "../B/x.pdf#page=1&page=2",
            "../../outside.pdf",
            "%2E%2E/%2E%2E/outside.pdf",
            "absent.pdf",
        ] {
            assert!(link(bad).unwrap().is_err(), "{bad}");
        }
        assert!(file("../outside.pdf").is_none());
        assert!(link("https://example.org/outside.pdf").is_none());
        assert!(link("A/Текст.md").is_none());
        fs::remove_file(root.join("B/x.pdf")).unwrap();
        assert!(
            v.pdf_bytes(&file("B/x.pdf").unwrap().unwrap().path)
                .is_err()
        );
    }
    #[test]
    fn rich_section_is_bounded_and_does_not_expand_embeds() {
        let d = tempfile::tempdir().unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        let src = "---\na: 1\n---\n# Вступление\nпропустить\n## Карта\n- [x] **путь** [[Место|дом]] #тег\n![[Место]]\n![[a.png]]\n![[a.base]]\n![[a.pdf]]\n~~~query\n**сырой**\n~~~\n> [!tip] Пример\n> текст\n## Дальше\nнет";
        v.create("А.md", src).unwrap();
        v.create("Место.md", "Секрет").unwrap();
        let (raw, lines) = v
            .excerpt_page(
                &PreviewTarget::Link("А.md".into(), "#Карта".into()),
                &Default::default(),
            )
            .unwrap();
        assert_eq!(raw.row, 5);
        assert!(raw.text.ends_with("> текст"));
        assert_eq!(lines[0].heading_level, 2);
        assert_eq!(lines[0].text, "Карта");
        assert_eq!(lines[1].text, "☑  путь дом #тег");
        assert!(!lines[1].formats.is_empty());
        assert_eq!(lines[1].spans.len(), 2);
        assert!(
            lines
                .iter()
                .any(|l| l.code.is_some() && l.text == "**сырой**")
        );
        assert!(lines.iter().any(|l| l.callout.is_some()));
        assert!(lines.iter().all(|l| l.depth == 0
            && !l.text.contains("Секрет")
            && l.task.is_none()
            && l.picture.is_none()
            && l.pdf.is_none()
            && l.base.is_none()));
        assert_eq!(std::fs::read_to_string(d.path().join("А.md")).unwrap(), src);
        v.create("Б.md", &("🧭".repeat(400) + "\n").repeat(25))
            .unwrap();
        let (raw, lines) = v
            .excerpt_page(
                &PreviewTarget::File("Б.md".into(), None),
                &Default::default(),
            )
            .unwrap();
        assert_eq!(raw.text.chars().count(), 1400);
        assert_eq!(lines[0].text.chars().count(), 320);
        assert_eq!(lines.len(), 5);
    }
    #[test]
    fn preview_prefers_committed_changes_but_refreshes_clean_buffers() {
        let d = tempfile::tempdir().unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        v.create("А.md", "Старая").unwrap();
        let note = v.read("А.md").unwrap();
        std::fs::write(d.path().join("А.md"), "На диске").unwrap();
        let mut buffers = crate::ReadingBuffers::default();
        buffers.insert(&note, || "Старая".into());
        let target = PreviewTarget::File("А.md".into(), None);
        assert_eq!(
            v.excerpt_page(&target, &buffers).unwrap().0.text,
            "На диске"
        );
        buffers.insert(&note, || "# Новый\n**черновик**".into());
        let link = PreviewTarget::Link("А.md".into(), "#Новый".into());
        assert_eq!(
            v.excerpt_page(&link, &buffers).unwrap().1[1].text,
            "черновик"
        );
        assert_eq!(v.read("А.md").unwrap().text, "На диске");
    }
    #[test]
    fn bounded_target_and_missing_fragments() {
        let d = tempfile::tempdir().unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        let source = "---\nx: 1\n---\n# A\nабзац ^id\n\n# B\nконец";
        v.create("А.md", source).unwrap();
        let read = |l: &str| v.excerpt(&PreviewTarget::Link("А.md".into(), l.into()));
        assert_eq!(read("#A").unwrap().text, "# A\nабзац ^id");
        assert_eq!(read("А#^id|текст").unwrap().text, "абзац ^id");
        assert_eq!(read("А").unwrap().row, 3);
        assert!(read("А#C").is_err());
        assert!(read("Нет").is_err());
        assert_eq!(
            v.excerpt(&PreviewTarget::File("А.md".into(), Some(7)))
                .unwrap()
                .text,
            "конец"
        );
        assert_eq!(
            std::fs::read_to_string(d.path().join("А.md")).unwrap(),
            source
        );
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
    }
}
