use super::*;
mod footer;
mod keyboard;
mod mcp;
mod review;
use review::{Mark, Selection};
mod navigation;
mod result_menu;
use crate::search_panel::SearchOpen;
use crate::sidebar::link_cursor::{Choice, Cursor};
pub(crate) use result_menu::BacklinkMatch;
use std::sync::Weak;
use vault::{
    SearchOrder,
    mentions::{Options, Report},
};

const PAGE: usize = 20;

// A view can fail to reload even after a successful disk commit.
pub(super) struct SavedMention {
    pub(super) revision: String,
    pub(super) warning: Option<String>,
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
    Review(usize, usize, Arc<()>),
    MarkReview(usize, Mark, Arc<()>),
    CancelReview(Arc<()>),
    SaveReview(usize, usize, Arc<()>),
    Card(usize, usize, Arc<()>, Option<String>),
}
pub(super) struct Panel {
    pub result: Option<vault::Result<Arc<Report>>>,
    linked_hits: usize,
    shared: bool,
    pub filter: Entity<InputState>,
    pub(crate) show_filter: bool,
    query: String,
    excluded: String,
    pub(crate) target: String,
    target_rev: String,
    write_epoch: u64,
    source: Weak<Vault>,
    generation: Arc<()>,
    pub stamp: Arc<()>,
    review: Option<Selection>,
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
    pub(super) footer_height: u16,
    restore_footer: Option<Box<vault::FooterPosition>>,
    // Keep at most one extra page per section, even for very large vaults.
    detail: [Option<(usize, vault::mentions::Source)>; 2],
    pending: Option<(usize, usize, Arc<()>)>,
    detail_error: Option<String>,
}
impl Panel {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Desk>, lang: vault::UiLanguage) -> Self {
        Self {
            result: None,
            linked_hits: 0,
            shared: false,
            filter: cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(lang.text("Фильтр по запросу", "Filter by query"))
            }),
            query: String::new(),
            excluded: String::new(),
            show_filter: false,
            target: String::new(),
            target_rev: String::new(),
            write_epoch: 0,
            source: Weak::new(),
            generation: Arc::new(()),
            stamp: Arc::new(()),
            review: None,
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
            footer_height: footer::DEFAULT,
            restore_footer: None,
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
    fn selection(&self, i: usize, format: vault::LinkFormat) -> Option<&Selection> {
        self.review.as_ref().filter(|r| {
            r.group == i
                && r.format == format
                && self.pending.is_none()
                && r.stamp.ptr_eq(&Arc::downgrade(&self.stamp))
        })
    }

    pub(crate) fn import_options(&mut self, next: &vault::WindowBacklinks) {
        if self.window_options() == *next {
            return;
        }
        let refresh = self.order != next.order || self.expanded != next.expanded;
        self.review = None;
        self.menu = false;
        if self.collapsed != next.collapsed {
            self.set_collapsed(next.collapsed);
        }
        self.restore_options(next.clone());
        if refresh {
            self.reset();
        } else {
            self.clear_cursor();
            self.pending = None;
            self.stamp = Arc::new(());
        }
    }

    fn set_collapsed(&mut self, collapsed: bool) {
        self.clear_cursor();
        self.review = None;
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
            self.apply_footer_position(r);
            self.linked_hits = r.linked.iter().map(|g| g.count).sum();
            self.pending = None;
            self.detail_error = None;
            for (i, groups) in [&r.linked, &r.plain].into_iter().enumerate() {
                if let Some((_, detail)) = self.detail[i].take()
                    && let Some(index) = groups.iter().position(|g| g.same_source(&detail))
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
        self.restore_footer = None;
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
    // Reuse live, unfiltered reports. Rendering a status bar must never
    // initiate vault I/O or walk all matching files on every frame.
    pub(crate) fn status_backlinks(&self, t: &Tab) -> Option<crate::status::Incoming> {
        if !self.workspace.backlinks || t.opening {
            return None;
        }
        let source = Arc::downgrade(&self.v);
        self.backlinks
            .iter()
            .chain(t.footer.iter())
            .chain(self.sidebar.companion_links.iter().map(|(_, p)| p))
            .chain(self.linked_backlinks.iter().map(|l| &l.panel))
            .chain(self.window_mentions.values().flat_map(|r| r.reports()))
            .find_map(|p| {
                if p.task.is_none()
                    || p.write_epoch != self.search_index.write_epoch()
                    || !p.source.ptr_eq(&source)
                    || p.target != t.n.path
                    || p.target_rev != t.n.rev
                    || !p.query.is_empty()
                    || p.excluded != self.workspace.search.excluded
                {
                    return None;
                }
                let report = p.result.as_ref()?.as_ref().ok()?;
                Some(crate::status::Incoming {
                    occurrences: p.linked_hits,
                    files: report.linked.len(),
                    skipped: report.skipped,
                })
            })
    }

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
            panel
                .filter
                .update(cx, |q, cx| q.set_value(query.clone(), w, cx));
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
        if self
            .sidebar
            .companion_links
            .as_ref()
            .is_some_and(|(current, _)| *current == plain)
        {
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
            if self
                .sidebar
                .companion_links
                .as_ref()
                .is_some_and(|(plain, _)| *plain == self.sidebar.plain)
            {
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
            if !t.show_footer {
                t.footer = None;
                t.saved_footer = None;
            } else if !self.workspace.backlinks {
                if t.footer.is_some() {
                    t.saved_footer = Some(t.snapshot_footer(cx));
                    t.footer = None;
                }
            } else if visible.contains(&t.e.entity_id()) {
                t.open_footer(w, cx, self.appearance.language);
            } else if let Some(p) = &mut t.footer
                && p.task.is_some()
            {
                let position = p.footer_position();
                p.reset();
                p.restore_footer = position.map(Box::new);
            }
        }
    }
    fn mention_tab(&self, owner: Option<EntityId>) -> Option<&Tab> {
        match owner {
            Some(id) => {
                if let Some((plain, _)) = self.companion_report(id) {
                    let kind = if plain {
                        RightTab::Mentions
                    } else {
                        RightTab::Backlinks
                    };
                    return (self.companion_kind() == Some(kind))
                        .then(|| self.link_tab())
                        .flatten();
                }
                if let Some(rail) = self.rail_by_id(id) {
                    rail.report_by_id(id)?;
                    return rail.source(self, RightTab::Backlinks);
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
            && let Some(rail) = self
                .window_mentions
                .values_mut()
                .find(|r| r.report_by_id(id).is_some())
        {
            return Some(if rail.id() == id {
                &mut rail.panel
            } else {
                &mut rail.plain
            });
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
        let epoch = self.search_index.write_epoch();
        // Both sections are produced by one query. Only share immutable reports
        // while the same primary worker owns the exact target and options.
        let shared = owner.and_then(|id| {
            let (primary, secondary) = if let Some(rail) = self.rail_by_id(id) {
                if id != rail.plain.filter.entity_id() {
                    return None;
                }
                (
                    rail.report(RightTab::Backlinks)?,
                    rail.report(RightTab::Mentions)?,
                )
            } else {
                (self.backlinks.as_ref()?, self.companion_report(id)?.1)
            };
            let filter = secondary.filter.read(cx);
            let query = filter.value();
            (primary.task.is_some()
                && primary.write_epoch == epoch
                && primary.source.ptr_eq(&Arc::downgrade(&v))
                && primary.target == target
                && primary.target_rev == target_rev
                && primary.excluded == excluded
                && primary.order == secondary.order
                && primary.expanded == secondary.expanded
                && primary.query
                    == if secondary.show_filter {
                        query.as_ref()
                    } else {
                        ""
                    })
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
            // The first watcher binds a newly restored footer to its vault.
            let initial = if p.target.is_empty() && p.query == query {
                p.restore_footer.take()
            } else {
                None
            };
            p.reset();
            p.restore_footer = initial;
            p.target = target;
            p.target_rev = target_rev.clone();
            p.source = Arc::downgrade(&v);
            p.query = query;
            p.excluded = excluded.clone();
            cx.notify();
        }
        if p.write_epoch != epoch {
            // Preserve pages and folds when a different source changed.
            // install_report checks the exact source revision before reusing detail.
            p.write_epoch = epoch;
            p.generation = Arc::default();
            p.stamp = Arc::default();
            p.task = None;
            p.result = None;
            p.pending = None;
            p.review = None;
            p.clear_cursor();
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
        let mut excerpts = p.restore_footer.as_ref().map(|pos| pos.excerpts.clone());
        p.task = Some(cx.spawn(async move |this, cx| {
            let mut watch: Option<vault::QueryWatch> = None;
            loop {
                let (vault, path, opts, token) = (
                    v.clone(),
                    target.clone(),
                    options.clone(),
                    generation.clone(),
                );
                let restore = excerpts.clone();
                let revision = target_rev.clone();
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
                        let result = vault.mentions(&path, &opts, cancel);
                        let detail = match (&result, restore) {
                            (Ok(report), Some(pages)) => Some(vault.restore_mention_pages(
                                (&path, &revision),
                                &opts,
                                report,
                                &pages,
                                cancel,
                            )),
                            _ => None,
                        };
                        (next, Some((result, detail)))
                    })
                    .await;
                if next.is_none() {
                    return;
                }
                watch = next;
                if let Some((result, detail)) = result
                    && this
                        .update(cx, |s, cx| {
                            if !s
                                .mention_tab(owner)
                                .is_some_and(|t| t.n.path == target && t.n.rev == target_rev)
                            {
                                return false;
                            }
                            let valid =
                                Arc::ptr_eq(&v, &s.v) && s.search_index.write_epoch() == epoch;
                            let Some(p) = s.mentions_mut(owner) else {
                                return false;
                            };
                            if !generation.ptr_eq(&Arc::downgrade(&p.generation)) || !valid {
                                return false;
                            }
                            if let Some(detail) = detail {
                                excerpts = None;
                                if p.restore_footer.is_some() {
                                    p.detail = detail;
                                }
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
        batch: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<SavedMention> {
        let p = match owner {
            Some(id) if self.companion_report(id).is_some() => self
                .companion_report(id)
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
        if batch {
            let review = p
                .selection(i, self.workspace.links)
                .ok_or("Обновите просмотр упоминаний")?;
            if review.seed != j
                || review.selected.is_empty()
                || p.folded[1]
                || (p.collapsed ^ p.exceptions[1].contains(&source.path))
                || !(p.page[1]..p.page[1] + PAGE).contains(&i)
            {
                return Err("Обновите просмотр упоминаний".into());
            }
            let indices = source.repeated(j).ok_or("Обновите упоминания")?;
            if !indices.into_iter().eq(review.members.iter().copied()) {
                return Err("Обновите просмотр упоминаний".into());
            }
            let mut hits = Vec::with_capacity(review.selected.len());
            let mut checked = [false; 2];
            for &k in &review.selected {
                let hit = &source.hits[k];
                let known = &mut checked[hit.in_table() as usize];
                if !*known {
                    let current = self.v.mention_markup(hit, review.format)?;
                    if review.replacement(k) != Some(current.as_str()) {
                        return Err("Формат ссылки изменился · повторите просмотр".into());
                    }
                    *known = true;
                }
                hits.push(hit.clone());
            }
            let (path, target) = (source.path.clone(), p.target.clone());
            return self.apply_mentions(&path, &target, &hits, w, cx);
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
        self.apply_mentions(source, target, std::slice::from_ref(hit), w, cx)
    }

    pub(super) fn apply_mentions(
        &mut self,
        source: &str,
        target: &str,
        hits: &[vault::mentions::Mention],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<SavedMention> {
        let first = hits.first().ok_or("Нет упоминаний")?;
        let last = hits.last().ok_or("Нет упоминаний")?;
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
                        || t.conflict.is_some())
            })
        {
            return Err("Сохраните изменения и обновите упоминания".into());
        }
        if self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .any(|t| {
                (t.n.path == source || t.n.path == target) && self.v.changed(&t.n.path, &t.n.rev)
            })
        {
            return Err("Конфликт версий на диске. Обновите заметку и упоминания".into());
        }
        let save = || self.v.link_mentions_with(hits, self.workspace.links);
        let next = if let Some(t) = self.tabs.iter().find(|t| t.n.path == source) {
            self.in_note_window(t, w, cx, |window, cx| {
                let next = save()?;
                t.e.update(cx, |e, cx| {
                    let range = Some(first.source_span().start..last.source_span().end);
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
            if let Err(message) = t.install_external(&self.v, next, w, cx) {
                t.conflict = Some(message);
                warning = Some("Ссылка сохранена · обновите связанный вид".to_owned());
            } else if let Some(tags) = &mut self.tags {
                tags.update_note(&t.n);
            }
        }
        self.after_notes_changed([source.to_owned()].into(), cx);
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
        p.review = None;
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
                            && (group.offset..group.offset + group.hits.len()).contains(&hit)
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
            && let Some(primary) = rail
                .report(RightTab::Backlinks)
                .map(|p| p.filter.entity_id())
        {
            if let Some(p) = self.mentions_mut(Some(primary)) {
                p.reset();
            }
            self.watch_panel(Some(primary), cx);
        }
        if matches!(op, Refresh)
            && owner
                .and_then(|id| self.companion_report(id))
                .is_some_and(|(_, p)| p.shared)
            && let Some(primary) = &mut self.backlinks
        {
            primary.reset();
            self.watch_panel(None, cx);
        }
        let format = self.workspace.links;
        let vault = self.v.clone();
        let Some(p) = self.mentions_mut(owner) else {
            return;
        };
        if matches!(op, ToggleSource(..) | Section(_) | Page(..) | Filter) {
            p.clear_cursor();
            p.review = None;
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
            Card(i, absolute, stamp, expected) => {
                let Some((source, hit)) = p
                    .result
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .and_then(|r| r.plain.get(i))
                    .and_then(|g| {
                        let group = p.source(1, i, g);
                        let hit = group.hits.get(absolute.checked_sub(group.offset)?)?;
                        Some((group.path.clone(), hit.clone()))
                    })
                else {
                    return;
                };
                let (target, rev) = (p.target.clone(), p.target_rev.clone());
                if !self.backlink_current(owner, &stamp, cx)
                    || self.jump_busy(cx)
                    || self.mcp_dialog_open()
                    || !self.workspace.canvas
                {
                    self.status = "Обновите упоминания на холсте".into();
                    cx.notify();
                    return;
                }
                self.draft_canvas_mention(owner, stamp, source, target, rev, hit, expected, w, cx);
            }
            Review(i, j, stamp) => {
                if !Arc::ptr_eq(&stamp, &p.stamp)
                    || p.pending.is_some()
                    || p.folded[1]
                    || !(p.page[1]..p.page[1] + PAGE).contains(&i)
                {
                    return;
                }
                let Some(base) = p
                    .result
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .and_then(|r| r.plain.get(i))
                else {
                    return;
                };
                let g = p.source(1, i, base);
                if p.collapsed ^ p.exceptions[1].contains(&g.path) {
                    return;
                }
                let mut review = match Selection::new(i, j, g, &vault, format) {
                    Ok(review) => review,
                    Err(message) => {
                        self.status = message;
                        return;
                    }
                };
                let absolute = g.offset + j;
                if p.show_filter {
                    p.choose(1, (i, Some(absolute)));
                }
                p.stamp = Arc::new(());
                review.stamp = Arc::downgrade(&p.stamp);
                p.review = Some(review);
            }
            MarkReview(i, mark, stamp) => {
                if !Arc::ptr_eq(&stamp, &p.stamp) || p.selection(i, format).is_none() {
                    return;
                }
                if let Some(review) = p.review.as_mut()
                    && review.mark(mark)
                {
                    p.stamp = Arc::new(());
                    review.stamp = Arc::downgrade(&p.stamp);
                }
            }
            CancelReview(stamp) => {
                if Arc::ptr_eq(&stamp, &p.stamp) && p.pending.is_none() {
                    p.review = None;
                    p.stamp = Arc::new(());
                }
            }
            SaveReview(i, j, stamp) => {
                if Arc::ptr_eq(&stamp, &p.stamp) {
                    let _ = self.commit_mention(owner, i, j, true, w, cx);
                }
            }
            Link(i, j, stamp) => {
                if !Arc::ptr_eq(&stamp, &p.stamp) {
                    self.status = "Список изменился · выберите упоминание ещё раз".into();
                    return;
                }
                let _ = self.commit_mention(owner, i, j, false, w, cx);
            }
        }
        cx.notify()
    }
    fn commit_mention(
        &mut self,
        owner: Option<EntityId>,
        i: usize,
        j: usize,
        batch: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<SavedMention> {
        let result = self.convert_mention(owner, i, j, batch, w, cx);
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
        if result.is_ok()
            && (owner.is_none() || owner.and_then(|id| self.companion_report(id)).is_some())
        {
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
                Some(id) => self
                    .rail_by_id(id)
                    .map(|r| (id == r.plain.filter.entity_id()) as usize)
                    .or_else(|| self.companion_report(id).map(|(plain, _)| plain as usize)),
            };
            view = view
                .capture_key_down(cx.listener(move |d, e: &KeyDownEvent, w, cx| {
                    d.mention_key(owner, host, only, e, w, cx)
                }))
                .child(Input::new(&p.filter))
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
            view = view.child(format!(
                "{} · {}",
                lang.text("Пропущено файлов", "Skipped files"),
                report.skipped
            ))
        }
        for (section, (name, groups)) in [
            (lang.text("Ссылки", "Linked mentions"), &report.linked),
            (lang.text("Без ссылки", "Unlinked mentions"), &report.plain),
        ]
        .into_iter()
        .enumerate()
        {
            let count = groups.iter().map(|g| g.count).sum::<usize>();
            if owner
                .and_then(|id| self.rail_by_id(id))
                .is_some_and(|r| (owner == Some(r.plain.filter.entity_id())) != (section == 1))
                || owner
                    .and_then(|id| self.companion_report(id))
                    .is_some_and(|(plain, _)| plain != (section == 1))
                || owner.is_none() && (section == 1) != self.sidebar.plain
            {
                continue;
            }
            let folded = p.folded[section];
            let stamp = p.stamp.clone();
            let label = format!(
                "{name} · {count} · {} {}",
                lang.text("файлов", "files"),
                groups.len()
            );
            view = view.child(
                crate::tree_style::Style::new(self)
                    .heading(div().id(95020 + section), label, folded)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        if s.workspace.backlinks
                            && s.move_progress.is_none()
                            && s.mentions_mut(owner).is_some_and(|panel| {
                                Arc::ptr_eq(&panel.stamp, &stamp) && panel.folded[section] == folded
                            })
                        {
                            s.mention_op(owner, Section(section), w, cx);
                        }
                    })),
            );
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
                view = view.child(
                    p.mark(
                        self,
                        section,
                        (i, None),
                        div()
                            .flex()
                            .items_center()
                            .min_w_0()
                            .child(button(
                                id + 67,
                                if closed { "▸" } else { "▾" }.into(),
                                ToggleSource(section, g.path.clone()),
                            ))
                            .child(div().min_w_0().flex_1().child({
                                let path = &g.path;
                                let hover = self.chrome_hover();
                                let title = div()
                                    .id(id)
                                    .role(Role::Button)
                                    .aria_label(format!("{} · {}", path, g.count))
                                    .truncate()
                                    .py_1()
                                    .px_2()
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(hover))
                                    .child(format!("{} · {}", path, g.count));
                                self.mention_menu(
                                    title, owner, host, p, section, i, &g.path, None, cx,
                                )
                            })),
                    ),
                );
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
                        controls =
                            controls.child(lang.text("Загрузка упоминаний…", "Loading mentions…"));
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
                            controls = controls.child(format!(
                                "{}–{} {} {}",
                                g.offset + 1,
                                end,
                                lang.text("из", "of"),
                                g.count
                            ));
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
                let review = p
                    .selection(i, self.workspace.links)
                    .filter(|_| section == 1);
                if let Some(r) = review {
                    view = view.child(div().text_xs().child(format!(
                        "{} · {} / {}",
                        lang.text("Выбрано", "Selected"),
                        r.selected.len(),
                        r.members.len()
                    )));
                    if p.show_filter {
                        view = view.child(div().text_xs().whitespace_normal().child(
                            crate::hotkeys::display_chord(lang.text(
                                "Enter · Отметить повтор   Shift+Enter · Все повторы страницы   Esc · Отмена",
                                "Enter · Toggle match   Shift+Enter · Toggle all on page   Esc · Cancel",
                            )),
                        ));
                    }
                    let mut controls = div().flex().flex_wrap();
                    for (n, (label, mark)) in [
                        (lang.text("Все", "All"), Mark::All(true)),
                        (lang.text("Снять все", "Clear"), Mark::All(false)),
                        (lang.text("Инвертировать", "Invert"), Mark::Invert),
                        (lang.text("В таблицах", "Tables only"), Mark::Tables(true)),
                        (
                            lang.text("Вне таблиц", "Outside tables"),
                            Mark::Tables(false),
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        controls = controls.child(button(
                            3000000 + id * 100 + 70 + n,
                            label.into(),
                            MarkReview(i, mark, p.stamp.clone()),
                        ));
                    }
                    view = view.child(controls);
                }
                for (j, h) in g.hits.iter().enumerate() {
                    let hover = self.chrome_hover();
                    let range = h.before.len()..h.before.len() + h.text.len();
                    let label = StyledText::new(format!(
                        "{}{}{}{}",
                        h.before,
                        h.text,
                        if h.clipped() { "…" } else { "" },
                        h.after
                    ))
                    .with_highlights([(
                        range,
                        HighlightStyle {
                            background_color: Some(self.selected().into()),
                            color: Some(self.accent().into()),
                            ..Default::default()
                        },
                    )]);
                    let row = div()
                        .id(("mention", id + j))
                        .role(Role::Button)
                        .aria_label(format!(
                            "{} · {} {} · {}",
                            g.path,
                            lang.text("строка", "line"),
                            h.row + 1,
                            h.text
                        ))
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
                                Some((number, row)) => format!(
                                    "{} {number} · {} {row}",
                                    lang.text("Карточка", "Card"),
                                    lang.text("строка", "line")
                                ),
                                None => format!("{} {}", lang.text("Строка", "Line"), h.row + 1),
                            };
                            d.child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .text_xs()
                                    .text_color(self.accent())
                                    .child(position)
                                    .when(g.count > 1, |line| {
                                        line.child(format!("{} / {}", g.offset + j + 1, g.count))
                                    }),
                            )
                        })
                        .child(label)
                        .when(h.context_clipped, |row| {
                            row.child(
                                div()
                                    .text_xs()
                                    .text_color(self.accent())
                                    .child(lang.text("Часть контекста скрыта", "Partial context")),
                            )
                        })
                        .when(h.individual_only(), |row| {
                            row.child(div().text_color(self.accent()).child(lang.text(
                                "Пересекается с другим упоминанием · только по одному",
                                "Overlaps another mention · link individually",
                            )))
                        });
                    let absolute = g.offset + j;
                    let menu = self.mention_menu(
                        row,
                        owner,
                        host,
                        p,
                        section,
                        i,
                        &g.path,
                        Some((absolute, h.navigation())),
                        cx,
                    );
                    view =
                        view.child(p.mark(self, section, (i, Some(absolute)), div().child(menu)));
                    if section == 1
                        && self.workspace.canvas
                        && h.can_draft_card()
                        && self
                            .mention_tab(owner)
                            .is_some_and(|t| t.n.path == p.target)
                    {
                        view = view.child(div().text_color(self.accent()).child(button(
                            id + j + 1,
                            lang.text("Связать в карточке…", "Link in card…").into(),
                            Card(i, g.offset + j, p.stamp.clone(), None),
                        )));
                    }
                    if h.can_link()
                        && self
                            .mention_tab(owner)
                            .is_some_and(|t| t.n.path == p.target)
                    {
                        if let Some(r) = review {
                            if let Some(markup) = r.replacement(j) {
                                let included = r.selected.contains(&j);
                                let check = if included { "☑" } else { "☐" };
                                let table = if h.in_table() {
                                    lang.text(" · таблица", " · table")
                                } else {
                                    ""
                                };
                                view = view.child(button(
                                    id + j + 1,
                                    format!(
                                        "{check} {} {}{table}",
                                        lang.text("Строка", "Line"),
                                        h.row + 1
                                    ),
                                    MarkReview(i, Mark::One(j, !included), p.stamp.clone()),
                                ));
                                if included {
                                    view = view.child(
                                        div()
                                            .text_xs()
                                            .text_color(self.accent())
                                            .child(format!("→ {markup}")),
                                    );
                                }
                            }
                            continue;
                        }
                        let single = button(
                            id + j + 1,
                            lang.text("Связать", "Link").into(),
                            Link(i, j, p.stamp.clone()),
                        );
                        view = view.child(
                            div()
                                .text_color(self.accent())
                                .child(self.mention_link_button(id + j, h, single)),
                        );
                        if section == 1
                            && p.pending.is_none()
                            && let Some(indices) = g.repeated(j)
                            && indices[0] == j
                        {
                            view = view.child(button(
                                3000000 + id * 100 + j,
                                format!(
                                    "{} · {}{}",
                                    lang.text("Повторы на странице…", "Review repeats on page…"),
                                    indices.len(),
                                    if p.show_filter {
                                        crate::hotkeys::display_chord(" · Alt+Enter")
                                    } else {
                                        String::new()
                                    }
                                ),
                                Review(i, j, p.stamp.clone()),
                            ));
                        }
                    }
                }
                if let Some(r) = review {
                    view = view.child(button(
                        id + 68,
                        lang.text("Отмена", "Cancel").into(),
                        CancelReview(p.stamp.clone()),
                    ));
                    if !r.selected.is_empty() {
                        view = view.child(button(
                            id + 69,
                            format!(
                                "{} · {}{}",
                                lang.text("Связать и сохранить", "Link and save"),
                                r.selected.len(),
                                if p.show_filter && p.selected_repeat(r).is_some() {
                                    format!(
                                        " · {}",
                                        crate::hotkeys::display_chord(
                                            crate::hotkeys::SAVE_MENTIONS
                                        )
                                    )
                                } else {
                                    String::new()
                                }
                            ),
                            SaveReview(i, r.seed, p.stamp.clone()),
                        ));
                    }
                }
                if !g.navigable() && self.v.is_board(&g.path) {
                    view = view.child(div().text_xs().child(lang.text(
                        "Доступно только количество. Переход к карточкам недоступен.",
                        "Only the count is available. Navigation to cards is unavailable.",
                    )))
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
                .h(px(f32::from(panel.footer_height)))
                .flex_none()
                .flex()
                .flex_col()
                .border_t_1()
                .border_color(self.selected())
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("document-backlinks-content")
                        .flex_1()
                        .min_h_0()
                        .pt_2()
                        .px_2()
                        .overflow_y_scroll()
                        .track_scroll(&panel.scroll)
                        .child(
                            div().text_sm().text_color(self.accent()).mb_1().child(
                                self.appearance
                                    .language
                                    .text("Обратные ссылки", "Backlinks"),
                            ),
                        )
                        .child(self.mentions_view(Some(owner), panel, cx)),
                )
                .child(self.footer_handle(owner, panel, cx))
                .into_any_element(),
        )
    }
}
