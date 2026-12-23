use super::*;
use std::sync::Weak;
use vault::bases::{Embed, Position, RowWatch};

struct Probe {
    token: Weak<()>,
    path: String,
    index: usize,
    embed: Option<Embed>,
    definition: Option<String>,
    rows: Option<Arc<RowWatch>>,
    tree_changed: bool,
    position: Option<Position>,
    sort: Option<(usize, bool)>,
}
struct Update {
    data: vault::Result<Document>,
    index: usize,
    path: Option<String>,
    position: Option<Position>,
}
impl Probe {
    fn run(&self, vault: &Vault) -> Option<Update> {
        let cancelled = || self.token.strong_count() == 0;
        if cancelled() {
            return None;
        }
        let definition_changed = self
            .definition
            .as_deref()
            .is_some_and(|rev| vault.base_changed(&self.path, rev));
        if !definition_changed
            && !self.tree_changed
            && self
                .rows
                .as_ref()
                .is_some_and(|r| !r.changed(vault, cancelled))
        {
            return None;
        }
        if cancelled() {
            return None;
        }
        let mut path = None;
        let mut index = self.index;
        let mut data = if let Some(embed) = &self.embed {
            let same_target = match embed {
                Embed::File { from, link } if self.tree_changed => vault
                    .base_target(from, link)
                    .is_some_and(|p| p.as_deref() == Ok(self.path.as_str())),
                _ => true,
            };
            let selected =
                (same_target && !definition_changed && self.rows.is_some()).then_some(self.index);
            embed.load(vault, selected, cancelled).map(|(p, i, doc)| {
                path = p;
                index = i;
                doc
            })
        } else {
            vault.base(&self.path, index, cancelled)
        };
        let position = data
            .as_mut()
            .ok()
            .and_then(|d| d.restore_position(self.position.clone()));
        Some(Update {
            data,
            index,
            path,
            position,
        })
    }
}
impl Desk {
    fn watched_bases(&mut self) -> impl Iterator<Item = (&mut View, Option<&Embed>)> {
        self.base
            .iter_mut()
            .map(|v| (v, None))
            .chain(self.embeds.bases.watches())
            .chain(
                self.split
                    .iter_mut()
                    .chain(self.grid.branches.iter_mut().map(|(_, p)| p))
                    .flat_map(|pane| {
                        let view = match &mut pane.file {
                            Some(pane_file::Preview::Base(v)) => Some((v.as_mut(), None)),
                            _ => None,
                        };
                        view.into_iter().chain(pane.embeds.bases.watches())
                    }),
            )
    }
    pub(crate) fn poll_bases(&mut self, cx: &mut Context<Self>) {
        if !self.workspace.bases || self.move_progress.is_some() {
            return;
        }
        let vault = self.v.clone();
        let tree = Arc::downgrade(&vault);
        for (path, link) in &self.files_out {
            if !vault.is_base(path) {
                continue;
            }
            let view = link.view.downgrade();
            let current = vault.clone();
            cx.defer(move |cx| {
                let _ = view.update(cx, |s, cx| {
                    if s.file_host.is_some() {
                        s.v = current;
                        s.poll_bases(cx);
                    }
                });
            });
        }
        let mut probes = Vec::new();
        for (v, embed) in self.watched_bases() {
            if v.checking || v.edit.is_some() {
                continue;
            }
            let Some(data) = v.data.as_ref() else {
                continue;
            };
            let doc = data.as_ref().ok();
            let position = doc.and_then(|d| d.position(v.sort, v.offset, [0, 0]));
            probes.push(Probe {
                token: Arc::downgrade(&v.generation),
                path: v.path.clone(),
                index: v.index,
                embed: embed.cloned(),
                definition: doc.and_then(|d| d.file_revision()).map(str::to_owned),
                rows: doc.map(|d| d.rows_watch.clone()),
                tree_changed: !v.tree.ptr_eq(&tree),
                position,
                sort: v.sort,
            });
            v.checking = true;
        }
        if probes.is_empty() {
            return;
        }
        // Serialise checks so a note containing many bases cannot start a scan
        // per block in parallel. Keep the old grid interactive while evaluating.
        cx.spawn(async move |this, cx| {
            for probe in probes {
                let current = vault.clone();
                let (probe, update) = cx
                    .background_executor()
                    .spawn(async move {
                        let update = probe.run(&current);
                        (probe, update)
                    })
                    .await;
                if this
                    .update(cx, |s, cx| {
                        let valid = Arc::ptr_eq(&s.v, &vault) && s.workspace.bases;
                        let Some((v, _)) = s
                            .watched_bases()
                            .find(|(v, _)| probe.token.ptr_eq(&Arc::downgrade(&v.generation)))
                        else {
                            return;
                        };
                        v.checking = false;
                        let Some(update) = update else { return };
                        if !valid
                            || v.edit.is_some()
                            || v.sort != probe.sort
                            || v.offset
                                != probe
                                    .position
                                    .as_ref()
                                    .map_or(0, |p| usize::from(p.page) * PAGE)
                        {
                            return;
                        }
                        if let (Some(Err(old)), Err(new)) = (&v.data, &update.data)
                            && old == new
                        {
                            return;
                        }
                        let offset = update
                            .position
                            .as_ref()
                            .map_or(0, |p| usize::from(p.page) * PAGE);
                        if offset != v.offset || (v.sort.is_some() && update.position.is_none()) {
                            v.scroll = ScrollHandle::default();
                        }
                        v.offset = offset;
                        v.sort = update.position.and_then(|p| p.sort);
                        v.index = update.index;
                        if let Some(path) = update.path {
                            v.path = path
                        }
                        v.tree = tree.clone();
                        v.data = Some(update.data);
                        v.generation = Arc::new(());
                        v.refresh_images();
                        cx.notify()
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach()
    }
}
