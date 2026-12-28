use super::*;
mod mcp;
mod keyboard;
mod navigation;
use crate::search_panel::SearchOpen;
use crate::sidebar::link_cursor::{Cursor,Choice};
use std::sync::Weak;
use vault::{
    SearchOrder,
    mentions::{Options, Report},
};

const PAGE: usize = 20;

// A view can fail to reload even after a successful disk commit.
pub(super) struct SavedMention {
    revision: String,
    warning: Option<String>,
}
#[derive(Clone)]
pub(super) enum Op {
    Refresh,
    Sort,
    Order(SearchOrder),
    Context,
    Collapse,
    Filter,
    Section(usize),
    ToggleSource(usize, String),
    Page(usize, usize),
    Hits(usize, usize, usize, Arc<()>),
    Link(usize, usize, Arc<()>),
}
pub(super) struct Panel {
    pub result: Option<vault::Result<Arc<Report>>>,
    shared: bool,
    pub filter: Entity<InputState>,
    pub(crate) show_filter: bool,
    query: String,
    excluded: String,
    pub(crate) target: String,
    target_rev: String,
    source: Weak<Vault>,
    generation: Arc<()>,
    pub stamp: Arc<()>,
    task: Option<Task<()>>,
    order: SearchOrder,
    menu: bool,
    expanded: bool,
    collapsed: bool,
    folded: [bool; 2],
    exceptions: [std::collections::BTreeSet<String>; 2],
    page: [usize; 2],
    cursor: Cursor,
    selected_section: usize,
    requested_hit: Option<usize>,
    pub(crate) scroll: ScrollHandle,
    // Keep at most one extra page per section, even for very large vaults.
    detail: [Option<(usize, vault::mentions::Source)>; 2],
    pending: Option<(usize, usize, Arc<()>)>,
    detail_error: Option<String>,
}
impl Panel {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Desk>, lang: vault::UiLanguage) -> Self {
        Self {
            result: None,
            shared: false,
            filter: cx.new(|cx| InputState::new(w, cx).placeholder(lang.text("Фильтр по запросу", "Filter by query"))),
            query: String::new(),
            excluded: String::new(),
            show_filter: false,
            target: String::new(),
            target_rev: String::new(),
            source: Weak::new(),
            generation: Arc::new(()),
            stamp: Arc::new(()),
            task: None,
            order: SearchOrder::Name,
            menu: false,
            expanded: false,
            collapsed: false,
            folded: [false; 2],
            exceptions: Default::default(),
            page: [0; 2],
            cursor: Default::default(),
            selected_section: 0,
            requested_hit: None,
            scroll: Default::default(),
            detail: [None, None],
            pending: None,
            detail_error: None,
        }
    }
    pub(crate) fn window_options(&self) -> vault::WindowBacklinks {
        vault::WindowBacklinks {
            order: self.order,
            expanded: self.expanded,
            collapsed: self.collapsed,
            folded: self.folded,
        }
    }
    pub(crate) fn restore_options(&mut self, options: vault::WindowBacklinks) {
        self.order = options.order;
        self.expanded = options.expanded;
        self.collapsed = options.collapsed;
        self.folded = options.folded;
    }
    fn set_collapsed(&mut self, collapsed: bool) {
        self.clear_cursor();
        self.collapsed = collapsed;
        self.exceptions = Default::default();
    }
    fn clear_details(&mut self) {
        self.clear_cursor();
        self.detail = [None, None];
        self.pending = None;
        self.detail_error = None;
    }

    fn source<'a>(
        &'a self,
        section: usize,
        index: usize,
        base: &'a vault::mentions::Source,
    ) -> &'a vault::mentions::Source {
        self.detail[section]
            .as_ref()
            .filter(|(i, _)| *i == index)
            .map_or(base, |(_, g)| g)
    }

    fn options(&self) -> Options {
        Options {
            order: self.order,
            filter: self.query.clone(),
            expanded: self.expanded,
            excluded: self.excluded.clone(),
        }
    }

    fn install_report(&mut self, result: vault::Result<Arc<Report>>) {
        self.clear_cursor();
        if let Ok(r) = &result {
            self.pending = None;
            self.detail_error = None;
            for (i, groups) in [&r.linked, &r.plain].into_iter().enumerate() {
                if let Some((_, detail)) = self.detail[i].take()
                    && let Some(index) =
                        groups.iter().position(|g| g.same_source(&detail))
                {
                    self.page[i] = index / PAGE * PAGE;
                    self.detail[i] = Some((index, detail));
                }
                if self.page[i] >= groups.len() {
                    self.page[i] = 0;
                }
            }
        } else {
            self.clear_details();
        }
        self.stamp = Arc::new(());
        self.result = Some(result);
    }

    pub(super) fn running(&self) -> bool {
        self.task.is_some()
    }
    pub(super) fn reset(&mut self) {
        self.clear_details();
        self.exceptions = Default::default();
        self.stamp = Arc::new(());
        self.task = None;
        self.shared = false;
        self.generation = Arc::new(());
        self.result = None;
        self.page = [0; 2];
    }
}
impl Desk {
    fn new_side_report(&self, plain: bool, w: &mut Window, cx: &mut Context<Self>) -> Panel {
        let saved = &self.sidebar.saved;
        let mut panel = Panel::new(w, cx, self.appearance.language);
        let (query, show, options) = match saved.mention_options.as_ref().filter(|_| plain) {
            Some(options) => (&saved.mention_filter, saved.show_mention_filter, options),
            None => (&saved.backlinks, saved.show_filter, &saved.backlink_options),
        };
        panel.show_filter = show;
        panel.restore_options(options.clone());
        if !query.is_empty() {
            panel.filter.update(cx, |q, cx| q.set_value(query.clone(), w, cx));
        }
        panel
    }

    pub(super) fn sync_companion_links(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let plain = match self.companion_kind() {
            Some(RightTab::Backlinks) => false,
            Some(RightTab::Mentions) => true,
            _ => {
                self.park_companion_links(cx);
                return;
            }
        };
        if self.sidebar.companion_links.as_ref().is_some_and(|(current, _)| *current == plain) {
            return;
        }
        self.park_companion_links(cx);
        self.sidebar.companion_links = Some((plain, self.new_side_report(plain, w, cx)));
    }

    // Only the filter entity of this specific mounted panel may address it.
    fn companion_report(&self, id: EntityId) -> Option<(bool, &Panel)> {
        let (plain, panel) = self.sidebar.companion_links.as_ref()?;
        (panel.filter.entity_id() == id).then_some((*plain, panel))
    }

    pub(super) fn toggle_backlinks(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.leave_graph();
        self.close_primary_history();
        self.drafts = None;
        self.trash = None;
        if self.right && self.backlinks.is_some() {
            self.park_backlinks(cx);
            self.focus_document(w, cx);
            return;
        }
        self.right = true;
        if self.backlinks.is_none() {
            if self.sidebar.companion_links.as_ref().is_some_and(|(plain, _)| *plain == self.sidebar.plain) {
                self.park_companion_links(cx);
            }
            self.backlinks = Some(self.new_side_report(self.sidebar.plain, w, cx));
        }
    }
    pub(super) fn sync_document_links(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let visible: Vec<_> = self
            .live_views()
            .filter_map(|v| {
                self.tabs
                    .iter()
                    .find(|t| t.show_footer && t.n.path == v.path)
                    .map(|t| t.e.entity_id())
            })
            .collect();
        for t in &mut self.tabs {
            if !self.workspace.backlinks || !t.show_footer {
                t.footer = None;
            } else if visible.contains(&t.e.entity_id()) {
                t.footer.get_or_insert_with(|| Panel::new(w, cx, self.appearance.language));
            } else if let Some(p) = &mut t.footer
                && p.task.is_some()
            {
                p.reset()
            }
        }
    }
    fn mention_tab(&self, owner: Option<EntityId>) -> Option<&Tab> {
        match owner {
            Some(id) => {
                if let Some((plain, _)) = self.companion_report(id) {
                    let kind = if plain { RightTab::Mentions } else { RightTab::Backlinks };
                    return (self.companion_kind() == Some(kind)).then(|| self.link_tab()).flatten();
                }
                if let Some(rail) = self.rail_by_id(id) {
                    rail.report_by_id(id)?;
                    return rail.source(self);
                }
                let note = self
                    .linked_backlinks
                    .iter()
                    .find(|l| l.id() == id)
                    .map_or(id, |l| l.note);
                self.link_source(note)
            }
            None => self.link_tab(),
        }
    }
    fn mentions_mut(&mut self, owner: Option<EntityId>) -> Option<&mut Panel> {
        if let Some(id) = owner
            && let Some((_, panel)) = self.sidebar.companion_links.as_mut()
            && panel.filter.entity_id() == id
        {
            return Some(panel);
        }
        if let Some(id) = owner
            && let Some(rail) = self.window_mentions.values_mut().find(|r| r.report_by_id(id).is_some())
        {
            return Some(if rail.id() == id { &mut rail.panel } else { &mut rail.plain });
        }
        if let Some(id) = owner
            && let Some(l) = self.linked_backlinks.iter_mut().find(|l| l.id() == id)
        {
            return Some(&mut l.panel);
        }
        match owner {
            Some(id) => self
                .tabs
                .iter_mut()
                .find(|t| t.e.entity_id() == id)?
                .footer
                .as_mut(),
            None => self.backlinks.as_mut(),
        }
    }
    pub(super) fn watch_backlinks(&mut self, cx: &mut Context<Self>) {
        if self.backlinks.is_some() {
            self.watch_panel(None, cx)
        }
        if let Some((_, panel)) = &self.sidebar.companion_links {
            self.watch_panel(Some(panel.filter.entity_id()), cx);
        }
        self.sync_linked();
        if self.workspace.backlinks {
            let rails: Vec<_> = self
                .window_mentions
                .values()
                .flat_map(|r| r.reports().map(|p| p.filter.entity_id()))
                .collect();
            for id in rails {
                self.watch_panel(Some(id), cx);
            }
            for id in self.visible_linked() {
                self.watch_panel(Some(id), cx)
            }
            let ids: Vec<_> = self
                .live_views()
                .filter_map(|v| self.document_owner(v.path))
                .collect();
            for id in ids {
                self.watch_panel(Some(id), cx)
            }
        }
    }
    pub(super) fn document_owner(&self, path: &str) -> Option<EntityId> {
        self.tabs
            .iter()
            .find(|t| t.n.path == path && t.footer.is_some())
            .map(|t| t.e.entity_id())
    }
    fn watch_panel(&mut self, owner: Option<EntityId>, cx: &mut Context<Self>) {
        let enabled = owner.is_some()
            || self.right
                && self.graph.is_none()
                && self.main_tags().is_none()
                && (self.history.is_none() || self.sidebar.secondary_history);
        let Some((target, target_rev)) = self
            .mention_tab(owner)
            .filter(|_| enabled)
            .map(|t| (t.n.path.clone(), t.n.rev.clone()))
        else {
            if let Some(p) = self.mentions_mut(owner)
                && (p.task.is_some() || p.shared)
            {
                p.reset()
            }
            return;
        };
        let v = self.v.clone();
        let excluded = self.workspace.search.excluded.clone();
        // Both sections are produced by one query. Only share immutable reports
        // while the same primary worker owns the exact target and options.
        let shared = owner.and_then(|id| {
            let (primary, secondary) = if let Some(rail) = self.rail_by_id(id) {
                if id != rail.plain.filter.entity_id() { return None; }
                (rail.report(RightTab::Backlinks)?, rail.report(RightTab::Mentions)?)
            } else {
                (self.backlinks.as_ref()?, self.companion_report(id)?.1)
            };
            let filter = secondary.filter.read(cx);
            let query = filter.value();
            (primary.task.is_some()
                && primary.source.ptr_eq(&Arc::downgrade(&v))
                && primary.target == target && primary.target_rev == target_rev
                && primary.excluded == excluded && primary.order == secondary.order
                && primary.expanded == secondary.expanded
                && primary.query == if secondary.show_filter { query.as_ref() } else { "" })
                .then(|| primary.result.clone())
        });
        let Some(p) = self.mentions_mut(owner) else {
            return;
        };
        let query = if p.show_filter {
            p.filter.read(cx).value().to_string()
        } else {
            String::new()
        };
        if p.target != target
            || p.target_rev != target_rev
            || !p.source.ptr_eq(&Arc::downgrade(&v))
            || p.query != query
            || p.excluded != excluded
        {
            p.reset();
            p.target = target;
            p.target_rev = target_rev.clone();
            p.source = Arc::downgrade(&v);
            p.query = query;
            p.excluded = excluded.clone();
            cx.notify();
        }
        if let Some(report) = shared {
            if !p.shared {
                p.reset();
                p.shared = true;
            }
            let unchanged = match (&p.result, &report) {
                (Some(Ok(a)), Some(Ok(b))) => Arc::ptr_eq(a, b),
                (Some(Err(a)), Some(Err(b))) => a == b,
                (None, None) => true,
                _ => false,
            };
            if !unchanged {
                if let Some(report) = report {
                    p.install_report(report);
                } else {
                    p.reset();
                    p.shared = true;
                }
                cx.notify();
            }
            return;
        }
        p.shared = false;
        if p.task.is_some() || p.filter.read(cx).is_composing() {
            return;
        }
        let generation = Arc::downgrade(&p.generation);
        let target = p.target.clone();

        let options = Arc::new(p.options());
        p.task = Some(cx.spawn(async move |this, cx| {
            let mut watch: Option<vault::QueryWatch> = None;
            loop {
                let (vault, path, opts, token) = (
                    v.clone(),
                    target.clone(),
                    options.clone(),
                    generation.clone(),
                );
                let (next, result) = cx
                    .background_executor()
                    .spawn(async move {
                        let cancel = || token.strong_count() == 0;
                        if let Some(old) = watch
                            && !old.changed(&vault, cancel)
                        {
                            return (Some(old), None);
                        }
                        let next = vault::QueryWatch::capture(&vault, cancel);
                        if next.is_none() {
                            return (None, None);
                        }
                        (next, Some(vault.mentions(&path, &opts, cancel)))
                    })
                    .await;
                if next.is_none() {
                    return;
                }
                watch = next;
                if let Some(result) = result
                    && this
                        .update(cx, |s, cx| {
                            if !s
                                .mention_tab(owner)
                                .is_some_and(|t| t.n.path == target && t.n.rev == target_rev)
                            {
                                return false;
                            }
                            let valid = Arc::ptr_eq(&v, &s.v);
                            let Some(p) = s.mentions_mut(owner) else {
                                return false;
                            };
                            if !generation.ptr_eq(&Arc::downgrade(&p.generation)) || !valid {
                                return false;
                            }
                            p.install_report(result.map(Arc::new));
                            cx.notify();
                            true
                        })
                        .ok()
                        != Some(true)
                {
                    return;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(4))
                    .await;
            }
        }));
    }
    fn convert_mention(
        &mut self,
        owner: Option<EntityId>,
        i: usize,
        j: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<SavedMention> {
        let p = match owner {
            Some(id) if self.companion_report(id).is_some() => self.companion_report(id)
                .filter(|(plain, _)| *plain && self.companion_kind() == Some(RightTab::Mentions))
                .map(|(_, p)| p),
            Some(id) => self
                .rail_by_id(id)
                .and_then(|r| r.report(RightTab::Mentions))
                .filter(|p| p.filter.entity_id() == id)
                .or_else(|| {
                    self.linked_backlinks
                        .iter()
                        .find(|l| l.id() == id)
                        .map(|l| &l.panel)
                })
                // A dismissed window panel must never fall back to another
                // report for the same note, whose result indices may differ.
                .or_else(|| {
                    self.tabs
                        .iter()
                        .find(|t| t.e.entity_id() == id)?
                        .footer
                        .as_ref()
                }),
            None => self.backlinks.as_ref(),
        }
        .ok_or("Обновите упоминания")?;
        let source = p
            .result
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|r| r.plain.get(i))
            .ok_or("Обновите упоминания")?;
        let source = p.source(1, i, source);
        let hit = source.hits.get(j).ok_or("Обновите упоминания")?;
        if !p.source.ptr_eq(&Arc::downgrade(&self.v))
            || p.filter.read(cx).is_composing()
            || p.show_filter && p.filter.read(cx).value().as_ref() != p.query
            || !p.show_filter && !p.query.is_empty()
            || !self
                .mention_tab(owner)
                .is_some_and(|t| t.n.path == p.target && t.n.rev == p.target_rev)
        {
            return Err("Обновите упоминания".into());
        }
        let (source, target, hit) = (source.path.clone(), p.target.clone(), hit.clone());
        self.apply_mention(&source, &target, &hit, w, cx)
    }
    pub(super) fn apply_mention(
        &mut self,
        source: &str,
        target: &str,
        hit: &vault::mentions::Mention,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<SavedMention> {
        if self.review.is_some()
            || self.move_progress.is_some()
            || self.rename.is_some()
            || self.deleting.is_some()
            || self.picker.is_some()
        {
            return Err("Завершите текущую операцию с заметкой".into());
        }
        if !self.finish_periodic(cx) {
            return Err(self.status.clone());
        }
        if self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .any(|t| {
                (t.n.path == source || t.n.path == target)
                    && (t.opening
                        || t.e.read(cx).is_composing()
                        || t.e.read(cx).value().as_ref() != t.n.text
                        || t.conflict.is_some()
                        || self.v.changed(&t.n.path, &t.n.rev))
            })
        {
            return Err("Сохраните изменения и обновите упоминания".into());
        }
        let save = || self.v.link_mention_with(hit, self.workspace.links);
        let next = if let Some(t) = self.tabs.iter().find(|t| t.n.path == source) {
            self.in_note_window(t, w, cx, |window, cx| {
                let next = save()?;
                t.e.update(cx, |e, cx| {
                    let range = hit.navigation().selection_in(&t.n.text);
                    reload::replace_edit(e, &t.n.text, &next.text, range, window, cx)
                });
                Ok(next)
            })?
        } else {
            save()?
        };
        let revision = next.rev.clone();
        let mut warning = None;
        if let Some(index) = self.tabs.iter().position(|t| t.n.path == next.path) {
            let t = &mut self.tabs[index];
            t.n = next;
            t.outline.clear_restore();
            self.after_saved_edit(index, cx);
            return Ok(SavedMention { revision, warning });
        } else if let Some(t) = self
            .linked_sources
            .values_mut()
            .find(|t| t.n.path == next.path)
        {
            if let Err(message) = t.install_external(next, w, cx) {
                t.conflict = Some(message);
                warning = Some("Ссылка сохранена · обновите связанный вид".to_owned());
            } else if let Some(tags) = &mut self.tags {
                tags.update_note(&t.n);
            }
        }
        self.after_notes_changed(cx);
        self.invalidate_live_source(source);
        self.poll_live_notes(false, cx);
        self.poll_window_readers(cx);
        Ok(SavedMention { revision, warning })
    }
    fn request_mentions(
        &mut self,
        owner: Option<EntityId>,
        section: usize,
        index: usize,
        offset: usize,
        stamp: Arc<()>,
        cx: &mut Context<Self>,
    ) {
        let v = self.v.clone();
        let Some(p) = self.mentions_mut(owner) else {
            return;
        };
        if !Arc::ptr_eq(&stamp, &p.stamp) || !p.source.ptr_eq(&Arc::downgrade(&v)) {
            return;
        }
        let Some(Ok(report)) = &p.result else { return };
        let groups = match section {
            0 => &report.linked,
            1 => &report.plain,
            _ => return,
        };
        let Some(request) = groups.get(index).and_then(|g| g.page(section == 1, offset)) else {
            return;
        };
        let target = p.target.clone();
        let revision = p.target_rev.clone();
        let options = p.options();
        let token = Arc::new(());
        let cancel = Arc::downgrade(&token);
        p.clear_cursor();
        p.pending = Some((section, index, token));
        p.detail_error = None;
        cx.spawn(async move |this, cx| {
            let weak = Arc::downgrade(&v);
            let stop = cancel.clone();
            let file = target.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    if v.changed(&file, &revision) {
                        return Err("Целевая заметка изменилась".into());
                    }
                    v.mention_page(&file, &options, request, || stop.strong_count() == 0)
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                if cancel.strong_count() == 0
                    || !weak.ptr_eq(&Arc::downgrade(&s.v))
                    || !s.mention_tab(owner).is_some_and(|t| t.n.path == target)
                {
                    return;
                }
                let Some(p) = s.mentions_mut(owner) else {
                    return;
                };
                if !Arc::ptr_eq(&p.stamp, &stamp) {
                    return;
                }
                p.pending = None;
                match result {
                    Ok(group) => {
                        if let Some(hit) = p.requested_hit.take()
                            && (group.offset..group.offset+group.hits.len()).contains(&hit)
                        {
                            p.choose(section, (index, Some(hit)));
                        }
                        p.detail[section] = Some((index, group));
                        p.stamp = Arc::new(());
                    }
                    Err(message) => p.detail_error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn mention_op(
        &mut self,
        owner: Option<EntityId>,
        op: Op,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use Op::*;
        if matches!(op, Refresh)
            && let Some(id) = owner
            && let Some(rail) = self.rail_by_id(id)
            && rail.report_by_id(id).is_some_and(|p| p.shared)
            && let Some(primary) = rail.report(RightTab::Backlinks).map(|p| p.filter.entity_id())
        {
            if let Some(p) = self.mentions_mut(Some(primary)) { p.reset(); }
            self.watch_panel(Some(primary), cx);
        }
        if matches!(op, Refresh) && owner.and_then(|id| self.companion_report(id))
            .is_some_and(|(_, p)| p.shared) && let Some(primary) = &mut self.backlinks {
            primary.reset();
            self.watch_panel(None, cx);
        }
        let Some(p) = self.mentions_mut(owner) else {
            return;
        };
        if matches!(op, ToggleSource(..) | Section(_) | Page(..) | Filter) {
            p.clear_cursor();
        }
        match op {
            Refresh => p.reset(),
            Sort => p.menu = !p.menu,
            Order(order) => {
                p.order = order;
                p.menu = false;
                p.reset()
            }
            Context => {
                p.expanded = !p.expanded;
                p.reset()
            }
            Collapse => p.set_collapsed(!p.collapsed),
            ToggleSource(section, path) => {
                if !p.exceptions[section].remove(&path) {
                    p.exceptions[section].insert(path);
                }
            }
            Filter => {
                p.show_filter = !p.show_filter;
                if p.show_filter {
                    p.filter.update(cx, |q, cx| q.focus(w, cx))
                } else if self.has_window(w.window_handle()) {
                    self.focus_window_note(w, cx);
                } else if let Some(t) = self.window_tab(w.window_handle()) {
                    t.e.update(cx, |e, cx| e.focus(w, cx));
                } else {
                    self.focus_document(w, cx)
                }
            }
            Section(i) => p.folded[i] = !p.folded[i],
            Page(i, start) => {
                p.pending = None;
                p.detail_error = None;
                p.page[i] = start;
                p.detail[i] = None;
                p.stamp = Arc::new(());
            }
            Hits(section, index, offset, stamp) => {
                self.request_mentions(owner, section, index, offset, stamp, cx)
            }
            Link(i, j, stamp) => {
                if !Arc::ptr_eq(&stamp, &p.stamp) {
                    self.status = "Список изменился · выберите упоминание ещё раз".into();
                    return;
                }
                let _ = self.commit_mention(owner, i, j, w, cx);
            }
        }
        cx.notify()
    }
    fn commit_mention(
        &mut self,
        owner: Option<EntityId>,
        i: usize,
        j: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<SavedMention> {
        let result = self.convert_mention(owner, i, j, w, cx);
        let message = match &result {
            Ok(saved) => saved.warning.clone(),
            Err(error) => Some(error.clone()),
        };
        if let Some(rail) = self
            .window_mentions
            .values_mut()
            .find(|r| owner.is_some_and(|id| r.report_by_id(id).is_some()))
        {
            if result.is_ok() {
                rail.panel.reset();
                rail.plain.reset();
            }
            rail.error = message.clone();
        }
        self.status = message.unwrap_or_else(|| "Упоминание связано".into());
        // A conversion moves a hit from plain to linked. Invalidate both views
        // before either can reuse the previous shared report.
        if result.is_ok() && (owner.is_none() || owner.and_then(|id| self.companion_report(id)).is_some()) {
            if let Some(p) = &mut self.backlinks {
                p.reset();
            }
            if let Some((_, p)) = &mut self.sidebar.companion_links {
                p.reset();
            }
        } else if let Some(p) = self.mentions_mut(owner) {
            p.reset()
        }
        cx.notify();
        result
    }
    pub(super) fn mention_link_button(
        &self,
        id: usize,
        hit: &vault::mentions::Mention,
        button: AnyElement,
    ) -> impl IntoElement {
        let vault = Arc::downgrade(&self.v);
        let format = self.workspace.links;
        let candidate = hit.clone();
        div()
            .id(("mention-link-preview", id))
            .tooltip(move |w, cx| {
                let markup = vault
                    .upgrade()
                    .ok_or_else(|| "Обновите упоминания".to_owned())
                    .and_then(|v| v.mention_markup(&candidate, format))
                    .unwrap_or_else(|message| message);
                gpui_component::tooltip::Tooltip::new(markup).build(w, cx)
            })
            .child(button)
    }
    pub(super) fn mentions_view(
        &self,
        owner: Option<EntityId>,
        p: &Panel,
        cx: &Context<Self>,
    ) -> Div {
        self.mentions_at(owner, p, None, cx)
    }
    pub(super) fn mentions_at(
        &self,
        owner: Option<EntityId>,
        p: &Panel,
        host: Option<AnyWindowHandle>,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        use Op::*;
        #[cfg(all(test, windows))]
        let marker = if self
            .linked_backlinks
            .last()
            .is_some_and(|l| Some(l.id()) == owner)
        {
            189602
        } else {
            189600
        };
        let button = |id, label, op| {
            self.linked_button(
                host,
                id,
                label,
                match owner {
                    Some(id) => Cmd::DocumentMention(id, op),
                    None => Cmd::Mention(op),
                },
                cx,
            )
        };
        let mut view = div()
            .flex()
            .flex_col()
            .gap_1()
            .text_xs()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .child(button(
                        95000,
                        if p.collapsed {
                            lang.text("Развернуть", "Expand")
                        } else {
                            lang.text("Свернуть", "Collapse")
                        }
                        .into(),
                        Collapse,
                    ))
                    .child(button(
                        95001,
                        if p.expanded {
                            lang.text("✓ Контекст", "✓ Context")
                        } else {
                            lang.text("Контекст", "Context")
                        }
                        .into(),
                        Context,
                    ))
                    .child(button(95002, lang.text("Фильтр", "Filter").into(), Filter))
                    .child(button(95003, "↻".into(), Refresh)),
            )
            .child(button(95004, format!("↕ {}", p.order.label()), Sort));
        if p.menu {
            for (i, order) in SearchOrder::ALL.into_iter().enumerate() {
                view = view.child(button(95010 + i, order.label().into(), Order(order)))
            }
        }
        if p.show_filter {
            let only = match owner {
                None => Some(self.sidebar.plain as usize),
                Some(id) => self.rail_by_id(id).map(|r| (id == r.plain.filter.entity_id()) as usize)
                    .or_else(|| self.companion_report(id).map(|(plain,_)| plain as usize)),
            };
            view = view.capture_key_down(cx.listener(move |d,e:&KeyDownEvent,w,cx| {
                d.mention_key(owner,host,only,e,w,cx)
            })).child(Input::new(&p.filter))
        }
        let report = match &p.result {
            None => return view.child(lang.text("Поиск упоминаний…", "Finding mentions…")),
            Some(Err(e)) => return view.child(e.clone()),
            Some(Ok(report)) => report,
        };
        if let Some(message) = &p.detail_error {
            view = view.child(div().text_color(self.accent()).child(message.clone()));
        }
        if report.skipped > 0 {
            view = view.child(format!("{} · {}", lang.text("Пропущено файлов", "Skipped files"), report.skipped))
        }
        for (section, (name, groups)) in [(lang.text("Ссылки", "Linked mentions"), &report.linked), (lang.text("Без ссылки", "Unlinked mentions"), &report.plain)]
            .into_iter()
            .enumerate()
        {
            let count = groups.iter().map(|g| g.count).sum::<usize>();
            if owner
                .and_then(|id| self.rail_by_id(id))
                .is_some_and(|r| (owner == Some(r.plain.filter.entity_id())) != (section == 1))
                || owner.and_then(|id| self.companion_report(id)).is_some_and(|(plain, _)| plain != (section == 1))
                || owner.is_none() && (section == 1) != self.sidebar.plain
            {
                continue;
            }
            let folded = p.folded[section];
            let stamp = p.stamp.clone();
            let label = format!("{name} · {count} · {} {}", lang.text("файлов", "files"), groups.len());
            view = view.child(crate::tree_style::Style::new(self)
                .heading(div().id(95020 + section), label, folded)
                .on_click(cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    if s.workspace.backlinks && s.move_progress.is_none()
                        && s.mentions_mut(owner).is_some_and(|panel|
                            Arc::ptr_eq(&panel.stamp, &stamp) && panel.folded[section] == folded)
                    {
                        s.mention_op(owner, Section(section), w, cx);
                    }
                })));
            if p.folded[section] {
                continue;
            }
            let start = p.page[section];
            let base = 96000 + section * 2000;
            if start > 0 {
                view = view.child(button(
                    95030 + section,
                    lang.text("← Назад", "← Previous").into(),
                    Page(section, start - PAGE),
                ))
            }
            for (i, g) in groups.iter().enumerate().skip(start).take(PAGE) {
                let g = p.source(section, i, g);
                let id = base + (i - start) * 70;
                let closed = p.collapsed ^ p.exceptions[section].contains(&g.path);
                if i > start {
                    view = view.child(div().h(px(1.)).bg(self.chrome_line()).my_1());
                }
                view = view.child(p.mark(self,section,(i,None),
                    div()
                        .flex()
                        .items_center()
                        .min_w_0()
                        .child(button(
                            id + 67,
                            if closed { "▸" } else { "▾" }.into(),
                            ToggleSource(section, g.path.clone()),
                        ))
                        .child(div().min_w_0().flex_1().child(
                            {
                                let path = g.path.clone();
                                let stamp = p.stamp.clone();
                                let hover = self.chrome_hover();
                                div()
                                    .id(id)
                                    .role(Role::Button)
                                    .aria_label(format!("{} · {}", path, g.count))
                                    .truncate()
                                    .py_1()
                                    .px_2()
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(hover))
                                    .child(format!("{} · {}", path, g.count))
                                    .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                                        cx.stop_propagation();
                                        s.route_backlink(owner, host, stamp.clone(), path.clone(), None,
                                            SearchOpen::from_modifiers(event.modifiers()), w, cx);
                                    }))
                            },
                        )),
                ));
                if closed {
                    continue;
                }
                let loading = p
                    .pending
                    .as_ref()
                    .is_some_and(|(s, k, _)| *s == section && *k == i);
                let end = g.offset + g.hits.len();
                if g.navigable() && (g.offset > 0 || end < g.count) {
                    let mut controls = div().flex().flex_wrap().items_center().gap_1();
                    if loading {
                        controls = controls.child(lang.text("Загрузка упоминаний…", "Loading mentions…"));
                    } else {
                        if g.offset > 0 {
                            controls = controls.child(button(
                                id + 65,
                                lang.text("← Назад", "← Previous").into(),
                                Hits(
                                    section,
                                    i,
                                    g.offset.saturating_sub(vault::mentions::PAGE_SIZE),
                                    p.stamp.clone(),
                                ),
                            ));
                        }
                        if !g.hits.is_empty() {
                            controls =
                                controls.child(format!("{}–{} {} {}", g.offset + 1, end, lang.text("из", "of"), g.count));
                        }
                        if end < g.count {
                            controls = controls.child(button(
                                id + 66,
                                if g.hits.is_empty() {
                                    lang.text("Показать", "Show")
                                } else {
                                    lang.text("Далее →", "Next →")
                                }
                                .into(),
                                Hits(section, i, end, p.stamp.clone()),
                            ));
                        }
                    }
                    view = view.child(controls);
                }
                for (j, h) in g.hits.iter().enumerate() {
                    let hover = self.chrome_hover();
                    let range = h.before.len()..h.before.len() + h.text.len();
                    let label = StyledText::new(format!("{}{}{}", h.before, h.text, h.after))
                        .with_highlights([(
                            range,
                            HighlightStyle {
                                background_color: Some(self.selected().into()),
                                color: Some(self.accent().into()),
                                ..Default::default()
                            },
                        )]);
                    let path = g.path.clone();
                    let hit = h.navigation();
                    let stamp = p.stamp.clone();
                    view = view.child(p.mark(self,section,(i,Some(g.offset+j)),div().child(
                        div()
                            .id(("mention", id + j)).role(Role::Button).aria_label(format!("{} · {} {} · {}", g.path, lang.text("строка", "line"), h.row+1, h.text))
                            .when(owner.is_some() && i == 0 && j == 0, |d| {
                                #[cfg(all(test, windows))]
                                let d = smoke::toolbar_point(d, marker + section);
                                d
                            })
                            .cursor_pointer()
                            .rounded_sm()
                            .px_2()
                            .py_1()
                            .hover(move |d| d.bg(hover))
                            .when(g.count > 1 || h.card_position().is_some(), |d| {
                                let position = match h.card_position() {
                                    Some((number,row)) => format!("{} {number} · {} {row}", lang.text("Карточка", "Card"), lang.text("строка", "line")),
                                    None => format!("{} {}", lang.text("Строка", "Line"), h.row+1),
                                };
                                d.child(div().flex().justify_between().text_xs()
                                    .text_color(self.accent()).child(position)
                                    .when(g.count > 1, |line|line.child(format!("{} / {}",g.offset+j+1,g.count))))
                            })
                            .child(label)
                            .on_click(cx.listener(move |s, event:&ClickEvent, w, cx| {
                                cx.stop_propagation();
                                s.route_backlink(owner, host, stamp.clone(), path.clone(), Some(hit.clone()),
                                    SearchOpen::from_modifiers(event.modifiers()), w, cx);
                            })),
                    )));
                    if h.can_link()
                        && self
                            .mention_tab(owner)
                            .is_some_and(|t| t.n.path == p.target)
                    {
                        let button =
                            button(id + j + 1, lang.text("Связать", "Link").into(), Link(i, j, p.stamp.clone()));
                        view = view.child(
                            div()
                                .text_color(self.accent())
                                .child(self.mention_link_button(id + j, h, button)),
                        )
                    }
                }
                if !g.navigable() && self.v.is_board(&g.path) {
                    view = view.child(
                        div()
                            .text_xs()
                            .child(lang.text("Доступно только количество. Переход к карточкам недоступен.", "Only the count is available. Navigation to cards is unavailable.")),
                    )
                }
            }
            if groups.len() > start + PAGE {
                view = view.child(button(
                    95040 + section,
                    lang.text("Далее →", "Next →").into(),
                    Page(section, start + PAGE),
                ))
            }
        }
        view
    }
}

pub(super) const FOOTER_HEIGHT: f32 = 276.;
impl Desk {
    pub(super) fn document_panel(&self, owner: EntityId, cx: &Context<Self>) -> Option<AnyElement> {
        let tab = self.mention_tab(Some(owner))?;
        let panel = tab.footer.as_ref()?;
        if !self.workspace.backlinks
            || !tab.show_footer
            || tab.n.path != panel.target
            || tab.n.rev != panel.target_rev
        {
            return None;
        }
        Some(
            div()
                .id("document-backlinks")
                .w_full()
                .h(px(FOOTER_HEIGHT))
                .flex_none()
                .border_t_1()
                .border_color(self.selected())
                .pt_2()
                .px_2()
                .overflow_y_scroll()
                .track_scroll(&panel.scroll)
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_sm()
                        .text_color(self.accent())
                        .mb_1()
                        .child(self.appearance.language.text("Обратные ссылки", "Backlinks")),
                )
                .child(self.mentions_view(Some(owner), panel, cx))
                .into_any_element(),
        )
    }
}
