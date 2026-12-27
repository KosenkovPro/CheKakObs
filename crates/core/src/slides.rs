use super::{Note, ReadingPage, Result, Vault, properties, references};
use std::ops::Range;

/// Snapshot of the editor. Only the current slide resolves embeds.
pub struct Slides {
    note: Note,
    draft: String,
    ranges: Vec<Range<usize>>,
}
impl Slides {
    pub fn new(mut note: Note, draft: String) -> Self {
        note.text = String::new();
        note.links = Vec::new();
        let draft = draft.replace("\r\n", "\n");
        let body = properties::body(&draft);
        let mut start = draft.len() - body.len();
        let hidden = references::mask_code(&draft);
        let mut ranges = Vec::new();
        let mut pos = start;
        for line in hidden[start..].split_inclusive('\n') {
            if line.trim_end() == "---" && draft[pos..pos + line.len()].trim_end() == "---" {
                ranges.push(start..pos);
                start = pos + line.len();
            }
            pos += line.len();
        }
        ranges.push(start..draft.len());
        Self {
            note,
            draft,
            ranges,
        }
    }
    pub fn path(&self) -> &str {
        &self.note.path
    }

    /// Keep the overview local to the immutable presentation snapshot.
    pub fn label(&self, index: usize) -> Option<String> {
        let span = self.ranges.get(index)?;
        let first = self.draft[span.clone()]
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("");
        let body = first.trim_start_matches('#');
        let text = if (1..=6).contains(&(first.len() - body.len())) && body.starts_with([' ', '\t'])
        {
            body.trim_start()
        } else {
            first
        };
        let mut chars = text.chars();
        let mut label: String = chars.by_ref().take(100).collect();
        if chars.next().is_some() {
            label.push('…');
        }
        Some(label)
    }

    pub fn count(&self) -> usize {
        self.ranges.len()
    }
    pub fn page(&self, v: &Vault, index: usize) -> Result<ReadingPage> {
        let span = self.ranges.get(index).ok_or("Слайд не найден")?;
        v.reading_buffer(self.note.clone(), self.draft[span.clone()].to_owned())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn setup() -> (tempfile::TempDir, Vault, Note) {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("А.md"), "\u{feff}текст\r\n").unwrap();
        fs::write(d.path().join("Б.md"), "вложение\n\n---\n\nхвост").unwrap();
        fs::write(d.path().join("рис.png"), "stub").unwrap();
        let v = Vault::open(d.path()).unwrap();
        let note = v.read("А.md").unwrap();
        (d, v, note)
    }
    #[test]
    fn boundaries_and_fenced_code() {
        let (_d, v, n) = setup();
        let s=Slides::new(n,"---\r\nkey: a\r\n---\r\n# Привет 🌱\r\n---\r\n~~~rs\n---\n~~~\n---  \n> ---\n----\n   ---\n".into());
        assert_eq!(s.count(), 3);
        assert_eq!(&s.draft[s.ranges[0].clone()], "# Привет 🌱\n");
        assert!(
            s.page(&v, 1)
                .unwrap()
                .lines
                .iter()
                .any(|l| l.code.is_some() && l.text == "---")
        );
        assert!(s.page(&v, 3).is_err());
    }
    #[test]
    fn draft_embeds_and_no_writes() {
        let (d, v, n) = setup();
        let s = Slides::new(
            n,
            "# Доклад\n**слово**\n- [ ] проверить\n---\n![[Б]]\n![[рис.png]]".into(),
        );
        let a = s.page(&v, 0).unwrap();
        assert!(a.lines.iter().any(|l| l.heading && l.text == "Доклад"));
        assert!(a.lines.iter().any(|l| !l.formats.is_empty()));
        assert!(a.lines.iter().any(|l| l.task.is_some()));
        let b = s.page(&v, 1).unwrap();
        assert_eq!(s.count(), 2);
        assert!(b.lines.iter().any(|l| l.depth > 0 && l.text == "хвост"));
        assert!(b.lines.iter().any(|l| l.picture.is_some()));
        assert_eq!(
            fs::read(d.path().join("А.md")).unwrap(),
            "\u{feff}текст\r\n".as_bytes()
        );
        assert_eq!(
            fs::read_to_string(d.path().join("Б.md")).unwrap(),
            "вложение\n\n---\n\nхвост"
        );
    }
    #[test]
    fn empty_slides_and_unclosed_fence() {
        let (_d, v, n) = setup();
        let blank = Slides::new(n.clone(), String::new());
        assert_eq!(blank.count(), 1);
        blank.page(&v, 0).unwrap();
        assert_eq!(Slides::new(n.clone(), "а\n---\n---\n".into()).count(), 3);
        assert_eq!(Slides::new(n, "а\n---\n~~~\n---\n".into()).count(), 2);
    }
}
