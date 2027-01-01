use super::*;
use gpui_component::menu::PopupMenu;
use serde_json::{Value, json};
use std::rc::Rc;

#[derive(Clone, Copy)]
pub(crate) enum Side {
    Others,
    Left,
    Right,
}

impl Side {
    pub(crate) fn direction(right: bool) -> Self {
        if right { Self::Right } else { Self::Left }
    }

    pub(crate) fn request(args: &Value) -> Result<(Self, bool), &'static str> {
        let side = match args["side"].as_str() {
            Some("others") => Self::Others,
            Some("left") => Self::Left,
            Some("right") => Self::Right,
            _ => return Err("Specify others, left or right"),
        };
        Ok((side, args["preview"].as_bool().ok_or("Specify preview")?))
    }
    pub(crate) fn includes(self, pos: usize, pivot: usize) -> bool {
        match self {
            Self::Others => pos != pivot,
            Self::Left => pos < pivot,
            Self::Right => pos > pivot,
        }
    }
    pub(crate) fn labels(d: &Desk) -> [(Self, &'static str); 3] {
        let lang = d.appearance.language;
        [
            (
                Self::Others,
                lang.text("Закрыть другие вкладки", "Close other tabs"),
            ),
            (
                Self::Left,
                lang.text("Закрыть вкладки слева", "Close tabs to the left"),
            ),
            (
                Self::Right,
                lang.text("Закрыть вкладки справа", "Close tabs to the right"),
            ),
        ]
    }
}

// A nested pane can become the secondary pane on the first close. Follow its
// actual strip, checking the remaining visual order before every further close.
struct Row {
    group: std::sync::Weak<()>,
    items: Vec<Hit>,
    pivot: usize,
    protected: Vec<bool>,
    whole: bool,
}
impl Row {
    fn active(d: &Desk) -> Option<Self> {
        if d.file_host.is_some()
            || d.graph_host.is_some()
            || d.review.is_some()
            || d.move_progress.is_some()
        {
            return None;
        }
        let group = Arc::downgrade(&d.main_links[0].group);
        let items = Self::items(d, &group, true);
        let mut selected = items
            .iter()
            .enumerate()
            .filter(|(_, h)| h.selected_in_group(d) == Some(true));
        let pivot = selected.next()?.0;
        if selected.next().is_some() {
            return None;
        }
        let protected = Self::protected(d, &items);
        Some(Self {
            group,
            items,
            pivot,
            protected,
            whole: true,
        })
    }

    fn capture(d: &Desk, anchor: &Hit, whole: bool) -> Option<Self> {
        if !matches!(anchor.place, Place::Main(_))
            && !(whole && matches!(anchor.place, Place::Graph | Place::Web))
        {
            return None;
        }
        let group = anchor.group.clone()?;
        let items = Self::items(d, &group, whole);
        let pivot = items.iter().position(|h| h.same(anchor))?;
        let protected = Self::protected(d, &items);
        Some(Self {
            group,
            items,
            pivot,
            protected,
            whole,
        })
    }
    fn items(d: &Desk, group: &std::sync::Weak<()>, whole: bool) -> Vec<Hit> {
        d.open_tab_hits()
            .into_iter()
            .filter(|h| {
                (matches!(h.place, Place::Main(_))
                    || whole && matches!(h.place, Place::Graph | Place::Web))
                    && h.group.as_ref().is_some_and(|g| g.ptr_eq(group))
            })
            .collect()
    }
    fn protected(d: &Desk, items: &[Hit]) -> Vec<bool> {
        let detached: std::collections::HashSet<_> = d
            .tabs
            .iter()
            .filter(|t| t.popout.is_some())
            .map(|t| t.e.entity_id())
            .collect();
        items
            .iter()
            .map(|h| {
                h.pinned == Some(true)
                    || match &h.pick {
                        Pick::Note(_) => h.editor.is_none_or(|id| detached.contains(&id)),
                        Pick::File(path) => d.files_out.contains_key(path),
                        Pick::Blank(_) => false,
                        Pick::Current if h.place == Place::Graph => false,
                        Pick::Current if h.place == Place::Web => h
                            .page_index(d)
                            .is_none_or(|i| d.web.items[i].transferring()),
                        _ => true,
                    }
            })
            .collect()
    }
    fn matches_row(d: &Desk, row: &[Hit], expected: &[Hit], protected: &[bool]) -> bool {
        row.len() == expected.len()
            && Self::protected(d, row) == protected
            && row.iter().zip(expected).all(|(now, old)| {
                // Pages can have the same title and address. The weak key
                // remains stable across renumbering and group activation.
                (match (&now.web, &old.web) {
                    (Some(a), Some(b)) => {
                        a.ptr_eq(b)
                            && now.video_path == old.video_path
                            && now.media_kind == old.media_kind
                    }
                    (None, None) => true,
                    _ => false,
                }) && now.pick == old.pick
                    && now.slot == old.slot
                    && now.editor == old.editor
                    && now.linked_path == old.linked_path
                    && now.conflict == old.conflict
                    && now.pinned == old.pinned
            })
    }
    fn targets(&self, side: Side) -> impl DoubleEndedIterator<Item = usize> + '_ {
        (0..self.items.len()).filter(move |&i| side.includes(i, self.pivot) && !self.protected[i])
    }
    fn counts(&self, side: Side) -> (usize, usize, usize) {
        let mut count = 0;
        let mut pages = 0;
        let mut graphs = 0;
        for i in self.targets(side) {
            count += 1;
            pages += usize::from(self.items[i].place == Place::Web);
            graphs += usize::from(self.items[i].place == Place::Graph);
        }
        (count, pages, graphs)
    }
    fn run(
        &self,
        d: &mut Desk,
        side: Side,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<usize, (usize, &'static str)> {
        Views::guard_tabs(d, cx).map_err(|e| (0, e))?;
        if self.targets(side).next().is_none() {
            return Ok(0);
        }
        if self.whole && !d.guard_group_bases(cx) {
            return Err((0, "Finish the embedded Base edit before closing tabs"));
        }
        if self.whole
            && (d.move_progress.is_some()
                || d.review.is_some()
                || d.tabs.iter().any(|t| t.e.read(cx).is_composing())
                || !d.guard_file_edit(cx))
        {
            return Err((0, "Finish editing before closing tabs"));
        }
        for i in self.targets(side) {
            let h = &self.items[i];
            if h.conflict
                || match &h.pick {
                    Pick::Note(path) => d
                        .tabs
                        .iter()
                        .any(|t| t.n.path == *path && (t.opening || t.conflict.is_some())),
                    Pick::File(path) => d.file_openings.contains_key(path),
                    Pick::Current if h.place == Place::Graph => h
                        .editor
                        .and_then(|id| d.graph_by_id(id))
                        .is_none_or(|g| g.busy(cx)),
                    _ => false,
                }
            {
                return Err((0, "Finish loading or resolve conflicts before closing tabs"));
            }
        }
        let mut expected = self.items.clone();
        let mut protected = self.protected.clone();
        let mut closed = 0;
        let mut row = Self::items(d, &self.group, self.whole);
        if !Self::matches_row(d, &row, &expected, &protected) {
            return Err((0, "Tab strip changed"));
        }
        // Keep the pivot visible if removing its last backing document could
        // otherwise collapse a pane with a background page or graph.
        let anchor = &row[self.pivot];
        let closes_documents = self
            .targets(side)
            .any(|i| matches!(row[i].place, Place::Main(_)));
        if matches!(anchor.place, Place::Web | Place::Graph)
            && (anchor.selected_in_group(d) != Some(true)
                || closes_documents && !self.group.ptr_eq(&Arc::downgrade(&d.main_links[0].group)))
        {
            d.jump_open_tab(anchor.clone(), w, cx);
            row = Self::items(d, &self.group, self.whole);
            if !Self::matches_row(d, &row, &expected, &protected)
                || row[self.pivot].selected_in_group(d) != Some(true)
            {
                return Err((0, "Cannot activate the anchor in its original group"));
            }
        }
        for i in self.targets(side).rev() {
            let hit = &row[i];
            match hit.place {
                Place::Web => {
                    let page = hit.page_index(d).ok_or((closed, "Page changed"))?;
                    d.page_op(page, web::Op::Close, w, cx);
                }
                Place::Graph => {
                    let id = hit.editor.ok_or((closed, "Graph changed"))?;
                    if !d.close_graph_tab(id, w, cx) {
                        return Err((closed, "Graph busy or closed"));
                    }
                }
                _ => {
                    let role = hit.main_group(d).ok_or((closed, "Group changed"))?;
                    d.close_main_view(role, hit.pick.clone(), w, cx)
                        .map_err(|e| (closed, e))?;
                }
            }
            protected.remove(i);
            if let Pick::Blank(removed) = expected.remove(i).pick {
                for h in &mut expected {
                    if let Pick::Blank(index) = &mut h.pick
                        && *index > removed
                    {
                        *index -= 1;
                    }
                }
            }
            row = Self::items(d, &self.group, self.whole);
            if !Self::matches_row(d, &row, &expected, &protected) {
                return Err((closed, "Could not verify tab closure"));
            }
            closed += 1;
        }
        Ok(closed)
    }
}

impl Desk {
    pub(crate) fn can_close_tab_side(&self, right: bool) -> bool {
        Row::active(self).is_some_and(|row| row.targets(Side::direction(right)).next().is_some())
    }

    pub(crate) fn close_tab_side(&mut self, right: bool, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = Row::active(self) {
            self.close_tab_row(&row, Side::direction(right), w, cx);
        }
    }

    fn close_tab_row(&mut self, row: &Row, side: Side, w: &mut Window, cx: &mut Context<Self>) {
        let count = row.targets(side).count();
        if let Err((closed, reason)) = row.run(self, side, w, cx) {
            self.status = format!(
                "{} {closed}/{count} · {reason}",
                self.appearance.language.text("Закрыто", "Closed")
            );
            cx.notify();
        }
    }

    pub(crate) fn close_around_page_or_blank(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let anchor = self.open_tab_hits().into_iter().find(|h| {
            if let Some(page) = self.web.active {
                h.place == Place::Web && h.page_index(self) == Some(page)
            } else {
                h.place == Place::Main(PaneTarget::Active)
                    && matches!(h.pick, Pick::Blank(i) if self.empty_index() == Some(i))
            }
        });
        let Some(row) = anchor.and_then(|hit| Row::capture(self, &hit, true)) else {
            return;
        };
        self.close_tab_row(&row, Side::Others, w, cx);
    }

    pub(crate) fn graph_neighbors(
        menu: PopupMenu,
        desk: &Entity<Desk>,
        id: EntityId,
        cx: &App,
    ) -> PopupMenu {
        let Some(hit) = desk
            .read(cx)
            .open_tab_hits()
            .into_iter()
            .find(|h| h.place == Place::Graph && h.editor == Some(id))
        else {
            return menu;
        };
        Self::neighbor_items(menu, desk, &hit, cx)
    }

    pub(super) fn neighbor_items(
        mut menu: PopupMenu,
        desk: &Entity<Desk>,
        hit: &Hit,
        cx: &App,
    ) -> PopupMenu {
        let d = desk.read(cx);
        let Some(row) = Row::capture(d, hit, true).map(Rc::new) else {
            return menu;
        };
        if d.workspace.bookmarks_enabled && d.mark_edit.is_none() {
            let items = Hit::group_marks(&row.items, d, cx);
            if !items.is_empty() {
                let title = d.mark_group_label(items.len());
                let row = row.clone();
                let desk = desk.clone();
                menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                    desk.update(cx, |d, cx| {
                        if !d.workspace.bookmarks_enabled || d.mark_edit.is_some() {
                            return;
                        }
                        let current = Row::items(d, &row.group, true);
                        if !Row::matches_row(d, &current, &row.items, &row.protected)
                            || Hit::group_marks(&current, d, cx) != items
                        {
                            d.status = d
                                .appearance
                                .language
                                .text(
                                    "Группа изменилась. Откройте меню заново",
                                    "Tab group changed. Reopen the menu",
                                )
                                .into();
                            cx.notify();
                            return;
                        }
                        d.place_marks(items.clone(), w, cx);
                    });
                }));
            }
        }
        for (side, label) in Side::labels(d) {
            let (count, pages, graphs) = row.counts(side);
            if count == 0 {
                continue;
            }
            let row = row.clone();
            let desk = desk.clone();
            let lang = d.appearance.language;
            let mut title = format!("{label} · {count}");
            if pages > 0 {
                title.push_str(&format!(" · {} {pages}", lang.text("страниц", "pages")));
            }
            if graphs > 0 {
                title.push_str(&format!(" · {} {graphs}", lang.text("графов", "graphs")));
            }
            menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                desk.update(cx, |d, cx| {
                    d.close_tab_row(&row, side, w, cx);
                });
            }));
        }
        menu
    }
    pub(crate) fn close_neighbors_mcp(
        &mut self,
        hit: Hit,
        args: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let (side, preview) = Side::request(args)?;
        let whole = match args.get("scope").and_then(Value::as_str) {
            Some("group") => true,
            Some("documents") => false,
            None if args.get("scope").is_none() => false,
            _ => return Err("Choose documents or group scope"),
        };
        let row = Row::capture(self, &hit, whole)
            .ok_or("Choose a main strip tab. Pages and graphs require group scope")?;
        let (count, pages, graphs) = row.counts(side);
        let (closed, stopped) = if preview {
            (0, None)
        } else {
            match row.run(self, side, w, cx) {
                Ok(n) => (n, None),
                Err((0, e)) => return Err(e),
                Err((n, e)) => (n, Some(e)),
            }
        };
        Ok(
            json!({"preview":preview,"count":count,"closed":closed,"stopped":stopped,
            "documents":count-pages-graphs,"pages":pages,"graphs":graphs}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_group_counts_preserve_pivot_and_protected_tabs() {
        let tab = |place| Hit::new(place, Pick::Current, "", "");
        let row = Row {
            group: std::sync::Weak::new(),
            items: vec![
                tab(Place::Main(PaneTarget::Active)),
                tab(Place::Web),
                tab(Place::Web),
                tab(Place::Web),
                tab(Place::Graph),
                tab(Place::Graph),
            ],
            pivot: 2,
            protected: vec![false, true, false, false, true, false],
            whole: true,
        };
        assert_eq!(row.counts(Side::Left), (1, 0, 0));
        assert_eq!(row.counts(Side::Right), (2, 1, 1));
        assert_eq!(row.counts(Side::Others), (3, 1, 1));
        assert_eq!(row.targets(Side::direction(false)).collect::<Vec<_>>(), [0]);
        assert_eq!(
            row.targets(Side::direction(true)).rev().collect::<Vec<_>>(),
            [5, 3]
        );
        assert_eq!(
            row.targets(Side::Others).rev().collect::<Vec<_>>(),
            vec![5, 3, 0]
        );
    }
}
