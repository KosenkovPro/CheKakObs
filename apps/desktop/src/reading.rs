use super::*;
pub(crate) mod callout_icons;
pub(crate) mod code;
pub(crate) mod colors;
pub(crate) mod find;
pub(crate) mod fold_control;
mod folds;
pub(crate) mod inline_code;
mod link_lines;
pub(crate) mod lists;
pub(crate) mod metadata;
pub(crate) mod selection;
pub(crate) mod tables;
pub(crate) mod task_box;
mod task_history;
pub(crate) use task_history::TaskTrail;
pub(super) mod source;
pub(super) mod viewport;
pub(super) use viewport::Viewport;

pub(super) fn format_style(f: vault::Format, light: bool) -> HighlightStyle {
    format_with_weight(f, light, FontWeight(colors::tasks(light).body_weight()))
}

pub(super) fn format_with_weight(
    f: vault::Format,
    light: bool,
    parent: FontWeight,
) -> HighlightStyle {
    use vault::Format;
    let mut style = HighlightStyle::default();
    match f {
        Format::Strong => {
            style.font_weight = Some(colors::strong_weight(light, parent));
            style.color = colors::get(light, "--bold-color").map(Into::into);
        }
        Format::Emphasis => {
            style.font_style = Some(FontStyle::Italic);
            style.color = colors::get(light, "--italic-color").map(Into::into);
        }
        Format::Strike => {
            style.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.),
                color: None,
            })
        }
        Format::Highlight => {
            style.background_color = Some(
                colors::color(
                    light,
                    "--text-highlight-bg",
                    rgb(if light { 0xffec94 } else { 0x65521b }),
                )
                .into(),
            )
        }
        Format::Code => {
            style.color = colors::get(light, "--code-normal").map(Into::into);
            style.background_color = Some(
                colors::color(
                    light,
                    "--code-background",
                    rgb(if light { 0xddd4ef } else { 0x414044 }),
                )
                .into(),
            )
        }
    }
    style
}

pub(super) fn rule_color(light: bool) -> Rgba {
    colors::color(
        light,
        "--hr-color",
        rgb(if light { 0xd7d7de } else { 0x42424d }),
    )
}

pub(super) fn callout_color(kind: &str, identifier: &str, light: bool) -> Rgba {
    if let Some(color) = colors::callout(light, identifier) {
        return color;
    }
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
    tables: tables::Cache,
    code: code::Blocks,
    pub(super) syntax_requested: std::cell::Cell<bool>,
    pub(super) blocks: query_blocks::Blocks,
    pub(super) bases: bases::InlineBases,
    draft_render: Option<Task<()>>,
    viewport: Option<std::rc::Rc<viewport::Page>>,
    pub(super) sources: Arc<vault::ReadingSources>,
    pub(super) root_revision: String,
    tree: std::sync::Weak<Vault>,
    selection_session: std::sync::Weak<()>,
    checking: bool,
}

impl Embeds {
    pub(crate) fn media_ready(&self, t: &Tab, cx: &App) -> bool {
        self.draft_render.is_none()
            && self
                .viewport
                .as_ref()
                .is_some_and(|p| p.matches_source(t.e.read(cx).committed_text()))
    }

    pub(crate) fn split_ready(&self, field: &EditorState) -> bool {
        self.draft_render.is_none()
            && self.viewport.as_ref().is_some_and(|page| {
                page.matches_source(field.committed_text())
                    || &page.source == field.committed_text()
            })
    }

    fn clear_reader(&mut self, path: &str, epoch: &Arc<()>) {
        let bases = std::mem::take(&mut self.bases);
        *self = Self::default();
        if bases.belongs_to(path, epoch) {
            self.bases = bases;
        }
    }
}

pub(crate) fn linked_picture_cmd(link: &Option<(String, String)>, m: Modifiers) -> Option<Cmd> {
    let (from, target) = link.as_ref()?;
    if m.alt && !m.control && !m.platform && !m.shift {
        return None;
    }
    Some(Cmd::clicked_link(from.clone(), target.clone(), m, false))
}

pub(super) fn retain_folds(old: &[vault::ReadingLine], new: &mut [vault::ReadingLine]) {
    code::prepare_folds(new);
    if old.is_empty() || new.is_empty() || lists::retain_reflow(old, new) {
        return;
    }
    for (from, to) in lists::fold_pairs(old, new) {
        let a = &old[from];
        let b = &mut new[to];
        lists::retain_fold(a, b);
        if let (Some(first), Some(second)) = (&a.callout, &mut b.callout)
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
        for t in self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .filter(|t| t.n.path != root)
        {
            let editor = t.e.read(cx);
            let snapshot = editor.committed_text().clone();
            buffers.insert(&t.n, move || snapshot.to_string());
        }
        buffers
    }
    pub(crate) fn split_note(
        &self,
        target: PaneTarget,
        cx: &App,
    ) -> Result<(&Tab, &groups::Pane), &'static str> {
        let pane = target
            .pane(self)
            .filter(|p| p.file.is_none() && !p.state.empty_tabs.contains(&true))
            .ok_or("Pane changed")?;
        let tab = self
            .tabs
            .iter()
            .find(|t| t.n.path == pane.state.selected)
            .ok_or("Note changed")?;
        let editor = pane.mirror.read(cx);
        let writer = tab.e.read(cx);
        if tab.opening
            || tab.conflict.is_some()
            || editor.is_composing()
            || writer.is_composing()
            || editor.text() != writer.committed_text()
        {
            return Err("Wait for pane refresh");
        }
        if pane.state.reading && !pane.embeds.split_ready(editor) {
            return Err("Wait for reader refresh");
        }
        Ok((tab, pane))
    }

    pub(crate) fn reveal_note_row(
        &mut self,
        pane: PaneTarget,
        row: usize,
    ) -> Result<(), &'static str> {
        let (page, scroll) = if pane == PaneTarget::Active {
            (&mut self.page, &self.tabs[self.active].reading_scroll)
        } else {
            let p = pane.pane_mut(self).ok_or("Pane changed")?;
            (&mut p.page, &p.scroll)
        };
        Self::reveal_reading_row(page, row);
        scroll.remember_folds(page);
        scroll.scroll_to_top_of_item(row);
        Ok(())
    }

    pub(crate) fn current_link_origin(
        &self,
        root: &str,
        from: &str,
        sources: &vault::ReadingSources,
        cx: &App,
    ) -> bool {
        if root == from {
            return true;
        }
        let mut buffers = vault::ReadingBuffers::default();
        if let Some(t) = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .find(|t| t.n.path == from)
        {
            let e = t.e.read(cx);
            if t.opening || t.conflict.is_some() || e.is_composing() {
                return false;
            }
            let source = e.committed_text().clone();
            buffers.insert(&t.n, move || source.to_string());
        }
        sources.matches_origin(from, &self.v, &buffers)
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
    pub(super) fn generation(
        &self,
        pane_target: PaneTarget,
    ) -> Option<&Arc<vault::ReadingSources>> {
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
                    s.page_buffers(&t.n.path, cx),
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
                    if page.sources.strict_line_breaks != s.workspace.strict_line_breaks
                        || page.sources.folding != s.workspace.folding()
                    {
                        return;
                    }
                    if pane_target == PaneTarget::Active
                        && s.embeds
                            .selection_session
                            .ptr_eq(&Arc::downgrade(&s.vault_session))
                    {
                        retain_folds(&s.page, &mut page.lines);
                    }
                    let update_index = refreshed || !page.changed_tags.is_empty();
                    s.set_page(page, pane_target, cx);
                    if update_index {
                        s.refresh_visible_graphs(cx);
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
        code::prepare_folds(&mut page.lines);
        let mut embeds = Embeds {
            tables: Default::default(),
            code: Default::default(),
            syntax_requested: Default::default(),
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
            root_revision: page.root_revision,
            tree: Arc::downgrade(&self.v),
            selection_session: Arc::downgrade(&self.vault_session),
            checking: false,
        };
        let (selection, previous, old) = if let Some(p) = pane_target.pane(self) {
            if p.embeds.selection_session.ptr_eq(&embeds.selection_session) {
                retain_folds(&p.page, &mut page.lines);
            }
            p.scroll
                .install_folds(&embeds.sources, &embeds.root_revision, &mut page.lines);
            (&p.selection, &p.page, &p.embeds)
        } else {
            self.tabs[self.active].reading_scroll.install_folds(
                &embeds.sources,
                &embeds.root_revision,
                &mut page.lines,
            );
            (&self.reader_selection, &self.page, &self.embeds)
        };
        let restored = if old.bases.belongs_to(owner, &self.window_epoch)
            // An unrelated file can invalidate the tree without changing
            // this selection. Revalidate each selected row in the new page.
            && old.selection_session.ptr_eq(&embeds.selection_session)
            && old.root_revision == embeds.root_revision
        {
            self.refreshed_selection(
                selection,
                &old.sources,
                previous,
                &embeds.sources,
                &page.lines,
            )
        } else {
            None
        };
        if pane_target != PaneTarget::Active {
            let Some(p) = pane_target.pane_mut(self) else {
                return;
            };
            if let Some(selection) = restored {
                p.selection = selection;
            }
            p.page = page.lines;
            embeds.bases.retain(&mut p.embeds.bases);
            p.embeds = embeds;
        } else {
            if let Some(selection) = restored {
                self.reader_selection = selection;
            }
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

    pub(super) fn reflow_readers(&mut self, cx: &mut Context<Self>) {
        self.poll_live_notes(false, cx);
        self.poll_window_readers(cx);
        let mut targets = self.inactive_readers();
        if self.preview() {
            targets.push(PaneTarget::Active);
        }
        for target in targets {
            let path = if target == PaneTarget::Active {
                self.tabs.get(self.active).map(|t| &t.n.path)
            } else {
                target.pane(self).map(|p| &p.state.selected)
            };
            if let Some(editor) = self
                .tabs
                .iter()
                .find(|t| Some(&t.n.path) == path)
                .map(|t| t.e.clone())
            {
                self.render_draft(&editor, target, false, cx);
            }
        }
    }

    pub(crate) fn page_buffers(&self, path: &str, cx: &App) -> vault::ReadingBuffers {
        self.reading_buffers(path, cx)
            .with_strict_line_breaks(self.workspace.strict_line_breaks)
            .with_folding(self.workspace.folding())
    }

    pub(super) fn poll_readers(&mut self, cx: &mut Context<Self>) {
        self.poll_window_readers(cx);
        self.poll_bases(cx);
        self.poll_live_notes(true, cx);
        self.poll_page(PaneTarget::Active, cx);
        for target in self.inactive_readers() {
            self.poll_page(target, cx);
        }
    }

    fn poll_page(&mut self, pane_target: PaneTarget, cx: &mut Context<Self>) {
        let vault = self.v.clone();
        let strict = self.workspace.strict_line_breaks;
        let folding = self.workspace.folding();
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
        let tree_changed = !embeds.tree.ptr_eq(&Arc::downgrade(&vault))
            || strict != embeds.sources.strict_line_breaks
            || folding != embeds.sources.folding;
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
            .reading_with_buffers(tab.n.clone(), text, None, &self.page_buffers(path, cx))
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
                self.remember_reader_folds(PaneTarget::Active);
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
    pub(super) fn refresh_reading(&mut self, target: PaneTarget, cx: &mut Context<Self>) {
        if self.review.is_some() || self.move_progress.is_some() {
            return;
        }
        let path = if target == PaneTarget::Active {
            let Some(t) = self
                .visible_note()
                .filter(|t| t.reading || t.popout.is_some())
            else {
                return;
            };
            &t.n.path
        } else {
            let Some(p) = target
                .pane(self)
                .filter(|p| p.state.reading && p.file.is_none())
            else {
                return;
            };
            &p.state.selected
        };
        if !self
            .tabs
            .iter()
            .any(|t| t.n.path == *path && !t.opening && !t.e.read(cx).is_composing())
        {
            return;
        }
        match self.open_page(path, cx) {
            Ok(mut page) => {
                if target == PaneTarget::Active
                    && self
                        .embeds
                        .selection_session
                        .ptr_eq(&Arc::downgrade(&self.vault_session))
                {
                    retain_folds(&self.page, &mut page.lines);
                }
                self.set_page(page, target, cx);
            }
            Err(message) => self.status = message,
        }
        cx.notify();
    }

    pub(super) fn refresh_note_readers(&mut self, cx: &App) {
        self.reload_inactive_readers(cx);
        self.load_active_reader(true, cx);
    }

    pub(super) fn reload_active_reader(&mut self, cx: &App) {
        self.load_active_reader(false, cx);
    }

    fn load_active_reader(&mut self, refresh: bool, cx: &App) {
        // A task shortcut belongs to the mode where the user clicked the task.
        if self.preview() != self.live_task_origin.is_none() {
            self.task_trail = Default::default();
            self.live_task_origin = None;
        }
        if !refresh || !self.preview() {
            self.page.clear();
        }
        if self.preview()
            && let Some(t) = self.tabs.get(self.active)
        {
            match self.open_page(&t.n.path, cx) {
                Ok(mut page) => {
                    if refresh
                        && self.embeds.bases.belongs_to(&t.n.path, &self.window_epoch)
                        && self
                            .embeds
                            .selection_session
                            .ptr_eq(&Arc::downgrade(&self.vault_session))
                    {
                        retain_folds(&self.page, &mut page.lines);
                    }
                    self.set_page(page, PaneTarget::Active, cx);
                }
                Err(e) => {
                    self.page.clear();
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
    pub(crate) fn remember_reader_folds(&self, target: PaneTarget) {
        if let Some(p) = target.pane(self) {
            p.scroll.remember_folds(&p.page);
        } else if target == PaneTarget::Active
            && let Some(t) = self.tabs.get(self.active)
        {
            t.reading_scroll.remember_folds(&self.page);
        }
    }

    pub(super) fn fold_callout(
        &mut self,
        i: usize,
        pane_target: PaneTarget,
        nested: bool,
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
        if let Some(closed) = rows.get(i).and_then(|l| l.callout.as_ref()?.fold) {
            lists::set_callout(rows, i, nested, !closed);
            self.remember_reader_folds(pane_target);
            if let Some(find) = self.pane_find(pane_target) {
                find.invalidate_layout();
            }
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
        self.reader_range(line, range, None)
    }
    pub(crate) fn reader_range(
        &self,
        line: &vault::ReadingLine,
        range: std::ops::Range<usize>,
        find: Option<&find::Find>,
    ) -> StyledText {
        self.reader_range_selected(line, range, find, None, None, false)
            .0
    }

    pub(crate) fn reader_range_selected(
        &self,
        line: &vault::ReadingLine,
        range: std::ops::Range<usize>,
        find: Option<&find::Find>,
        selected: impl IntoIterator<Item = std::ops::Range<usize>>,
        hovered_link: Option<usize>,
        custom_lines: bool,
    ) -> (StyledText, Option<AnyElement>) {
        let mut lines = Vec::new();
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
        // A style can cross an inline image or formula. Clip it to this text run.
        let offset =
            |r: &std::ops::Range<usize>| r.start.saturating_sub(skip)..r.end.min(range.end) - skip;
        let theme = self.appearance.theme_colors.tasks(self.appearance.light);
        let parent = if line.heading {
            theme
                .heading_weight(line.heading_level)
                .unwrap_or_else(|| theme.semibold_weight())
        } else if line.callout.is_some()
            || line
                .table
                .as_ref()
                .is_some_and(|t| t.original.header == t.original.row)
        {
            theme.semibold_weight()
        } else {
            theme.body_weight()
        };
        let formats = line
            .formats
            .iter()
            .skip(line.formats.partition_point(|(r, _)| r.end <= range.start))
            .take_while(|(r, _)| r.start < range.end)
            .map(|(r, f)| {
                let style = format_with_weight(*f, self.appearance.light, FontWeight(parent));
                (offset(r), style)
            });
        let base = combine_highlights(
            formats,
            visible.iter().map(|(r, a)| {
                if let vault::Inline::Link { target, from } = a {
                    let (mut link, pattern) = colors::link_paint(
                        self.appearance.light,
                        target,
                        Some((&self.v, from)),
                        self.accent(),
                        hovered_link == Some(r.start),
                        line.table.is_some(),
                        f32::from(self.appearance.note_font()),
                    );
                    if custom_lines
                        && let Some(pattern) = pattern
                        && let Some(underline) = link.underline.take()
                        && let Some(color) = underline.color.or(link.color)
                    {
                        lines.push(link_lines::Stroke {
                            range: offset(r),
                            pattern,
                            color: color.into(),
                            thickness: underline.thickness,
                        });
                    }
                    return (offset(r), link);
                }
                (
                    offset(r),
                    HighlightStyle {
                        color: match a {
                            vault::Inline::Tag(_) => Some(
                                colors::color(self.appearance.light, "--tag-color", self.accent())
                                    .into(),
                            ),
                            _ => style.color,
                        },
                        background_color: if matches!(a, vault::Inline::Tag(_)) {
                            Some(
                                colors::color(self.appearance.light, "--tag-background", hover)
                                    .into(),
                            )
                        } else {
                            None
                        },
                        ..style
                    },
                )
            }),
        );
        let value = &line.text[range.clone()];
        let text = StyledText::new(value.to_owned());
        let base = combine_highlights(
            syntax::styles(
                line.code.as_ref().map(|c| &c.info),
                value,
                skip,
                self.appearance.light,
            ),
            base,
        );
        let base = combine_highlights(
            base,
            selected.into_iter().map(|range| {
                (
                    range,
                    HighlightStyle {
                        background_color: Some(
                            colors::color(
                                self.appearance.light,
                                "--text-selection",
                                self.accent().opacity(0.38),
                            )
                            .into(),
                        ),
                        ..Default::default()
                    },
                )
            }),
        );
        let text = if let Some(f) = find {
            let marks = f.marks(line, range.clone(), text.layout());
            text.with_highlights(combine_highlights(base, marks))
        } else {
            text.with_highlights(base)
        };
        let text = inline_code::styled(text, &line.formats, range);
        let overlay = link_lines::overlay(text.layout(), lines);
        (text, overlay)
    }
    fn inline_text(
        &self,
        i: usize,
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
        let (selection, sources) = self.page_selection(pane_target);
        let selectable = selection::selectable(line);
        let selected = if selectable {
            selection.highlights(sources, i, range.clone())
        } else {
            Default::default()
        };
        let (text, overlay) = self.reader_range_selected(
            line,
            range.clone(),
            self.pane_find(pane_target),
            selected,
            selection.link_at(sources, i, skip),
            true,
        );
        let layout = text.layout().clone();
        let select_layout = layout.clone();
        let label = if selectable {
            selection.measured_label(sources, i, line, &range, &layout)
        } else {
            div()
        };
        if visible.is_empty() {
            let label = label
                .id(("inline", range.start))
                .min_w_0()
                .max_w_full()
                .when(!mixed, |b| b.flex_1())
                .child(text);
            return if selectable {
                selection
                    .bind(
                        label,
                        sources,
                        i,
                        range,
                        select_layout,
                        self.selection_focus(pane_target),
                        move |d| d.selection_for(pane_target),
                        cx,
                    )
                    .into_any_element()
            } else {
                label.into_any_element()
            };
        }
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
        let origin = line.origin.clone();
        let names = visible.iter().map(|(_, a)| a.clone()).collect::<Vec<_>>();
        let generation = self.generation(pane_target).map(Arc::downgrade);
        let hover_hit = hit.clone();
        let get_link = hit.clone();
        let link_starts = visible
            .iter()
            .map(|(r, a)| matches!(a, vault::Inline::Link { .. }).then_some(r.start))
            .collect::<Vec<_>>();
        let leave_page = generation.clone();
        let preview_page = generation.clone();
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
        let label = label
            .id(("inline", range.start))
            .relative()
            .when(!mixed, |s| s.flex_1())
            .max_w_full()
            .min_w_0()
            .child(text)
            .children(overlay)
            .child(cursor)
            .on_hover(cx.listener(move |s, over: &bool, _, cx| {
                if !*over
                    && let Some(page) = &leave_page
                    && let Some(state) = s.selection_for(pane_target)
                    && state.hover_link(page, i, skip, None)
                {
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                let hit = get_link(e.position);
                if let Some(page) = &preview_page
                    && let Some(state) = s.selection_for(pane_target)
                    && state.hover_link(page, i, skip, hit.and_then(|ix| link_starts[ix]))
                {
                    cx.notify();
                }
                if let Some(ix) = hit
                    && let vault::Inline::Link { from, target } = &actions[ix]
                    && let Some(page) = &preview_page
                    && let Some(editor) = s.reader_preview_editor(page)
                {
                    s.reader_link_preview(editor, None, page.clone(), from, target, e, cx)
                }
            }))
            .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                if selectable && {
                    let (selection, page) = s.page_selection(pane_target);
                    selection.active(page)
                } {
                    cx.stop_propagation();
                    return;
                }
                let Some(index) = hit(event.position()) else {
                    return;
                };
                if let ClickEvent::Mouse(mouse) = event
                    && hit(mouse.down.position) != Some(index)
                {
                    return;
                }
                cx.stop_propagation();
                let action = &names[index];
                let Some(page) = generation
                    .as_ref()
                    .and_then(|g| g.upgrade())
                    .filter(|page| {
                        s.generation(pane_target)
                            .is_some_and(|now| Arc::ptr_eq(page, now))
                    })
                else {
                    return;
                };
                if let vault::Inline::Link { from, .. } = action {
                    let root = match pane_target {
                        PaneTarget::Active => s.tabs.get(s.active).map(|t| &t.n.path),
                        _ => pane_target.pane(s).map(|p| &p.state.selected),
                    };
                    if !root.is_some_and(|path| s.current_link_origin(path, from, &page, cx)) {
                        s.status = "Источник ссылки изменился. Обновите просмотр".into();
                        cx.notify();
                        return;
                    }
                }
                let footnote = matches!(
                    action,
                    vault::Inline::Footnote(_) | vault::Inline::Return(..)
                );
                if !footnote && !s.focus_reader(pane_target, w, cx) {
                    return;
                }
                match action {
                    vault::Inline::Footnote(_) | vault::Inline::Return(..) => {
                        if let Some(origin) = &origin {
                            s.follow_footnote(pane_target, origin, action, w, cx);
                        }
                    }
                    vault::Inline::Formula(_) | vault::Inline::Picture(_) => {
                        unreachable!("picture split before text layout")
                    }
                    vault::Inline::Tag(name) => {
                        s.select_tag(name, crate::hotkeys::primary(event.modifiers()), w, cx)
                    }
                    vault::Inline::Link { from, target } => s.action(
                        Cmd::clicked_link(from.clone(), target.clone(), event.modifiers(), false),
                        w,
                        cx,
                    ),
                }
            }));

        if selectable {
            selection
                .bind(
                    label,
                    sources,
                    i,
                    range,
                    select_layout,
                    self.selection_focus(pane_target),
                    move |d| d.selection_for(pane_target),
                    cx,
                )
                .into_any_element()
        } else {
            label.into_any_element()
        }
    }
    pub(crate) fn canvas_embed_card(&self, row: usize, pic: &vault::Picture) -> Stateful<Div> {
        let lang = self.appearance.language;
        let hint = if self.workspace.page_preview {
            lang.text(
                "Открыть холст · Alt+щелчок для предпросмотра",
                "Open Canvas · Alt-click to preview",
            )
        } else {
            lang.text("Открыть холст", "Open Canvas")
        };
        div()
            .id(("embedded-canvas", row))
            .max_w_full()
            .rounded_md()
            .border_1()
            .border_color(self.chrome_line())
            .bg(self.panel())
            .overflow_hidden()
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(format!("{hint} · {}", pic.path))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
            .child(self.pictures.view(pic))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_sm()
                    .text_color(self.muted_text())
                    .truncate()
                    .child(pic.path.clone()),
            )
    }

    fn note_picture(
        &self,
        pic: &vault::Picture,
        id: (&'static str, usize),
        pane_target: PaneTarget,
        cx: &Context<Self>,
    ) -> AnyElement {
        if self.v.is_board(&pic.path) {
            if !self.workspace.canvas {
                return div().text_sm().child(pic.path.clone()).into_any_element();
            }
            let displayed = self.generation(pane_target).map(Arc::downgrade);
            let path = pic.path.clone();
            let from = pic.link.as_ref().map(|(from, _)| from.clone());
            return self
                .canvas_embed_card(id.1, pic)
                .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                    cx.stop_propagation();
                    let Some(page) = s.generation(pane_target).filter(|now| {
                        displayed
                            .as_ref()
                            .is_some_and(|p| p.ptr_eq(&Arc::downgrade(now)))
                    }) else {
                        return;
                    };
                    let root = match pane_target {
                        PaneTarget::Active => s
                            .tabs
                            .get(s.active)
                            .filter(|t| s.preview() && s.embeds.media_ready(t, cx))
                            .map(|t| &t.n.path),
                        _ => pane_target
                            .pane(s)
                            .filter(|p| p.state.reading)
                            .map(|p| &p.state.selected),
                    };
                    if !s.workspace.canvas
                        || !s.v.is_board(&path)
                        || !root
                            .zip(from.as_ref())
                            .is_some_and(|(root, from)| s.current_link_origin(root, from, page, cx))
                    {
                        return;
                    }
                    if e.modifiers().alt && s.workspace.page_preview {
                        let _ = s.preview_visit(
                            vault::PreviewTarget::File(path.clone(), None),
                            None,
                            w,
                            cx,
                        );
                    } else if s.focus_reader(pane_target, w, cx) {
                        s.action(Cmd::Open(path.clone()), w, cx);
                    }
                }))
                .into_any_element();
        }
        let path = pic.path.clone();
        let link = pic.link.clone();
        let displayed = self.generation(pane_target).map(Arc::downgrade);
        let hover = displayed.clone();
        let image = div()
            .id(id)
            .max_w_full()
            .cursor_pointer()
            .when_some(link.clone(), |el, (from, target)| {
                let hint = self.appearance.language.text(
                    "Alt + щелчок · открыть изображение",
                    "Alt + click to open image",
                );
                el.tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
                    .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                        if let Some(page) = &hover
                            && let Some(editor) = s.reader_preview_editor(page)
                        {
                            s.reader_link_preview(
                                editor,
                                None,
                                page.clone(),
                                &from,
                                &target,
                                e,
                                cx,
                            );
                        }
                    }))
            })
            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                cx.stop_propagation();
                let Some(page) = s.generation(pane_target).filter(|now| {
                    displayed
                        .as_ref()
                        .is_some_and(|p| p.ptr_eq(&Arc::downgrade(now)))
                }) else {
                    return;
                };
                if let Some(cmd) = linked_picture_cmd(&link, e.modifiers()) {
                    let root = match pane_target {
                        PaneTarget::Active => s.tabs.get(s.active).map(|t| &t.n.path),
                        _ => pane_target.pane(s).map(|p| &p.state.selected),
                    };
                    if !root.zip(link.as_ref()).is_some_and(|(path, (from, _))| {
                        s.current_link_origin(path, from, page, cx)
                    }) {
                        s.status = s
                            .appearance
                            .language
                            .text("Обновите просмотр", "Refresh reading view")
                            .into();
                        cx.notify();
                        return;
                    }
                    if s.focus_reader(pane_target, w, cx) {
                        s.action(cmd, w, cx);
                    }
                } else if s.focus_reader(pane_target, w, cx) {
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
        i: usize,
        line: &vault::ReadingLine,
        range: std::ops::Range<usize>,
        pane_target: PaneTarget,
        cx: &Context<Self>,
    ) -> AnyElement {
        let skip = range.start;
        let end = range.end;
        let mut start = skip;
        let mut flow = div().flex().flex_wrap().items_center().min_w_0().flex_1();
        let mut objects = Vec::new();
        let mut child = 0;
        for (range, action) in line
            .spans
            .iter()
            .skip(line.spans.partition_point(|(r, _)| r.end <= skip))
            .take_while(|(r, _)| r.start < end)
        {
            if range.start < start || range.end > end || range.is_empty() {
                continue;
            }
            let item = match action {
                vault::Inline::Formula(key) => {
                    let Some(view) = self.figures.view(key) else {
                        // Leave the raw formula in the selectable text until rendered.
                        continue;
                    };
                    view
                }
                vault::Inline::Picture(pic) => self
                    .note_picture(pic, ("inline-picture", range.start), pane_target, cx)
                    .into_any_element(),
                _ => continue,
            };
            if start < range.start {
                flow = flow.child(self.inline_text(
                    i,
                    line,
                    start..range.start,
                    true,
                    pane_target,
                    cx,
                ));
                child += 1;
            }
            objects.push((child, range.clone()));
            child += 1;
            flow = flow.child(item);
            start = range.end;
        }
        if start == skip {
            self.inline_text(i, line, skip..end, false, pane_target, cx)
        } else {
            if start < end {
                flow = flow.child(self.inline_text(i, line, start..end, true, pane_target, cx));
            }
            if selection::selectable(line) {
                let (selection, sources) = self.page_selection(pane_target);
                flow = selection.measured_flow(
                    flow,
                    sources,
                    i,
                    line,
                    objects,
                    self.accent().opacity(0.32),
                );
            }
            flow.into_any_element()
        }
    }

    pub(crate) fn table_row(
        &self,
        table: &vault::ReadingRow,
        columns: tables::Columns,
        i: usize,
        render: impl Fn(std::ops::Range<usize>) -> AnyElement,
        select: impl Fn(source::Action, &mut Window, &mut App) + Clone + 'static,
        bind: impl Fn(usize, Stateful<Div>) -> Stateful<Div>,
    ) -> impl IntoElement {
        self.table_grid(table, columns, i, render, |j, cell| {
            let target = table.original.cells[j].clone();
            let select = select.clone();
            bind(j,cell).on_click(move |event: &ClickEvent, w, cx| {
                if matches!(event,ClickEvent::Mouse(m) if !m.down.modifiers.alt && m.down.click_count == 2 && m.down.button == MouseButton::Left) {
                    cx.stop_propagation();
                    select(source::Action::Cell(target.start, target.end), w, cx);
                }
            })
        })
    }

    pub(crate) fn table_grid(
        &self,
        table: &vault::ReadingRow,
        columns: tables::Columns,
        i: usize,
        render: impl Fn(std::ops::Range<usize>) -> AnyElement,
        decorate: impl Fn(usize, Stateful<Div>) -> Stateful<Div>,
    ) -> Stateful<Div> {
        use vault::ColumnAlignment;
        let row = &table.original;
        let heading = row.row == row.header;
        let palette = colors::TablePalette::row(self.appearance.light, row);
        let stroke = palette.border.unwrap_or_else(|| {
            rgb(if self.appearance.light {
                0xd6d2df
            } else {
                0x47454f
            })
        });
        let widths = columns.widths();
        let mut grid = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .border_l_1()
            .border_b_1()
            .border_color(stroke)
            .group("reading-table-row")
            .when_some(palette.text, |d, color| d.text_color(color))
            .when(heading, |d| {
                d.border_t_1().font_weight(FontWeight(
                    colors::tasks(self.appearance.light).semibold_weight(),
                ))
            });
        let mut band = div().flex().w_full().min_w_0();
        for (j, range) in table.cells.iter().enumerate() {
            if j > 0 && j % widths.len() == 0 {
                grid = grid.child(band.border_b_1().border_color(stroke));
                band = div().flex().w_full().min_w_0();
            }
            let align = row.align[j];
            let mut cell = div()
                .id(("cell", j))
                .when_some(
                    palette.cell(j).or_else(|| {
                        heading.then(|| {
                            rgb(if self.appearance.light {
                                0xf0edf6
                            } else {
                                0x2d2b34
                            })
                        })
                    }),
                    |d, background| d.bg(background),
                )
                .when_some(palette.hover, |d, hover| {
                    d.group_hover("reading-table-row", move |s| s.bg(hover))
                })
                .flex_none()
                .w(relative(widths[j % widths.len()]))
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
                cell = cell.child(div().max_w_full().min_w_0().child(render(range.clone())));
            } else {
                cell = cell.child(" ");
            }
            band = band.child(decorate(j, cell));
        }
        div()
            .id(("markdown-table", i))
            .w_full()
            .min_w_0()
            .when(row.list_columns > 0, |outer| {
                let marker = row.display_marker().unwrap_or_default().to_owned();
                outer.flex().items_start().child(
                    div()
                        .flex_none()
                        .w(px((row.list_columns as f32 * 9.0 + 8.0).min(180.0)))
                        .flex()
                        .justify_end()
                        .pr_2()
                        .py_1()
                        .child(marker),
                )
            })
            .child(columns.observe(grid.child(band)))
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
        let page = scroll
            .attach(
                div(),
                map,
                &self.page_selection(pane_target).0.layouts,
                &self.appearance,
            )
            .id(if pane_target != PaneTarget::Active {
                "other-page"
            } else {
                "page"
            })
            .size_full()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .when(pane_target != PaneTarget::Active, |d| {
                d.track_focus(&self.selection_focus(pane_target))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let (selection, page) = s.page_selection(pane_target);
                        if selection.active(page) {
                            return;
                        }
                        s.focus_reader(pane_target, w, cx);
                    }))
            });
        let blocks = &pane_target
            .pane(self)
            .map_or(&self.embeds, |p| &p.embeds)
            .code;
        let find = self.pane_find(pane_target);
        if let Some(f) = find {
            f.begin();
        }
        let from = match pane_target {
            PaneTarget::Active => &self.tabs[self.active].n.path,
            _ => &pane_target.pane(self).unwrap().state.selected,
        };
        let owner = cx.weak_entity();
        let run: metadata::Handler = std::rc::Rc::new(move |click, m, w, cx| {
            let _ = owner.update(cx, |d, cx| {
                let _ = d.activate_reader_property(pane_target, click, m, w, cx);
            });
        });
        let writable = self
            .tabs
            .iter()
            .find(|t| t.n.path == *from)
            .is_some_and(|t| !t.opening && t.conflict.is_none() && t.e.read(cx).is_editable());
        let mut page = metadata::Content::new(
            page,
            self,
            scroll,
            map.as_deref(),
            find,
            from,
            writable,
            run,
        );
        let mut folded_until = 0;
        let mut query_tail = false;
        let mut hidden = vec![false; rows.len()];
        let mut levels = vec![0usize; rows.len()];
        for (i, line) in rows.iter().enumerate() {
            if let Some(f) = find {
                f.track_row(i, line);
            }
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
            }
            if hidden[i] || i < folded_until {
                hidden[i] = true;
                if let Some(f) = find
                    && !(self.workspace.bases && line.base.is_some())
                    && !line
                        .code
                        .as_ref()
                        .and_then(|c| c.header.as_ref())
                        .is_some_and(|h| {
                            self.workspace.search_enabled && h.language == "query"
                                || h.diagram
                                    .as_ref()
                                    .is_some_and(|key| self.figures.ready(key))
                        })
                {
                    f.hidden_row(i, line, self, false);
                }
                // Preserve scroll indices even when searching collapsed rows.
                page = page.child(div().h(px(0.)));
                continue;
            }
            if line.layout.folded
                && let Some(end) = line.layout.fold_end
            {
                folded_until = end;
            }
            let header = line.callout.as_ref();
            let block =
                header.or_else(|| line.parent_callout.and_then(|p| rows[p].callout.as_ref()));
            let level = levels[i].saturating_sub(usize::from(header.is_none()));
            let layout = line.layout;
            let quoted = layout
                .quotes
                .saturating_sub(levels[i] + usize::from(header.is_some()));
            let list_indent = lists::indent(
                layout.list_depth,
                self.appearance.note_font(),
                self.appearance.light,
            );
            let quote = (quoted > 0 && block.is_none()).then(|| {
                colors::quote(
                    self.appearance.light,
                    f32::from(self.appearance.note_font()),
                    self.accent(),
                )
            });
            let indent = px(14. * line.depth as f32
                + 18. * level.min(10) as f32
                + list_indent
                + lists::plain_indent(layout, self.appearance.note_font())
                + quote.map_or(14. * quoted.saturating_sub(1).min(10) as f32, |q| {
                    q.extra(quoted, 1.)
                }));
            let color = block.map_or_else(
                || self.accent(),
                |c| callout_color(c.kind, &c.identifier, self.appearance.light),
            );
            let decorate = |row| self.reader_actions(row, line, i, pane_target, cx);
            let base = div()
                .mt(lists::gap(
                    layout,
                    self.appearance.note_font(),
                    self.appearance.light,
                ))
                .ml(indent)
                .when(
                    (list_indent > 0. || layout.plain_guides != 0)
                        && self.workspace.show_indent_guides(),
                    |s| {
                        s.relative().child(lists::guides(
                            layout,
                            self.appearance.note_font(),
                            self.appearance.light,
                        ))
                    },
                )
                .when(line.depth > 0, |s| {
                    s.border_l_2().border_color(rgb(0x67547b))
                })
                .when_some(quote, |s, q| q.nested(s, quoted, 1.))
                .when(block.is_some(), |s| {
                    colors::frame(
                        s.bg(Rgba { a: 0.10, ..color }),
                        rows,
                        i,
                        color,
                        self.appearance.light,
                        self.appearance.note_font() as f32,
                    )
                });
            if let Some(height) = lists::paragraph_row(
                layout,
                colors::tasks(self.appearance.light),
                f32::from(self.appearance.note_font()),
            ) {
                page = page.child(decorate(
                    base.id(("paragraph-gap", i)).h(height).flex_none(),
                ));
                continue;
            }
            if layout.rule && line.code.is_none() && line.table.is_none() {
                let rule = div()
                    .h(px(1.))
                    .w_full()
                    .bg(rule_color(self.appearance.light));
                page = page.child(decorate(
                    base.id(("markdown-rule", i)).px_2().py_3().child(rule),
                ));
                continue;
            }
            if self.workspace.bases && line.base.is_some() {
                page = page.child(decorate(
                    base.id(("source-base", i))
                        .p_2()
                        .child(self.inline_base(pane_target, i, cx)),
                ));
                continue;
            }
            if line.table.is_some() {
                page = page.child(decorate(base.id(("source-table", i)).px_2().min_w_0()));
                continue;
            }
            if let Some(media) = &line.media {
                let path = &media.path;
                let time = media.time;
                let label = media.caption.as_deref().unwrap_or(path);
                if let Some(player) = self.inline_player(pane_target, i, media, cx) {
                    page = page.child(decorate(
                        base.id(("source-video", i)).px_2().py_1().child(player),
                    ));
                    continue;
                }
                let video = self.v.local_media(path) == Some(vault::LocalMedia::Video);
                let active = self.audio.current(path, time);
                let mut player = div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .rounded_lg()
                    .bg(self.panel())
                    .border_1()
                    .border_color(self.selected())
                    .p_2()
                    .gap_1();
                let mut title = div().flex().items_center().gap_2().min_w_0().text_sm();
                if !active {
                    let source = self.generation(pane_target).map(Arc::downgrade);
                    let file = path.clone();
                    title = title.child(
                        div()
                            .id("play-embed")
                            .cursor_pointer()
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .text_color(self.accent())
                            .hover(|s| s.bg(rgba(0x88888830)))
                            .child(if video {
                                "▶ Видео"
                            } else {
                                "▶ Играть"
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                if source
                                    .as_ref()
                                    .zip(s.generation(pane_target))
                                    .is_some_and(|(old, g)| old.ptr_eq(&Arc::downgrade(g)))
                                    && !s.audio.current(&file, time)
                                {
                                    let Some(anchor) = web::Anchor::new(s, pane_target, i) else {
                                        return;
                                    };
                                    if video {
                                        s.play_inline(anchor, file.clone(), time, w, cx);
                                    } else if let Err(e) =
                                        s.play_audio(Ok(file.clone()), time, Some(anchor), w, cx)
                                    {
                                        s.status = e;
                                    }
                                    cx.notify();
                                }
                            })),
                    );
                }
                player = player.child(
                    title.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("{label}{}", time.fragment())),
                    ),
                );
                if active {
                    player = player.child(self.audio_bar(true, cx));
                } else if let Some(error) = self.audio.playback_error(path, time) {
                    player = player.child(div().text_sm().child(error.to_owned()));
                }
                page = page.child(decorate(
                    base.id(("source-media", i)).px_2().py_1().child(player),
                ));
                continue;
            }
            if let Some(t) = &line.pdf {
                page = page.child(decorate(
                    base.id(("source-pdf", i))
                        .p_2()
                        .child(self.pdf_inline(t, i, pane_target, cx)),
                ));
                continue;
            }
            if self.workspace.canvas
                && let Some(pic) = &line.canvas
            {
                let card = self.note_picture(pic, ("source-canvas-image", i), pane_target, cx);
                page = page.child(decorate(
                    base.id(("source-canvas", i)).py_1().px_2().child(card),
                ));
                continue;
            }
            if let Some(picture) = &line.picture {
                page =
                    page.child(decorate(base.id(("source-image", i)).py_1().px_2().child(
                        self.note_picture(picture, ("picture", i), pane_target, cx),
                    )));
                continue;
            }
            if let Some(code) = &line.code {
                let mut row = base
                    .id(("code", i))
                    .px_3()
                    .bg(colors::color(
                        self.appearance.light,
                        "--code-background",
                        self.panel(),
                    ))
                    .when_some(
                        colors::get(self.appearance.light, "--code-normal"),
                        |el, c| el.text_color(c),
                    )
                    .when(code.last || line.layout.folded, |s| s.pb_2().rounded_b_md());
                if let Some(header) = &code.header {
                    let displayed = self.generation(pane_target).map(Arc::downgrade);
                    let generation = displayed.clone();
                    let fold = code::fold_button(
                        i,
                        line,
                        self.appearance.language,
                        move |s, cx| {
                            if !s.generation(pane_target).is_some_and(|page| {
                                generation
                                    .as_ref()
                                    .is_some_and(|old| old.ptr_eq(&Arc::downgrade(page)))
                            }) {
                                return;
                            }
                            let rows = if pane_target == PaneTarget::Active {
                                &mut s.page
                            } else if let Some(p) = pane_target.pane_mut(s) {
                                &mut p.page
                            } else {
                                return;
                            };
                            lists::toggle_block(rows, i, false);
                            s.remember_reader_folds(pane_target);
                            if let Some(find) = s.pane_find(pane_target) {
                                find.invalidate_layout();
                            }
                            cx.notify();
                        },
                        cx,
                    );
                    row = row.rounded_t_md().child(self.reading_code_header(
                        i,
                        header,
                        blocks.at(rows, i).filter(|_| {
                            !(self.workspace.search_enabled && header.language == "query"
                                || header
                                    .diagram
                                    .as_ref()
                                    .is_some_and(|f| self.figures.ready(f)))
                        }),
                        fold,
                        move |s, cx| {
                            if !s.generation(pane_target).is_some_and(|page| {
                                displayed
                                    .as_ref()
                                    .is_some_and(|old| old.ptr_eq(&Arc::downgrade(page)))
                            }) {
                                return false;
                            }
                            s.status = s
                                .appearance
                                .language
                                .text("Код скопирован", "Code copied")
                                .into();
                            cx.notify();
                            true
                        },
                        cx,
                    ));
                    if let Some(view) = header.diagram.as_ref().and_then(|f| self.figures.view(f)) {
                        page = page.child(decorate(row.rounded_b_md().pb_2().child(view)));
                        continue;
                    }
                    if self.workspace.search_enabled && header.language == "query" {
                        page = page.child(decorate(row.rounded_b_md().child(self.query_view(
                            pane_target,
                            i,
                            cx,
                        ))));
                        continue;
                    }
                }
                page = page.child(decorate(row.child(blocks.body(
                    rows,
                    i,
                    self.appearance.note_font(),
                    self.inline_text(i, line, 0..line.text.len(), false, pane_target, cx),
                    cx,
                ))));
                continue;
            }
            let row = base
                .id(("paragraph", i))
                .px_2()
                .py_1()
                .when(
                    layout.list_depth > 0 || layout.indent_columns.is_some() || line.heading,
                    |s| {
                        s.flex().items_start().py(px(2.)).child(self.block_gutter(
                            line,
                            i,
                            pane_target,
                            cx,
                        ))
                    },
                )
                .when(line.task.as_ref().is_some_and(|t| t.done), |s| {
                    s.text_color(colors::completed_task(self.appearance.light))
                        .when(
                            colors::tasks(self.appearance.light).strike == Some(true),
                            |d| d.line_through(),
                        )
                })
                .when_some(header, |s, h| {
                    s.flex()
                        .items_center()
                        .gap_2()
                        .py_2()
                        .text_color(color)
                        .font_weight(FontWeight(
                            colors::tasks(self.appearance.light).semibold_weight(),
                        ))
                        .child(callout_icons::element(
                            h,
                            self.appearance.light,
                            color,
                            self.appearance.note_font() as f32,
                        ))
                        .when_some(h.fold, |s, closed| {
                            let generation = self.generation(pane_target).map(Arc::downgrade);
                            s.cursor_pointer()
                                .child(if closed { "▸" } else { "▾" })
                                .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    if s.generation(pane_target).is_some_and(|page| {
                                        generation
                                            .as_ref()
                                            .is_some_and(|g| g.ptr_eq(&Arc::downgrade(page)))
                                    }) {
                                        s.fold_callout(i, pane_target, e.modifiers().shift, cx)
                                    }
                                }))
                        })
                })
                .when(line.heading, |s| {
                    let em = f32::from(self.appearance.note_font());
                    let style = colors::tasks(self.appearance.light);
                    lists::heading_text(
                        s.mt(lists::heading_margin(line, style, em)
                            + lists::gap(
                                layout,
                                self.appearance.note_font(),
                                self.appearance.light,
                            )),
                        style,
                        line.heading_level,
                        em,
                        em * lists::heading_scale(line.heading_level),
                    )
                    .text_color(colors::heading(
                        self.appearance.light,
                        line.heading_level,
                        self.accent(),
                    ))
                });
            if !line.spans.is_empty() || line.task.is_some() || !line.formats.is_empty() {
                let skip = if line.task.is_some() {
                    "☐  ".len()
                } else {
                    layout.prefix_bytes
                };
                let label = self.inline_flow(i, line, skip..line.text.len(), pane_target, cx);
                let row = row.when_some(line.task.clone(), |r, task| {
                    r.flex().items_start().child(
                        task_box::control(
                            ("task", i),
                            &line.text,
                            task.done,
                            self.appearance.light,
                            self.appearance.note_font(),
                            self.appearance.language,
                        )
                        .map(|control| {
                            #[cfg(all(test, windows))]
                            if i == 0 && matches!(pane_target, PaneTarget::Branch(_)) {
                                return crate::smoke::toolbar_point(control, 188298);
                            }
                            control
                        })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            if !s.focus_reader(pane_target, w, cx) {
                                return;
                            }
                            s.action(Cmd::ToggleTask(task.clone()), w, cx)
                        })),
                    )
                });
                page = page.child(decorate(row.child(label)));
                continue;
            }
            let body = self.inline_text(
                i,
                line,
                layout.prefix_bytes..line.text.len(),
                false,
                pane_target,
                cx,
            );
            page = page.child(decorate(row.child(body)));
        }
        let (selection, sources) = self.page_selection(pane_target);
        let mut page = selection.track_page(
            page.finish(),
            sources,
            scroll,
            blocks,
            move |s| s.selection_for(pane_target),
            cx,
        );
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
        if let Some(f) = find {
            f.wrap(page, sources, blocks, self, map.is_some(), cx)
        } else {
            page.into_any_element()
        }
    }
    pub(super) fn search_view(&self, cx: &Context<Self>) -> impl IntoElement {
        let style = search_panel::Style::resolve(&self.appearance);
        let lang = self.appearance.language;
        let hover = self.selected();
        let mut view = div()
            .min_h_0()
            .flex_1()
            .flex()
            .flex_col()
            .gap_1()
            .text_xs()
            .child(self.search_controls(cx));
        if let Some(results) = self.results.as_ref().or(self.partial_results.as_ref()) {
            if let Some(error) = results.error {
                return view.child(
                    div()
                        .py_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(search_panel::query_message(error, lang))
                        .when_some(
                            search_panel::error_link(&self.q, results, lang, cx),
                            |d, link| d.child(link.text_color(self.accent())),
                        ),
                );
            }
            let prefix = if self.results.is_some() {
                ""
            } else {
                lang.text("Поиск… · ", "Searching… · ")
            };
            view = view.child(self.main_search_info(
                format!(
                    "{prefix}{} {} · {} {}",
                    lang.text("Совпадений", "Matches"),
                    results.total,
                    lang.text("Файлов", "Files"),
                    results.files
                ),
                cx,
            ));
            if self.search_presentation().explain {
                view = view.child(div().py_1().child(results.explanation_in(lang).to_owned()))
            }
            let id = self.query_id;
            let canvas_drag = self.search_boards(cx);
            let mut list = self
                .search_list()
                .id("search-results")
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .track_scroll(self.search_scroll());
            let mut index = 0;
            for (i, g) in results.groups.iter().enumerate() {
                let first = index;
                let path = g.path.clone();
                let preview = path.clone();
                let title = path.clone();
                let closed = self.search_closed(&path);
                let single = closed || g.lines.is_empty();
                let fold_path = path.clone();
                let header = div().flex().items_center().bg(style.background).when(
                    !g.lines.is_empty(),
                    |d| {
                        d.child(
                            div()
                                .id(("search-fold", i))
                                .role(Role::Button)
                                .aria_label(if closed {
                                    lang.text("Раскрыть совпадения", "Expand matches")
                                } else {
                                    lang.text("Свернуть совпадения", "Collapse matches")
                                })
                                .cursor_pointer()
                                .px_1()
                                .py_1()
                                .rounded_sm()
                                .hover(move |d| d.bg(hover))
                                .child(if closed { "▸" } else { "▾" })
                                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.fold_search_file(id, &fold_path, cx)
                                })),
                        )
                    },
                );
                list = list.child(
                    header
                        .child(
                            div()
                                .id(("search-file", i))
                                .role(Role::Button)
                                .flex_1()
                                .min_w_0()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .cursor_pointer()
                                .when(single && self.search_choice() == Some(first), |d| {
                                    d.bg(hover).text_color(self.accent())
                                })
                                .hover(move |d| d.bg(hover))
                                .child(search_panel::path_label(
                                    &g.path,
                                    &g.path_matches,
                                    Some(g.count),
                                    style.marker,
                                ))
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(title.clone())
                                        .build(w, cx)
                                })
                                .on_mouse_move(cx.listener(move |s, e, _, cx| {
                                    s.search_preview(
                                        &preview,
                                        None,
                                        preview::SearchSource::Panel(id),
                                        e,
                                        cx,
                                    );
                                }))
                                .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                                    s.click_search_row(
                                        id,
                                        first,
                                        &path,
                                        None,
                                        crate::search_panel::SearchOpen::from_modifiers(
                                            e.modifiers(),
                                        ),
                                        w,
                                        cx,
                                    )
                                }))
                                .map(|button| {
                                    self.search_file_drag(button, &g.path, &canvas_drag, cx)
                                })
                                .map(|button| {
                                    self.search_result_menu(button, first, &g.path, None, cx)
                                }),
                        )
                        .when(
                            !closed
                                && self.results.is_some()
                                && (g.more_lines || g.line_offset > 0),
                            |header| {
                                let offset = g.line_offset;
                                header.child(search_panel::excerpt_controls(
                                    lang,
                                    g,
                                    i,
                                    self.turning_excerpts(i),
                                    cx,
                                    move |s, forward, cx| {
                                        s.turn_excerpts(id, i, offset, forward, cx);
                                    },
                                ))
                            },
                        ),
                );
                if single {
                    index += 1;
                }
                if closed {
                    continue;
                }
                for (j, h) in g.lines.iter().enumerate() {
                    let path = g.path.clone();
                    let row = h.row;
                    let hit = h.clone();
                    let preview_path = path.clone();
                    let text = style.excerpt(h);
                    let current = index;
                    index += 1;
                    list = list.child(
                        div()
                            .id(("result", i * 8 + j))
                            .bg(style.background)
                            .role(Role::Button)
                            .when(self.search_choice() == Some(current), |d| {
                                d.bg(hover).border_l_2().border_color(self.accent())
                            })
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
                                s.search_preview(
                                    &preview_path,
                                    Some(row),
                                    preview::SearchSource::Panel(id),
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
                            .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                                s.click_search_row(
                                    id,
                                    current,
                                    &path,
                                    Some(&hit),
                                    crate::search_panel::SearchOpen::from_modifiers(
                                        event.modifiers(),
                                    ),
                                    w,
                                    cx,
                                );
                            }))
                            .map(|button| self.search_file_drag(button, &g.path, &canvas_drag, cx))
                            .map(|button| {
                                self.search_result_menu(button, current, &g.path, Some(h), cx)
                            }),
                    )
                }
            }
            view = view.child(list);
        } else {
            view = view.child(lang.text("Поиск…", "Searching…"))
        }
        view
    }
}
