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
    editing: bool,
    view_name: Option<String>,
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
        } else if definition_changed {
            vault
                .refresh_base(&self.path, index, self.view_name.as_deref(), cancelled)
                .map(|(i, doc)| {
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
    fn watched_bases(
        &mut self,
        visible_only: bool,
    ) -> impl Iterator<Item = (&mut View, Option<&Embed>)> {
        self.base
            .iter_mut()
            .map(|v| (v, None))
            .chain(self.embeds.bases.watches())
            .chain(
                self.window_blocks
                    .values_mut()
                    .filter(move |v| !visible_only || v.active)
                    .flat_map(|v| v.blocks.watches()),
            )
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
            if !path.to_ascii_lowercase().ends_with(".base") {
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
        for (v, embed) in self.watched_bases(true) {
            if v.checking {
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
                editing: v.edit.is_some() || v.cell.is_some(),
                view_name: doc.and_then(|d| {
                    let name = d.views.get(v.index)?;
                    (name != "Без названия" && d.views.iter().filter(|n| *n == name).count() == 1)
                        .then(|| name.clone())
                }),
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
                let (probe, update, conflict) = cx
                    .background_executor()
                    .spawn(async move {
                        if probe.editing {
                            let conflict = probe
                                .definition
                                .as_ref()
                                .is_none_or(|rev| current.base_changed(&probe.path, rev));
                            (probe, None, conflict)
                        } else {
                            let update = probe.run(&current);
                            (probe, update, false)
                        }
                    })
                    .await;
                if this
                    .update(cx, |s, cx| {
                        s.finish_base_probe(&vault, probe, update, conflict, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach()
    }

    fn finish_base_probe(
        &mut self,
        vault: &Arc<Vault>,
        probe: Probe,
        update: Option<Update>,
        conflict: bool,
        cx: &mut Context<Self>,
    ) {
        let valid =
            Arc::ptr_eq(&self.v, &vault) && self.workspace.bases && self.move_progress.is_none();
        let Some((v, _)) = self
            .watched_bases(false)
            .find(|(v, _)| probe.token.ptr_eq(&Arc::downgrade(&v.generation)))
        else {
            return;
        };
        v.checking = false;
        if !valid || (v.edit.is_some() || v.cell.is_some()) != probe.editing {
            return;
        }
        if let Some(cell) = &mut v.cell {
            if conflict {
                cell.reviewed = false;
                cell.error =
                    Some("База изменилась. Скопируйте ввод и обновите представление".into());
                cx.notify();
            }
            return;
        }
        if let Some(edit) = &mut v.edit {
            if conflict {
                edit.reviewed = false;
            }
            let message=conflict.then(||"Файл базы изменён или недоступен. Скопируйте ввод и закройте правку для обновления".to_owned());
            if message != v.external {
                v.external = message;
                cx.notify()
            }
            return;
        }
        let Some(update) = update else {
            if v.external.take().is_some() {
                cx.notify()
            }
            return;
        };
        if v.sort != probe.sort
            || v.offset
                != probe
                    .position
                    .as_ref()
                    .map_or(0, |p| usize::from(p.page) * PAGE)
        {
            return;
        }
        if probe.embed.is_none()
            && matches!(v.data, Some(Ok(_)))
            && let Err(error) = &update.data
        {
            v.resize = None;
            v.cell_load = None;
            v.empty = None;
            let message = format!("Показана последняя доступная версия · {error}");
            if v.external.as_ref() != Some(&message) {
                v.external = Some(message);
                cx.notify()
            }
            return;
        }
        v.external = None;
        v.resize = None;
        v.cell_load = None;
        v.empty = None;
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
        v.tree = Arc::downgrade(vault);
        v.data = Some(update.data);
        v.generation = Arc::new(());
        v.refresh_images();
        cx.notify()
    }
}
