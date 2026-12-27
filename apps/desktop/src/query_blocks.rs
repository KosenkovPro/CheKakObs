use super::*;
use crate::bases::{Host, WindowAction};
use std::sync::Weak;
use vault::{QueryWatch, ReadingLine, Results, SearchRequest};

mod agent;
pub(crate) use agent::QueryAction;

const LIMIT: usize = 8;
const SIZE: usize = SearchRequest::BLOCK_SIZE;
#[derive(Default)]
pub(super) struct Blocks {
    slots: Vec<Slot>,
    // Repeated fences share search results, but each viewport scrolls independently.
    scrolls: std::collections::BTreeMap<usize, ScrollHandle>,
    live: Option<(Weak<Vec<vault::bases::LiveQuery>>, u16)>,
    owner: String,
    excluded: String,
    rows: std::collections::BTreeMap<usize, Result<usize, String>>,
    generation: Arc<()>,
    source: Weak<Vault>,
    worker: Option<Task<()>>,
}
struct Slot {
    query: String,
    offset: usize,
    result: Option<Results>,
    version: Arc<()>,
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
        Self::from_headers(headers, owner, previous, vault, excluded)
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
            let slot = query.and_then(|query| {
                if blocks.rows.len() >= 16 {
                    return Err("На странице доступно до 16 блоков поиска".into());
                }
                if let Some(i) = blocks.slots.iter().position(|s| s.query == query) {
                    return Ok(i);
                }
                if blocks.slots.len() >= LIMIT {
                    return Err(format!("На странице доступно до {LIMIT} разных запросов"));
                }
                blocks.slots.push(Slot {
                    query: query.into(),
                    offset: if resume {
                        previous
                            .slots
                            .iter()
                            .find(|s| s.query == query)
                            .map_or(0, |s| s.offset)
                    } else {
                        0
                    },
                    result: None,
                    version: Arc::new(()),
                });
                Ok(blocks.slots.len() - 1)
            });
            blocks.rows.insert(row, slot);
        }
        blocks
    }
    pub(crate) fn sync_live(
        &mut self,
        owner: &str,
        queries: &Arc<Vec<vault::bases::LiveQuery>>,
        mask: u16,
        vault: &Arc<Vault>,
        excluded: &str,
    ) {
        let stamp = Arc::downgrade(queries);
        if self.owner == owner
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
            .filter(|(i, _)| mask & (1u16 << i) != 0)
            .map(|(_, q)| (q.first, &q.code));
        let next = Self::from_headers(headers, owner, self, vault, excluded);
        // Keep the worker and current page when unrelated Markdown shifts a fence.
        if self.live.is_some()
            && self.owner == owner
            && self
                .slots
                .iter()
                .map(|s| &s.query)
                .eq(next.slots.iter().map(|s| &s.query))
        {
            self.scrolls.retain(|row, _| {
                next.rows.contains_key(row) && self.rows.get(row) == next.rows.get(row)
            });
            self.rows = next.rows;
        } else {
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
        for slot in &mut self.slots {
            slot.version = Arc::new(());
        }
        self.generation = Arc::new(());
    }
    pub(super) fn page(&mut self, id: usize, offset: usize) {
        self.stop();
        for (row, scroll) in &self.scrolls {
            if self.rows.get(row) == Some(&Ok(id)) {
                scroll.set_offset(point(px(0.), px(0.)));
            }
        }
        self.slots[id].offset = offset;
        self.slots[id].result = None;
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
            blocks.stop();
            blocks.source = Arc::downgrade(&vault);
            for slot in &mut blocks.slots {
                slot.offset = 0;
                slot.result = None
            }
        }
        if blocks.worker.is_some() {
            return;
        }
        let generation = Arc::downgrade(&blocks.generation);
        let mut jobs = blocks
            .slots
            .iter()
            .map(|s| (s.query.clone(), s.offset))
            .collect::<Vec<_>>();
        blocks.worker = Some(cx.spawn(async move |this, cx| {
            let mut watch: Option<QueryWatch> = None;
            loop {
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
                    for (id, (query, current)) in jobs.iter_mut().enumerate() {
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
                                            ..SearchRequest::block(&query, start)
                                        },
                                        || cancel.strong_count() == 0,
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
                        // A page removed by an external edit stays on page one
                        // when a later rescan finds more matches again.
                        *current = offset;
                        if this
                            .update(cx, |s, cx| {
                                if !Arc::ptr_eq(&s.v, &vault) {
                                    return false;
                                }
                                let Some(blocks) = s.host_queries(host) else {
                                    return false;
                                };
                                if !generation.ptr_eq(&Arc::downgrade(&blocks.generation)) {
                                    return false;
                                }
                                let slot = &mut blocks.slots[id];
                                slot.offset = offset;
                                slot.version = Arc::new(());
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
    fn query_target(
        &mut self,
        host: Host,
        path: String,
        row: Option<u32>,
        separate: bool,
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
                if self.search_viewer(&path, separate, w, cx) {
                    return;
                }
                if let Some(hit) = hit.filter(|h| h.canvas.is_some()) {
                    self.resolve_canvas_hit(path, hit, Some(pane), true, Some(version), w, cx)
                } else if let Some(hit) = hit.filter(|_| self.v.contains_note(&path)) {
                    if !self.focus_base_host(pane, w, cx) {
                        return;
                    }
                    if separate {
                        self.duplicate_search_hit(path, hit.clone(), w, cx);
                    } else {
                        self.open_checked_hit(path, hit.clone(), true, w, cx);
                    }
                } else {
                    self.follow_query(pane, path, row, w, cx)
                }
            }
            Host::Window(id) => self.open_window_target(
                id,
                path,
                WindowAction::Search(row, hit.cloned(), separate, version),
                w,
                cx,
            ),
        }
    }
    fn query_panel(&self, host: Host, blocks: &Blocks, i: usize, cx: &Context<Self>) -> Div {
        let mut view = div().flex().flex_col().gap_1().py_2().text_sm();
        let Some(slot_id) = blocks.rows.get(&i) else {
            return view;
        };
        let id = match slot_id {
            Ok(id) => *id,
            Err(msg) => return view.child(msg.clone()),
        };
        let slot = &blocks.slots[id];
        let Some(r) = &slot.result else {
            return view.child("Поиск…");
        };
        if let Some(error) = r.error {
            return view.child(error);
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
            .child(format!("Совпадений {} · Файлов {}", r.total, r.files));
        for (n, label, offset) in [
            (0, "← Назад", slot.offset.checked_sub(SIZE)),
            (
                1,
                "Далее →",
                (slot.offset + SIZE < r.files).then_some(slot.offset + SIZE),
            ),
            (2, "Обновить", Some(slot.offset)),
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
        view = view.child(top);
        for (j, g) in r.groups.iter().enumerate() {
            let generation = blocks.token();
            let path = g.path.clone();
            let preview_path = path.clone();
            let version = Arc::downgrade(&slot.version);
            let preview_token = version.clone();
            let mut group = div().flex().flex_col().gap_1().py_1().child(
                div()
                    .id(("query-file", i * SIZE + j))
                    .cursor_pointer()
                    .text_color(self.accent())
                    .hover(move |d| d.bg(hover))
                    .child(search_panel::path_label(
                        &path,
                        &g.path_matches,
                        Some(g.count),
                        hover,
                    ))
                    .on_mouse_move(cx.listener(move |s, e, w, cx| {
                        let window = matches!(host, Host::Window(_)).then(|| w.window_handle());
                        let source = preview::SearchSource::Results(preview_token.clone(), window);
                        s.search_preview(&preview_path, None, source, e, cx);
                    }))
                    .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                        cx.stop_propagation();
                        if s.host_queries(host).is_some_and(|b| {
                            generation.ptr_eq(&b.token()) && b.rows.get(&i) == Some(&Ok(id))
                        }) {
                            s.query_target(
                                host,
                                path.clone(),
                                None,
                                event.modifiers().control || event.modifiers().platform,
                                None,
                                version.clone(),
                                w,
                                cx,
                            )
                        }
                    })),
            );
            for (k, h) in g.lines.iter().enumerate() {
                let generation = blocks.token();
                let path = g.path.clone();
                let row = h.row;
                let preview_path = path.clone();
                let version = Arc::downgrade(&slot.version);
                let preview_token = version.clone();
                let hit = h.clone();
                let canvas = h.canvas.as_ref();
                let range = h.before.len()..h.before.len() + h.matched.len();
                let text = StyledText::new(format!("{}{}{}", h.before, h.matched, h.after))
                    .with_highlights([(
                        range,
                        HighlightStyle {
                            background_color: Some(hover.into()),
                            ..Default::default()
                        },
                    )]);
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
                                    event.modifiers().control || event.modifiers().platform,
                                    Some(&hit),
                                    version.clone(),
                                    w,
                                    cx,
                                )
                            }
                        })),
                )
            }
            view = view.child(group)
        }
        view
    }
}
