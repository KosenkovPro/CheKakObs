use super::*;
use std::collections::BTreeMap;
use std::sync::Weak;
use vault::bases::Embed;

const LIMIT: usize = 8;
#[derive(Default)]
pub(crate) struct InlineBases {
    slots: BTreeMap<usize, Slot>,
    owner: String,
    epoch: Weak<()>,
    source: Weak<Vault>,
}
struct Slot {
    def: Embed,
    selected: Option<usize>,
    view: View,
    pending: bool,
}
impl Slot {
    fn new(def: Embed) -> Self {
        let path = match &def {
            Embed::Block { .. } => "Встроенная база".to_owned(),
            Embed::File { link, .. } => link.clone(),
        };
        Self {
            def,
            selected: None,
            pending: false,
            view: View {
                path,
                index: 0,
                data: None,
                source: false,
                resize: None,
                cell_load: None,
                cell: None,
                empty: None,
                edit: None,
                sort: None,
                offset: 0,
                found: None,
                link_page: None,
                scroll: ScrollHandle::default(),
                choices: ScrollHandle::default(),
                images: Arc::default(),
                generation: Arc::new(()),
                tree: Weak::new(),
                checking: false,
                external: None,
            },
        }
    }
    fn reset(&mut self, selected: Option<usize>) {
        self.selected = selected;
        self.pending = false;
        self.view.generation = Arc::new(());
        self.view.checking = false;
        self.view.data = None;
        self.view.offset = 0;
        self.view.link_page = None;
        self.view.sort = None;
        self.view.scroll = ScrollHandle::default();
        self.view.refresh_images();
    }
}
impl InlineBases {
    pub(crate) fn belongs_to(&self, owner: &str, epoch: &Arc<()>) -> bool {
        self.owner == owner && self.epoch.ptr_eq(&Arc::downgrade(epoch))
    }
    pub(crate) fn sync_live(
        &mut self,
        owner: &str,
        epoch: &Arc<()>,
        defs: &[vault::bases::LiveBase],
    ) {
        let key = Arc::downgrade(epoch);
        if self.owner == owner
            && self.epoch.ptr_eq(&key)
            && self.slots.len() == defs.len().min(LIMIT)
            && defs.iter().take(LIMIT).all(|d| {
                self.slots
                    .get(&d.first)
                    .is_some_and(|s| s.def == d.bind(owner))
            })
        {
            return;
        }
        let mut next = Self {
            owner: owner.into(),
            epoch: key,
            slots: defs
                .iter()
                .take(LIMIT)
                .map(|d| (d.first, Slot::new(d.bind(owner))))
                .collect(),
            ..Default::default()
        };
        next.retain(self);
        *self = next;
    }
    pub(crate) fn new(lines: &[vault::ReadingLine], owner: &str, epoch: &Arc<()>) -> Self {
        Self {
            owner: owner.into(),
            epoch: Arc::downgrade(epoch),
            slots: lines
                .iter()
                .enumerate()
                .filter_map(|(i, l)| l.base.clone().map(|def| (i, Slot::new(def))))
                .take(LIMIT)
                .collect(),
            ..Default::default()
        }
    }
    // A rescan also re-renders Markdown. Carry the matching views across
    // the render so the background row refresh can restore their positions.
    pub(crate) fn retain(&mut self, old: &mut Self) {
        if self.owner != old.owner || !self.epoch.ptr_eq(&old.epoch) {
            return;
        }
        self.source = old.source.clone();
        // Keep duplicate definitions in document order. If one occurrence
        // was added/removed there is no unambiguous owner for its local state.
        let old_defs = old
            .slots
            .values()
            .map(|s| s.def.clone())
            .collect::<Vec<_>>();
        let mut available = std::mem::take(&mut old.slots);
        available.retain(|_, slot| {
            let count = self.slots.values().filter(|s| s.def == slot.def).count();
            count > 0 && count == old_defs.iter().filter(|d| **d == slot.def).count()
        });
        for slot in self.slots.values_mut() {
            if let Some(key) = available
                .iter()
                .find_map(|(&k, v)| (v.def == slot.def).then_some(k))
                && let Some(previous) = available.remove(&key)
                && !matches!(previous.view.data, Some(Err(_)))
            {
                *slot = previous;
            }
        }
    }
    pub(super) fn watches(&mut self) -> impl Iterator<Item = (&mut View, Option<&Embed>)> {
        self.slots
            .values_mut()
            .map(|slot| (&mut slot.view, Some(&slot.def)))
    }
    pub(crate) fn images(&self) -> impl Iterator<Item = &Arc<Vec<String>>> {
        self.slots
            .values()
            .map(|s| &s.view.images)
            .filter(|v| !v.is_empty())
    }
    pub(crate) fn get(&self, row: usize) -> Option<&View> {
        Some(&self.slots.get(&row)?.view)
    }
}
pub(crate) enum WindowAction {
    Base(Option<usize>),
    Computed(String),
    Search(
        Option<u32>,
        Option<vault::SearchHit>,
        bool,
        std::sync::Weak<()>,
    ),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Host {
    Pane(PaneTarget),
    Window(EntityId),
}
type Location = (Host, usize);
pub(crate) struct WindowBlocks {
    pub(crate) window: AnyWindowHandle,
    owner: AnyWindowHandle,
    page: window::Page,
    pub(crate) active: bool,
    pub(crate) blocks: InlineBases,
    pub(crate) queries: query_blocks::Blocks,
    modules: (bool, bool),
}

mod agent;
mod window;
impl Desk {
    pub(crate) fn reader_bases_mut(&mut self, pane: PaneTarget) -> Option<&mut InlineBases> {
        if pane == PaneTarget::Active {
            Some(&mut self.embeds.bases)
        } else {
            Some(&mut pane.pane_mut(self)?.embeds.bases)
        }
    }
    pub(crate) fn start_bases(&mut self, pane: PaneTarget, visible: bool, cx: &mut Context<Self>) {
        let live = !visible && self.sync_live_bases(pane, cx);
        self.start_inline_bases(Host::Pane(pane), live || visible, cx)
    }
    fn host_blocks(&mut self, host: Host) -> Option<&mut InlineBases> {
        match host {
            Host::Pane(pane) => self.reader_bases_mut(pane),
            Host::Window(id) => self
                .window_blocks
                .get_mut(&id)
                .filter(|v| v.active)
                .map(|v| &mut v.blocks),
        }
    }
    fn start_inline_bases(&mut self, host: Host, visible: bool, cx: &mut Context<Self>) {
        let enabled = self.workspace.bases;
        let vault = self.v.clone();
        let Some(blocks) = self.host_blocks(host) else {
            return;
        };
        if blocks.slots.is_empty() {
            return;
        }
        let changed = !blocks.source.ptr_eq(&Arc::downgrade(&vault));
        if changed {
            blocks.source = Arc::downgrade(&vault)
        }
        if changed || !enabled || !visible {
            for slot in blocks.slots.values_mut() {
                if slot.pending
                    || (!enabled && slot.view.data.is_some())
                    || (changed && matches!(slot.view.data, Some(Err(_))))
                {
                    slot.reset(slot.selected)
                }
            }
        }
        if !enabled || !visible || blocks.slots.values().any(|s| s.pending) {
            return;
        }
        // One evaluation per pane at a time, with cancellation when its page disappears.
        let Some(slot) = blocks.slots.values_mut().find(|s| s.view.data.is_none()) else {
            return;
        };
        slot.pending = true;
        slot.view.tree = Arc::downgrade(&vault);
        let token = Arc::downgrade(&slot.view.generation);
        let def = slot.def.clone();
        let selected = slot.selected;
        let task = cx.background_executor().spawn(async move {
            let result = def.load(&vault, selected, || token.strong_count() == 0);
            (token, result)
        });
        cx.spawn(async move |this, cx| {
            let (token, result) = task.await;
            if token.strong_count() == 0 {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                // A reader may have moved to another pane while its job was running.
                let readers = std::iter::once(&mut s.embeds)
                    .chain(s.split.iter_mut().map(|p| &mut p.embeds))
                    .chain(s.grid.branches.iter_mut().map(|(_, p)| &mut p.embeds));
                if let Some(slot) = readers
                    .flat_map(|r| r.bases.slots.values_mut())
                    .chain(
                        s.window_blocks
                            .values_mut()
                            .flat_map(|v| v.blocks.slots.values_mut()),
                    )
                    .find(|b| token.ptr_eq(&Arc::downgrade(&b.view.generation)))
                {
                    slot.pending = false;
                    slot.view.data = Some(result.map(|(path, i, doc)| {
                        slot.view.index = i;
                        if let Some(path) = path {
                            slot.view.path = path
                        }
                        doc
                    }));
                    slot.view.refresh_images();
                    cx.notify()
                }
            });
        })
        .detach()
    }
    pub(crate) fn inline_base(&self, pane: PaneTarget, row: usize, cx: &Context<Self>) -> Div {
        let blocks = if pane == PaneTarget::Active {
            &self.embeds.bases
        } else {
            &pane.pane(self).unwrap().embeds.bases
        };
        self.inline_panel(blocks, Host::Pane(pane), row, cx)
    }
    fn inline_panel(
        &self,
        blocks: &InlineBases,
        host: Host,
        row: usize,
        cx: &Context<Self>,
    ) -> Div {
        let Some(v) = blocks.get(row) else {
            return div()
                .p_2()
                .child(format!("До {LIMIT} встроенных баз на странице"));
        };
        let h = match &v.data {
            None => 72.,
            Some(Err(_)) => 110.,
            _ => 340.,
        };
        div().child(
            div()
                .id(("inline-base", row))
                .w_full()
                .h(px(h))
                .overflow_hidden()
                .border_1()
                .border_color(self.selected())
                .rounded_md()
                .child(self.base_panel(v, Some((host, row)), cx)),
        )
    }
    pub(super) fn inline_reload(
        &mut self,
        (pane, row): Location,
        token: &Weak<()>,
        selected: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if let Some(slot) = self.host_blocks(pane).and_then(|b| b.slots.get_mut(&row))
            && token.ptr_eq(&Arc::downgrade(&slot.view.generation))
        {
            slot.reset(selected);
            cx.notify()
        }
    }
    pub(super) fn panel_mut(
        &mut self,
        at: Option<Location>,
        token: &Weak<()>,
    ) -> Option<&mut View> {
        if let Some((pane, row)) = at {
            let v = &mut self.host_blocks(pane)?.slots.get_mut(&row)?.view;
            token.ptr_eq(&Arc::downgrade(&v.generation)).then_some(v)
        } else {
            self.base.as_mut()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, InlineBases};
    use vault::bases::live_bases;

    #[test]
    fn shifted_duplicate_views_preserve_selection_without_crossing_owners() {
        let epoch = Arc::new(());
        let mut state = InlineBases::default();
        let same = "![[A.base]]\n![[A.base]]";
        state.sync_live("N.md", &epoch, &live_bases(same));
        for (row, slot) in &mut state.slots {
            slot.reset(Some(*row + 1));
            slot.pending = true;
        }
        let token = Arc::downgrade(&state.get(1).unwrap().generation);
        let shifted = live_bases(&format!("Текст\n{same}"));
        state.sync_live("N.md", &epoch, &shifted);
        assert!(state.get(0).is_none());
        assert_eq!(state.slots[&1].selected, Some(1));
        assert_eq!(state.slots[&2].selected, Some(2));
        assert!(state.slots[&2].pending);
        assert!(token.ptr_eq(&Arc::downgrade(&state.get(2).unwrap().generation)));
        state.sync_live("N.md", &epoch, &live_bases("Текст\n![[A.base]]"));
        assert!(state.slots[&1].selected.is_none());
        assert!(token.upgrade().is_none());
        let one = live_bases("![[A.base]]");
        state.slots.get_mut(&1).unwrap().reset(Some(3));
        state.sync_live("Other.md", &epoch, &one);
        assert!(state.slots[&0].selected.is_none());
        state.slots.get_mut(&0).unwrap().reset(Some(4));
        state.sync_live("Other.md", &Arc::new(()), &one);
        assert!(state.slots[&0].selected.is_none());
    }
}
