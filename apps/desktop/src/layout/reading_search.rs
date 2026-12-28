use super::*;
use crate::reading::find::Host;
use vault::ReadingSearch;

pub(crate) struct Saved {
    pub path: String,
    pub revision: String,
    pub search: ReadingSearch,
}

impl Saved {
    pub fn new(view: &vault::View, search: ReadingSearch) -> Self {
        Self {
            path: view.path.clone(),
            revision: view.revision.clone(),
            search,
        }
    }
    pub fn matches(&self, t: &Tab) -> bool {
        t.n.path == self.path && t.n.rev == self.revision && !t.opening && self.search.valid()
    }
}

fn selected(layout: &Layout, key: usize) -> Option<&vault::View> {
    let pane = match key {
        0 => return layout.tabs.get(layout.active),
        1 => layout.split.as_ref()?,
        i => &layout.grid.as_ref()?.branches.get(i - 2)?.1,
    };
    pane.other.iter().find(|v| v.path == pane.selected)
}

pub(super) fn take(layout: &mut Layout) -> Vec<(usize, Saved)> {
    std::mem::take(&mut layout.group_reading_searches)
        .into_iter()
        .filter_map(|(key, search)| Some((key, Saved::new(selected(layout, key)?, search))))
        .collect()
}

pub(super) fn capture(d: &Desk, layout: &mut Layout, cx: &mut App) {
    if d.preview()
        && !d.special_view()
        && d.graph.is_none()
        && let Some(t) = d.tabs.get(d.active)
        && let Some(find) = d
            .reader_find
            .as_ref()
            .filter(|f| f.owner == t.e.entity_id())
        && let Some(search) = find.snapshot(cx)
    {
        layout.group_reading_searches.insert(0, search);
    }
    for (target, p) in d.split_readers() {
        let key = match target {
            PaneTarget::Secondary => 1,
            PaneTarget::Branch(id) => {
                let Some(i) = d
                    .grid
                    .branches
                    .iter()
                    .position(|(_, p)| p.mirror.entity_id() == id)
                else {
                    continue;
                };
                i + 2
            }
            PaneTarget::Active => continue,
        };
        if selected(layout, key).is_some_and(|v| v.path == p.state.selected)
            && let Some(search) = p.reader_find.as_ref().and_then(|f| f.snapshot(cx))
        {
            layout.group_reading_searches.insert(key, search);
        }
    }
    for (index, t) in d.tabs.iter().enumerate() {
        if let Some(h) = t.popout
            && layout.tabs[index].window_tab == Some(index)
            && let Some(search) = popout::snapshot_reading_search(h, t.e.entity_id(), cx)
        {
            layout.window_reading_searches.insert(index, search);
        }
    }
}

pub(super) fn restore(
    d: &mut Desk,
    entries: Vec<(usize, Saved)>,
    w: &mut Window,
    cx: &mut Context<Desk>,
) {
    for (key, saved) in entries {
        let (owner, scroll, back) = if key == 0 {
            let Some(t) = d.tabs.get(d.active).filter(|t| saved.matches(t)) else {
                continue;
            };
            if !d.preview() || d.special_view() || d.graph.is_some() {
                continue;
            }
            (
                t.e.entity_id(),
                t.reading_scroll.clone(),
                d.view_focus.clone(),
            )
        } else {
            let target = if key == 1 {
                PaneTarget::Secondary
            } else {
                let Some((_, p)) = d.grid.branches.get(key - 2) else {
                    continue;
                };
                PaneTarget::Branch(p.mirror.entity_id())
            };
            let Some((_, p)) = d.split_readers().find(|(k, _)| *k == target) else {
                continue;
            };
            if p.state.selected != saved.path || !d.tabs.iter().any(|t| saved.matches(t)) {
                continue;
            }
            (
                p.mirror.entity_id(),
                p.scroll.clone(),
                p.selection_focus.clone(),
            )
        };
        d.install_find(
            owner,
            scroll,
            back,
            d.appearance.language,
            Some(&saved.search),
            w,
            cx,
        );
    }
}
