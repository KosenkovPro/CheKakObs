//! Local file metadata for the CLI. This does not grant content access to attachments.
use super::*;

pub struct LocalInventory<'a> {
    owner: &'a VaultReader,
    vault: Vault,
}

impl VaultReader {
    /// Resolve a literal desktop target without granting access to attachment contents.
    pub fn desktop_document(
        &mut self,
        path: &str,
        fragment: Option<&str>,
        obsidian: bool,
    ) -> Result<(&'static str, String)> {
        if !safe_name(path) || !crate::launch::is_document_path(path) {
            return Err("Укажите относительный путь к поддерживаемому документу".into());
        }
        let mut inventory;
        let v = if fragment.is_none() && path.to_ascii_lowercase().ends_with(".md") {
            self.select(path)?;
            verified_input(&self.index.canonical_file(path)?, LIMIT)?;
            &self.index
        } else {
            inventory = self.inventory()?;
            inventory.metadata(path)?;
            inventory.vault.restricted_inputs = true;
            &inventory.vault
        };
        let kind = v
            .document_kind_at(path)
            .ok_or("Тип документа не поддерживается")?;
        let uri = if let Some(fragment) = fragment {
            v.checked_fragment_uri(path, fragment, obsidian)?
        } else {
            v.document_uri(path, obsidian)
                .ok_or("Не удалось создать ссылку на документ")?
        };
        self.check()?;
        Ok((kind, uri))
    }

    pub fn desktop_search_uri(&self, query: &str, case: bool, obsidian: bool) -> Result<String> {
        self.check()?;
        Vault {
            root: self.root.clone(),
            ..Default::default()
        }
        .search_uri(query, case, obsidian)
    }

    pub fn inventory(&self) -> Result<LocalInventory<'_>> {
        self.check()?;
        let vault = Vault::open(&self.root)?;
        self.check()?;
        if self.root != vault.root {
            return Err("Папка хранилища изменилась".into());
        }
        Ok(LocalInventory { owner: self, vault })
    }
}

impl LocalInventory<'_> {
    pub fn folders(&self) -> impl Iterator<Item = &str> {
        self.vault.folders.iter().map(String::as_str).filter(|p| {
            let path = p.trim_end_matches('/');
            let dir = self.vault.root.join(path);
            safe_name(path) && dir.canonicalize().is_ok_and(|d| d == dir && d.is_dir())
        })
    }

    pub fn files(
        &self,
        include: impl Fn(&str) -> bool,
    ) -> impl Iterator<Item = (&str, fs::Metadata)> {
        self.vault
            .paths
            .iter()
            .chain(&self.vault.assets)
            .chain(&self.vault.canvases)
            .chain(&self.vault.other_files)
            .map(String::as_str)
            .filter(move |p| include(p))
            .filter_map(|p| Some((p, self.metadata(p).ok()?)))
    }

    pub fn metadata(&self, path: &str) -> Result<fs::Metadata> {
        let v = &self.vault;
        let note = v.paths.contains(path);
        if !safe_name(path)
            || !(note
                || v.assets.contains(path)
                || v.canvases.contains(path)
                || v.other_files.contains(path))
        {
            return Err("Файл недоступен".into());
        }
        let limit = if note {
            v.validate_note_path(path)?;
            LIMIT
        } else {
            u64::MAX
        };
        let p = v.canonical_file(path)?;
        let file = verified_input(&p, limit)?;
        self.owner.check()?;
        file.metadata().map_err(err)
    }
}

#[cfg(test)]
mod desktop_targets {
    use super::*;
    use crate::launch::{Action, Request};

    #[test]
    fn exact_names_fragments_and_search_are_not_commands() {
        let root = tempfile::Builder::new()
            .prefix("ckobs-open-")
            .tempdir()
            .unwrap();
        let dir = root.path().join("Lab & Co");
        fs::create_dir(&dir).unwrap();
        let path = "Счёт #1%.md";
        fs::write(dir.join(path), "# План & итоги\n\nТекст ^ref\n").unwrap();
        fs::write(dir.join("File #1.pdf"), "%PDF").unwrap();
        let mut reader = VaultReader::open(&dir).unwrap();
        for (target, fragment, kind) in [
            (path, None, "markdown"),
            (path, Some("План & итоги"), "markdown"),
            (path, Some("^ref"), "markdown"),
            ("File #1.pdf", Some("page=2"), "pdf"),
        ] {
            let (actual, uri) = reader.desktop_document(target, fragment, false).unwrap();
            assert_eq!(actual, kind);
            let request = Request::uri(&uri).unwrap();
            assert_eq!(request.vault.as_deref(), Some("Lab & Co"));
            let Action::Open { file, .. } = request.action else {
                panic!()
            };
            let expected = fragment.map_or(target.to_owned(), |part| format!("{target}#{part}"));
            assert_eq!(file, expected);
        }
        let query = "a&file=something";
        let uri = reader.desktop_search_uri(query, true, true).unwrap();
        assert!(
            matches!(Request::uri(&uri).unwrap().action, Action::Search(q) if q == format!("match-case:({query})"))
        );
        assert!(
            reader
                .desktop_document("../Outside.md", None, false)
                .is_err()
        );
        assert!(reader.desktop_document(path, Some("Нет"), false).is_err());
        fs::write(dir.join(format!("{path}#План & итоги.md")), "").unwrap();
        assert!(
            reader
                .desktop_document(path, Some("План & итоги"), false)
                .is_err()
        );
    }
}
