use super::*;
mod viewport;
pub(super) use viewport::{Viewport, remap};

pub(super) fn format_style(f: vault::Format, light: bool) -> HighlightStyle {
    use vault::Format;
    let mut style = HighlightStyle::default();
    match f {
        Format::Strong => style.font_weight = Some(FontWeight::BOLD),
        Format::Emphasis => style.font_style = Some(FontStyle::Italic),
        Format::Strike => {
            style.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.),
                color: None,
            })
        }
        Format::Highlight => {
            style.background_color = Some(rgb(if light { 0xffec94 } else { 0x65521b }).into())
        }
        Format::Code => {
            style.background_color = Some(rgb(if light { 0xddd4ef } else { 0x414044 }).into())
        }
    }
    style
}

pub(super) fn callout_color(kind: &str, light: bool) -> Rgba {
    let (dark, bright) = match kind {
        "abstract" => (0x58c9da, 0x007e90),
        "info" => (0x79baff, 0x2563bd),
        "todo" => (0x79baff, 0x2563bd),
        "tip" => (0x56d7bd, 0x007b69),
        "success" => (0x70d69d, 0x14824c),
        "question" => (0xf3ce68, 0x936300),
        "warning" => (0xffb359, 0xad5700),
        "failure" => (0xff8686, 0xb92739),
        "danger" => (0xff8686, 0xb92739),
        "bug" => (0xff8686, 0xb92739),
        "example" => (0xc39afa, 0x7842bf),
        "quote" => (0xb6b8c2, 0x595c69),
        _ => (0x79baff, 0x2563bd),
    };
    rgb(if light { bright } else { dark })
}

#[derive(Default)]
pub(super) struct Embeds {
    pub(super) blocks: query_blocks::Blocks,
    pub(super) bases: bases::InlineBases,
    draft_render: Option<Task<()>>,
    viewport: Option<std::rc::Rc<viewport::Page>>,
    pub(super) sources: Arc<vault::ReadingSources>,
    tree: std::sync::Weak<Vault>,
    checking: bool,
}

impl Embeds {
    fn clear_reader(&mut self, path: &str, epoch: &Arc<()>) {
        let bases = std::mem::take(&mut self.bases);
        *self = Self::default();
        if bases.belongs_to(path, epoch) {
            self.bases = bases;
        }
    }
}

pub(super) fn retain_folds(old: &[vault::ReadingLine], new: &mut [vault::ReadingLine]) {
    // Match moved root callouts only when the kind and caption identify
    // exactly one header in both versions. Nested notes have separate owners.
    let mut choices = std::collections::HashMap::new();
    for a in old {
        if a.depth == 0
            && let Some(c) = &a.callout
            && let Some(fold) = c.fold
        {
            choices
                .entry((c.kind, a.text.clone()))
                .and_modify(|v| *v = None)
                .or_insert(Some((fold, 0usize)));
        }
    }
    for b in new.iter() {
        if b.depth == 0
            && let Some(c) = &b.callout
            && c.fold.is_some()
            && let Some(Some((_, count))) = choices.get_mut(&(c.kind, b.text.clone()))
        {
            *count += 1;
        }
    }
    for (i, b) in new.iter_mut().enumerate() {
        if b.depth == 0
            && let Some(c) = &mut b.callout
            && c.fold.is_some()
            && let Some(Some((fold, 1))) = choices.get(&(c.kind, b.text.clone()))
        {
            c.fold = Some(*fold);
            continue;
        }
        let Some(a) = old.get(i) else { continue };
        if a.source_row == b.source_row
            && a.depth == b.depth
            && a.text == b.text
            && let (Some(first), Some(second)) = (&a.callout, &mut b.callout)
            && first.kind == second.kind
            && first.fold.is_some()
            && second.fold.is_some()
        {
            second.fold = first.fold;
        }
    }
}

impl Desk {
    pub(super) fn preview_draft(&mut self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.iter().find(|t| &t.e == editor) else {
            return;
        };
        let path = t.n.path.clone();
        if editor.read(cx).is_composing() {
            return;
        }
        self.invalidate_live_source(&path);
        let mut readers = self.inactive_readers();
        if self.preview() {
            readers.push(PaneTarget::Active);
        }
        for target in readers {
            let (root, embeds) = if target == PaneTarget::Active {
                (&self.tabs[self.active].n.path, &self.embeds)
            } else {
                let Some(p) = target.pane(self) else { continue };
                (&p.state.selected, &p.embeds)
            };
            // A pending render may discover a new nested dependency.
            if (root == &path || embeds.sources.contains(&path) || embeds.draft_render.is_some())
                && let Some(source) = self
                    .tabs
                    .iter()
                    .find(|t| t.n.path == *root)
                    .map(|t| t.e.clone())
            {
                self.render_draft(&source, target, false, cx);
            }
        }
        cx.notify();
    }
    pub(super) fn reading_buffers(&self, root: &str, cx: &App) -> vault::ReadingBuffers {
        let mut buffers = vault::ReadingBuffers::default();
        for t in self.tabs.iter().filter(|t| t.n.path != root) {
            let editor = t.e.read(cx);
            let snapshot = editor.committed_text().clone();
            buffers.insert(&t.n, move || snapshot.to_string());
        }
        buffers
    }
    fn inactive_readers(&self) -> Vec<PaneTarget> {
        self.split
            .iter()
            .filter(|p| p.state.reading)
            .map(|_| PaneTarget::Secondary)
            .chain(
                self.grid
                    .branches
                    .iter()
                    .filter(|(_, p)| p.state.reading)
                    .map(|(_, p)| PaneTarget::Branch(p.mirror.entity_id())),
            )
            .collect()
    }
    fn generation(&self, pane_target: PaneTarget) -> Option<&Arc<vault::ReadingSources>> {
        if pane_target != PaneTarget::Active {
            Some(&pane_target.pane(self)?.embeds.sources)
        } else {
            Some(&self.embeds.sources)
        }
    }
    fn render_draft(
        &mut self,
        editor: &Entity<EditorState>,
        pane_target: PaneTarget,
        refreshed: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(generation) = self.generation(pane_target).cloned() else {
            return;
        };
        let embeds = if pane_target != PaneTarget::Active {
            &mut pane_target.pane_mut(self).unwrap().embeds
        } else {
            &mut self.embeds
        };
        embeds.draft_render = None;
        if editor.read(cx).is_composing() {
            return;
        }
        let editor = editor.clone();
        embeds.draft_render = Some(cx.spawn(async move |this, cx| {
            if !refreshed {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(90))
                    .await;
            }
            let Ok(Some((vault, n, text, buffers))) = this.read_with(cx, |s, cx| {
                let t = s.tabs.iter().find(|t| t.e == editor)?;
                let e = editor.read(cx);
                if e.is_composing() || !Arc::ptr_eq(&generation, s.generation(pane_target)?) {
                    return None;
                }
                Some((
                    s.v.clone(),
                    t.n.clone(),
                    e.value(),
                    s.reading_buffers(&t.n.path, cx),
                ))
            }) else {
                return;
            };
            let content = text.clone();
            let previous = generation.clone();
            let source = vault.clone();
            let revision = n.rev.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    source.reading_with_buffers(n, content.to_string(), Some(&previous), &buffers)
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                if !s
                    .generation(pane_target)
                    .is_some_and(|v| Arc::ptr_eq(&generation, v))
                    || !Arc::ptr_eq(&vault, &s.v)
                    || !s.tabs.iter().any(|t| t.e == editor && t.n.rev == revision)
                    || editor.read(cx).is_composing()
                    || editor.read(cx).value() != text
                {
                    return;
                }
                if let Ok(mut page) = result {
                    if pane_target == PaneTarget::Active {
                        retain_folds(&s.page, &mut page.lines);
                    }
                    let update_index = refreshed || !page.changed_tags.is_empty();
                    s.set_page(page, pane_target, cx);
                    if update_index {
                        s.build_graph(true, cx);
                        if !s.term.is_empty() {
                            s.refresh(cx);
                        }
                    }
                    cx.notify()
                }
            });
        }));
    }
    fn set_page(&mut self, mut page: vault::ReadingPage, pane_target: PaneTarget, cx: &App) {
        let (owner, previous) = if pane_target == PaneTarget::Active {
            (&self.tabs[self.active].n.path, &self.embeds.blocks)
        } else {
            let Some(p) = pane_target.pane(self) else {
                return;
            };
            (&p.state.selected, &p.embeds.blocks)
        };
        let mut embeds = Embeds {
            bases: bases::InlineBases::new(&page.lines, owner, &self.window_epoch),
            viewport: self
                .tabs
                .iter()
                .find(|t| t.n.path == *owner)
                .map(|t| viewport::Page::new(t.e.read(cx).committed_text(), &page.lines)),
            blocks: query_blocks::Blocks::new(
                &page.lines,
                owner,
                previous,
                &self.v,
                &self.workspace.search.excluded,
            ),
            draft_render: None,
            sources: Arc::new(page.sources),
            tree: Arc::downgrade(&self.v),
            checking: false,
        };
        if pane_target != PaneTarget::Active {
            let Some(p) = pane_target.pane_mut(self) else {
                return;
            };
            retain_folds(&p.page, &mut page.lines);
            p.page = page.lines;
            embeds.bases.retain(&mut p.embeds.bases);
            p.embeds = embeds;
        } else {
            self.page = page.lines;
            embeds.bases.retain(&mut self.embeds.bases);
            self.embeds = embeds;
        }
        if let Some(panel) = &mut self.tags {
            for (path, tags) in page.changed_tags {
                panel.update_tags(&path, tags);
            }
        }
    }

    pub(super) fn poll_embeds(&mut self, cx: &mut Context<Self>) {
        self.images(true, cx);
        self.pdf_pages(true, cx);
    }

    pub(super) fn poll_readers(&mut self, cx: &mut Context<Self>) {
        self.poll_bases(cx);
        self.poll_live_notes(true, cx);
        self.poll_page(PaneTarget::Active, cx);
        for target in self.inactive_readers() {
            self.poll_page(target, cx);
        }
    }

    fn poll_page(&mut self, pane_target: PaneTarget, cx: &mut Context<Self>) {
        let vault = self.v.clone();
        let (path, embeds) = if pane_target != PaneTarget::Active {
            let Some(p) = pane_target.pane_mut(self).filter(|p| p.state.reading) else {
                return;
            };
            (&p.state.selected, &mut p.embeds)
        } else {
            let Some(t) = self.tabs.get(self.active).filter(|_| self.preview()) else {
                return;
            };
            (&t.n.path, &mut self.embeds)
        };
        let tree_changed = !embeds.tree.ptr_eq(&Arc::downgrade(&vault));
        if embeds.checking || (!tree_changed && embeds.sources.is_empty()) {
            return;
        }
        let path = path.clone();
        let sources = embeds.sources.clone();
        embeds.checking = true;
        let buffers = self.reading_buffers(&path, cx);
        let job = cx.background_executor().spawn(async move {
            let result = tree_changed || sources.changed_with_buffers(&vault, &buffers);
            (vault, sources, path, result)
        });
        cx.spawn(async move |this, cx| {
            let (vault, sources, path, result) = job.await;
            let _ = this.update(cx, |s, cx| {
                // A navigation, task edit or synchronous reload invalidates this generation.
                let embeds = if pane_target != PaneTarget::Active {
                    let Some(p) = pane_target
                        .pane_mut(s)
                        .filter(|p| p.state.reading && p.state.selected == path)
                    else {
                        return;
                    };
                    &mut p.embeds
                } else {
                    &mut s.embeds
                };
                if !Arc::ptr_eq(&sources, &embeds.sources) {
                    return;
                }
                embeds.checking = false;
                if !result
                    || (pane_target == PaneTarget::Active && !s.preview())
                    || !Arc::ptr_eq(&vault, &s.v)
                {
                    return;
                }
                // A disk-only refresh could discard a draft render queued during
                // the source check. Take the newest editor snapshot instead.
                if let Some(editor) = s
                    .tabs
                    .iter()
                    .find(|t| t.n.path == path)
                    .map(|t| t.e.clone())
                {
                    s.render_draft(&editor, pane_target, true, cx);
                }
            });
        })
        .detach()
    }

    fn open_page(&self, path: &str, cx: &App) -> Result<vault::ReadingPage, String> {
        let tab = self
            .tabs
            .iter()
            .find(|t| t.n.path == path)
            .ok_or("Заметка не открыта")?;
        let editor = tab.e.read(cx);
        let text = editor.committed_text().to_string();
        self.v
            .reading_with_buffers(tab.n.clone(), text, None, &self.reading_buffers(path, cx))
    }
    pub(super) fn reload_other_page(&mut self, cx: &App) {
        self.reload_reader(PaneTarget::Secondary, cx);
    }
    pub(super) fn reload_reader(&mut self, pane_target: PaneTarget, cx: &App) {
        let epoch = self.window_epoch.clone();
        let Some(p) = pane_target.pane_mut(self) else {
            return;
        };

        if p.state.reading {
            let path = p.state.selected.clone();
            match self.open_page(&path, cx) {
                Ok(page) => self.set_page(page, pane_target, cx),
                Err(e) => {
                    let Some(p) = pane_target.pane_mut(self) else {
                        return;
                    };
                    p.state.reading = false;
                    p.embeds = Embeds::default();
                    p.page.clear();
                    self.status = e;
                }
            }
        } else {
            p.embeds.clear_reader(&p.state.selected, &epoch);
            p.page.clear();
        }
    }
    // A copy changes the path of the editor without emitting an input
    // event. Existing embeds of the original must stop using that buffer.
    pub(super) fn refresh_after_copy(
        &mut self,
        original: &str,
        copy: &str,
        cx: &mut Context<Self>,
    ) {
        let affected = |root: &str, embeds: &Embeds| {
            root == copy || embeds.sources.contains(original) || embeds.draft_render.is_some()
        };
        for target in self.inactive_readers() {
            if target
                .pane(self)
                .is_some_and(|p| affected(&p.state.selected, &p.embeds))
            {
                self.reload_reader(target, cx);
            }
        }
        if self.preview()
            && self
                .tabs
                .get(self.active)
                .is_some_and(|t| affected(&t.n.path, &self.embeds))
        {
            let previous = std::mem::take(&mut self.page);
            self.reload_active_reader(cx);
            if self.tabs[self.active].n.path != copy {
                retain_folds(&previous, &mut self.page);
            }
        }
        self.invalidate_live_source(original);
        self.poll_live_notes(false, cx);
        cx.notify();
    }
    pub(super) fn reload_page(&mut self, cx: &App) {
        self.reload_inactive_readers(cx);
        self.reload_active_reader(cx);
    }

    pub(super) fn reload_inactive_readers(&mut self, cx: &App) {
        self.reload_other_page(cx);
        for i in 0..self.grid.branches.len() {
            let p = &self.grid.branches[i].1;
            if p.state.reading {
                self.reload_reader(PaneTarget::Branch(p.mirror.entity_id()), cx);
            }
        }
    }
    fn reload_active_reader(&mut self, cx: &App) {
        self.page.clear();
        if self.preview()
            && let Some(t) = self.tabs.get(self.active)
        {
            match self.open_page(&t.n.path, cx) {
                Ok(page) => self.set_page(page, PaneTarget::Active, cx),
                Err(e) => {
                    self.tabs[self.active].reading = false;
                    self.embeds = Embeds::default();
                    self.status = e
                }
            }
        } else if let Some(t) = self.tabs.get(self.active) {
            self.embeds.clear_reader(&t.n.path, &self.window_epoch);
        } else {
            self.embeds = Embeds::default();
        }
    }
    pub(super) fn change_task(
        &mut self,
        task: vault::Task,
        history: Option<bool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sync(w, cx) {
            return;
        }
        match self.v.toggle_task(&task) {
            Ok(next) => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.outline.clear_restore()
                }
                self.live_task_origin = self
                    .tabs
                    .get(self.active)
                    .filter(|_| !self.preview())
                    .map(|t| (t.e.entity_id(), t.e.read(cx).text().clone()));
                if history == Some(false) {
                    self.undo_task = None;
                    self.redo_task = Some(next)
                } else {
                    self.undo_task = Some(next);
                    self.redo_task = None
                }
                if let Some(t) = self.tabs.iter_mut().find(|t| t.n.path == task.path)
                    && let Ok(n) = self.v.read(&task.path)
                {
                    t.e.update(cx, |e, cx| reload::replace(e, &t.n.text, &n.text, w, cx));
                    t.n = n;
                }
                self.status = format!("Задача обновлена · {}", task.path);
                self.refresh(cx);
            }
            Err(e) => self.status = e,
        }
        self.refresh_live_task();
        let previous = std::mem::take(&mut self.page);
        self.reload_page(cx);
        retain_folds(&previous, &mut self.page);
    }
    pub(super) fn fold_callout(
        &mut self,
        i: usize,
        pane_target: PaneTarget,
        cx: &mut Context<Self>,
    ) {
        let rows = if pane_target != PaneTarget::Active {
            let Some(p) = pane_target.pane_mut(self) else {
                return;
            };
            &mut p.page
        } else {
            &mut self.page
        };
        if let Some(state) = rows
            .get_mut(i)
            .and_then(|l| l.callout.as_mut())
            .and_then(|c| c.fold.as_mut())
        {
            *state = !*state;
            cx.notify();
        }
    }
    pub(super) fn focus_reader(
        &mut self,
        target: PaneTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if target == PaneTarget::Active {
            return true;
        }
        let Some(p) = target.pane(self).filter(|p| p.state.reading) else {
            return false;
        };
        let path = p.state.selected.clone();
        target.focus(self, w, cx)
            && self.preview()
            && self.tabs.get(self.active).is_some_and(|t| t.n.path == path)
    }
    pub(super) fn styled_range(
        &self,
        line: &vault::ReadingLine,
        range: std::ops::Range<usize>,
    ) -> StyledText {
        let hover = self.selected();
        let style = HighlightStyle {
            color: Some(self.accent().into()),
            underline: line.table.is_some().then_some(UnderlineStyle {
                thickness: px(1.),
                color: None,
                wavy: false,
            }),
            background_color: Some(hover.into()),
            ..Default::default()
        };
        let skip = range.start;
        let visible = &line.spans[line.spans.partition_point(|(r, _)| r.end <= range.start)
            ..line.spans.partition_point(|(r, _)| r.start < range.end)];
        let offset = |r: &std::ops::Range<usize>| r.start - skip..r.end - skip;
        let formats = line
            .formats
            .iter()
            .skip(line.formats.partition_point(|(r, _)| r.end <= range.start))
            .take_while(|(r, _)| r.start < range.end)
            .map(|(r, f)| {
                let style = format_style(*f, self.appearance.light);
                (offset(r), style)
            });
        StyledText::new(line.text[range.clone()].to_string()).with_highlights(combine_highlights(
            formats,
            visible.iter().map(|(r, a)| {
                (
                    offset(r),
                    HighlightStyle {
                        background_color: if matches!(a, vault::Inline::Tag(_)) {
                            style.background_color
                        } else {
                            None
                        },
                        ..style
                    },
                )
            }),
        ))
    }
    fn inline_text(
        &self,
        line: &vault::ReadingLine,
        range: std::ops::Range<usize>,
        mixed: bool,
        pane_target: PaneTarget,
        cx: &Context<Self>,
    ) -> AnyElement {
        let skip = range.start;
        let visible = &line.spans[line.spans.partition_point(|(r, _)| r.end <= range.start)
            ..line.spans.partition_point(|(r, _)| r.start < range.end)];
        let offset = |r: &std::ops::Range<usize>| r.start - skip..r.end - skip;
        let text = self.styled_range(line, range.clone());
        let layout = text.layout().clone();
        #[cfg(test)]
        if line.table.is_some() && !visible.is_empty() && &line.text[range.clone()] == "сюда" {
            crate::smoke::TABLE_LAYOUT.with_borrow_mut(|slot| *slot = Some(layout.clone()));
        }
        #[cfg(test)]
        if let Some((r, vault::Inline::Return(..))) = visible.first() {
            crate::smoke::RETURN_LAYOUT
                .with_borrow_mut(|slot| *slot = Some((layout.clone(), offset(r).start)));
        }
        let spans = visible.iter().map(|(r, _)| offset(r)).collect::<Vec<_>>();
        let hit = move |point| {
            let ix = layout.index_for_position(point).ok()?;
            spans.iter().position(|r| r.contains(&ix))
        };
        let names = visible.iter().map(|(_, a)| a.clone()).collect::<Vec<_>>();
        let hover_hit = hit.clone();
        let get_link = hit.clone();
        let actions = names.clone();
        let cursor = canvas(
            |bounds, w, _| w.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, box_id, w, _| {
                if box_id.is_hovered(w) && hover_hit(w.mouse_position()).is_some() {
                    w.set_cursor_style(CursorStyle::PointingHand, &box_id);
                }
            },
        )
        .absolute()
        .inset_0();
        // Handle both halves of a fast click even when no frame separates them.
        let label = div()
            .id(("inline", range.start))
            .relative()
            .when(!mixed, |s| s.flex_1())
            .max_w_full()
            .min_w_0()
            .child(text)
            .child(cursor)
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if let Some(ix) = get_link(e.position)
                    && let vault::Inline::Link { from, target } = &actions[ix]
                {
                    s.hover_target(
                        vault::PreviewTarget::Link(from.clone(), target.clone()),
                        e,
                        cx,
                    )
                }
            }))
            .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                let Some(index) = hit(event.position()) else {
                    return;
                };
                if let ClickEvent::Mouse(mouse) = event
                    && hit(mouse.down.position) != Some(index)
                {
                    return;
                }
                cx.stop_propagation();
                if !s.focus_reader(pane_target, w, cx) {
                    return;
                }
                match &names[index] {
                    vault::Inline::Footnote(i) => s.follow_footnote(*i, w, cx),
                    vault::Inline::Return(_, row) => s.jump_in_mode(*row, w, cx),
                    vault::Inline::Formula(_) | vault::Inline::Picture(_) => {
                        unreachable!("picture split before text layout")
                    }
                    vault::Inline::Tag(name) => {
                        s.select_tag(name, event.modifiers().control, w, cx)
                    }
                    vault::Inline::Link { from, target } => {
                        let m = event.modifiers();
                        if m.control
                            && m.alt
                            && m.shift
                            && let [path] = s.v.link_targets(from, target).as_slice()
                        {
                            s.open_in_window(path.clone(), w, cx)
                        } else {
                            s.action(Cmd::Link(from.clone(), target.clone()), w, cx)
                        }
                    }
                }
            }));

        label.into_any_element()
    }
    fn note_picture(
        &self,
        pic: &vault::Picture,
        id: (&'static str, usize),
        pane_target: PaneTarget,
        cx: &Context<Self>,
    ) -> AnyElement {
        let path = pic.path.clone();
        let image = div()
            .id(id)
            .max_w_full()
            .cursor_pointer()
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                if s.focus_reader(pane_target, w, cx) {
                    s.show_picture(Some(path.clone()), w, cx)
                }
            }))
            .child(self.pictures.view(pic));
        #[cfg(all(windows, test))]
        let image = image.when(
            pane_target == PaneTarget::Secondary && self.pictures.dimensions(&pic.path).is_some(),
            |d| {
                let path = pic.path.clone();
                d.relative().child(
                    canvas(
                        move |b, _, _| {
                            crate::smoke::READING_IMAGE.with(|target| {
                                let mut target = target.borrow_mut();
                                if target.0 == path {
                                    target.1 = Some(b.center());
                                }
                            })
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            },
        );
        image.into_any_element()
    }
    fn inline_flow(
        &self,
        line: &vault::ReadingLine,
        range: std::ops::Range<usize>,
        pane_target: PaneTarget,
        cx: &Context<Self>,
    ) -> AnyElement {
        let skip = range.start;
        let end = range.end;
        let mut start = skip;
        let mut flow = div().flex().flex_wrap().items_center().min_w_0().flex_1();
        for (range, action) in line
            .spans
            .iter()
            .skip(line.spans.partition_point(|(r, _)| r.end <= skip))
            .take_while(|(r, _)| r.start < end)
        {
            if let vault::Inline::Formula(key) = action {
                if start < range.start {
                    flow = flow.child(self.inline_text(
                        line,
                        start..range.start,
                        true,
                        pane_target,
                        cx,
                    ));
                }
                flow = flow.child(self.figures.view(key).unwrap_or_else(|| {
                    div()
                        .child(line.text[range.clone()].to_owned())
                        .into_any_element()
                }));
                start = range.end;
                continue;
            }
            let vault::Inline::Picture(pic) = action else {
                continue;
            };
            if start < range.start {
                flow =
                    flow.child(self.inline_text(line, start..range.start, true, pane_target, cx));
            }
            flow = flow.child(self.note_picture(
                pic,
                ("inline-picture", range.start),
                pane_target,
                cx,
            ));
            start = range.end;
        }
        if start == skip {
            self.inline_text(line, skip..end, false, pane_target, cx)
        } else {
            if start < end {
                flow = flow.child(self.inline_text(line, start..end, true, pane_target, cx));
            }
            flow.into_any_element()
        }
    }

    fn table_row(
        &self,
        line: &vault::ReadingLine,
        table: &vault::ReadingRow,
        i: usize,
        pane_target: PaneTarget,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        use vault::ColumnAlignment;
        let row = &table.original;
        let heading = row.row == row.header;
        let stroke = rgb(if self.appearance.light {
            0xd6d2df
        } else {
            0x47454f
        });
        let mut grid = div()
            .id(("markdown-table", i))
            .flex()
            .w_full()
            .min_w_0()
            .border_l_1()
            .border_b_1()
            .border_color(stroke)
            .when(heading, |d| {
                d.border_t_1()
                    .bg(rgb(if self.appearance.light {
                        0xf0edf6
                    } else {
                        0x2d2b34
                    }))
                    .font_weight(FontWeight::SEMIBOLD)
            });
        for (j, range) in table.cells.iter().enumerate() {
            let align = row.align[j];
            let mut cell = div()
                .id(("cell", j))
                .flex_1()
                .min_w_0()
                .px_2()
                .py_1()
                .border_r_1()
                .border_color(stroke)
                .overflow_hidden()
                .flex()
                .when(align == ColumnAlignment::Right, |c| c.justify_end())
                .when(align == ColumnAlignment::Center, |c| c.justify_center());
            if !range.is_empty() {
                cell = cell.child(div().max_w_full().min_w_0().child(self.inline_flow(
                    line,
                    range.clone(),
                    pane_target,
                    cx,
                )));
            } else {
                cell = cell.child(" ");
            }
            if line.depth == 0 {
                let line_number = line.source_row;
                let raw = table.raw.clone();
                let source = row.source.clone();
                let target = row.cells[j].clone();
                let generation = self.generation(pane_target).cloned();
                cell = cell.on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                    if !matches!(event,ClickEvent::Mouse(m) if m.down.click_count==2)
                        || !generation
                            .as_ref()
                            .zip(s.generation(pane_target))
                            .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
                    {
                        return;
                    }
                    cx.stop_propagation();
                    if !s.focus_reader(pane_target, w, cx) {
                        return;
                    }
                    let Some(t) = s.tabs.get(s.active) else {
                        return;
                    };
                    let e = t.e.read(cx);
                    let text = e.value();
                    if e.is_composing() || text.get(source.clone()) != Some(raw.as_ref()) {
                        return;
                    }
                    let Some(selection) = vault::cell_content(&text, target.clone()) else {
                        return;
                    };
                    s.action(Cmd::Jump(line_number), w, cx);
                    if let Some(t) = s.tabs.get(s.active) {
                        t.e.update(cx, |e, cx| e.set_selected_range(selection, cx));
                    }
                }));
            }
            grid = grid.child(cell);
        }
        grid
    }

    pub(super) fn reading_view(
        &self,
        pane_target: PaneTarget,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let (rows, scroll, map) = if pane_target != PaneTarget::Active {
            let p = pane_target.pane(self).unwrap();
            (&p.page, &p.scroll, &p.embeds.viewport)
        } else {
            (
                &self.page,
                &self.tabs[self.active].reading_scroll,
                &self.embeds.viewport,
            )
        };
        let hover = self.selected();
        let mut page = scroll
            .attach(div(), map)
            .id(if pane_target != PaneTarget::Active {
                "other-page"
            } else {
                "page"
            })
            .size_full()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .when(pane_target != PaneTarget::Active, |d| {
                d.on_click(cx.listener(move |s, _, w, cx| {
                    s.focus_reader(pane_target, w, cx);
                }))
            });
        let mut query_tail = false;
        let mut hidden = vec![false; rows.len()];
        let mut levels = vec![0usize; rows.len()];
        for (i, line) in rows.iter().enumerate() {
            if let Some(code) = &line.code {
                if let Some(header) = &code.header {
                    query_tail = (self.workspace.bases && line.base.is_some()
                        || self.workspace.search_enabled && header.language == "query"
                        || header
                            .diagram
                            .as_ref()
                            .is_some_and(|f| self.figures.ready(f)))
                        && !code.last
                } else if query_tail {
                    query_tail = !code.last;
                    page = page.child(div().h(px(0.)));
                    continue;
                }
            }
            if let Some(p) = line.parent_callout {
                levels[i] = levels[p] + 1;
                hidden[i] = hidden[p]
                    || rows[p]
                        .callout
                        .as_ref()
                        .is_some_and(|c| c.fold == Some(true));
                if hidden[i] {
                    // Preserve the scroll handle's source-to-child indices for fragment jumps.
                    page = page.child(div().h(px(0.)));
                    continue;
                }
            }
            let header = line.callout.as_ref();
            let block =
                header.or_else(|| line.parent_callout.and_then(|p| rows[p].callout.as_ref()));
            let level = levels[i].saturating_sub(usize::from(header.is_none()));
            let indent = px(14. * line.depth as f32 + 18. * level.min(10) as f32);
            let color = callout_color(block.map_or("", |c| c.kind), self.appearance.light);
            let base = div()
                .ml(indent)
                .when(line.depth > 0, |s| {
                    s.border_l_2().border_color(rgb(0x67547b))
                })
                .when(block.is_some(), |s| {
                    s.bg(Rgba { a: 0.10, ..color })
                        .border_l_2()
                        .border_color(color)
                });
            if self.workspace.bases && line.base.is_some() {
                page = page.child(base.p_2().child(self.inline_base(pane_target, i, cx)));
                continue;
            }
            if let Some(table) = &line.table {
                page = page.child(base.px_2().min_w_0().child(self.table_row(
                    line,
                    table,
                    i,
                    pane_target,
                    cx,
                )));
                continue;
            }
            if let Some(t) = &line.pdf {
                page = page.child(base.p_2().child(self.pdf_inline(t, i, cx)));
                continue;
            }
            if let Some(picture) = &line.picture {
                page = page.child(base.py_1().px_2().child(self.note_picture(
                    picture,
                    ("picture", i),
                    pane_target,
                    cx,
                )));
                continue;
            }
            if let Some(code) = &line.code {
                let mut row = base
                    .id(("code", i))
                    .px_3()
                    .bg(self.panel())
                    .when(code.last, |s| s.pb_2().rounded_b_md());
                if let Some(header) = &code.header {
                    let contents = header.contents.clone();
                    let language = if self.workspace.search_enabled && header.language == "query" {
                        format!(
                            "Поиск · {}",
                            header
                                .contents
                                .trim()
                                .chars()
                                .take(100)
                                .collect::<String>()
                                .replace(['\n', '\r'], " ")
                        )
                    } else if header.language.is_empty() {
                        "Код".to_owned()
                    } else {
                        header.language.clone()
                    };
                    row = row.rounded_t_md().child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .py_2()
                            .gap_2()
                            .text_sm()
                            .text_color(self.accent())
                            .child(div().min_w_0().truncate().child(language))
                            .child(
                                div()
                                    .id(("copy-code", i))
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .rounded_sm()
                                    .px_2()
                                    .hover(|s| s.bg(hover))
                                    .child("Копировать")
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        cx.stop_propagation();
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            contents.to_string(),
                                        ));
                                        s.status = "Код скопирован".into();
                                        cx.notify();
                                    })),
                            ),
                    );
                    if let Some(view) = header.diagram.as_ref().and_then(|f| self.figures.view(f)) {
                        page = page.child(row.rounded_b_md().pb_2().child(view));
                        continue;
                    }
                    if self.workspace.search_enabled && header.language == "query" {
                        page = page.child(row.rounded_b_md().child(self.query_view(
                            pane_target,
                            i,
                            cx,
                        )));
                        continue;
                    }
                }
                page = page.child(
                    row.child(
                        div()
                            .font_family("Consolas")
                            .text_size(px(15.))
                            .line_height(px(22.))
                            .min_h(px(22.))
                            .child(line.text.clone()),
                    ),
                );
                continue;
            }
            let row = base
                .id(("paragraph", i))
                .px_2()
                .py_1()
                .when_some(header, |s, h| {
                    s.flex()
                        .items_center()
                        .gap_2()
                        .py_2()
                        .text_color(color)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(
                            div()
                                .w(px(18.))
                                .text_center()
                                .child(vault::callout_icon(h.kind).to_string()),
                        )
                        .when_some(h.fold, |s, closed| {
                            s.cursor_pointer()
                                .child(if closed { "▸" } else { "▾" })
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    cx.stop_propagation();
                                    s.fold_callout(i, pane_target, cx)
                                }))
                        })
                })
                .when(line.heading, |s| {
                    let size = match line.heading_level {
                        1 => 26.,
                        2 => 23.,
                        3 => 20.,
                        4 => 18.,
                        _ => 16.,
                    };
                    s.text_size(px(size))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(self.accent())
                });
            if !line.spans.is_empty() || line.task.is_some() || !line.formats.is_empty() {
                let skip = if line.task.is_some() {
                    "☐  ".len()
                } else {
                    0
                };
                let label = self.inline_flow(line, skip..line.text.len(), pane_target, cx);
                let row = row.when_some(line.task.clone(), |r, task| {
                    r.flex().items_start().child(
                        div()
                            .id(("task", i))
                            .w(px(23.))
                            .flex_shrink_0()
                            .cursor_pointer()
                            .child(if task.done { "☑" } else { "☐" })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                if !s.focus_reader(pane_target, w, cx) {
                                    return;
                                }
                                s.action(Cmd::ToggleTask(task.clone()), w, cx)
                            })),
                    )
                });
                page = page.child(row.child(label));
                continue;
            }
            page = page.child(row.child(line.text.clone()));
        }
        let path = if pane_target == PaneTarget::Active {
            &self.tabs[self.active].n.path
        } else {
            &pane_target.pane(self).unwrap().state.selected
        };
        if let Some(owner) = self.document_owner(path)
            && let Some(panel) = self.document_panel(owner, cx)
        {
            page = page.child(panel);
        }
        page
    }
    pub(super) fn search_view(&self, cx: &Context<Self>) -> impl IntoElement {
        let hover = self.selected();
        let mut view = div()
            .flex()
            .flex_col()
            .gap_1()
            .text_xs()
            .child(self.search_controls(cx));
        if let Some(results) = self.results.as_ref().or(self.partial_results.as_ref()) {
            if let Some(error) = results.error {
                return view.child(div().py_2().child(error));
            }
            let prefix = if self.results.is_some() {
                ""
            } else {
                "Поиск… · "
            };
            view = view.child(div().py_2().text_color(self.accent()).child(format!(
                "{prefix}Совпадений {} · Файлов {}",
                results.total, results.files
            )));
            if self.workspace.search.explain {
                view = view.child(div().py_1().child(results.explanation.clone()))
            }
            for (i, g) in results.groups.iter().enumerate() {
                view = view.child(self.btn(
                    100 + i,
                    format!("{}  ·  {}", g.path.trim_end_matches(".md"), g.count),
                    Cmd::Open(g.path.clone()),
                    cx,
                ));
                if self.workspace.search.collapsed {
                    continue;
                }
                for (j, h) in g.lines.iter().enumerate() {
                    let path = g.path.clone();
                    let row = h.row;
                    let hit = h.clone();
                    let preview_path = path.clone();
                    let label = format!("{}{}{}", h.before, h.matched, h.after);
                    let range = h.before.len()..h.before.len() + h.matched.len();
                    let text = StyledText::new(label).with_highlights([(
                        range,
                        HighlightStyle {
                            background_color: Some(
                                if self.appearance.light {
                                    rgb(0xe4c6ff)
                                } else {
                                    rgb(0x684980)
                                }
                                .into(),
                            ),
                            ..Default::default()
                        },
                    )]);
                    view = view.child(
                        div()
                            .id(("result", i * 8 + j))
                            // Keep keyboard focus until the Canvas revision passes validation.
                            .when(hit.canvas.is_some(), |d| {
                                d.on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                            })
                            .map(|d| {
                                #[cfg(all(test, windows))]
                                let d = smoke::toolbar_point(d, 197000 + i * 8 + j);
                                d
                            })
                            .on_mouse_move(cx.listener(move |s, e, _, cx| {
                                if !s.v.contains_note(&preview_path) {
                                    return;
                                }
                                s.hover_target(
                                    vault::PreviewTarget::File(preview_path.clone(), Some(row)),
                                    e,
                                    cx,
                                )
                            }))
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .child(text)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if hit.canvas.is_some() {
                                    s.open_canvas_match(path.clone(), &hit, None, w, cx);
                                    return;
                                }
                                s.open_hit(path.clone(), hit.clone(), w, cx);
                            })),
                    )
                }
            }
        } else {
            view = view.child("Поиск…")
        }
        view
    }
}
