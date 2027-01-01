use super::*;

/// A local record of the last verified network upload, independent of later HTML exports.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishedSite {
    pub(super) url: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(super) omitted: Paths,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) strict: Option<bool>,
    pub(super) site: Site,
    pub(super) revisions: BTreeMap<String, String>,
}

impl PublishedSite {
    pub fn files(&self) -> impl ExactSizeIterator<Item = &str> {
        self.revisions.keys().map(String::as_str)
    }

    pub fn url(&self) -> Option<String> {
        site_url(self.url.as_deref()?).ok()
    }

    pub fn page_url(&self, path: &str) -> Result<String> {
        let url = self.url().ok_or("Адрес публикации не сохранён")?;
        let notes = self.revisions.keys().filter(|p| {
            p.rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("md"))
        });
        let id = self
            .site
            .ordered(notes)
            .position(|p| p == path)
            .ok_or("Заметка отсутствует в подтверждённой публикации")?;
        Ok(format!("{url}#p{id}"))
    }

    pub fn site(&self) -> &Site {
        &self.site
    }
}

impl Manifest {
    pub(super) fn last_upload(&self) -> Option<PublishedSite> {
        self.upload.clone().or_else(|| {
            self.output.as_ref().filter(|o| o.verified_upload)?;
            Some(PublishedSite {
                url: None,
                digest: self.output.as_ref().map(|o| o.blake3.clone()),
                strict: self.strict_line_breaks,
                omitted: self.omitted.clone(),
                site: self.site.clone(),
                revisions: self.revisions.clone(),
            })
        })
    }
}

pub struct PublicationChange {
    pub path: String,
    pub status: &'static str,
}

impl Vault {
    pub(crate) fn published_site(&self) -> Result<Option<PublishedSite>> {
        let saved: Manifest = preferences::read(&self.state_dir("publish", &self.root)?)?;
        Ok(saved.last_upload().filter(|s| !s.revisions.is_empty()))
    }

    pub(crate) fn publication_changes(&self) -> Result<Vec<PublicationChange>> {
        let mut plan = self.publication()?;
        plan.stage_publication(crate::launch::PublicationEdit::Changes)?;
        let previous = plan.comparison();
        let edition = plan.review(self)?;
        let current = &edition.manifest.revisions;
        let mut changes = Vec::new();
        for path in previous
            .revisions
            .keys()
            .chain(current.keys())
            .collect::<BTreeSet<_>>()
        {
            let status = match (previous.revisions.get(path), current.get(path)) {
                (Some(a), Some(b)) if a == b => continue,
                (None, Some(_)) => "new",
                (Some(_), Some(_)) => "changed",
                (Some(_), None) if plan.blocked.contains_key(path) => "blocked",
                (Some(_), None) => "deleted",
                (None, None) => continue,
            };
            changes.push(PublicationChange {
                path: path.clone(),
                status,
            });
        }
        Ok(changes)
    }
}

impl Plan {
    pub(super) fn comparison(&self) -> &Manifest {
        self.upload_baseline.as_deref().unwrap_or(&self.old)
    }

    pub fn reviewing_upload(&self) -> bool {
        self.upload_baseline.is_some()
    }

    /// Build the same mutable plan as the UI. The original manifest remains
    /// the compare-and-swap guard even after an intervening local export.
    pub fn stage_publication(&mut self, edit: crate::launch::PublicationEdit) -> Result<()> {
        use crate::launch::PublicationEdit;
        if self.standalone || self.reviewing_upload() {
            return Err("Создайте новый план публикации".into());
        }
        let upload = self.old.last_upload().unwrap_or_default();
        if let PublicationEdit::Remove(path) = &edit
            && !upload.revisions.contains_key(path)
        {
            return Err("Заметка отсутствует в подтверждённой публикации".into());
        }
        if !matches!(edit, PublicationEdit::Changes) {
            // A one-note command must not pull in notes selected only for an offline copy.
            let mut selected: Paths = self
                .pages
                .keys()
                .filter(|p| upload.revisions.contains_key(*p))
                .filter(|p| self.rule(p) != Some(false) || self.exception_folder(p).is_some())
                .cloned()
                .collect();
            match edit {
                PublicationEdit::Add(path) => {
                    if !self.pages.contains_key(&path)
                        || (self.rule(&path) == Some(false)
                            && self.exception_folder(&path).is_none())
                    {
                        return Err(
                            "Проверьте доступ к заметке, свойство publish и исключения папок"
                                .into(),
                        );
                    }
                    selected.insert(path);
                }
                PublicationEdit::Remove(path) => {
                    selected.remove(&path);
                }
                PublicationEdit::Changes => unreachable!(),
            }
            self.selected = selected;
            if !upload.revisions.is_empty() {
                self.site = upload.site.clone();
            }
            if self
                .site
                .home
                .as_ref()
                .is_some_and(|p| !self.selected.contains(p))
            {
                self.site.home = None;
            }
        }
        // An offline HTML copy may explicitly include an image previously
        // omitted from the network site. Require a new choice in the review.
        self.omitted.extend(upload.omitted);
        self.approved.clear();
        self.upload_baseline = Some(Box::new(Manifest {
            site: upload.site,
            revisions: upload.revisions,
            strict_line_breaks: upload.strict,
            output: upload.digest.map(|blake3| SavedOutput {
                blake3,
                verified_upload: true,
            }),
            ..Default::default()
        }));
        Ok(())
    }

    /// Called only after a successful delete and a follow-up read confirming absence.
    pub fn remember_removal(&self, v: &Vault, address: &str) -> Result<()> {
        if self.standalone {
            return Err("Режим экспорта одной заметки".into());
        }
        let url = site_url(address)?;
        let Some(previous) = self.old.last_upload() else {
            return Ok(());
        };
        if previous.url.as_ref().is_some_and(|saved| *saved != url) {
            return Ok(());
        }
        if previous.url.is_none() && !previous.revisions.is_empty() {
            return Err("Адрес старой отправки неизвестен".into());
        }
        let mut next = self.old.clone();
        // Keep the source selection and historical HTML comparison intact.
        next.upload = Some(PublishedSite::default());
        preferences::store(&v.state_dir("publish", &v.root)?, &self.old, &next)
    }
}
