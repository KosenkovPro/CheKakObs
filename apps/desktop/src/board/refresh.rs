use super::*;
use std::sync::Weak;

struct Probe {
    identity: Weak<()>,
    path: String,
    revision: String,
    cards: Arc<vault::board::CardWatch>,
    force: bool,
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

    pub(super) fn poll_board_sources(&mut self, changed: Option<&str>, cx: &mut Context<Self>) {
        if !self.workspace.canvas || self.move_progress.is_some() {
            return;
        }
        let vault = self.v.clone();
        for (path, link) in &self.files_out {
            if !path.to_ascii_lowercase().ends_with(".canvas") {
                continue;
            }
            let current = vault.clone();
            let note = changed.map(str::to_owned);
            let view = link.view.downgrade();
            cx.defer(move |cx| {
                let _ = view.update(cx, |s, cx| {
                    if s.file_host.is_some() {
                        s.v = current;
                        s.poll_board_sources(note.as_deref(), cx);
                    }
                });
            });
        }
        // A checkbox edit keeps the file length and may also keep the
        // timestamp on coarse filesystems. Invalidate older in-flight reads.
        if let Some(path) = changed {
            for v in self.watched_boards() {
                if v.pending.is_some()
                    || v.data
                        .nodes
                        .iter()
                        .any(|n| matches!(&n.kind, Kind::File{file,..} if file==path))
                {
                    v.refresh_cards = true;
                }
            }
        }
        let probes = self
            .watched_boards()
            .filter(|v| !v.checking && v.pending.is_none())
            .map(|v| {
                v.checking = true;
                Probe {
                    identity: Arc::downgrade(&v.generation),
                    path: v.path.clone(),
                    revision: v.data.file_revision().to_owned(),
                    cards: v.cards.clone(),
                    force: std::mem::take(&mut v.refresh_cards),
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
        v.checking = false;
        if !valid || v.refresh_cards {
            return;
        }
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
                v.previews = ready.previews;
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
                    || v.drag.is_some() =>
            {
                Some(
                    "Холст изменён извне. Завершите действие или закройте правку для обновления"
                        .to_owned(),
                )
            }
            Ok(Some(ready)) => {
                let mut next = ready.into_view();
                next.read_only = v.read_only;
                next.zoom = v.zoom;
                next.pan = v.pan;
                next.retain_camera(v);
                next.card_folds = std::mem::take(&mut v.card_folds);
                next.card_scroll = std::mem::take(&mut v.card_scroll);
                next.figure_sources = std::mem::take(&mut v.figure_sources);
                next.unwrapped = std::mem::take(&mut v.unwrapped);
                next.restore_card_folds();
                next.restore_camera();
                next.selected_node = v
                    .selected_node
                    .and_then(|i| v.data.nodes.get(i))
                    .and_then(|n| next.data.index.get(&n.id).copied());
                if !v.multi.is_empty() {
                    let indices = v
                        .multi
                        .iter()
                        .filter_map(|&i| v.data.nodes.get(i))
                        .filter_map(|n| next.data.index.get(&n.id).copied())
                        .collect();
                    next.set_nodes(indices);
                }
                next.selected_edge = v
                    .selected_edge
                    .and_then(|i| v.data.edges.get(i))
                    .and_then(|e| next.data.edges.iter().position(|other| other.id == e.id));
                let summary = next.summary();
                next.find = v.find.take();
                if next.find.is_some() {
                    Self::scan_view(&mut next, true, cx);
                }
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
