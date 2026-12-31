use super::*;

impl Desk {
    // Defer until the Desk update ends. Each child then reads the same
    // immutable vault and editor snapshots as a manual refresh.
    pub(crate) fn poll_window_readers(&self, cx: &mut Context<Self>) {
        for h in self.popouts.iter().copied() {
            cx.defer(move |cx| {
                let _ = h.update(cx, |_, w, cx| {
                    if let Ok(p) = Root::read(w, cx).view().clone().downcast::<Popout>()
                        && !p.read(cx).readers.is_empty()
                    {
                        p.update(cx, |s, cx| s.request_page(h, false, cx));
                    }
                });
            });
        }
    }
}

struct Prepared {
    page: vault::ReadingPage,
    map: reading::viewport::Page,
    pdf_indices: Vec<usize>,
    images: Vec<String>,
    figures: Vec<vault::Figure>,
}

impl Popout {
    pub(super) fn request_page(&mut self, h: AnyWindowHandle, force: bool, cx: &mut Context<Self>) {
        let Some(desk) = self.desk.upgrade() else {
            return;
        };
        let d = desk.read(cx);
        if d.window_slides.contains_key(&h.window_id()) || self.blank.active.is_some() {
            return;
        }
        let Some(t) = d.window_tab(h) else { return };
        let id = t.e.entity_id();
        let Some(r) = self.readers.get_mut(&id) else {
            return;
        };
        if r.pending.is_some() {
            if force {
                r.queued = true;
                r.loading = true;
            }
            return;
        }
        let e = t.e.read(cx);
        if e.is_composing() || t.opening {
            return;
        }
        let vault = d.v.clone();
        let strict = d.workspace.strict_line_breaks;
        let folding = d.workspace.folding();
        let full = force
            || strict != r.sources.strict_line_breaks
            || folding != r.sources.folding
            || r.queued
            || r.revision.is_empty()
            || r.error.is_some()
            || !r.tree.ptr_eq(&Arc::downgrade(&vault))
            || r.path != t.n.path
            || !ropes_are_instances(&r.source, e.committed_text());
        if !full && r.sources.is_empty() {
            return;
        }
        let path = t.n.path.clone();
        let revision = t.n.rev.clone();
        let seed = t.n.reading_seed();
        let source = e.committed_text().clone();
        let buffers = d.page_buffers(&path, cx);
        let inputs = d
            .tabs
            .iter()
            .filter(|tab| tab.e.entity_id() != id)
            .map(|tab| (tab.n.path.clone(), tab.e.read(cx).committed_text().clone()))
            .collect::<std::collections::HashMap<_, _>>();
        let token = Arc::new(());
        let alive = Arc::downgrade(&token);
        r.pending = Some(token);
        r.loading = full;
        r.queued = false;
        if full {
            r.error = None;
        }
        let previous = r.sources.clone();
        let content = source.clone();
        let tree = vault.clone();
        let generation = alive.clone();
        let job = cx.background_executor().spawn(async move {
            if alive.strong_count() == 0
                || (!full && !previous.changed_with_buffers(&tree, &buffers))
            {
                return None;
            }
            let result = seed
                .render(&tree, content.to_string(), &buffers)
                .map(|page| {
                    syntax::prepare(syntax::blocks(&page.lines));
                    let images = pictures::reading_images(&page.lines);
                    let figures = page
                        .lines
                        .iter()
                        .flat_map(figures::line_figures)
                        .take(128)
                        .cloned()
                        .collect();
                    Prepared {
                        pdf_indices: page
                            .lines
                            .iter()
                            .enumerate()
                            .filter_map(|(i, l)| l.pdf.as_ref().map(|_| i))
                            .collect(),
                        map: reading::viewport::Page::build(&content, &page.lines),
                        page,
                        images,
                        figures,
                    }
                });
            Some(result)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                let Some(r) = s.readers.get_mut(&id) else {
                    return;
                };
                if !r
                    .pending
                    .as_ref()
                    .is_some_and(|p| generation.ptr_eq(&Arc::downgrade(p)))
                {
                    return;
                }
                r.pending = None;
                r.loading = false;
                let Some(desk) = s.desk.upgrade() else { return };
                let d = desk.read(cx);
                let Some(t) = d
                    .tabs
                    .iter()
                    .find(|t| t.e.entity_id() == id && t.in_window(h))
                else {
                    return;
                };
                let e = t.e.read(cx);
                let current = d.window_tab(h).is_some_and(|t| t.e.entity_id() == id)
                    && s.blank.active.is_none();
                let stale = r.queued
                    || strict != d.workspace.strict_line_breaks
                    || folding != d.workspace.folding()
                    || !Arc::ptr_eq(&vault, &d.v)
                    || t.n.path != path
                    || t.n.rev != revision
                    || !ropes_are_instances(&source, e.committed_text())
                    || e.is_composing();
                // Only edits in documents actually reached by this page invalidate it.
                let changed_input =
                    result
                        .as_ref()
                        .and_then(|v| v.as_ref().ok())
                        .is_some_and(|v| {
                            let sources = &v.page.sources;
                            d.tabs.iter().any(|tab| {
                                sources.contains(&tab.n.path)
                                    && !inputs.get(&tab.n.path).is_some_and(|old| {
                                        ropes_are_instances(old, tab.e.read(cx).committed_text())
                                    })
                            }) || inputs.keys().any(|p| {
                                sources.contains(p) && !d.tabs.iter().any(|tab| tab.n.path == *p)
                            })
                        });
                if stale || changed_input {
                    r.queued = true;
                    if current && !e.is_composing() {
                        s.request_page(h, true, cx);
                    }
                    cx.notify();
                    return;
                }
                let Some(result) = result else { return };
                match result {
                    Ok(mut prepared) => {
                        let first = r.revision.is_empty();
                        let cursor = e.selected_range().start;
                        let previous = if r.path == path
                            && r.selection_session
                                .ptr_eq(&Arc::downgrade(&d.vault_session))
                        {
                            r.rows.as_slice()
                        } else {
                            &[]
                        };
                        reading::retain_folds(previous, &mut prepared.page.lines);
                        if r.path != path {
                            r.history = Default::default();
                            r.after_task = None;
                        } else if let Some((replay, inverse)) = r.after_task.take() {
                            r.history.record(id, replay, inverse, None);
                        } else if r.revision != prepared.page.root_revision {
                            r.history = Default::default();
                        }
                        r.history.retain_visible(&prepared.page.lines);
                        r.images = prepared.images;
                        r.figures = prepared.figures;
                        let same_note = current
                            && r.path == path
                            && r.selection_session
                                .ptr_eq(&Arc::downgrade(&d.vault_session))
                            && r.revision == prepared.page.root_revision;
                        r.path = path;
                        r.revision = prepared.page.root_revision;
                        if r.section
                            .as_ref()
                            .is_some_and(|step| step.revision != r.revision)
                        {
                            r.section = None;
                        }
                        let sources = Arc::new(prepared.page.sources);
                        r.scroll
                            .install_folds(&sources, &r.revision, &mut prepared.page.lines);
                        let moved = r.moving_selection.take();
                        if same_note
                            && let Some(selection) = d.refreshed_selection(
                                &s.reader_selection,
                                &r.sources,
                                &r.rows,
                                &sources,
                                &prepared.page.lines,
                            )
                        {
                            s.reader_selection = selection;
                        }
                        r.sources = sources;
                        r.tree = Arc::downgrade(&vault);
                        r.selection_session = Arc::downgrade(&d.vault_session);
                        r.source = source;
                        r.retain_pdf_pages(&prepared.page.lines, prepared.pdf_indices);
                        r.tables = Default::default();
                        r.code = Default::default();
                        r.rows = prepared.page.lines;
                        r.map = Some(std::rc::Rc::new(prepared.map));
                        r.error = None;
                        let entry_top = r.entry_top.take();
                        if let Some(view) = r.restore.take().filter(|v| {
                            v.revision == r.revision && v.path == r.path && r.cursor == cursor
                        }) {
                            r.restore_visit(&view, cursor);
                            // The restored folds determine which endpoints are visible.
                            if current
                                && r.revision == t.n.rev
                                && let Some(selection) =
                                    moved.and_then(|m| m.restore(d, &r.sources, &r.rows))
                            {
                                s.reader_selection = selection;
                            }
                        } else if first || cursor != r.cursor {
                            let selected = first
                                && current
                                && s.reader_selection.show_editor_selection(
                                    d.reading_returns.take(&t.e),
                                    e,
                                    &r.sources,
                                    &r.rows,
                                    &d.selection_hidden(&r.rows),
                                    &r.scroll,
                                );
                            let positioned = selected
                                || (first
                                    && r.cursor == cursor
                                    && !(current && s.reader_find.is_some())
                                    && entry_top.is_some_and(|top| {
                                        top.enter(
                                            e,
                                            &r.rows,
                                            &d.selection_hidden(&r.rows),
                                            &r.scroll,
                                        )
                                    }));
                            if positioned {
                                r.cursor = cursor.min(r.source.len());
                            } else {
                                r.reveal(cursor);
                            }
                        }
                    }
                    Err(error) => {
                        r.moving_selection = None;
                        r.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
