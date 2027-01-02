use super::*;

#[derive(Default)]
pub(crate) struct Windows(BTreeMap<String, Vec<Link>>);

impl Windows {
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&String, &Link)> {
        self.0
            .iter()
            .flat_map(|(path, links)| links.iter().map(move |link| (path, link)))
    }
    pub(crate) fn values(&self) -> impl Iterator<Item = &Link> {
        self.0.values().flatten()
    }
    pub(crate) fn keys(&self) -> std::collections::btree_map::Keys<'_, String, Vec<Link>> {
        self.0.keys()
    }
    pub(crate) fn contains_key(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }
    pub(crate) fn links(&self, path: &str) -> &[Link] {
        self.0.get(path).map_or(&[], Vec::as_slice)
    }
    // A path-only user navigation may focus any open copy. Directed commands
    // must use the exact window, entity, or strip instead.
    pub(crate) fn get(&self, path: &str) -> Option<&Link> {
        self.links(path).first()
    }
    pub(crate) fn window(&self, path: &str, h: AnyWindowHandle) -> Option<&Link> {
        self.links(path).iter().find(|l| l.window == h)
    }
    pub(crate) fn entity(&self, path: &str, id: EntityId) -> Option<&Link> {
        self.links(path).iter().find(|l| l.view.entity_id() == id)
    }
    pub(crate) fn for_group(&self, path: &str, group: Option<&shared::Group>) -> Option<&Link> {
        self.links(path)
            .iter()
            .find(|l| same_group(l.owner_group.as_ref(), group))
    }
    // A standalone window reserves its sole tab until another group needs
    // the same path. Bind that reservation to its original strip first.
    pub(super) fn bind_single(&mut self, path: &str, group: shared::Group) -> bool {
        let Some([link]) = self.0.get_mut(path).map(Vec::as_mut_slice) else {
            return false;
        };
        if link.owner_group.is_some() {
            return false;
        }
        link.owner_group = Some(group);
        true
    }

    pub(super) fn insert(&mut self, path: String, link: Link) {
        self.0.entry(path).or_default().push(link);
    }
    pub(super) fn take(&mut self, path: &str, id: EntityId) -> Option<Link> {
        let links = self.0.get_mut(path)?;
        let pos = links.iter().position(|l| l.view.entity_id() == id)?;
        let link = links.remove(pos);
        if links.is_empty() {
            self.0.remove(path);
        }
        Some(link)
    }
    pub(super) fn drain_path(&mut self, path: &str) -> Vec<Link> {
        self.0.remove(path).unwrap_or_default()
    }
    pub(super) fn drain(&mut self) -> impl Iterator<Item = Link> {
        std::mem::take(&mut self.0).into_values().flatten()
    }
    #[cfg(all(test, windows))]
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    #[cfg(all(test, windows))]
    pub(crate) fn len(&self) -> usize {
        self.values().count()
    }
}
#[cfg(test)]
impl std::ops::Index<&str> for Windows {
    type Output = Link;
    fn index(&self, path: &str) -> &Link {
        self.get(path).unwrap()
    }
}

fn same_group(a: Option<&shared::Group>, b: Option<&shared::Group>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.ptr_eq(b),
        _ => true, // A legacy path-wide window reserves the whole document.
    }
}

pub(crate) type Request = std::rc::Rc<std::cell::Cell<Option<vault::PdfTarget>>>;
#[derive(Default)]
pub(crate) struct Openings(BTreeMap<String, Vec<(Option<shared::Group>, Request)>>);
impl std::ops::Deref for Openings {
    type Target = BTreeMap<String, Vec<(Option<shared::Group>, Request)>>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for Openings {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
impl Openings {
    pub(crate) fn cancel_group(&mut self, path: &str, group: &shared::Group) {
        if let Some(tasks) = self.0.get_mut(path) {
            tasks.retain(|(g, _)| !same_group(g.as_ref(), Some(group)));
            if tasks.is_empty() {
                self.0.remove(path);
            }
        }
    }
    pub(crate) fn pending(&self, path: &str, group: Option<&shared::Group>) -> bool {
        self.0
            .get(path)
            .is_some_and(|tasks| tasks.iter().any(|(g, _)| same_group(g.as_ref(), group)))
    }
    pub(crate) fn first_request(&self, path: &str) -> Option<&Request> {
        self.0.get(path)?.first().map(|(_, r)| r)
    }
    pub(super) fn complete(&mut self, path: &str, request: &Request) -> bool {
        let Some(tasks) = self.0.get_mut(path) else {
            return false;
        };
        let Some(i) = tasks
            .iter()
            .position(|(_, r)| std::rc::Rc::ptr_eq(r, request))
        else {
            return false;
        };
        tasks.remove(i);
        if tasks.is_empty() {
            self.0.remove(path);
        }
        true
    }
}
