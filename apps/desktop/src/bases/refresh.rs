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
    writes: Arc<vault::bases::RowWrites>,
    tree_changed: bool,
    editing: bool,
    cell: Option<Arc<vault::bases::CellDraft>>,
    request: Option<TabRequest>,
    position: Option<Position>,
    sort: Option<(usize, bool)>,
}
struct Update {
    interrupted_range: bool,
    unresolved: Option<Arc<embedded::Unresolved>>,
    data: vault::Result<Document>,
    index: usize,
    path: Option<String>,
    position: Option<Position>,
}
impl Probe {
    fn capture(v: &View, embed: Option<&Embed>, tree_changed: bool) -> Self {
        let doc = v.data.as_ref().and_then(|d| d.as_ref().ok());
        let position = doc.and_then(|d| d.position(v.sort, v.offset, [0, 0]));
        Self {
            token: Arc::downgrade(&v.generation),
            path: v.path.clone(),
            index: v.index,
            embed: embed.cloned(),
            definition: doc
                .and_then(|d| d.file_revision())
                .map(str::to_owned)
                .or_else(|| v.unresolved.as_ref().map(|u| u.revision.clone())),
            rows: doc.map(|d| d.rows_watch.clone()),
            writes: v.row_writes.clone(),
            tree_changed,
            editing: v.edit.is_some() || v.cell.is_some(),
            cell: v.cell.as_ref().map(|editor| editor.draft.clone()),
            request: v.pending_tab.clone().or_else(|| {
                let d = doc?;
                if let Some(name) = d.saved_view_name() {
                    Some(TabRequest::Named(name.to_owned()))
                } else {
                    d.file_revision()
                        .map(|rev| TabRequest::Numbered(rev.to_owned()))
                }
            }),
            position,
            sort: v.sort,
        }
    }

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
            && self.rows.as_ref().map_or_else(
                || self.definition.is_some(),
                |r| !r.changed_after_writes(vault, &self.writes, cancelled),
            )
        {
            return None;
        }
        if cancelled() {
            return None;
        }
        let mut path = None;
        let mut unresolved = None;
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
            let preview = match (selected, self.definition.as_deref()) {
                (Some(i), Some(revision)) => {
                    embed.preview_choice(vault, &self.path, revision, i, cancelled)
                }
                _ => embed.preview(vault, selected, cancelled),
            };
            embedded::unpack_preview(preview, &mut unresolved).map(|(p, i, doc)| {
                path = p;
                index = i;
                doc
            })
        } else {
            let preview = vault.preview_base(&self.path, index, self.request.as_ref(), cancelled);
            embedded::unpack_preview(preview, &mut unresolved).map(|(_, i, doc)| {
                index = i;
                doc
            })
        };
        let position = data
            .as_mut()
            .ok()
            .and_then(|d| d.restore_position(self.position.clone()));
        Some(Update {
            // Refresh the recovery banner with the same snapshot as the rows.
            // Treat unreadable journals as pending, just like initial loading.
            interrupted_range: vault.pending_base_range().unwrap_or(true),
            unresolved,
            data,
            index,
            path,
            position,
        })
    }
}
impl Desk {
    pub(super) fn watched_bases(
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
    // Refresh only the requested view. Keep the last good document and its
    // scroll position visible until the background read has been accepted.
    pub(super) fn refresh_base_view(
        &mut self,
        token: &Weak<()>,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !self.workspace.bases
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || cx.has_active_drag()
        {
            return Err("Workspace busy");
        }
        let vault = self.v.clone();
        let (v, _) = self
            .watched_bases(false)
            .find(|(v, embed)| embed.is_none() && token.ptr_eq(&Arc::downgrade(&v.generation)))
            .ok_or("Base view changed")?;
        if v.checking || v.data.is_none() || !v.can_reload() {
            return Err("Finish editing or wait for the base refresh");
        }
        let probe = Probe::capture(v, None, true);
        v.checking = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let current = vault.clone();
            let (probe, update) = cx
                .background_executor()
                .spawn(async move {
                    let update = probe.run(&current);
                    (probe, update)
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.finish_base_probe(&vault, probe, update, false, cx);
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    pub(crate) fn poll_bases(&mut self, cx: &mut Context<Self>) {
        self.poll_base_inputs(None, cx);
    }

    pub(crate) fn poll_base_inputs(
        &mut self,
        changed: Option<SourceChanges>,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.bases || self.move_progress.is_some() {
            return;
        }
        if let Some(paths) = &changed {
            // Queue even on hidden panes, draft forms and views being loaded.
            for (v, _) in self.watched_bases(false) {
                paths.enqueue(&mut v.row_writes);
            }
            self.invalidate_canvas_bases(paths, cx);
        }
        let vault = self.v.clone();
        let tree = Arc::downgrade(&vault);
        for (path, link) in self.files_out.iter() {
            let canvas = self.v.is_board(path);
            if !(path.to_ascii_lowercase().ends_with(".base") || canvas && changed.is_some()) {
                continue;
            }
            let writes = changed.clone();
            let view = link.view.downgrade();
            let current = vault.clone();
            cx.defer(move |cx| {
                let _ = view.update(cx, |s, cx| {
                    if s.file_host.is_some() {
                        s.v = current;
                        s.poll_base_inputs(writes, cx);
                    }
                });
            });
        }
        let mut probes = Vec::new();
        for (v, embed) in self.watched_bases(true) {
            // The inline cursor owns a draft, including a possible formula
            // preview. Rebuilding the table drops the entire selection object.
            if v.checking
                || v.item_review.is_some()
                || v.paste.is_some()
                || v.summary.is_some()
                || v.editing_cursor()
                || v.resize.is_some()
                || v.cell_load.is_some()
                || v.empty.is_some()
            {
                continue;
            }
            let Some(_) = v.data.as_ref() else {
                continue;
            };
            // Fenced definitions are owned by the Markdown renderer. Replacing
            // the block drops the search. Keep the loaded rows stable until
            // search closes, without checking a nonexistent .base revision.
            if v.inline_search_id().is_some() && matches!(embed, Some(Embed::Block { .. })) {
                continue;
            }
            probes.push(Probe::capture(v, embed, !v.tree.ptr_eq(&tree)));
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
                            let conflict = if let Some(cell) = &probe.cell {
                                cell.verify(&current).is_err()
                            } else {
                                probe
                                    .definition
                                    .as_ref()
                                    .is_none_or(|rev| current.base_changed(&probe.path, rev))
                            };
                            let redirected = match &probe.embed {
                                Some(Embed::File { from, link }) if probe.tree_changed => !current
                                    .base_target(from, link)
                                    .is_some_and(|p| p.as_deref() == Ok(probe.path.as_str())),
                                _ => false,
                            };
                            (probe, None, conflict || redirected)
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
            Arc::ptr_eq(&self.v, vault) && self.workspace.bases && self.move_progress.is_none();
        let Some((v, _)) = self
            .watched_bases(false)
            .find(|(v, _)| probe.token.ptr_eq(&Arc::downgrade(&v.generation)))
        else {
            return;
        };
        v.checking = false;
        // Incoming writes detach the queue via Arc::make_mut. Never accept
        // a result or clear paths added while its worker was running.
        if !Arc::ptr_eq(&v.row_writes, &probe.writes) {
            cx.notify();
            return;
        }
        if !valid
            || v.item_review.is_some()
            || v.paste.is_some()
            || v.summary.is_some()
            || v.editing_cursor()
            || v.resize.is_some()
            || v.cell_load.is_some()
            || v.empty.is_some()
            || v.cell.is_some() != probe.cell.is_some()
            || (v.edit.is_some() || v.cell.is_some()) != probe.editing
        {
            return;
        }
        if let Some(cell) = &mut v.cell {
            if probe
                .cell
                .as_ref()
                .is_some_and(|draft| Arc::ptr_eq(draft, &cell.draft))
                && cell.set_conflict(conflict)
            {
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
            if v.row_writes.pending() {
                v.row_writes = Arc::default();
                cx.notify();
            }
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
            && update.unresolved.is_none()
            && (v.unresolved.is_some() || matches!(v.data, Some(Ok(_))))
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
        v.interrupted_range = update.interrupted_range;
        v.row_writes = Arc::default();
        v.external = None;
        v.resize = None;
        v.cell_load = None;
        v.empty = None;
        if let (Some(Err(old)), Err(new)) = (&v.data, &update.data)
            && old == new
            && v.unresolved.as_ref().map(|u| (&u.path, &u.revision))
                == update.unresolved.as_ref().map(|u| (&u.path, &u.revision))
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
        // Capture at installation time. The user may have changed the range
        // since this worker started. A redirected embed must start unselected.
        let same_definition = update.path.as_ref().is_none_or(|path| path == &v.path)
            && matches!((&v.data, &update.data), (Some(Ok(old)), Ok(new))
                if old.display_revision() == new.display_revision());
        if !same_definition {
            v.formats.clear();
            v.formatted_csv.clear();
            v.embedded_separators.clear();
            v.csv_separator = Default::default();
        }
        let saved = match (&v.data, &update.data) {
            (Some(Ok(old)), Ok(_))
                if same_definition
                    && update.index == v.index
                    && offset == v.offset
                    && v.sort == update.position.as_ref().and_then(|p| p.sort) =>
            {
                v.saved_range(old)
            }
            _ => None,
        };
        v.offset = offset;
        v.sort = update.position.and_then(|p| p.sort);
        // Use the live fold selection, including clicks made after the probe started.
        // Never reuse numeric offsets from the previous result set.
        v.folds = match (&v.data, &update.data) {
            (Some(Ok(old)), Ok(new))
                if update.index == v.index
                    && update.path.as_ref().is_none_or(|path| path == &v.path)
                    && old.views.get(v.index) == new.views.get(update.index) =>
            {
                folds::Folds::restore(new, v.folds.capture(old).as_ref())
            }
            _ => Default::default(),
        };
        v.index = update.index;
        if let Some(path) = update.path {
            v.path = path
        }
        v.tree = Arc::downgrade(vault);
        v.found = None;
        v.revealing_row.set(false);
        if let Some(catalog) = &update.unresolved {
            v.path.clone_from(&catalog.path);
        }
        if probe.embed.is_none() {
            v.pending_tab = if update.data.is_err() {
                probe.request
            } else {
                None
            };
        }
        if v.unresolved.is_some() || update.unresolved.is_some() {
            v.catalog_cursor = None;
            v.choices = ScrollHandle::default();
            v.choice_geometry = Default::default();
        }
        v.unresolved = update.unresolved;
        v.data = Some(update.data);
        v.generation = Arc::new(());
        v.refresh_images_with_range(saved, cx);
        cx.notify()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn embedded_refresh_tracks_catalog_even_when_error_text_is_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Views.base");
        fs::write(dir.path().join("Row.md"), "row").unwrap();
        let write_view = |name: &str| {
            fs::write(
                &file,
                format!("views:\n  - type: table\n    name: {name}\n    order: [file.name]\n"),
            )
            .unwrap();
        };
        write_view("First");
        let vault = Vault::open(dir.path()).unwrap();
        let generation = Arc::new(());
        let mut probe = Probe {
            token: Arc::downgrade(&generation),
            path: "Views.base".into(),
            index: 0,
            embed: Some(Embed::File {
                from: "Row.md".into(),
                link: "Views.base#Wanted".into(),
            }),
            definition: None,
            rows: None,
            writes: Arc::default(),
            tree_changed: false,
            editing: false,
            cell: None,
            request: None,
            position: None,
            sort: None,
        };
        let first = probe.run(&vault).unwrap();
        let original = first.unresolved.unwrap();
        probe.definition = Some(original.revision.clone());
        assert!(probe.run(&vault).is_none());
        write_view("Second");
        let second = probe.run(&vault).unwrap();
        assert_eq!(first.data.err(), second.data.err());
        let replacement = second.unresolved.unwrap();
        assert_ne!(original.revision, replacement.revision);
        probe.definition = Some(replacement.revision.clone());
        write_view("Wanted");
        let recovered = probe.run(&vault).unwrap();
        assert!(recovered.unresolved.is_none());
        assert_eq!(recovered.data.unwrap().link_name(), Some("Wanted"));
    }
}
