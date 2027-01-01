use super::*;
use std::sync::Weak;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub(crate) enum Destination {
    Resolved { path: String },
    Create { path: String },
    Ambiguous { count: usize },
    Web,
    Uri,
    Unresolved,
}

impl Destination {
    fn lookup(vault: &Vault, from: &str, target: &str) -> Self {
        if vault::web::address(target).is_ok() {
            return Self::Web;
        }
        if vault::launch::is_uri(target) {
            return Self::Uri;
        }
        let mut paths = vault.navigation_paths(from, target);
        match paths.len() {
            0 if vault.file_target(from, target).is_some() => Self::Unresolved,
            0 => match vault.missing_note_path(from, target) {
                Some(path) => Self::Create { path },
                None => Self::Unresolved,
            },
            1 => Self::Resolved {
                path: paths.pop().unwrap(),
            },
            count => Self::Ambiguous { count },
        }
    }

    fn label(&self, target: &str, lang: vault::UiLanguage) -> String {
        match self {
            Self::Resolved { path } if path == target => path.clone(),
            Self::Resolved { path } => format!("{target} → {path}"),
            Self::Create { path } => format!(
                "{} · {path}",
                lang.text("Предложить создание", "Offer to create")
            ),
            Self::Ambiguous { count } => format!(
                "{} {count} · {target}",
                lang.text("Выбор из", "Choose from")
            ),
            Self::Web | Self::Uri => target.to_owned(),
            Self::Unresolved => format!(
                "{} · {target}",
                lang.text("Цель не найдена", "Unresolved target")
            ),
        }
    }
}

struct Entry {
    source: String,
    target: String,
    value: Destination,
}

// The main and detached panels share the index. Keep only a few expanded
// destinations so GPUI repaints do not repeatedly probe candidate paths.
#[derive(Default)]
pub(super) struct Cache {
    index: Weak<Vault>,
    entries: Vec<Entry>,
}

impl Cache {
    fn get(&mut self, vault: &Arc<Vault>, from: &str, target: &str) -> Destination {
        let index = Arc::downgrade(vault);
        if !self.index.ptr_eq(&index) {
            self.entries.clear();
            self.index = index;
        }
        if let Some(hit) = self
            .entries
            .iter()
            .find(|e| e.source == from && e.target == target)
        {
            return hit.value.clone();
        }
        let value = Destination::lookup(vault, from, target);
        if target.len() > 32_000 {
            return value;
        }
        if self.entries.len() >= 16 {
            self.entries.remove(0);
        }
        self.entries.push(Entry {
            source: from.to_owned(),
            target: target.to_owned(),
            value: value.clone(),
        });
        value
    }
}

impl Desk {
    pub(crate) fn outgoing_destination(&self, from: &str, target: &str) -> Destination {
        self.sidebar
            .destinations
            .borrow_mut()
            .get(&self.v, from, target)
    }

    pub(crate) fn outgoing_details_header(
        &self,
        from: &str,
        link: &vault::Outgoing,
        offset: usize,
    ) -> Div {
        let lang = self.appearance.language;
        let status = self
            .outgoing_destination(from, &link.target)
            .label(&link.target, lang);
        div()
            .flex()
            .flex_col()
            .px_3()
            .text_xs()
            .child(div().text_color(self.accent()).child(status))
            .child(format!(
                "{} · {}–{} {} {}",
                lang.text("В тексте", "In text"),
                offset + 1,
                (offset + link_cursor::EXCERPTS).min(link.count),
                lang.text("из", "of"),
                link.count
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn expanded_link_tracks_source_and_reindexed_destinations() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for folder in ["A", "B"] {
            fs::create_dir(root.join(folder)).unwrap();
            fs::write(root.join(folder).join("Source.md"), "[[Next]]").unwrap();
        }
        let mut cache = Cache::default();
        let vault = Arc::new(Vault::open(root).unwrap());
        for folder in ["A", "B"] {
            assert_eq!(
                cache.get(&vault, &format!("{folder}/Source.md"), "Next"),
                Destination::Create {
                    path: format!("{folder}/Next.md")
                }
            );
        }
        fs::write(root.join("A/Next.md"), "").unwrap();
        let updated = Arc::new(Vault::open(root).unwrap());
        assert_eq!(
            cache.get(&updated, "A/Source.md", "Next"),
            Destination::Resolved {
                path: "A/Next.md".into()
            }
        );
        fs::write(root.join("B/Next.md"), "").unwrap();
        let collision = Arc::new(Vault::open(root).unwrap());
        assert_eq!(
            cache.get(&collision, "A/Source.md", "Next"),
            Destination::Ambiguous { count: 2 }
        );
        assert_eq!(
            cache.get(&collision, "A/Source.md", "https://example.org"),
            Destination::Web
        );
        assert_eq!(
            cache.get(&collision, "A/Source.md", "obsidian://open?file=Next"),
            Destination::Uri
        );
    }
}
