//! Local CLI only. Keep the Markdown reader's index and its MCP capability unchanged.
use super::*;
use crate::bases::Document;

pub struct BaseCatalog<'a> {
    owner: &'a VaultReader,
    vault: Vault,
}

impl VaultReader {
    pub fn base_catalog(&self) -> Result<BaseCatalog<'_>> {
        self.check()?;
        let mut vault = Vault::open(&self.root)?;
        if vault.root != self.root {
            return Err("Корень изменился".into());
        }
        vault.restricted_inputs = true;
        vault.bases = vault
            .bases
            .iter()
            .filter(|path| {
                safe_name(path)
                    && vault
                        .canonical_file(path)
                        .and_then(|p| verified_input(&p, 1_048_576))
                        .is_ok()
            })
            .cloned()
            .collect();
        self.check()?;
        Ok(BaseCatalog { owner: self, vault })
    }
}

impl<'a> BaseCatalog<'a> {
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.vault.bases.iter().map(String::as_str)
    }

    pub fn resolve(&self, file: Option<&str>, path: Option<&str>) -> Result<String> {
        match (file, path) {
            (None, Some(exact)) if self.vault.is_base(exact) => Ok(exact.into()),
            (None, Some(_)) => Err("База недоступна. Сверьте путь через bases".into()),
            (Some(name), None) => {
                let mut hits = self.paths().filter(|p| {
                    let leaf = p.rsplit('/').next().unwrap_or_default();
                    leaf == name || leaf.rsplit_once('.').is_some_and(|(stem, _)| stem == name)
                });
                let target = hits.next().ok_or("База не найдена")?;
                if hits.next().is_some() {
                    return Err("Несколько баз с таким именем. Укажите path".into());
                }
                Ok(target.to_owned())
            }
            _ => Err("Укажите один параметр file или path".into()),
        }
    }

    /// The catalogue must remain usable for unsupported views and broken formulas.
    pub fn views(&self, path: &str) -> Result<Vec<(Option<String>, Option<String>)>> {
        Ok(self
            .view_details(path)?
            .into_iter()
            .map(|v| (v.name, v.kind))
            .collect())
    }

    pub fn view_details(&self, path: &str) -> Result<Vec<crate::bases::ViewInfo>> {
        self.owner.check()?;
        let source = self.vault.read_definition(path)?;
        let result = Vault::base_view_catalog(&source)?;
        self.owner.check()?;
        Ok(result)
    }

    pub fn query(
        mut self,
        path: &str,
        index: usize,
        name: Option<&str>,
    ) -> Result<(usize, Document)> {
        self.query_inner(path, index, name)
    }

    fn query_inner(
        &mut self,
        path: &str,
        index: usize,
        name: Option<&str>,
    ) -> Result<(usize, Document)> {
        self.owner.check()?;
        let v = &mut self.vault;
        if !v.is_base(path) {
            return Err("База не найдена".into());
        }
        // Formulas can inspect names and metadata without opening the content.
        // Exclude unsafe entries even from counts and backlink resolution.
        let allowed = |path: &str, limit| {
            safe_name(path)
                && v.canonical_file(path)
                    .and_then(|p| verified_input(&p, limit))
                    .is_ok()
        };
        let notes: std::collections::BTreeSet<_> = v
            .paths
            .iter()
            .filter(|p| v.validate_note_path(p).is_ok() && allowed(p, LIMIT))
            .cloned()
            .collect();
        let boards: std::collections::BTreeSet<_> = v
            .canvases
            .iter()
            .filter(|p| allowed(p, LIMIT))
            .cloned()
            .collect();
        let assets: std::collections::BTreeSet<_> = v
            .assets
            .iter()
            .filter(|p| {
                if p.to_ascii_lowercase().ends_with(".base") {
                    v.bases.contains(*p)
                } else {
                    allowed(p, u64::MAX)
                }
            })
            .cloned()
            .collect();
        v.paths = notes.into();
        v.canvases = boards.into();
        v.assets = assets.into();
        v.other_files.clear();
        self.owner.check()?;
        v.set_base_language(self.owner.saved_appearance()?.language);
        let (selected, doc) = v.base_selected(path, index, name, || false)?;
        if doc
            .file_revision()
            .is_none_or(|rev| v.base_changed(path, rev))
            || doc.rows_watch.changed_for_export(v, || false)
        {
            return Err("База или её данные изменились. Повторите запрос".into());
        }
        self.owner.check()?;
        Ok((selected, doc))
    }

    pub fn plan_item(
        mut self,
        base: &str,
        index: usize,
        view: Option<&str>,
        name: Option<&str>,
        content: &str,
    ) -> Result<BaseItem<'a>> {
        if content.len() > LIMIT as usize || content.contains('\0') {
            return Err(UNAVAILABLE.into());
        }
        let (selected, doc) = self.query_inner(base, index, view)?;
        let revision = doc.file_revision().ok_or(UNAVAILABLE)?.to_owned();
        let ws = self.vault.workspace()?;
        if !ws.bases {
            return Err("Включите Bases".into());
        }
        let item = self.vault.plan_base_item(
            base,
            (&doc, selected),
            &ws,
            self.vault.base_language(),
            name,
            content,
        )?;
        let (path, text, partial) = (
            item.path().to_owned(),
            item.text().to_owned(),
            item.partial_filters(),
        );
        let mut hash = self.vault.revision_hasher(&path);
        hash.update(b"ckobs-base-create-v1\0");
        hash.update(&serde_json::to_vec(&(base, &revision, selected, partial)).map_err(err)?);
        hash.update(text.as_bytes());
        let token = hash.finalize().to_hex().to_string();
        self.owner.check()?;
        Ok(BaseItem {
            catalog: self,
            base: base.to_owned(),
            revision,
            selected,
            path,
            text,
            partial,
            token,
        })
    }
}

pub struct BaseItem<'a> {
    catalog: BaseCatalog<'a>,
    base: String,
    revision: String,
    selected: usize,
    path: String,
    text: String,
    partial: bool,
    token: String,
}

impl BaseItem<'_> {
    pub fn preview(&self) -> (&str, &str, usize, bool, &str) {
        (
            &self.path,
            &self.text,
            self.selected,
            self.partial,
            &self.token,
        )
    }

    pub fn commit(mut self, token: &str) -> Result<()> {
        if self.token != token {
            return Err("Повторите предпросмотр base:create".into());
        }
        let owner = self.catalog.owner;
        owner.check()?;
        self.catalog
            .vault
            .create_recovery_checked(&self.path, &self.text, |v| {
                owner.check()?;
                if !v.workspace()?.bases || v.base_changed(&self.base, &self.revision) {
                    return Err("База изменилась или отключена".into());
                }
                Ok(())
            })
    }
}
