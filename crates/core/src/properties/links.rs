use super::{Kind, Value};
use crate::{FileKind, Vault, graph, references};

fn unsafe_text(text: &str) -> bool {
    text.chars()
        .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PropertyLink {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub daily: Option<String>,
    pub kind: FileKind,
    pub target: String,
    pub label: String,
    pub path: String,
}

fn internal_link(raw: &str) -> Option<(String, String)> {
    let text = raw.trim();
    let embedded = text.starts_with('!');
    let text = text.strip_prefix('!').unwrap_or(text);
    if !text.starts_with('[') {
        return None;
    }
    let (range, _, raw) = graph::inline_links(text).next()?;
    if range != (0..text.len()) {
        return None;
    }
    let target = references::logical(raw.trim());
    let addr = references::path_part(&target);
    if addr.contains([':', '\\'])
        || addr.starts_with('/')
        || target.is_empty()
        || unsafe_text(&target)
    {
        return None;
    }
    let label = if text.starts_with("[[") {
        references::wiki_label(&target, embedded)
    } else {
        let caption = &text[graph::inline_caption(text)?];
        if caption.is_empty() {
            references::link_label(&target)
        } else {
            caption.to_owned()
        }
    };
    Some((target, label))
}

impl Value {
    /// A single explicit HTTP(S) destination, never a URL inferred from prose.
    /// The caller decides whether navigation is enabled. Reading never fetches it.
    pub fn web_link(&self) -> Option<String> {
        self.web_destination().map(|(url, _)| url)
    }

    pub fn web_destination(&self) -> Option<(String, &str)> {
        if self.kind != Kind::Text
            || self.text.len() > 16384
            || !self.text.contains("://")
            || unsafe_text(&self.text)
        {
            return None;
        }
        let text = self.text.trim();
        let raw = if text.starts_with('[') && !text.starts_with("[[") {
            let (range, _, target) = graph::inline_links(text).next()?;
            if range != (0..text.len()) {
                return None;
            }
            target
        } else if let Some(inner) = text.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
            inner
        } else {
            text
        };
        if raw.chars().any(char::is_whitespace) || raw.contains(['<', '>', '"']) {
            return None;
        }
        let url = crate::web::address(raw).ok()?;
        let label = graph::inline_caption(text)
            .map(|caption| &text[caption])
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(raw);
        Some((url, label))
    }

    pub fn internal_link_label(&self) -> Option<String> {
        self.link_text()?;
        let (_, label) = internal_link(&self.text)?;
        (!label.is_empty() && !unsafe_text(&label)).then_some(label)
    }

    // An embed in a property is navigable, but never render or play it on read.
    pub fn link_text(&self) -> Option<&str> {
        let text = self.text.trim();
        let text = text.strip_prefix('!').unwrap_or(text);
        (self.kind == Kind::Text && text.starts_with('[')).then_some(text)
    }
}

impl Vault {
    /// Index-only styling hint. Existing short names (even ambiguous ones),
    /// attachments and invalid addresses must not invite note creation.
    pub fn unresolved_note_link(&self, from: &str, target: &str) -> bool {
        let name = crate::references::path_part(target);
        if name.is_empty() || name.contains(':') || name.len() > 12288 {
            return false;
        }
        self.resolve(from, target).is_none()
            && self.file_target(from, target).is_none()
            && self.unresolved_destination(from, target).is_some()
    }

    fn unresolved_destination(&self, from: &str, target: &str) -> Option<String> {
        // Render from the index alone. Recheck the filesystem at dispatch,
        // never substitute a different destination for the displayed one.
        if !self.paths.contains(from) {
            return None;
        }
        self.unresolved_paths(from, target)?.into_iter().find(|p| {
            self.validate_note_path(p).is_ok()
                && p.trim() == p
                && p.len() <= 4096
                && !self.paths.contains(p)
                && !self.folders.contains(&format!("{p}/"))
                && p.rfind('/').is_none_or(|i| self.folders.contains(&p[..=i]))
        })
    }

    fn property_destination(&self, from: &str, target: &str) -> Option<(FileKind, String)> {
        if let Some(file) = self.file_target(from, target) {
            return Some(file.ok()?.destination());
        }
        if let Some(path) = self.resolve(from, target) {
            return Some((FileKind::Note, path));
        }
        let path = self.unresolved_destination(from, target)?;
        Some((FileKind::MissingNote, path))
    }

    pub(crate) fn daily_link_allowed(&self, path: &str) -> bool {
        path.len() <= 4096
            && !unsafe_text(path)
            && self.validate_note_path(path).is_ok()
            && !self.missing.contains(path)
            && !self.folders.contains(&format!("{path}/"))
    }

    pub fn daily_property_link(
        &self,
        journal: &crate::Journal,
        date: &str,
    ) -> Option<PropertyLink> {
        let path = journal.property_day_path(date)?;
        if !self.daily_link_allowed(&path) {
            return None;
        }
        let kind = if self.contains_note(&path) {
            FileKind::Note
        } else {
            FileKind::MissingNote
        };
        Some(PropertyLink {
            daily: Some(date.to_owned()),
            kind,
            target: path.clone(),
            label: date.to_owned(),
            path,
        })
    }

    pub fn journal_property_link(
        &self,
        journal: &crate::Journal,
        from: &str,
        value: &Value,
    ) -> Option<PropertyLink> {
        match value.kind {
            Kind::Date => self.daily_property_link(journal, &value.text),
            Kind::DateTime => {
                // Civil YAML timestamps refer to the written day. Never
                // convert through UTC or substitute the current local date.
                let (day, _) = value.text.split_once('T')?;
                if super::kind(&value.text) != Kind::DateTime {
                    return None;
                }
                self.daily_property_link(journal, day)
            }
            _ => self.property_link(from, value),
        }
    }

    // Only on explicit preparation. Rendering never reads templates or probes disk.
    pub fn check_missing_property(
        &self,
        journal: &crate::Journal,
        from: &str,
        link: &PropertyLink,
    ) -> Result<(), &'static str> {
        const STALE: &str = "Property destination changed. Refresh properties";
        if link.kind != FileKind::MissingNote {
            return Err(STALE);
        }
        if let Some(date) = &link.daily {
            let req = crate::launch::Capture::property_daily(date).map_err(|_| STALE)?;
            let plan = self
                .prepare_capture(&req, journal, "/", None)
                .map_err(|_| "Check daily note folder, template and index")?;
            if plan.operation != "create" || plan.path != link.path {
                return Err(STALE);
            }
        } else if self.file_target(from, &link.target).is_some()
            || self.missing_note_path(from, &link.target).as_ref() != Some(&link.path)
        {
            return Err(STALE);
        }
        Ok(())
    }

    pub fn journal_link_current(
        &self,
        journal: &crate::Journal,
        from: &str,
        link: &PropertyLink,
    ) -> bool {
        if let Some(date) = &link.daily {
            self.daily_property_link(journal, date).as_ref() == Some(link)
        } else {
            self.property_link_current(from, link)
        }
    }

    pub fn property_link_current(&self, from: &str, link: &PropertyLink) -> bool {
        self.property_destination(from, &link.target)
            .is_some_and(|(kind, path)| kind == link.kind && path == link.path)
    }

    /// Resolve only a whole, decoded text value. Mixed prose and external
    /// schemes remain editable text and cannot dispatch a URI action.
    pub fn property_link(&self, from: &str, value: &Value) -> Option<PropertyLink> {
        value.link_text()?;
        self.property_link_text(from, &value.text)
    }

    pub fn property_link_text(&self, from: &str, raw: &str) -> Option<PropertyLink> {
        let (target, label) = internal_link(raw)?;
        let (kind, path) = self.property_destination(from, &target)?;
        if unsafe_text(&path) {
            return None;
        }
        let label = if label.is_empty() || unsafe_text(&label) {
            path.clone()
        } else {
            label
        };
        Some(PropertyLink {
            daily: None,
            kind,
            target,
            label,
            path,
        })
    }
}

#[cfg(test)]
mod unresolved_style_tests {
    use super::*;

    #[test]
    fn unresolved_color_uses_only_indexed_names_and_source_context() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for folder in ["A", "B"] {
            std::fs::create_dir(root.join(folder)).unwrap();
            std::fs::write(root.join(folder).join("Existing.md"), "").unwrap();
        }
        std::fs::write(root.join("A/Source.md"), "").unwrap();
        std::fs::write(root.join("A/photo.png"), "image").unwrap();
        let index = Vault::open(root).unwrap();
        let from = "A/Source.md";
        for link in [
            "Existing",
            "existing.md#Section",
            "#Here",
            "photo.png",
            "Unknown.pdf",
            "https://example.com",
            "mailto:a@example.com",
            "../../Outside",
            ".hidden",
            "MissingFolder/File",
            "%2Fabsolute",
            "Bad%3Aname",
        ] {
            assert!(!index.unresolved_note_link(from, link), "{link}");
        }
        assert!(!index.unresolved_note_link("Absent.md", "New"));
        for link in ["New", "./New.md", "../B/New", "New#Heading", "New%20file"] {
            assert!(index.unresolved_note_link(from, link), "{link}");
        }
        std::fs::write(root.join("A/New.md"), "").unwrap();
        assert!(index.unresolved_note_link(from, "New"));
        assert!(!Vault::open(root).unwrap().unresolved_note_link(from, "New"));
    }
}
