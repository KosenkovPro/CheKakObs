use super::*;
use vault::{Bookmark, MarkItem};

enum Target {
    Item(MarkItem),
    Graph(EntityId),
}

impl Hit {
    fn bookmark_target(&self, d: &Desk) -> Option<Target> {
        match self.place {
            Place::Detached(_) => return None,
            Place::Graph => {
                let id = self.editor?;
                return d
                    .graph_by_id(id)?
                    .options
                    .local
                    .is_none()
                    .then_some(Target::Graph(id));
            }
            Place::Web => {
                let page = d.web.items.get(self.page_index(d)?)?;
                if !page.loaded || page.transferring() {
                    return None;
                }
                if self.video_path.is_none() {
                    let url = vault::web::address(&page.url).ok()?;
                    return Some(Target::Item(MarkItem::Target(Bookmark::Link(url))));
                }
            }
            Place::Main(_) if self.return_header => return None,
            Place::Main(_) | Place::Window(_) => {}
        }
        let path = self.reference_path(d)?;
        Some(Target::Item(MarkItem::File(path.to_owned())))
    }

    pub(super) fn group_marks(hits: &[Hit], d: &Desk, cx: &App) -> Vec<MarkItem> {
        hits.iter()
            .filter_map(|hit| match hit.bookmark_target(d)? {
                Target::Item(item) => Some(item),
                Target::Graph(id) => {
                    let graph =
                        vault::GraphBookmark::try_from(d.graph_by_id(id)?.state(true, cx)).ok()?;
                    Some(MarkItem::Target(Bookmark::Graph(graph)))
                }
            })
            .collect()
    }
}

impl Desk {
    fn bookmark_strip(&self, window: Option<AnyWindowHandle>) -> Vec<Hit> {
        let group = Arc::downgrade(&self.main_links[0].group);
        self.open_tab_hits()
            .into_iter()
            .filter(|hit| match window {
                Some(h) => hit.place == Place::Window(h),
                None => {
                    matches!(hit.place, Place::Main(_) | Place::Web | Place::Graph)
                        && hit.group.as_ref().is_some_and(|g| g.ptr_eq(&group))
                }
            })
            .collect()
    }

    pub(crate) fn can_mark_group(&self, window: Option<AnyWindowHandle>) -> bool {
        self.workspace.bookmarks_enabled
            && self.mark_edit.is_none()
            && self
                .bookmark_strip(window)
                .iter()
                .any(|hit| hit.bookmark_target(self).is_some())
    }

    pub(crate) fn mark_group_label(&self, count: usize) -> String {
        let lang = self.appearance.language;
        format!(
            "{} · {count}",
            lang.text("Вкладки в закладки", "Bookmark tabs")
        )
    }

    pub(crate) fn group_mark_items(
        &self,
        window: Option<AnyWindowHandle>,
        cx: &App,
    ) -> Vec<MarkItem> {
        if !self.workspace.bookmarks_enabled || self.mark_edit.is_some() {
            return Vec::new();
        }
        Hit::group_marks(&self.bookmark_strip(window), self, cx)
    }

    pub(crate) fn mark_window_tabs(
        &mut self,
        window: Option<AnyWindowHandle>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.bookmarks_enabled || self.mark_edit.is_some() {
            return;
        }
        let items = Hit::group_marks(&self.bookmark_strip(window), self, cx);
        self.place_marks(items, w, cx);
    }
}
