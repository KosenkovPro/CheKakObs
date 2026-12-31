use super::*;
use crate::bases::{Host, WindowAction};
use crate::search_panel::SearchOpen;
use std::sync::Weak;
use vault::{QueryWatch, ReadingLine, Results, SearchOrder, SearchRequest};

mod agent;
mod result_menu;
pub(crate) use result_menu::MatchKey;
mod copy;
pub(crate) use agent::QueryAction;

const SIZE: usize = SearchRequest::BLOCK_SIZE;
#[derive(Default)]
pub(super) struct Blocks {
    slots: Vec<Slot>,
    invalid: std::collections::BTreeMap<usize, InvalidQuery>,
    origins: std::collections::BTreeMap<usize, (Arc<vault::ReadingOrigin>, u32)>,
    priority: Option<usize>,
    sort_menu: Option<usize>,
    copy: Option<copy::CopyMenu>,
    // Repeated fences share search results, but each viewport scrolls independently.
    scrolls: std::collections::BTreeMap<usize, ScrollHandle>,
    folded: std::collections::BTreeMap<usize, std::collections::BTreeSet<String>>,
    live: Option<(Weak<Vec<vault::bases::LiveQuery>>, u64)>,
    owner: String,
    excluded: String,
    rows: std::collections::BTreeMap<usize, Result<usize, String>>,
    generation: Arc<()>,
    source: Weak<Vault>,
    write_epoch: u64,
    worker: Option<Task<()>>,
}
#[derive(Clone, Copy)]
pub(crate) enum ResultControl {
    Explain,
    Bookmark,
    Copy(usize, Option<vault::SearchCopy>),
    CopyQuery,
    CopyUri(bool),
    Context,
    Sidebar,
    Excerpts(usize, bool),
}
struct InvalidQuery {
    contents: Arc<str>,
    version: Arc<()>,
}

impl InvalidQuery {
    fn range(&self) -> std::ops::Range<usize> {
        let term = self.contents.trim();
        term.floor_char_boundary(4096.min(term.len()))..term.len()
    }
}

struct Slot {
    explanation: Option<(String, String)>,
    extended: bool,
    turning: Option<(usize, Weak<()>)>,
    excerpt_error: Option<String>,
    order: SearchOrder,
    query: String,
    offset: usize,
    result: Option<Results>,
    version: Arc<()>,
    revision: u64,
}
impl Slot {
    // MCP tokens must distinguish revisions even if an Arc address is reused.
    fn next_revision() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    fn invalidate(&mut self) {
        self.version = Arc::new(());
        self.revision = Self::next_revision();
    }

    // The pane can move before the worker returns to its original host.
    fn loading_group(&self) -> Option<usize> {
        self.turning
            .as_ref()
            .and_then(|(index, job)| (job.strong_count() > 0).then_some(*index))
    }
}
impl Blocks {
    pub(super) fn new(
        lines: &[ReadingLine],
        owner: &str,
        previous: &Self,
        vault: &Arc<Vault>,
        excluded: &str,
    ) -> Self {
        let headers = lines
            .iter()
            .enumerate()
            .filter_map(|(i, line)| Some((i, line.code.as_ref()?.header.as_ref()?)));
        let mut blocks = Self::from_headers(headers, owner, previous, vault, excluded);
        blocks.origins = blocks
            .rows
            .keys()
            .filter_map(|&i| {
                let line = lines.get(i)?;
                Some((i, (line.origin.clone()?, line.source_row)))
            })
            .collect();
        blocks
    }
    fn from_headers<'a>(
        headers: impl Iterator<Item = (usize, &'a vault::CodeHeader)>,
        owner: &str,
        previous: &Self,
        vault: &Arc<Vault>,
        excluded: &str,
    ) -> Self {
        let mut blocks = Self {
            owner: owner.into(),
            source: Arc::downgrade(vault),
            excluded: excluded.into(),
            ..Self::default()
        };
        // Rebuild results, but keep the page of each unchanged query even
        // when an edit above the fence has shifted its row.
        let resume = owner == previous.owner
            && previous.source.ptr_eq(&Arc::downgrade(vault))
            && previous.excluded == excluded;
        for (row, header) in headers {
            let Some(query) = header.query() else {
                continue;
            };
            if query.is_err() && blocks.rows.len() < vault::bases::LiveQuery::MAX_BLOCKS {
                blocks.invalid.insert(
                    row,
                    InvalidQuery {
                        contents: header.contents.clone(),
                        version: Arc::new(()),
                    },
                );
            }
            let slot = query.and_then(|query| {
                if blocks.rows.len() >= vault::bases::LiveQuery::MAX_BLOCKS {
                    return Err(format!(
                        "На странице доступно до {} блоков поиска",
                        vault::bases::LiveQuery::MAX_BLOCKS
                    ));
                }
                if let Some(i) = blocks.slots.iter().position(|s| s.query == query) {
                    return Ok(i);
                }
                let prior = previous.slots.iter().find(|s| resume && s.query == query);
                blocks.slots.push(Slot {
                    explanation: prior.and_then(|s| s.explanation.clone()),
                    extended: prior.is_some_and(|s| s.extended),
                    turning: None,
                    excerpt_error: None,
                    order: prior.map_or(SearchOrder::Name, |s| s.order),
                    query: query.into(),
                    offset: prior.map_or(0, |s| s.offset),
                    result: None,
                    version: Arc::new(()),
                    revision: Slot::next_revision(),
                });
                Ok(blocks.slots.len() - 1)
            });
            if resume
                && let Ok(id) = &slot
                && let Some(Ok(old)) = previous.rows.get(&row)
                && previous.slots[*old].query == blocks.slots[*id].query
                && let Some(paths) = previous.folded.get(&row)
            {
                blocks.folded.insert(row, paths.clone());
            }
            blocks.rows.insert(row, slot);
        }
        blocks
    }
    pub(crate) fn sync_live(
        &mut self,
        owner: &str,
        queries: &Arc<Vec<vault::bases::LiveQuery>>,
        mask: u64,
        vault: &Arc<Vault>,
        excluded: &str,
    ) {
        let stamp = Arc::downgrade(queries);
        let same_source = self.live.is_some()
            && self.owner == owner
            && self.source.ptr_eq(&Arc::downgrade(vault))
            && self.excluded == excluded;
        if same_source
            && self
                .live
                .as_ref()
                .is_some_and(|(old, m)| old.ptr_eq(&stamp) && *m == mask)
        {
            return;
        }
        let headers = queries
            .iter()
            .enumerate()
            .filter(|(i, _)| mask & (1u64 << i) != 0)
            .map(|(_, q)| (q.first, &q.code));
        let mut next = Self::from_headers(headers, owner, self, vault, excluded);
        // Keep the worker and current page when unrelated Markdown shifts a fence.
        if same_source
            && self
                .slots
                .iter()
                .map(|s| &s.query)
                .eq(next.slots.iter().map(|s| &s.query))
        {
            self.scrolls.retain(|row, _| {
                next.rows.contains_key(row) && self.rows.get(row) == next.rows.get(row)
            });
            self.folded.retain(|row, _| {
                next.rows.contains_key(row) && self.rows.get(row) == next.rows.get(row)
            });
            self.sort_menu = self.sort_menu.filter(|row| {
                next.rows.contains_key(row) && self.rows.get(row) == next.rows.get(row)
            });
            if self
                .copy
                .as_ref()
                .is_some_and(|m| next.rows.get(&m.row) != self.rows.get(&m.row))
            {
                self.copy = None;
            }
            self.invalid = next.invalid;
            self.rows = next.rows;
        } else {
            if same_source {
                // Editing one fence changes the visible slot indices. Transfer only
                // the displayed data, never jobs or callbacks bound to old indices.
                for (id, slot) in next.slots.iter_mut().enumerate() {
                    if let Some((old_id, prior)) = self
                        .slots
                        .iter_mut()
                        .enumerate()
                        .find(|(_, prior)| prior.query == slot.query)
                    {
                        slot.result = prior.result.take();
                        if self.priority == Some(old_id) {
                            next.priority = Some(id);
                        }
                    }
                }
                for (&row, target) in &next.rows {
                    if let Ok(id) = target
                        && let Some(Ok(old)) = self.rows.get(&row)
                        && next.slots[*id].query == self.slots[*old].query
                        && let Some(scroll) = self.scrolls.remove(&row)
                    {
                        next.scrolls.insert(row, scroll);
                    }
                }
            }
            *self = next;
        }
        for row in self.rows.keys() {
            self.scrolls.entry(*row).or_default();
        }
        self.live = Some((stamp, mask));
    }
    pub(crate) fn owns_live(&self, owner: &str) -> bool {
        self.live.is_some() && self.owner == owner && !self.slots.is_empty()
    }
    pub(crate) fn clear_live(&mut self) {
        if self.live.is_some() {
            *self = Self::default();
        }
    }
    pub(crate) fn stop(&mut self) {
        self.worker = None;
        self.copy = None;
        for slot in &mut self.slots {
            slot.invalidate();
            slot.turning = None;
        }
        self.generation = Arc::new(());
    }
    fn collapsed(&self, row: usize, path: &str) -> bool {
        self.folded
            .get(&row)
            .is_some_and(|paths| paths.contains(path))
    }
    fn fold(&mut self, row: usize, path: Option<&str>, closed: bool) {
        let Some(Ok(id)) = self.rows.get(&row) else {
            return;
        };
        let Some(result) = &self.slots[*id].result else {
            return;
        };
        let paths = self.folded.entry(row).or_default();
        for group in &result.groups {
            if group.lines.is_empty() || path.is_some_and(|p| p != group.path) {
                continue;
            }
            if closed {
                paths.insert(group.path.clone());
            } else {
                paths.remove(&group.path);
            }
        }
        if path.is_none()
            && let Some(scroll) = self.scrolls.get(&row)
        {
            scroll.set_offset(point(px(0.), px(0.)));
        }
    }
    fn sort(&mut self, row: usize, order: Option<SearchOrder>) {
        let Some(&Ok(id)) = self.rows.get(&row) else {
            return;
        };
        self.copy = None;
        if let Some(order) = order {
            self.sort_menu = None;
            if self.slots[id].order != order {
                self.slots[id].order = order;
                self.page(id, 0);
            }
        } else {
            self.sort_menu = (self.sort_menu != Some(row)).then_some(row);
        }
    }
    pub(super) fn page(&mut self, id: usize, offset: usize) {
        self.sort_menu = None;
        if offset != self.slots[id].offset {
            self.folded
                .retain(|row, _| self.rows.get(row) != Some(&Ok(id)));
        }
        self.stop();
        for (row, scroll) in &self.scrolls {
            if self.rows.get(row) == Some(&Ok(id)) {
                scroll.set_offset(point(px(0.), px(0.)));
            }
        }
        self.priority = Some(id);
        self.slots[id].offset = offset;
        self.slots[id].result = None;
        self.slots[id].excerpt_error = None;
    }
    #[cfg(test)]
    pub(super) fn result(&self, id: usize) -> Option<&Results> {
        self.slots.get(id)?.result.as_ref()
    }
    pub(super) fn token(&self) -> Weak<()> {
        Arc::downgrade(&self.generation)
    }
}
impl Desk {
    pub(super) fn blocks_mut(&mut self, pane_target: PaneTarget) -> Option<&mut Blocks> {
        if pane_target != PaneTarget::Active {
            Some(&mut pane_target.pane_mut(self)?.embeds.blocks)
        } else {
            Some(&mut self.embeds.blocks)
        }
    }
    pub(super) fn start_queries(&mut self, pane_target: PaneTarget, cx: &mut Context<Self>) {
        let visible = if pane_target != PaneTarget::Active {
            pane_target.pane(self).is_some_and(|p| {
                p.state.reading && p.file.is_none() && !p.state.empty_tabs.contains(&true)
            })
        } else {
            self.preview() && !self.special_view()
        };
        self.start_bases(pane_target, visible, cx);
        let host = Host::Pane(pane_target);
        let live = !visible && self.sync_live_queries(host, cx);
        self.start_block_search(host, visible || live, cx)
    }
    pub(crate) fn host_queries(&mut self, host: Host) -> Option<&mut Blocks> {
        match host {
            Host::Pane(pane) => self.blocks_mut(pane),
            Host::Window(id) => self
                .window_blocks
                .get_mut(&id)
                .filter(|v| v.active)
                .map(|v| &mut v.queries),
        }
    }
    pub(crate) fn start_block_search(&mut self, host: Host, visible: bool, cx: &mut Context<Self>) {
        let visible = visible && self.workspace.search_enabled;
        let vault = self.v.clone();
        let index = self.search_index.clone();
        let excluded = self.workspace.search.excluded.clone();
        let Some(blocks) = self.host_queries(host) else {
            return;
        };
        if blocks.slots.is_empty() {
            return;
        }
        if !visible {
            if blocks.worker.is_some() {
                blocks.stop()
            }
            return;
        }
        if blocks.excluded != excluded || !blocks.source.ptr_eq(&Arc::downgrade(&vault)) {
            blocks.excluded = excluded.clone();
            blocks.folded.clear();
            blocks.sort_menu = None;
            blocks.stop();
            blocks.source = Arc::downgrade(&vault);
            for slot in &mut blocks.slots {
                slot.offset = 0;
                slot.result = None
            }
        }
        let epoch = index.write_epoch();
        if blocks.write_epoch != epoch {
            blocks.write_epoch = epoch;
            blocks.stop();
            for slot in &mut blocks.slots {
                slot.result = None;
            }
        }
        if blocks.worker.is_some() {
            return;
        }
        let generation = Arc::downgrade(&blocks.generation);
        let mut jobs = blocks
            .slots
            .iter()
            .map(|s| (s.query.clone(), s.offset, s.order, s.extended))
            .enumerate()
            .collect::<Vec<_>>();
        // Keep stable slot IDs. A page turn comes first, then unfinished searches,
        // then the refresh of previously displayed results.
        let priority = blocks.priority.take();
        jobs.sort_by_key(|(id, _)| (Some(*id) != priority, blocks.slots[*id].result.is_some()));
        blocks.worker = Some(cx.spawn(async move |this, cx| {
            let mut watch: Option<QueryWatch> = None;
            while index.write_epoch() == epoch {
                let cancel = generation.clone();
                let source = vault.clone();
                let (next, changed) = cx
                    .background_executor()
                    .spawn(async move {
                        let cancelled = || cancel.strong_count() == 0;
                        if let Some(previous) = watch
                            && !previous.changed(&source, cancelled)
                        {
                            return (Some(previous), false);
                        }
                        (QueryWatch::capture(&source, cancelled), true)
                    })
                    .await;
                if next.is_none() {
                    return;
                }
                watch = next;
                if changed {
                    for (id, (query, current, order, extended)) in &mut jobs {
                        let id = *id;
                        let order = *order;
                        let extended = *extended;
                        let (query, offset, source, engine, cancel) = (
                            query.clone(),
                            *current,
                            vault.clone(),
                            index.clone(),
                            generation.clone(),
                        );
                        let rules = excluded.clone();
                        let (offset, result) = cx
                            .background_executor()
                            .spawn(async move {
                                let run = |start| {
                                    engine.find_request(
                                        &source,
                                        SearchRequest {
                                            excluded: &rules,
                                            order: Some(order),
                                            extended,
                                            ..SearchRequest::block(&query, start)
                                        },
                                        || {
                                            cancel.strong_count() == 0
                                                || engine.write_epoch() != epoch
                                        },
                                        |_| {},
                                    )
                                };
                                let result = run(offset);
                                if offset > 0 && result.files <= offset && cancel.strong_count() > 0
                                {
                                    (0, run(0))
                                } else {
                                    (offset, result)
                                }
                            })
                            .await;
                        if index.write_epoch() != epoch {
                            return;
                        }
                        // A page removed by an external edit stays on page one
                        // when a later rescan finds more matches again.
                        *current = offset;
                        if this
                            .update(cx, |s, cx| {
                                let obsolete = !Arc::ptr_eq(&s.v, &vault)
                                    || s.search_index.write_epoch() != epoch
                                    || !s.workspace.search_enabled
                                    || s.workspace.search.excluded != excluded;
                                let Some(blocks) = s.host_queries(host) else {
                                    return false;
                                };
                                if !generation.ptr_eq(&Arc::downgrade(&blocks.generation)) {
                                    return false;
                                }
                                if obsolete {
                                    blocks.stop();
                                    cx.notify();
                                    return false;
                                }
                                for (row, paths) in &mut blocks.folded {
                                    if blocks.rows.get(row) == Some(&Ok(id)) {
                                        paths.retain(|p| {
                                            result
                                                .groups
                                                .iter()
                                                .any(|g| g.path == *p && !g.lines.is_empty())
                                        });
                                    }
                                }
                                if blocks
                                    .copy
                                    .as_ref()
                                    .is_some_and(|m| blocks.rows.get(&m.row) == Some(&Ok(id)))
                                {
                                    blocks.copy = None;
                                }
                                let slot = &mut blocks.slots[id];
                                slot.offset = offset;
                                slot.invalidate();
                                slot.turning = None;
                                slot.excerpt_error = None;
                                slot.result = Some(result);
                                cx.notify();
                                true
                            })
                            .ok()
                            != Some(true)
                        {
                            return;
                        }
                    }
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(4))
                    .await;
            }
        }));
    }
    pub(super) fn follow_query(
        &mut self,
        pane_target: PaneTarget,
        path: String,
        row: Option<u32>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus_base_host(pane_target, w, cx) {
            return;
        }
        if !self.v.contains_note(&path) {
            self.action(Cmd::Open(path), w, cx);
            return;
        }
        let local = self.at_note(&path);
        if !local {
            self.navigate(path.clone(), w, cx);
        }
        if let Some(row) = row
            && self.tabs.get(self.active).is_some_and(|t| t.n.path == path)
        {
            if local {
                self.remember_jump(row, false, cx);
            }
            self.jump_in_mode(row, w, cx)
        }
        cx.notify()
    }
    pub(super) fn query_view(
        &self,
        pane_target: PaneTarget,
        i: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let blocks = if pane_target != PaneTarget::Active {
            &pane_target.pane(self).unwrap().embeds.blocks
        } else {
            &self.embeds.blocks
        };
        self.query_panel(Host::Pane(pane_target), blocks, i, cx)
    }
    pub(crate) fn live_query_panel(
        &self,
        host: Host,
        row: usize,
        queries: &Arc<Vec<vault::bases::LiveQuery>>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let blocks = match host {
            Host::Window(id) => &self.window_blocks.get(&id)?.queries,
            Host::Pane(PaneTarget::Active) => &self.embeds.blocks,
            Host::Pane(p) => &p.pane(self)?.embeds.blocks,
        };
        if !blocks.rows.contains_key(&row)
            || !blocks.live.as_ref()?.0.ptr_eq(&Arc::downgrade(queries))
        {
            return None;
        }
        Some(
            div().child(
                div()
                    .id(("live-query-scroll", row))
                    .track_scroll(blocks.scrolls.get(&row)?)
                    .w_full()
                    .h(px(340.))
                    .overflow_y_scroll()
                    .px_2()
                    .child(self.query_panel(host, blocks, row, cx)),
            ),
        )
    }
    pub(crate) fn window_queries(
        &self,
        id: EntityId,
        panels: &mut std::collections::BTreeMap<usize, Div>,
        cx: &Context<Self>,
    ) {
        let blocks = &self.window_blocks[&id].queries;
        for &i in blocks.rows.keys() {
            panels.insert(i, self.query_panel(Host::Window(id), blocks, i, cx));
        }
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    fn query_target(
        &mut self,
        host: Host,
        path: String,
        row: Option<u32>,
        opening: SearchOpen,
        hit: Option<&vault::SearchHit>,
        version: Weak<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if version.strong_count() == 0 || !self.workspace.search_enabled {
            return;
        }
        match host {
            Host::Pane(pane) => {
                if self.place_file_result(
                    &path,
                    hit,
                    opening,
                    crate::search_navigation::ResultOrigin::Search(Some(pane), version.clone()),
                    w,
                    cx,
                ) {
                    return;
                }
                let separate = opening != SearchOpen::Current;
                if self.search_viewer(&path, separate, w, cx) {
                    return;
                }
                if let Some(hit) = hit.filter(|h| h.canvas.is_some()) {
                    self.resolve_canvas_hit(
                        path,
                        hit,
                        crate::search_navigation::ResultOrigin::Search(Some(pane), version),
                        opening,
                        w,
                        cx,
                    )
                } else if self.v.contains_note(&path) && (hit.is_some() || separate) {
                    if self.jump_busy(cx)
                        || self.mcp_dialog_open()
                        || !self.focus_base_host(pane, w, cx)
                    {
                        return;
                    }
                    match (opening, hit) {
                        (SearchOpen::Place(place), Some(hit)) => {
                            let group = Arc::downgrade(&self.main_links[0].group);
                            let task = crate::search_navigation::WindowHit::start(
                                self,
                                path.clone(),
                                hit.clone(),
                                cx,
                            );
                            self.defer_hit(task, w, cx, move |checked, d, w, cx| {
                                if version.strong_count() == 0
                                    || !d.workspace.search_enabled
                                    || d.mcp_dialog_open()
                                    || !group.ptr_eq(&Arc::downgrade(&d.main_links[0].group))
                                {
                                    return;
                                }
                                if let Err(message) =
                                    d.place_search_result(&path, place, Some(checked), w, cx)
                                {
                                    d.status = message;
                                }
                                cx.notify();
                            });
                        }
                        (SearchOpen::Place(place), None) => {
                            if let Err(message) =
                                self.place_search_result(&path, place, None, w, cx)
                            {
                                self.status = message;
                            }
                        }
                        (SearchOpen::Duplicate, Some(hit)) => {
                            self.duplicate_search_hit(path, hit.clone(), w, cx)
                        }
                        (SearchOpen::Duplicate, None) => {
                            if let Err(message) = self.new_note_tab(path, w, cx) {
                                self.status = message;
                            }
                        }
                        (SearchOpen::Current, Some(hit)) => {
                            self.open_checked_hit(path, hit.clone(), true, w, cx)
                        }
                        (SearchOpen::Current, None) => unreachable!(),
                    }
                    cx.notify();
                } else {
                    self.follow_query(pane, path, row, w, cx)
                }
            }
            Host::Window(id) => self.open_window_target(
                id,
                path,
                WindowAction::Search(row, hit.cloned(), opening, version),
                w,
                cx,
            ),
        }
    }
    fn control_results(
        &mut self,
        host: Host,
        id: usize,
        control: ResultControl,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !self.workspace.search_enabled {
            return Err("Search disabled");
        }
        let vault = self.v.clone();
        if matches!(control, ResultControl::Bookmark)
            && (!self.workspace.bookmarks_enabled || self.mcp_dialog_open())
        {
            return Err("Enable bookmarks and close other dialogs");
        }
        if matches!(
            control,
            ResultControl::Copy(_, Some(_)) | ResultControl::CopyUri(_) | ResultControl::CopyQuery
        ) {
            self.search_panel.match_copy = None;
        }
        if let ResultControl::Copy(row, format) = control {
            return self.query_copy(host, row, id, format, cx);
        }
        let blocks = self.host_queries(host).ok_or("Query closed")?;
        let slot = blocks.slots.get_mut(id).ok_or("Query changed")?;
        let version = Arc::downgrade(&slot.version);
        let term = slot.query.clone();
        match control {
            ResultControl::Copy(..) => unreachable!(),
            ResultControl::CopyQuery => {
                let text = vault::query_markdown(&term, false)
                    .map_err(|_| "Cannot represent this search as a Markdown query block")?;
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                blocks.copy = None;
                self.status = self
                    .appearance
                    .language
                    .text("Блок поиска скопирован", "Search block copied")
                    .into();
            }
            ResultControl::CopyUri(obsidian) => {
                let uri = vault
                    .search_uri(&term, false, obsidian)
                    .map_err(|_| "Expected a valid single-line search within 4096 bytes")?;
                cx.write_to_clipboard(ClipboardItem::new_string(uri));
                blocks.copy = None;
                self.status = self
                    .appearance
                    .language
                    .text("URI поиска скопирован", "Search URI copied")
                    .into();
            }
            ResultControl::Explain => {
                slot.explanation = if slot.explanation.is_some() {
                    None
                } else {
                    Some(Results::explain_block(&term)?)
                };
            }
            ResultControl::Bookmark => match host {
                Host::Window(editor) => self.open_window_target(
                    editor,
                    String::new(),
                    WindowAction::QueryBookmark(term, version),
                    w,
                    cx,
                ),
                Host::Pane(_) => self.action(
                    Cmd::ToggleMark(vault::Bookmark::Search {
                        term,
                        case_sensitive: false,
                    }),
                    w,
                    cx,
                ),
            },
            ResultControl::Sidebar => match host {
                Host::Window(editor) => self.open_window_target(
                    editor,
                    String::new(),
                    WindowAction::QueryPanel(term, version),
                    w,
                    cx,
                ),
                Host::Pane(_) => self.visit_mark(
                    vault::Bookmark::Search {
                        term,
                        case_sensitive: false,
                    },
                    w,
                    cx,
                ),
            },
            ResultControl::Context => {
                slot.extended = !slot.extended;
                let offset = slot.offset;
                blocks.page(id, offset);
            }
            ResultControl::Excerpts(index, forward) => {
                if slot.loading_group().is_some() {
                    return Err("Wait for excerpts");
                }
                let group = slot
                    .result
                    .as_ref()
                    .and_then(|r| r.groups.get(index))
                    .filter(|g| {
                        if forward {
                            g.more_lines
                        } else {
                            g.line_offset > 0
                        }
                    })
                    .ok_or("No more excerpts")?
                    .clone();
                let job = Arc::new(());
                slot.turning = Some((index, Arc::downgrade(&job)));
                slot.excerpt_error = None;
                let extended = slot.extended;
                let work = cx.background_executor().spawn(async move {
                    let result = group.turn_page(&vault, &term, false, extended, forward);
                    (vault, result)
                });
                cx.spawn(async move |desk, cx| {
                    let (vault, result) = work.await;
                    let stamp = Arc::downgrade(&job);
                    drop(job);
                    let _ = desk.update(cx, |s, cx| {
                        cx.notify();
                        let current = Arc::ptr_eq(&s.v, &vault) && s.workspace.search_enabled;
                        let Some(slot) = s
                            .host_queries(host)
                            .and_then(|b| b.slots.get_mut(id))
                            .filter(|s| {
                                version.ptr_eq(&Arc::downgrade(&s.version))
                                    && s.turning
                                        .as_ref()
                                        .is_some_and(|(_, token)| stamp.ptr_eq(token))
                            })
                        else {
                            return;
                        };
                        slot.turning = None;
                        if !current {
                            return;
                        }
                        match result {
                            Ok(next) => {
                                if let Some(group) =
                                    slot.result.as_mut().and_then(|r| r.groups.get_mut(index))
                                {
                                    *group = next;
                                    slot.invalidate();
                                }
                            }
                            Err(message) => slot.excerpt_error = Some(message),
                        }
                    });
                })
                .detach();
            }
        }
        cx.notify();
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    fn query_source(
        &mut self,
        error_only: bool,
        host: Host,
        row: usize,
        stamp: &Weak<()>,
        version: &Weak<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        use crate::reading::source::{Action, Location};
        let stale = self.appearance.language.text(
            "Запрос изменился. Обновите просмотр",
            "Query changed. Refresh the view",
        );
        if self.jump_busy(cx)
            || self.mcp_dialog_open()
            || cx.has_active_drag()
            || !self.workspace.search_enabled
        {
            return Err(stale.into());
        }
        let blocks = self.host_queries(host).ok_or(stale)?;
        if !stamp.ptr_eq(&blocks.token()) {
            return Err(stale.into());
        }
        let (contents, range) = if let Some(invalid) = blocks.invalid.get(&row) {
            if !version.ptr_eq(&Arc::downgrade(&invalid.version)) {
                return Err(stale.into());
            }
            (invalid.contents.clone(), invalid.range())
        } else {
            let slot = blocks
                .rows
                .get(&row)
                .and_then(|id| id.as_ref().ok())
                .and_then(|&id| blocks.slots.get(id))
                .ok_or(stale)?;
            if !version.ptr_eq(&Arc::downgrade(&slot.version)) {
                return Err(stale.into());
            }
            let range = if error_only {
                slot.result
                    .as_ref()
                    .and_then(|r| r.error_range(&slot.query))
                    .ok_or(stale)?
            } else {
                0..slot.query.len()
            };
            (Arc::<str>::from(slot.query.as_str()), range)
        };
        let query = contents.trim();
        let range = if error_only { range } else { 0..query.len() };
        if let Some((old, mask)) = blocks.live.clone() {
            let (queries, visible) = self.current_queries(host, cx)?;
            if !old.ptr_eq(&Arc::downgrade(&queries)) || visible != mask || !self.live_in_host(host)
            {
                return Err(stale.into());
            }
            let (surface, mirror) = self.block_surface(host, cx).ok_or(stale)?;
            let field = mirror.as_ref().unwrap_or(surface.e);
            let input = field.read(cx);
            if input.is_composing() {
                return Err(stale.into());
            }
            let span = vault::query_source_range(&input.value(), row, query, range).ok_or(stale)?;
            field.update(cx, |e, cx| {
                groups::reveal_selection(e, &span, cx);
                e.set_selected_range(span, cx);
                e.focus(w, cx);
            });
        } else {
            let (origin, source_row) = blocks.origins.get(&row).cloned().ok_or(stale)?;
            let location = match host {
                Host::Pane(pane) => Location::Pane(pane),
                Host::Window(id) => {
                    Location::Window(self.window_blocks.get(&id).ok_or(stale)?.window)
                }
            };
            self.card_source_action(
                location,
                &origin,
                source_row,
                None,
                Some(query),
                Action::QueryError(range.start, range.end),
                w,
                cx,
            )?;
        }
        cx.notify();
        Ok(())
    }

    fn query_panel(&self, host: Host, blocks: &Blocks, i: usize, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let mut view = div().flex().flex_col().gap_1().py_2().text_sm();
        let Some(slot_id) = blocks.rows.get(&i) else {
            return view;
        };
        let error_panel = |mut panel: Div, message: String, version: Option<Weak<()>>| {
            panel = panel.child(message);
            if let Some(version) =
                version.filter(|_| blocks.live.is_some() || blocks.origins.contains_key(&i))
            {
                let stamp = blocks.token();
                let label = if blocks
                    .invalid
                    .get(&i)
                    .is_some_and(|q| q.contents.is_empty())
                {
                    lang.text(
                        "К началу блока · затем Enter",
                        "Go to opening fence · then press Enter",
                    )
                } else {
                    lang.text("Перейти к ошибке в Markdown", "Go to error in Markdown")
                };
                panel = panel.child(
                    div()
                        .id(("query-error", i))
                        .role(Role::Button)
                        .aria_label(label)
                        .cursor_pointer()
                        .text_color(self.accent())
                        .underline()
                        .child(label)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            if let Err(message) =
                                s.query_source(true, host, i, &stamp, &version, w, cx)
                            {
                                s.status = message;
                                cx.notify();
                            }
                        })),
                );
            }
            panel
        };
        let id = match slot_id {
            Ok(id) => *id,
            Err(msg) => {
                return error_panel(
                    view,
                    search_panel::query_message(msg, lang).to_owned(),
                    blocks.invalid.get(&i).map(|q| Arc::downgrade(&q.version)),
                );
            }
        };
        let slot = &blocks.slots[id];
        let Some(r) = &slot.result else {
            return view.child(lang.text("Поиск…", "Searching…"));
        };
        if let Some(error) = r.error {
            return error_panel(
                view,
                search_panel::query_message(error, lang).to_owned(),
                r.error_range(&slot.query)
                    .map(|_| Arc::downgrade(&slot.version)),
            );
        }
        if blocks.live.is_some() || blocks.origins.contains_key(&i) {
            let stamp = blocks.token();
            let version = Arc::downgrade(&slot.version);
            let label = lang.text("Изменить запрос", "Edit query");
            view = view.child(
                div()
                    .id(("query-edit", i))
                    .role(Role::Button)
                    .aria_label(label)
                    .cursor_pointer()
                    .text_xs()
                    .text_color(self.accent())
                    .underline()
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        if let Err(message) =
                            s.query_source(false, host, i, &stamp, &version, w, cx)
                        {
                            s.status = message;
                            cx.notify();
                        }
                    })),
            );
        }
        let hover = self.selected();
        let accent = self.accent();
        let mut top = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .text_xs()
            .text_color(self.accent())
            .child(format!(
                "{} {} · {} {}",
                lang.text("Совпадений", "Matches"),
                r.total,
                lang.text("Файлов", "Files"),
                r.files
            ));
        let fold_button = |file: Option<(usize, &str)>, closed: bool| {
            let label = if closed {
                lang.text("Развернуть", "Expand")
            } else {
                lang.text("Свернуть", "Collapse")
            };
            let version = Arc::downgrade(&slot.version);
            let path = file.map(|(_, p)| p.to_owned());
            let title = if let Some((_, p)) = file {
                format!("{label} · {p}")
            } else {
                lang.text("Все файлы на странице", "All files on this page")
                    .to_owned()
                    + " · "
                    + label
            };
            div()
                .id(("query-fold", i * (SIZE + 1) + file.map_or(SIZE, |(j, _)| j)))
                .role(Role::Button)
                .aria_label(title)
                .cursor_pointer()
                .flex_none()
                .px_1()
                .rounded_sm()
                .hover(move |d| d.bg(hover))
                .child(if file.is_some() {
                    if closed { "▸" } else { "▾" }
                } else if closed {
                    lang.text("Развернуть всё", "Expand all")
                } else {
                    lang.text("Свернуть всё", "Collapse all")
                })
                .on_click(cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(b) = s.host_queries(host)
                        && b.rows.get(&i) == Some(&Ok(id))
                        && version.ptr_eq(&Arc::downgrade(&b.slots[id].version))
                    {
                        b.fold(i, path.as_deref(), !closed);
                        cx.notify();
                    }
                }))
        };
        let mut foldable = r.groups.iter().filter(|g| !g.lines.is_empty()).peekable();
        if foldable.peek().is_some() {
            top = top.child(fold_button(
                None,
                foldable.all(|g| blocks.collapsed(i, &g.path)),
            ));
        }
        for (n, label, offset) in [
            (
                0,
                lang.text("← Назад", "← Previous"),
                slot.offset.checked_sub(SIZE),
            ),
            (
                1,
                lang.text("Далее →", "Next →"),
                (slot.offset + SIZE < r.files).then_some(slot.offset + SIZE),
            ),
            (2, lang.text("Обновить", "Refresh"), Some(slot.offset)),
        ] {
            if let Some(offset) = offset {
                let generation = Arc::downgrade(&blocks.generation);
                let button = div()
                    .id(("query-page", i * 3 + n))
                    .cursor_pointer()
                    .px_1()
                    .rounded_sm()
                    .hover(move |d| d.bg(hover))
                    .child(label)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(b) = s.host_queries(host)
                            && generation.ptr_eq(&Arc::downgrade(&b.generation))
                            && b.rows.get(&i) == Some(&Ok(id))
                        {
                            b.page(id, offset);
                            cx.notify()
                        }
                    }));
                #[cfg(all(test, windows))]
                let button =
                    if matches!(host, Host::Pane(PaneTarget::Branch(_))) && n == 1 && id == 0 {
                        smoke::toolbar_point(button, 188510)
                    } else {
                        button
                    };
                top = top.child(button);
            }
        }
        let sort_button = |n: usize, choice: Option<SearchOrder>| {
            let version = Arc::downgrade(&slot.version);
            let active =
                choice == Some(slot.order) || choice.is_none() && blocks.sort_menu == Some(i);
            let label = match choice {
                None => format!("↕ {} ▾", slot.order.label_in(lang)),
                Some(order) => {
                    format!("{}{}", if active { "✓ " } else { "" }, order.label_in(lang))
                }
            };
            div()
                .id(("query-order", i * (SearchOrder::SEARCH.len() + 1) + n))
                .role(Role::Button)
                .aria_label(label.clone())
                .cursor_pointer()
                .rounded_sm()
                .px_1()
                .py_1()
                .when(active, |d| d.bg(hover))
                .hover(move |d| d.bg(hover))
                .child(label)
                .on_click(cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(b) = s.host_queries(host)
                        && b.rows.get(&i) == Some(&Ok(id))
                        && version.ptr_eq(&Arc::downgrade(&b.slots[id].version))
                    {
                        b.sort(i, choice);
                        cx.notify();
                    }
                }))
        };
        let control_button =
            |n: usize, label: &'static str, control: ResultControl, active: bool| {
                let version = Arc::downgrade(&slot.version);
                div()
                    .id((
                        "query-control",
                        i * (2 * SIZE + 16 + vault::SearchCopy::ALL.len()) + n,
                    ))
                    .role(Role::Button)
                    .aria_label(label)
                    .cursor_pointer()
                    .rounded_sm()
                    .px_1()
                    .py_1()
                    .when(active, |d| d.bg(hover))
                    .hover(move |d| d.bg(hover))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        if s.host_queries(host).is_some_and(|b| {
                            b.rows.get(&i) == Some(&Ok(id))
                                && version.ptr_eq(&Arc::downgrade(&b.slots[id].version))
                        }) && s.control_results(host, id, control, w, cx).is_err()
                            && let ResultControl::Copy(_, Some(format)) = control
                        {
                            s.status = format.copy_error(s.appearance.language).into();
                            cx.notify();
                        }
                    }))
            };
        let menu = blocks.copy.as_ref().filter(|m| m.row == i);
        let extra = 2 * SIZE + 2;
        view = view.child(
            top.child(sort_button(0, None))
                .child(control_button(
                    extra,
                    lang.text("Объяснить запрос", "Explain search"),
                    ResultControl::Explain,
                    slot.explanation.is_some(),
                ))
                .when(self.workspace.bookmarks_enabled, |d| {
                    let marked = self.workspace.targets.contains(&vault::Bookmark::Search {
                        term: slot.query.clone(),
                        case_sensitive: false,
                    });
                    d.child(control_button(
                        extra + 4,
                        if marked {
                            lang.text("Изменить закладку…", "Edit bookmark…")
                        } else {
                            lang.text("В закладки…", "Bookmark search…")
                        },
                        ResultControl::Bookmark,
                        marked,
                    ))
                })
                .child(control_button(
                    extra + 1,
                    lang.text("Копировать…", "Copy…"),
                    ResultControl::Copy(i, None),
                    menu.is_some(),
                ))
                .child(control_button(
                    0,
                    lang.text("Больше контекста", "Show more context"),
                    ResultControl::Context,
                    slot.extended,
                ))
                .child(control_button(
                    1,
                    lang.text("Открыть в поиске", "Open in search"),
                    ResultControl::Sidebar,
                    false,
                )),
        );
        if blocks.sort_menu == Some(i) {
            view = view.child(
                div().flex().flex_wrap().gap_1().text_xs().children(
                    SearchOrder::SEARCH
                        .into_iter()
                        .enumerate()
                        .map(|(n, order)| sort_button(n + 1, Some(order))),
                ),
            );
        }
        if let Some(menu) = menu {
            let mut options = div()
                .flex()
                .flex_wrap()
                .items_center()
                .text_xs()
                .gap_1()
                .child(control_button(
                    extra + 10,
                    lang.text("Блок поиска Markdown", "Markdown search block"),
                    ResultControl::CopyQuery,
                    false,
                ));
            if !slot.query.trim().chars().any(char::is_control) {
                options = options
                    .child(control_button(
                        extra + 5,
                        lang.text("URI поиска CheKakObs", "CheKakObs search URI"),
                        ResultControl::CopyUri(false),
                        false,
                    ))
                    .child(control_button(
                        extra + 6,
                        lang.text("URI поиска Obsidian", "Obsidian search URI"),
                        ResultControl::CopyUri(true),
                        false,
                    ));
            }
            if r.files == 0 {
                options = options.child(lang.text("Нет файлов", "No files"));
            } else if let Some(list) = &menu.results {
                options = options.child(format!("{} {}", lang.text("Файлов", "Files"), list.files));
                for (n, format) in vault::SearchCopy::ALL.into_iter().enumerate() {
                    let button = control_button(
                        extra + 11 + n,
                        format.label(lang),
                        ResultControl::Copy(i, Some(format)),
                        false,
                    );
                    options = options.child(self.search_copy_hint(button, list, format));
                }
            } else if menu.changed() {
                options = options.child(lang.text(
                    "Выдача изменилась. Обновите поиск",
                    "Results changed. Refresh search",
                ));
            } else {
                options = options.child(lang.text("Сбор путей…", "Collecting paths…"));
            }
            view = view.child(options);
        }
        if let Some((ru, en)) = &slot.explanation {
            view = view.child(
                div()
                    .py_1()
                    .text_xs()
                    .text_color(self.muted_text())
                    .child(lang.text(ru, en).to_owned()),
            );
        }
        if let Some(message) = &slot.excerpt_error {
            view = view.child(div().text_xs().text_color(accent).child(message.clone()));
        }
        let style = search_panel::Style::resolve(&self.appearance);
        for (j, g) in r.groups.iter().enumerate() {
            let generation = blocks.token();
            let path = g.path.clone();
            let preview_path = path.clone();
            let version = Arc::downgrade(&slot.version);
            let preview_token = version.clone();
            let closed = blocks.collapsed(i, &g.path);
            let mut group = div()
                .flex()
                .flex_col()
                .gap_1()
                .py_1()
                .bg(style.background)
                .child(
                    div()
                        .flex()
                        .items_start()
                        .when(!g.lines.is_empty(), |d| {
                            d.child(fold_button(Some((j, &g.path)), closed))
                        })
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .id(("query-file", i * SIZE + j))
                                .cursor_pointer()
                                .text_color(self.accent())
                                .hover(move |d| d.bg(hover))
                                .child(search_panel::path_label(
                                    &path,
                                    &g.path_matches,
                                    Some(g.count),
                                    style.marker,
                                ))
                                .on_mouse_move(cx.listener(move |s, e, w, cx| {
                                    let window =
                                        matches!(host, Host::Window(_)).then(|| w.window_handle());
                                    let source = preview::SearchSource::Results(
                                        preview_token.clone(),
                                        window,
                                    );
                                    s.search_preview(&preview_path, None, source, e, cx);
                                }))
                                .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                                    cx.stop_propagation();
                                    if s.host_queries(host).is_some_and(|b| {
                                        generation.ptr_eq(&b.token())
                                            && b.rows.get(&i) == Some(&Ok(id))
                                    }) {
                                        s.query_target(
                                            host,
                                            path.clone(),
                                            None,
                                            SearchOpen::from_modifiers(event.modifiers()),
                                            None,
                                            version.clone(),
                                            w,
                                            cx,
                                        )
                                    }
                                }))
                                .map(|button| {
                                    self.query_row_menu(button, host, i, slot, &g.path, None, cx)
                                }),
                        ),
                );
            if closed {
                view = view.child(group);
                continue;
            }
            for (k, h) in g.lines.iter().enumerate() {
                let generation = blocks.token();
                let path = g.path.clone();
                let row = h.row;
                let preview_path = path.clone();
                let version = Arc::downgrade(&slot.version);
                let preview_token = version.clone();
                let hit = h.clone();
                let canvas = h.canvas.as_ref();
                let text = style.excerpt(h);
                group = group.child(
                    div()
                        .id(("query-hit", (i * SIZE + j) * 8 + k))
                        // Keep keyboard focus until the Canvas revision passes validation.
                        .when(canvas.is_some(), |d| {
                            d.on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                        })
                        .map(|d| {
                            #[cfg(all(test, windows))]
                            let d = if j == 0 && k == 0 && canvas.is_some() {
                                smoke::toolbar_point(
                                    d,
                                    match host {
                                        Host::Pane(PaneTarget::Active) => 188512,
                                        Host::Pane(PaneTarget::Secondary) => 188513,
                                        Host::Pane(PaneTarget::Branch(_)) => 188514,
                                        Host::Window(_) => 188515,
                                    },
                                )
                            } else {
                                d
                            };
                            d
                        })
                        .pl_3()
                        .py_1()
                        .text_xs()
                        .cursor_pointer()
                        .hover(move |d| d.text_color(accent))
                        .child(text)
                        .on_mouse_move(cx.listener(move |s, e, w, cx| {
                            let window = matches!(host, Host::Window(_)).then(|| w.window_handle());
                            let source =
                                preview::SearchSource::Results(preview_token.clone(), window);
                            s.search_preview(&preview_path, Some(row), source, e, cx);
                        }))
                        .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                            cx.stop_propagation();
                            if s.host_queries(host).is_some_and(|b| {
                                generation.ptr_eq(&b.token()) && b.rows.get(&i) == Some(&Ok(id))
                            }) {
                                s.query_target(
                                    host,
                                    path.clone(),
                                    Some(row),
                                    SearchOpen::from_modifiers(event.modifiers()),
                                    Some(&hit),
                                    version.clone(),
                                    w,
                                    cx,
                                )
                            }
                        }))
                        .map(|button| {
                            self.query_row_menu(button, host, i, slot, &g.path, Some(h), cx)
                        }),
                )
            }
            if g.line_offset > 0 || g.more_lines {
                let mut pager = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .pl_3()
                    .gap_2()
                    .text_xs()
                    .text_color(accent)
                    .child(format!(
                        "{}–{}",
                        g.line_offset + 1,
                        g.line_offset + g.lines.len()
                    ));
                if slot.loading_group() == Some(j) {
                    pager = pager.child(lang.text("Загрузка…", "Loading…"));
                } else if slot.loading_group().is_none() {
                    if g.line_offset > 0 {
                        pager = pager.child(control_button(
                            2 + j * 2,
                            lang.text("← Предыдущие совпадения", "← Previous matches"),
                            ResultControl::Excerpts(j, false),
                            false,
                        ));
                    }
                    if g.more_lines {
                        pager = pager.child(control_button(
                            3 + j * 2,
                            lang.text("Следующие совпадения →", "Next matches →"),
                            ResultControl::Excerpts(j, true),
                            false,
                        ));
                    }
                }
                group = group.child(pager);
            }
            view = view.child(group)
        }
        view
    }
}
