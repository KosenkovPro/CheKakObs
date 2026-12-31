use super::*;
use std::collections::BTreeMap;
use std::sync::Weak;
use vault::bases::Embed;

const LIMIT: usize = 8;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct RangeOwner {
    pub path: String,
    pub revision: String,
    pub origin: String,
    pub route: Vec<(String, String)>,
    editor: EntityId,
}
#[derive(Default)]
pub(crate) struct InlineBases {
    slots: BTreeMap<usize, Slot>,
    owner: String,
    epoch: Weak<()>,
    source: Weak<Vault>,
}
struct Slot {
    def: Embed,
    after_save: Option<(Embed, usize)>,
    selected: Option<usize>,
    view: View,
    pending: bool,
    saved_position: Option<(String, usize, String, vault::bases::Position)>,
    display_revision: Option<String>,
}
impl Slot {
    fn new(def: Embed) -> Self {
        let path = match &def {
            Embed::Block { .. } => "Встроенная база".to_owned(),
            Embed::File { link, .. } => link.clone(),
        };
        Self {
            def,
            after_save: None,
            selected: None,
            pending: false,
            saved_position: None,
            display_revision: None,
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
                table_font: Default::default(),
                revealing_row: Default::default(),
                folds: Default::default(),
                interrupted_range: false,
                history_focus: None,
                paste: None,
                summary: None,
                selection: None,
                link_page: None,
                scroll: ScrollHandle::default(),
                choices: ScrollHandle::default(),
                raw_scroll: ScrollHandle::default(),
                choice_geometry: Default::default(),
                cards: Default::default(),
                images: Arc::default(),
                generation: Arc::new(()),
                tree: Weak::new(),
                checking: false,
                row_writes: Arc::default(),
                external: None,
                csv: Default::default(),
                csv_separator: Default::default(),
                formatted_csv: Default::default(),
                formats: Default::default(),
                embedded_separators: Default::default(),
            },
        }
    }
    fn can_try_first(&self) -> bool {
        matches!(self.view.data, Some(Err(_)))
            && !self.pending
            && !self.view.checking
            && self.selected != Some(0)
            && matches!(self.def, Embed::File { ref link, .. } if link.contains('#'))
    }

    fn pin_name(&self) -> Option<&str> {
        let v = &self.view;
        let name = v.data.as_ref()?.as_ref().ok()?.link_name()?;
        (v.mcp_idle()
            && !v.checking
            && !v.interrupted_range
            && !v.source
            && self.def.requested_view().ok().flatten().as_deref() != Some(name))
        .then_some(name)
    }

    fn reset(&mut self, selected: Option<usize>) {
        if let Some(data) = &self.view.data {
            self.display_revision = data.as_ref().ok().map(|d| d.display_revision().to_owned());
            self.view
                .embedded_separators
                .insert(self.view.index, self.view.csv_separator);
            self.saved_position = data.as_ref().ok().and_then(|doc| {
                Some((
                    self.view.path.clone(),
                    self.view.index,
                    doc.views.get(self.view.index)?.clone(),
                    self.view.capture_position(doc)?,
                ))
            });
        }
        if selected.is_some_and(|i| i != self.view.index) {
            self.saved_position = None;
        }
        self.selected = selected;
        self.pending = false;
        self.view.edit = None;
        self.view.generation = Arc::new(());
        self.view.checking = false;
        self.view.row_writes = Arc::default();
        self.view.external = None;
        self.view.data = None;
        self.view.offset = 0;
        self.view.folds = Default::default();
        self.view.found = None;
        self.view.revealing_row = Default::default();
        self.view.selection = None;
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
        // A saved fenced block no longer equals its old definition. Transfer
        // only its selected view, never stale data or an editing session.
        for previous in old.slots.values() {
            let Some((saved, index)) = &previous.after_save else {
                continue;
            };
            if old_defs.contains(saved)
                || self.slots.values().any(|slot| slot.def == previous.def)
                || old
                    .slots
                    .values()
                    .filter(|s| s.after_save.as_ref().is_some_and(|(def, _)| def == saved))
                    .count()
                    != 1
            {
                continue;
            }
            let mut matching = self.slots.values_mut().filter(|slot| slot.def == *saved);
            if let Some(slot) = matching.next()
                && matching.next().is_none()
            {
                slot.selected = Some(*index);
            }
        }
        let mut available = std::mem::take(&mut old.slots);
        available.retain(|_, slot| {
            let count = self.slots.values().filter(|s| s.def == slot.def).count();
            count > 0 && count == old_defs.iter().filter(|d| **d == slot.def).count()
        });
        for (&row, slot) in &mut self.slots {
            if let Some(key) = available
                .iter()
                .find_map(|(&k, v)| (v.def == slot.def).then_some(k))
                && let Some(previous) = available.remove(&key)
                && !matches!(previous.view.data, Some(Err(_)))
            {
                *slot = previous;
                if key != row {
                    slot.view.paste = None;
                    slot.view.summary = None;
                    slot.view.edit = None;
                }
            }
        }
    }
    pub(crate) fn unfinished_input(&self) -> bool {
        self.pending_owners().next().is_some()
    }

    fn pending_owners(&self) -> impl Iterator<Item = &str> {
        self.slots
            .values()
            .filter(|slot| slot.view.unfinished_input())
            .map(|_| self.owner.as_str())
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
    pub(super) fn range_focused(&self, w: &Window, range_key: bool) -> bool {
        self.slots
            .values()
            .any(|s| s.view.range_focused(w, range_key))
    }
    pub(super) fn range_origin(&self, row: usize) -> Option<&str> {
        match &self.slots.get(&row)?.def {
            Embed::Block { from, .. } | Embed::File { from, .. } => Some(from),
        }
    }
    pub(crate) fn get(&self, row: usize) -> Option<&View> {
        Some(&self.slots.get(&row)?.view)
    }
}
pub(crate) enum WindowAction {
    QueryPanel(String, std::sync::Weak<()>),
    QueryBookmark(String, std::sync::Weak<()>),
    Base(Option<usize>),
    Computed(String),
    BasePlace(String, crate::search_panel::SearchOpen),
    BaseWeb {
        agent: bool,
        opening: crate::search_panel::SearchOpen,
    },
    Search(
        Option<u32>,
        Option<vault::SearchHit>,
        crate::search_panel::SearchOpen,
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
    pub(super) popout: WeakEntity<crate::popout::Popout>,
    pub(crate) window: AnyWindowHandle,
    pub(super) owner: AnyWindowHandle,
    page: window::Page,
    pub(crate) active: bool,
    pub(crate) blocks: InlineBases,
    pub(crate) queries: query_blocks::Blocks,
    modules: (bool, bool),
}

mod agent;
mod anchor;
pub(crate) use anchor::AnchorTransfer;
mod window;
impl Desk {
    /// One entry per editing surface, including inactive tabs in other windows.
    pub(crate) fn pending_embedded_bases(&self) -> impl Iterator<Item = (&str, bool)> {
        std::iter::once(&self.embeds.bases)
            .chain(self.split.iter().map(|p| &p.embeds.bases))
            .chain(self.grid.branches.iter().map(|(_, p)| &p.embeds.bases))
            .flat_map(|blocks| blocks.pending_owners().map(|path| (path, false)))
            .chain(
                self.window_blocks
                    .values()
                    .flat_map(|v| v.blocks.pending_owners().map(|path| (path, true))),
            )
    }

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
        slot.view.row_writes = Arc::default();
        slot.view.tree = Arc::downgrade(&vault);
        let token = Arc::downgrade(&slot.view.generation);
        let def = slot.def.clone();
        let selected = slot.selected;
        let saved = slot.saved_position.clone();
        let initial_path = slot.view.path.clone();
        let task = cx.background_executor().spawn(async move {
            let mut result = def.load(&vault, selected, || token.strong_count() == 0);
            // Reapply sorting off the UI thread, before resolving a range.
            let restored = result.as_mut().ok().and_then(|(path, index, doc)| {
                let (old_path, old_index, name, pos) = saved?;
                if path.as_ref().unwrap_or(&initial_path) != &old_path
                    || *index != old_index
                    || doc.views.get(*index) != Some(&name)
                {
                    return None;
                }
                doc.restore_position(Some(pos))
            });
            (
                token,
                result,
                restored,
                vault.pending_base_range().unwrap_or(true),
            )
        });
        cx.spawn(async move |this, cx| {
            let (token, result, restored, interrupted) = task.await;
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
                    if slot.view.row_writes.pending() {
                        cx.notify();
                        return;
                    }
                    slot.view.interrupted_range = interrupted;
                    let mut range = None;
                    slot.view.data = Some(result.map(|(path, i, doc)| {
                        if slot.display_revision.take().as_deref() != Some(doc.display_revision())
                            || path.as_ref().is_some_and(|p| p != &slot.view.path)
                        {
                            slot.view.formats.clear();
                            slot.view.formatted_csv.clear();
                            slot.view.embedded_separators.clear();
                        }
                        slot.view.csv_separator = slot
                            .view
                            .embedded_separators
                            .get(&i)
                            .copied()
                            .unwrap_or_default();
                        slot.view.index = i;
                        if let Some(path) = path {
                            slot.view.path = path
                        }
                        let previous = slot.saved_position.take();
                        if let Some(pos) = restored {
                            range = slot.view.install_position(pos, &doc);
                        } else if let Some((path, index, name, saved)) = previous
                            && slot.view.path == path
                            && i == index
                            && doc.views.get(i) == Some(&name)
                        {
                            slot.view.folds = folds::Folds::restore(&doc, saved.folds.as_ref());
                        }
                        doc
                    }));
                    slot.view.refresh_images_with_range(range, cx);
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
        let generation = Arc::downgrade(&v.generation);
        div().child(
            div()
                .id(("inline-base", row))
                .when_some(
                    v.history_focus.as_ref().filter(|_| v.selection.is_none()),
                    |d, focus| {
                        let handle = focus.clone();
                        d.track_focus(focus).on_key_down(cx.listener(
                            move |desk, e: &KeyDownEvent, w, cx| {
                                if !handle.is_focused(w) {
                                    return;
                                }
                                let mods = e.keystroke.modifiers;
                                let at = Some((host, row));
                                if e.keystroke.key == "z"
                                    && (mods.control || mods.platform)
                                    && !mods.alt
                                {
                                    cx.stop_propagation();
                                    w.prevent_default();
                                    if !e.is_held
                                        && desk
                                            .panel_mut(at, &generation)
                                            .is_some_and(|v| v.paste.is_none())
                                    {
                                        desk.preview_history(at, mods.shift, w, cx);
                                    }
                                } else if e.keystroke.key == "escape"
                                    && let Some(view) = desk.panel_mut(at, &generation)
                                {
                                    cx.stop_propagation();
                                    w.prevent_default();
                                    if view.paste.take().is_none() {
                                        view.history_focus = None;
                                        if matches!(host, Host::Window(_)) {
                                            w.blur(cx);
                                        } else {
                                            desk.view_focus.focus(w, cx);
                                        }
                                    }
                                    cx.notify();
                                }
                            },
                        ))
                    },
                )
                .w_full()
                .h(px(h))
                .overflow_hidden()
                .border_1()
                .border_color(self.selected())
                .rounded_md()
                .child(self.width_events(
                    self.base_panel(v, Some((host, row)), cx),
                    v,
                    Some((host, row)),
                    cx,
                )),
        )
    }
    pub(super) fn reload_edited_embed(
        &mut self,
        (pane, row): Location,
        token: &Weak<()>,
        index: usize,
        source: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(slot) = self.host_blocks(pane).and_then(|b| b.slots.get_mut(&row))
            && token.ptr_eq(&Arc::downgrade(&slot.view.generation))
        {
            match &slot.def {
                Embed::File { .. } => slot.reset(Some(index)),
                Embed::Block { from, .. } => {
                    slot.after_save = Some((
                        Embed::Block {
                            from: from.clone(),
                            source: Arc::from(source),
                        },
                        index,
                    ));
                    slot.view.generation = Arc::new(());
                    slot.view.checking = false;
                    slot.view.refresh_images();
                }
            }
            cx.notify();
        }
    }

    pub(super) fn can_try_first(&self, (host, row): Location) -> bool {
        self.range_blocks(host)
            .and_then(|b| b.slots.get(&row))
            .is_some_and(Slot::can_try_first)
    }

    fn editable_embed(&self, (host, row): Location) -> Option<&Slot> {
        match host {
            Host::Pane(pane) if self.pane_link(pane).is_some() => {}
            Host::Pane(PaneTarget::Active) if !self.preview() => {}
            Host::Pane(p)
                if p.pane(self).is_some_and(|p| {
                    !p.state.reading && p.file.is_none() && !p.state.empty_tabs.contains(&true)
                }) => {}
            Host::Window(id)
                if matches!(self.window_blocks.get(&id)?.page, window::Page::Live(_)) => {}
            _ => return None,
        }
        self.range_blocks(host)?.slots.get(&row)
    }

    pub(super) fn pin_candidate(&self, at: Location) -> Option<&str> {
        self.editable_embed(at)?.pin_name()
    }

    pub(super) fn can_clear_anchor(&self, at: Location) -> bool {
        self.editable_embed(at).is_some_and(|s| {
            let v = &s.view;
            matches!(&s.def, Embed::File{link,..} if link.split('|').next().is_some_and(|p| p.contains('#')))
                && matches!(v.data, Some(Ok(_))) && !v.checking && !v.interrupted_range && !v.source && v.mcp_idle()
        })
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
            if slot.view.can_reload() {
                slot.reset(selected);
            } else {
                self.status = self
                    .appearance
                    .language
                    .text(
                        "Завершите правку встроенной базы перед обновлением",
                        "Finish editing the embedded Base before refreshing",
                    )
                    .into();
            }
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
            self.base
                .as_mut()
                .filter(|v| token.ptr_eq(&Arc::downgrade(&v.generation)))
        }
    }
}

impl Desk {
    pub(super) fn range_blocks(&self, host: Host) -> Option<&InlineBases> {
        match host {
            Host::Pane(PaneTarget::Active)
                if (!self.special_view() || self.selected_link(false).is_some())
                    && self.graph.is_none() =>
            {
                Some(&self.embeds.bases)
            }
            Host::Pane(p) => Some(&p.pane(self)?.embeds.bases),
            Host::Window(id) => self
                .window_blocks
                .get(&id)
                .filter(|v| v.active)
                .map(|v| &v.blocks),
        }
    }

    pub(super) fn range_view(
        &self,
        at: Option<Location>,
        cx: &App,
    ) -> vault::Result<(&View, Option<RangeOwner>)> {
        let Some((host, row)) = at else {
            return self
                .base
                .as_ref()
                .map(|v| (v, None))
                .ok_or_else(|| "Откройте базу".into());
        };
        let stale = "Блок изменился. Обновите заметку";
        let blocks = self.range_blocks(host).ok_or(stale)?;
        let slot = blocks.slots.get(&row).filter(|s| !s.pending).ok_or(stale)?;
        let linked = self.linked_block_host(host, cx);
        let tab = if let Some((tab, _)) = &linked {
            Some(*tab)
        } else {
            match host {
                Host::Pane(PaneTarget::Active) if self.selected_link(false).is_none() => {
                    self.tabs.get(self.active)
                }
                Host::Pane(pane) => self
                    .tabs
                    .iter()
                    .find(|t| self.pane_link(pane).is_none() && t.n.path == blocks.owner),
                Host::Window(id) => self.tabs.iter().find(|t| {
                    t.e.entity_id() == id
                        && t.popout == self.window_blocks.get(&id).map(|v| v.window)
                }),
            }
        }
        .ok_or(stale)?;
        let editor = tab.e.read(cx);
        if !blocks.belongs_to(&tab.n.path, &self.window_epoch)
            || tab.opening
            || tab.conflict.is_some()
            || tab.draft.is_some()
            || editor.is_composing()
            || editor.value().as_ref() != tab.n.text
            || self.v.changed(&tab.n.path, &tab.n.rev)
        {
            return Err("Сохраните заметку и обновите блок базы".into());
        }
        let origin = match &slot.def {
            Embed::File { from, link } => {
                if self.v.base_target(from, link).and_then(|r| r.ok()).as_ref()
                    != Some(&slot.view.path)
                {
                    return Err(stale.into());
                }
                from
            }
            Embed::Block { from, .. } => from,
        };
        let mut reader = None;
        match host {
            _ if linked.is_some() => {
                let field = linked.as_ref().map(|(_, e)| e);
                if tab.visible_base_defs_for(LIMIT, field, cx)?.get(&row) != Some(&slot.def) {
                    return Err(stale.into());
                }
            }
            Host::Pane(PaneTarget::Active) if self.preview() => {
                reader = Some(self.embeds.sources.clone());
                if !self.embeds.media_ready(tab, cx)
                    || self.page.get(row).and_then(|l| l.base.as_ref()) != Some(&slot.def)
                {
                    return Err(stale.into());
                }
            }
            Host::Pane(PaneTarget::Active) => {
                if !self.note_live(tab)
                    || tab.visible_base_defs(LIMIT, cx)?.get(&row) != Some(&slot.def)
                {
                    return Err(stale.into());
                }
            }
            Host::Window(id) => {
                let win = self.window_blocks.get(&id).ok_or(stale)?;
                match &win.page {
                    window::Page::Live(_)
                        if win.live_in(tab, cx)
                            && tab.visible_base_defs(LIMIT, cx)?.get(&row) == Some(&slot.def) => {}
                    window::Page::Reader(weak) => reader = Some(weak.upgrade().ok_or(stale)?),
                    _ => return Err(stale.into()),
                }
            }
            Host::Pane(p) => {
                let pane = p.pane(self).ok_or(stale)?;
                if pane.state.reading {
                    reader = Some(pane.embeds.sources.clone());
                    if pane.page.get(row).and_then(|l| l.base.as_ref()) != Some(&slot.def) {
                        return Err(stale.into());
                    }
                }
                if pane.file.is_some()
                    || pane.state.empty_tabs.contains(&true)
                    || pane.state.selected != tab.n.path
                    || (!pane.state.reading
                        && (!self.live_in_host(host)
                            || self.current_base_defs(host, LIMIT, cx)?.get(&row)
                                != Some(&slot.def)))
                    || pane.mirror.read(cx).value().as_ref() != tab.n.text
                    || pane.mirror.read(cx).is_composing()
                {
                    return Err(stale.into());
                }
            }
        }
        let route = if let Some(sources) = reader {
            sources
                .base_route(row, &tab.n.path, &tab.n.rev, origin)
                .ok_or(stale)?
        } else if origin == &tab.n.path {
            vec![(tab.n.path.clone(), tab.n.rev.clone())]
        } else {
            return Err(stale.into());
        };
        for (path, rev) in route.iter().skip(1) {
            if self.v.changed(path, rev)
                || self
                    .tabs
                    .iter()
                    .chain(self.linked_sources.values())
                    .filter(|t| t.n.path == *path)
                    .any(|t| {
                        let e = t.e.read(cx);
                        t.opening
                            || t.conflict.is_some()
                            || t.draft.is_some()
                            || t.n.rev != *rev
                            || e.is_composing()
                            || e.value().as_ref() != t.n.text
                    })
            {
                return Err(format!("Сохраните заметку и обновите блок базы · {path}"));
            }
        }
        Ok((
            &slot.view,
            Some(RangeOwner {
                path: tab.n.path.clone(),
                revision: tab.n.rev.clone(),
                origin: origin.clone(),
                route,
                editor: tab.e.entity_id(),
            }),
        ))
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
