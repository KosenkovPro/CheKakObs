use super::*;
use std::sync::Weak;
use vault::{QueryWatch, ReadingLine, Results, SearchRequest};

const LIMIT: usize = 8;
const SIZE: usize = SearchRequest::BLOCK_SIZE;
#[derive(Default)]
pub(super) struct Blocks {
    slots: Vec<Slot>,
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
}
impl Blocks {
    pub(super) fn new(
        lines: &[ReadingLine],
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
        for (row, line) in lines.iter().enumerate() {
            let Some(query) = line
                .code
                .as_ref()
                .and_then(|c| c.header.as_ref())
                .and_then(|h| h.query())
            else {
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
                });
                Ok(blocks.slots.len() - 1)
            });
            blocks.rows.insert(row, slot);
        }
        blocks
    }
    fn stop(&mut self) {
        self.worker = None;
        self.generation = Arc::new(());
    }
    pub(super) fn page(&mut self, id: usize, offset: usize) {
        self.stop();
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
        let visible = visible && self.workspace.search_enabled;
        let vault = self.v.clone();
        let index = self.search_index.clone();
        let excluded = self.workspace.search.excluded.clone();
        let Some(blocks) = self.blocks_mut(pane_target) else {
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
                                let Some(blocks) = s.blocks_mut(pane_target) else {
                                    return false;
                                };
                                if !generation.ptr_eq(&Arc::downgrade(&blocks.generation)) {
                                    return false;
                                }
                                let slot = &mut blocks.slots[id];
                                slot.offset = offset;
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
        if !self.focus_reader(pane_target, w, cx) {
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
        let mut view = div().flex().flex_col().gap_1().py_2().text_sm();
        let id = match &blocks.rows[&i] {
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
                        if let Some(b) = s.blocks_mut(pane_target)
                            && generation.ptr_eq(&Arc::downgrade(&b.generation))
                            && b.rows.get(&i) == Some(&Ok(id))
                        {
                            b.page(id, offset);
                            cx.notify()
                        }
                    }));
                #[cfg(all(test, windows))]
                let button = if matches!(pane_target, PaneTarget::Branch(_)) && n == 1 && id == 0 {
                    smoke::toolbar_point(button, 188510)
                } else {
                    button
                };
                top = top.child(button);
            }
        }
        view = view.child(top);
        for (j, g) in r.groups.iter().enumerate() {
            let path = g.path.clone();
            let mut group = div().flex().flex_col().gap_1().py_1().child(
                div()
                    .id(("query-file", i * SIZE + j))
                    .cursor_pointer()
                    .text_color(self.accent())
                    .hover(move |d| d.bg(hover))
                    .child(format!(
                        "{} · {}",
                        path.strip_suffix(".md").unwrap_or(&path),
                        g.count
                    ))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        s.follow_query(pane_target, path.clone(), None, w, cx)
                    })),
            );
            for (k, h) in g.lines.iter().enumerate() {
                let path = g.path.clone();
                let row = h.row;
                let canvas = h.canvas.as_ref().map(|_| h.clone());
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
                                    match pane_target {
                                        PaneTarget::Active => 188512,
                                        PaneTarget::Secondary => 188513,
                                        PaneTarget::Branch(_) => 188514,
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
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            if let Some(hit) = &canvas {
                                s.open_canvas_match(path.clone(), hit, Some(pane_target), w, cx)
                            } else {
                                s.follow_query(pane_target, path.clone(), Some(row), w, cx)
                            }
                        })),
                )
            }
            view = view.child(group)
        }
        view
    }
}
