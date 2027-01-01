use super::*;
use std::sync::Weak;

struct Probe {
    identity: Weak<()>,
    path: String,
    revision: String,
    cards: Arc<vault::board::CardWatch>,
    force: bool,
}

impl View {
    pub(super) fn cards_pending(&self) -> bool {
        self.refresh_cards || self.source_check == SourceCheck::Forced
    }

    pub(super) fn stale_sources(&self, vault: &Vault) -> bool {
        self.cards_pending() || self.cards.changed(vault)
    }

    // External tools can reuse a node ID for a different source. Geometry
    // and colour edits leave the source intact. A linked note may itself
    // change while the card still points to the same section.
    fn keep_matching_card_sources(&mut self, old: &Self) {
        let data = &self.data;
        let same = |id: &str| {
            let (Some(&a), Some(&b)) = (old.data.index.get(id), data.index.get(id)) else {
                return false;
            };
            match (&old.data.nodes[a].kind, &data.nodes[b].kind) {
                (Kind::Text { text: a }, Kind::Text { text: b }) => a == b,
                (
                    Kind::File {
                        file: a,
                        subpath: x,
                    },
                    Kind::File {
                        file: b,
                        subpath: y,
                    },
                ) => a == b && x == y,
                _ => false,
            }
        };
        self.card_scroll.get_mut().retain(|id, _| same(id));
        self.card_folds.retain(|id, _| same(id));
        self.figure_sources.retain(|id, _| same(id));
        self.unwrapped.retain(|id, _| same(id));
        self.base_sources.retain(|id, _| same(id));
    }

    fn retain_scroll_sources(
        &mut self,
        next: &std::collections::HashMap<String, vault::board::CardPreview>,
    ) {
        use card_scroll::scroll_source;
        self.card_scroll.get_mut().retain(|id, _| {
            self.previews
                .get(id)
                .zip(next.get(id))
                .is_some_and(|(a, b)| scroll_source(a) == scroll_source(b))
        });
    }

    pub(super) fn restore_scroll_sources(&mut self) {
        let saved = std::mem::take(&mut self.pending_scroll_sources);
        self.card_scroll.get_mut().retain(|id, _| {
            saved
                .get(id)
                .zip(self.previews.get(id))
                .is_some_and(|(source, card)| *source == card_scroll::scroll_source(card))
        });
    }

    pub(super) fn take_card_state(&mut self, old: &mut Self) {
        if self.pending.is_some() {
            // A local write reloads asynchronously. Keep only the hashes until
            // the new projection arrives, without retaining the old previews.
            self.pending_scroll_sources = card_scroll::offsets(&old.card_scroll)
                .keys()
                .filter_map(|id| {
                    let source = old
                        .previews
                        .get(id)
                        .map(card_scroll::scroll_source)
                        .or_else(|| old.pending_scroll_sources.get(id).copied())?;
                    Some((id.clone(), source))
                })
                .collect();
        } else {
            old.retain_scroll_sources(&self.previews);
        }
        self.view_group = old.view_group.clone();
        self.card_folds = std::mem::take(&mut old.card_folds);
        self.card_scroll = std::mem::take(&mut old.card_scroll);
        self.figure_sources = std::mem::take(&mut old.figure_sources);
        self.unwrapped = std::mem::take(&mut old.unwrapped);
        self.base_sources = std::mem::take(&mut old.base_sources);
        self.base_tiles.restore_views(old.base_tiles.save_views());
    }
}

impl Desk {
    pub(super) fn watched_boards(&mut self) -> impl Iterator<Item = &mut View> {
        self.board.iter_mut().chain(
            self.split
                .iter_mut()
                .chain(self.grid.branches.iter_mut().map(|(_, pane)| pane))
                .filter_map(|pane| match pane.file.as_mut()? {
                    pane_file::Preview::Board(v) => Some(v.as_mut()),
                    _ => None,
                }),
        )
    }

    pub(crate) fn poll_boards(&mut self, cx: &mut Context<Self>) {
        self.poll_board_sources(None, cx)
    }

    pub(crate) fn poll_board_sources(
        &mut self,
        changed: Option<SourceChanges>,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.canvas || self.move_progress.is_some() {
            return;
        }
        let vault = self.v.clone();
        for (path, link) in self.files_out.iter() {
            if !path.to_ascii_lowercase().ends_with(".canvas") {
                continue;
            }
            let current = vault.clone();
            let notes = changed.clone();
            let view = link.view.downgrade();
            cx.defer(move |cx| {
                let _ = view.update(cx, |s, cx| {
                    if s.file_host.is_some() {
                        s.v = current;
                        s.poll_board_sources(notes, cx);
                    }
                });
            });
        }
        // A checkbox edit keeps the file length and may also keep the
        // timestamp on coarse filesystems. Invalidate older in-flight reads.
        if let Some(paths) = changed {
            for v in self.watched_boards() {
                if v.pending.is_some()
                    || matches!(&paths, SourceChanges::Paths(set) if set.contains(&v.path))
                    || paths.affects(&v.cards)
                {
                    v.refresh_cards = true;
                }
            }
            self.probe_board_changes(None, true, cx);
        } else {
            self.probe_local_boards(None, cx);
        }
    }

    pub(super) fn notify_canvas_write(&mut self, path: &str, cx: &mut Context<Self>) {
        self.refresh_canvas_peers(path, true, cx);
        if let Some(host) = &self.file_host {
            let path = path.to_owned();
            let writer = cx.entity_id();
            host.with_owner(
                move |desk, _, cx| {
                    desk.refresh_canvas_peers(&path, false, cx);
                    desk.after_canvas_write(&path, cx);
                    desk.refresh_canvas_windows(&path, Some(writer), cx);
                },
                cx,
            );
            return;
        }
        self.after_canvas_write(path, cx);
        self.refresh_canvas_windows(path, None, cx);
    }

    fn refresh_canvas_windows(&self, path: &str, writer: Option<EntityId>, cx: &mut Context<Self>) {
        for link in self.files_out.links(path) {
            if Some(link.view.entity_id()) == writer {
                continue;
            }
            let child = link.view.downgrade();
            let path = path.to_owned();
            cx.defer(move |cx| {
                let _ = child.update(cx, |desk, cx| {
                    if desk
                        .file_host
                        .as_ref()
                        .is_some_and(|host| host.path == path)
                    {
                        desk.refresh_canvas_peers(&path, false, cx);
                    }
                });
            });
        }
    }

    fn after_canvas_write(&mut self, path: &str, cx: &mut Context<Self>) {
        let changed = std::collections::BTreeSet::from([path.to_owned()]);
        self.search_index.invalidate_paths(&changed);
        if let Some(tags) = &mut self.tags {
            tags.invalidate_paths(&changed);
            self.poll_tag_changes(cx);
        }
        self.forget_graph_rewrites(&changed, cx);
        self.poll_base_inputs(Some(SourceChanges::Paths(Arc::new(changed))), cx);
        self.refresh_content_views(cx);
    }

    fn refresh_canvas_peers(&mut self, path: &str, writer: bool, cx: &mut Context<Self>) {
        let active = self
            .board
            .as_ref()
            .filter(|_| writer)
            .map(|v| v.generation.clone());
        for v in self.watched_boards().filter(|v| v.path == path) {
            if active
                .as_ref()
                .is_some_and(|id| Arc::ptr_eq(id, &v.generation))
            {
                continue;
            }
            // Discard the result of reads that began before the commit.
            if v.source_check != SourceCheck::Idle || v.pending.is_some() {
                v.refresh_cards = true;
            }
        }
        self.probe_local_boards(Some(path), cx);
    }

    pub(super) fn probe_local_boards(&mut self, only: Option<&str>, cx: &mut Context<Self>) {
        self.probe_board_changes(only, false, cx)
    }

    fn probe_board_changes(
        &mut self,
        only: Option<&str>,
        forced_only: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.canvas || self.move_progress.is_some() {
            return;
        }
        self.sync_canvas_bases(true, cx);
        let vault = self.v.clone();
        let probes = self
            .watched_boards()
            .filter(|v| {
                v.source_check == SourceCheck::Idle
                    && v.pending.is_none()
                    && (!forced_only || v.refresh_cards)
                    && only.is_none_or(|path| path == v.path)
            })
            .map(|v| {
                let force = std::mem::take(&mut v.refresh_cards);
                v.source_check = if force {
                    SourceCheck::Forced
                } else {
                    SourceCheck::Poll
                };
                Probe {
                    identity: Arc::downgrade(&v.generation),
                    path: v.path.clone(),
                    revision: v.data.file_revision().to_owned(),
                    cards: v.cards.clone(),
                    force,
                }
            })
            .collect::<Vec<_>>();
        if probes.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            for probe in probes {
                if probe.identity.strong_count() == 0 {
                    continue;
                }
                let current = vault.clone();
                let (identity, update) = cx
                    .background_executor()
                    .spawn(async move {
                        let update = probe.run(&current);
                        (probe.identity, update)
                    })
                    .await;
                if this
                    .update(cx, |s, cx| {
                        s.finish_board_probe(&vault, identity, update, cx)
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach()
    }
    fn finish_board_probe(
        &mut self,
        vault: &Arc<Vault>,
        identity: Weak<()>,
        update: vault::Result<Option<Prepared>>,
        cx: &mut Context<Self>,
    ) {
        let valid =
            Arc::ptr_eq(&self.v, vault) && self.move_progress.is_none() && self.workspace.canvas;
        let active = self
            .board
            .as_ref()
            .is_some_and(|v| identity.ptr_eq(&Arc::downgrade(&v.generation)));
        let Some(v) = self
            .watched_boards()
            .find(|v| identity.ptr_eq(&Arc::downgrade(&v.generation)))
        else {
            return;
        };
        let forced = std::mem::take(&mut v.source_check) == SourceCheck::Forced;
        if !valid {
            v.refresh_cards |= forced;
            return;
        }
        if v.refresh_cards {
            let path = v.path.clone();
            self.probe_local_boards(Some(&path), cx);
            return;
        }
        // A sharing violation must not consume the only hint that a
        // dependency changed without changing its stamp. Retry on next poll.
        v.refresh_cards = forced && update.is_err();
        let notice = match update {
            Ok(None) => None,
            Err(e) if v.error.is_some() => {
                if v.error.as_ref() != Some(&e) {
                    v.error = Some(e);
                    cx.notify()
                }
                return;
            }
            Err(e) => Some(format!("Не удалось обновить холст · {e}")),
            // A linked Markdown file changed without changing the JSON.
            // Replace previews only, preserving the editor and gesture state.
            Ok(Some(ready)) if ready.data.file_revision() == v.data.file_revision() => {
                v.cards = ready.cards;
                v.retain_scroll_sources(&ready.previews);
                v.previews = ready.previews;
                v.document_nodes = ready.document_nodes;
                v.images = ready.images;
                v.primary_images = ready.primary_images;
                v.code_queue.replace(ready.code_queue);
                v.restore_card_folds();
                if v.find.is_some() {
                    Self::scan_view(v, true, cx);
                }
                cx.notify();
                None
            }
            Ok(Some(_))
                if v.edit.is_some()
                    || v.history.is_some()
                    || v.gesture.is_some()
                    || v.wire.is_some()
                    || v.drag.is_some()
                    || v.scroll_drag.is_some()
                    || v.marquee.is_some()
                    || v.arrange.is_some() =>
            {
                Some(
                    "Холст изменён извне. Завершите действие или закройте правку для обновления"
                        .to_owned(),
                )
            }
            Ok(Some(ready)) => {
                let mut next = ready.into_view();
                next.steps = std::mem::take(&mut v.steps);
                next.steps.check(&next.path, &next.data);
                next.read_only = v.read_only;
                next.zoom = v.zoom;
                next.pan = v.pan;
                next.retain_camera(v);
                next.take_card_state(v);
                next.keep_matching_card_sources(v);
                next.restore_card_folds();
                next.restore_camera();
                next.resume = Some(v.suspend_view());
                next.resume_view(cx);
                let summary = next.summary();
                *v = next;
                if active {
                    self.status = format!("{summary} · обновлено извне")
                }
                cx.notify();
                return;
            }
        };
        if v.external != notice {
            if notice.is_some() {
                if let Some(edit) = &mut v.edit {
                    edit.reviewed = false
                }
                if let Some(h) = &mut v.history {
                    h.reviewed = false
                }
            }
            v.external = notice;
            cx.notify();
        }
    }
}

impl Probe {
    fn run(&self, vault: &Vault) -> vault::Result<Option<Prepared>> {
        let data = match vault.board_if_changed(&self.path, &self.revision)? {
            Some(data) => data,
            None if self.force || self.cards.changed(vault) => vault.board(&self.path)?,
            None => return Ok(None),
        };
        Prepared::new(self.path.clone(), data, vault).map(Some)
    }
}
